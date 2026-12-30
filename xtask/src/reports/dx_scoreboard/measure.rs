//! Instruments for the `measured` scoreboard metrics.
//!
//! Every child runs through `crate::run::capture_output_measured`, the
//! shared owned-subprocess path, with an explicit deadline. Corpus runs use
//! a fresh `RIPR_CACHE_DIR` per repository so "cold" means no ripr cache,
//! and the warm check reuses that same cache.

mod check_admission;
mod diagnostics;
pub(crate) use check_admission::typed_cause_of_static_limit;
mod editor_refresh;

use super::{Config, CorpusEntry, Options, RunContext, Sample, SampleOutcome, compiler};
use crate::run::{
    ByteCaptureBudget, MeasuredOutput, capture_bytes_in_dir_with_budget,
    capture_bytes_in_dir_with_timeout, capture_output_measured,
};
#[cfg(test)]
pub(crate) use check_admission::{
    CHECK_SCHEMA_VERSION, OUTCOME_CLAIM_BOUNDARY, PRODUCER_TOOL, admit_check_document,
    permissive_json_exit_zero,
};
pub(crate) use check_admission::{
    CheckAdmission, CheckSubject, admit_check_sample, scan_check_contradictions,
};
use ripr::domain::RelationReason;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CACHE_ENV: &str = "RIPR_CACHE_DIR";
const PILOT_REPO_EXPOSURE_JSON: &str = "pilot repo-exposure.json";
/// Lifts the byte bound on `ripr check --format json` findings (`0` = full set).
const FINDINGS_BYTES_ENV: &str = "RIPR_CHECK_FINDINGS_BYTES";
const GIT_TIMEOUT: Duration = Duration::from_mins(10);
const SHORT_TIMEOUT: Duration = Duration::from_mins(2);
/// Warm-check samples are always draft. The flag is explicit so a checkout
/// `ripr.toml` cannot retarget the producer away from the admission subject
/// (#7273). Shared with `warm_check_args` so command and subject cannot drift.
pub(crate) const WARM_CHECK_MODE: &str = "draft";
/// Directory name of the paste-safety fixture root. It holds a space, a
/// command substitution that would create `PWNED` if a printed command left
/// it unquoted, an apostrophe and double quotes.
const HOSTILE_DIR: &str = "dx paste $(touch PWNED) it's \"q\"";
const CANARY: &str = "PWNED";
/// Subcommands whose printed invocations the paste board replays.
const COMMAND_WORDS: [&str; 17] = [
    "check",
    "explain",
    "context",
    "pilot",
    "agent",
    "first-pr",
    "outcome",
    "reports",
    "init",
    "doctor",
    "receipt",
    "pr-summary",
    "pr-evidence",
    "review-comments",
    "cache",
    "gate",
    "status",
];

pub(super) fn measure(
    config: &Config,
    options: &Options,
    samples: &mut Vec<Sample>,
) -> Result<RunContext, String> {
    let boards = &options.boards;
    let wants = |board: &str| boards.iter().any(|b| b == board);
    let needs_binary = ["speed", "ci", "trust", "paste"]
        .iter()
        .any(|board| wants(board));
    let mut context = RunContext {
        revision: git_revision(),
        runner_class: runner_class(),
        ..RunContext::default()
    };
    if !needs_binary {
        return Ok(context);
    }
    let binary = match &options.ripr_bin {
        Some(path) => path.clone(),
        None => {
            let built = build_binary(crate::run::tool_build_timeout()?)?;
            context.rustc = built.rustc;
            built.path
        }
    };
    let binary = fs::canonicalize(&binary)
        .map_err(|err| format!("ripr binary {}: {err}", binary.display()))?;
    // Record the binary relative to the checkout so a committed report does
    // not carry a host-specific absolute path.
    context.binary = std::env::current_dir()
        .ok()
        .and_then(|cwd| binary.strip_prefix(cwd).ok().map(Path::to_path_buf))
        .unwrap_or_else(|| binary.clone())
        .display()
        .to_string();
    context.analyzer_version = analyzer_version(&binary);

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let scratch = std::env::current_dir()
        .map_err(|err| format!("current dir: {err}"))?
        .join("target/ripr/dx-scoreboard")
        .join(format!("run-{}-{stamp}", std::process::id()));
    fs::create_dir_all(scratch.parent().ok_or("scoreboard scratch has no parent")?)
        .map_err(|err| format!("create scoreboard scratch parent: {err}"))?;
    fs::create_dir(&scratch)
        .map_err(|err| format!("create scoreboard scratch {}: {err}", scratch.display()))?;
    let result = measure_in(config, options, &binary, &scratch, samples, &mut context);
    let _ = fs::remove_dir_all(&scratch);
    result.map(|()| context)
}

fn measure_in(
    config: &Config,
    options: &Options,
    binary: &Path,
    scratch: &Path,
    samples: &mut Vec<Sample>,
    context: &mut RunContext,
) -> Result<(), String> {
    let wants = |board: &str| options.boards.iter().any(|b| b == board);
    let timeout = Duration::from_millis(options.timeout_ms);
    if wants("speed") || wants("trust") {
        for (index, entry) in selected_corpus(config, options)?.into_iter().enumerate() {
            let corpus =
                measure_corpus_entry(entry, options, binary, scratch, index, timeout, samples);
            context.corpus.push(corpus);
        }
    }
    if wants("ci") {
        samples.extend(measure_ci(binary, scratch));
    }
    if wants("trust") {
        samples.push(measure_bad_input(binary, scratch));
        samples.push(measure_hostile_repos(binary));
    }
    if wants("paste") {
        samples.extend(measure_paste(binary, scratch));
    }
    Ok(())
}

fn selected_corpus<'a>(
    config: &'a Config,
    options: &Options,
) -> Result<Vec<&'a CorpusEntry>, String> {
    for repo in &options.repos {
        if !config.corpus.iter().any(|entry| &entry.id == repo) {
            return Err(format!("--repo `{repo}` is not in the scoreboard corpus"));
        }
    }
    Ok(config
        .corpus
        .iter()
        .filter(|entry| {
            if options.repos.is_empty() {
                options.include_heavy || !entry.heavy
            } else {
                options.repos.contains(&entry.id)
            }
        })
        .collect())
}

// ------------------------------------------------------------- corpus ----

pub(super) fn measure_corpus_entry(
    entry: &CorpusEntry,
    options: &Options,
    binary: &Path,
    scratch: &Path,
    index: usize,
    timeout: Duration,
    samples: &mut Vec<Sample>,
) -> Value {
    let repo = Some(super::SampleRepo::named(entry.id.clone()));
    let sample = |metric: &str, outcome: SampleOutcome, detail: String| Sample {
        metric: metric.to_string(),
        repo: repo.clone(),
        outcome,
        detail,
    };
    let corpus_metrics = [
        "speed.cold_pilot_ms",
        "speed.cold_pilot_peak_rss_mb",
        "speed.warm_check_ms",
        "speed.warm_check_p50_ms",
        "speed.warm_check_p95_ms",
        "speed.warm_check_peak_rss_mb",
        "speed.editor_refresh_ms",
        "speed.editor_refresh_unanswered_progress_ms",
        "speed.editor_refresh_peak_rss_mb",
        "trust.editor_resilience_failures",
        "trust.self_contradictions",
    ];
    let destination = scratch.join(format!("checkout-{index}"));
    let checkout = match prepare_measured_checkout(entry, options, &destination) {
        Ok(path) => path,
        Err((missing, reason)) => {
            let (outcome, status) = if missing {
                (SampleOutcome::NotMeasured, "not_measured")
            } else {
                (SampleOutcome::Failed, "failed")
            };
            for metric in corpus_metrics {
                samples.push(sample(metric, outcome.clone(), reason.clone()));
            }
            return json!({
                "id": entry.id,
                "sha": entry.sha,
                "language": entry.language(),
                "size_tier": entry.size_tier,
                "status": status,
                "reason": reason,
            });
        }
    };

    let cache = scratch.join(format!("cache-{}", entry.id));
    let out = scratch.join(format!("pilot-{}", entry.id));
    if let Some(reason) = linked_target(&checkout) {
        for metric in corpus_metrics {
            samples.push(sample(metric, SampleOutcome::Failed, reason.clone()));
        }
        return json!({
            "id": entry.id,
            "sha": entry.sha,
            "url": entry.url,
            "language": entry.language(),
                "size_tier": entry.size_tier,
            "status": "failed",
            "reason": reason,
        });
    }
    let _ = fs::remove_dir_all(checkout.join("target/ripr"));
    let cache_text = cache.display().to_string();
    let mut envs = vec![(CACHE_ENV, cache_text.as_str())];
    envs.extend(crate::repo_exposure_latency_envs(
        crate::repo_exposure_receipt_token(),
    ));
    let root = checkout.display().to_string();

    let pilot_args = vec![
        "pilot".to_string(),
        "--root".to_string(),
        root.clone(),
        "--out".to_string(),
        out.display().to_string(),
        "--mode".to_string(),
        "ready".to_string(),
        "--max-seams".to_string(),
        "5".to_string(),
        "--quiet".to_string(),
    ];
    let mut contradictions: Option<(usize, Vec<String>)> = None;
    // Both documents must be scanned; one alone would undercount.
    let mut missing_sources: Vec<&str> = Vec::new();
    // Hash only a bounded regular executable; an invalid --ripr-bin must
    // not turn diagnostic identity into an unbounded FIFO/device read.
    // This observation does not qualify concurrent filesystem mutation.
    let binary_sha256 = fs::metadata(binary)
        .ok()
        .filter(|metadata| metadata.is_file() && metadata.len() <= 256 * 1024 * 1024)
        .and_then(|_| crate::reports::release_server::sha256_file_io(binary).ok());
    let mut invocations = Vec::new();
    let pilot = capture_output_measured(
        &binary.display().to_string(),
        &pilot_args,
        None,
        &envs,
        timeout,
        "dx-scoreboard cold pilot",
    );
    let summary = read_json_file(&out.join("pilot-summary.json"));
    invocations.push(diagnostics::record("pilot", &pilot, summary.as_ref(), None));
    match pilot {
        Ok(measured) => {
            let status = diagnostics::pilot_status(summary.as_ref());
            let complete = exited_zero(&measured) && status == "complete";
            let ms = duration_ms(&measured);
            // Only the bounded vocabulary reaches the retained detail; an
            // arbitrary producer string is never copied into the report.
            let reason = match diagnostics::pilot_reason(summary.as_ref()) {
                "not_reported" => None,
                reason => Some(reason),
            };
            let detail = format!(
                "exit {}, pilot status `{status}`{}{}",
                exit_label(&measured),
                pilot_reason_suffix(reason),
                if measured.output.timed_out {
                    ", harness deadline reached"
                } else {
                    ""
                }
            );
            samples.push(sample(
                "speed.cold_pilot_ms",
                if complete {
                    SampleOutcome::Value(ms)
                } else {
                    SampleOutcome::Incomplete(ms)
                },
                detail.clone(),
            ));
            samples.push(rss_sample(
                &sample,
                "speed.cold_pilot_peak_rss_mb",
                &measured,
                complete,
            ));
            if let Some(exposure) = read_json_file(&out.join("repo-exposure.json")) {
                let found = repo_exposure_contradictions(&exposure);
                contradictions = Some(merge_contradictions(contradictions, found));
            } else {
                missing_sources.push(PILOT_REPO_EXPOSURE_JSON);
            }
        }
        Err(err) => {
            missing_sources.push(PILOT_REPO_EXPOSURE_JSON);
            samples.push(sample(
                "speed.cold_pilot_ms",
                SampleOutcome::Failed,
                err.clone(),
            ));
            samples.push(sample(
                "speed.cold_pilot_peak_rss_mb",
                SampleOutcome::Failed,
                err,
            ));
        }
    }

    drop(summary);
    let base = entry
        .base_sha
        .clone()
        .unwrap_or_else(|| "HEAD~1".to_string());
    // Known checkout HEAD only. Missing means unknown, not "any head".
    let head = git(Some(&checkout), &["rev-parse", "HEAD"])
        .ok()
        .map(|output| output.trim().to_string())
        .filter(|value| !value.is_empty());
    let check_args = warm_check_args(&root, &base);
    let editor_base = base.clone();
    let mut subject = warm_check_subject(root, base, head);
    subject.expected_partial = entry.expected_partial.clone();
    // The contradiction scan reads every finding, so the measured check
    // renders the full set instead of the byte-bounded prefix that a large
    // diff (131 findings on `ripr-swarm-2026-10`) is otherwise cut to.
    let mut check_envs = warm_check_envs(&cache_text).to_vec();
    check_envs.extend(crate::repo_exposure_latency_envs(
        crate::repo_exposure_receipt_token(),
    ));
    // The first run warms the cache for this exact diff; the second is the
    // edit-check loop a developer repeats. Warm-up success is required
    // before the measured population may be described as warm.
    let warmup = capture_output_measured(
        &binary.display().to_string(),
        &check_args,
        None,
        &check_envs,
        timeout,
        "dx-scoreboard warm-up check",
    );
    // N measured runs follow the warm-up. The first run that is not an
    // admitted success ends the series: the rest would only repeat a failure,
    // and `record_warm_check` reports the series as incomplete.
    invocations.push(diagnostics::record(
        "check_warmup",
        &warmup,
        None,
        Some(&subject),
    ));
    let mut measured_runs = Vec::new();
    let mut attempted = 0;
    let mut measured_error = None;
    if matches!(&warmup, Ok(warmup) if !warmup.output.timed_out) {
        for _ in 0..options.samples.max(1) {
            let captured = capture_output_measured(
                &binary.display().to_string(),
                &check_args,
                None,
                &check_envs,
                timeout,
                "dx-scoreboard warm check",
            );
            invocations.push(diagnostics::record(
                "check_measured",
                &captured,
                None,
                Some(&subject),
            ));
            attempted += 1;
            match captured {
                Ok(run) => {
                    let stop = run.output.timed_out || !exited_zero(&run);
                    measured_runs.push(run);
                    if stop {
                        break;
                    }
                }
                Err(err) => {
                    measured_error = Some(err);
                    break;
                }
            }
        }
    }
    for _ in attempted..options.samples.max(1) {
        invocations.push(diagnostics::not_run("check_measured"));
    }
    let measured = match measured_error {
        Some(err) => Err(err),
        None => Ok(measured_runs),
    };
    record_warm_check(
        &sample,
        &subject,
        warmup,
        measured,
        samples,
        &mut contradictions,
        &mut missing_sources,
    );

    // The same edit-save refresh through the editor server, once with the
    // client answering progress creation and once never answering it.
    for (metric, reply) in [
        (
            "speed.editor_refresh_ms",
            editor_refresh::ProgressReply::Answer,
        ),
        (
            "speed.editor_refresh_unanswered_progress_ms",
            editor_refresh::ProgressReply::Withhold,
        ),
    ] {
        let refresh = editor_refresh::measure_editor_refresh(
            binary,
            &checkout,
            &editor_base,
            &envs,
            reply,
            timeout,
        );
        samples.push(match &refresh {
            Ok(Some(refresh)) => sample(
                metric,
                if refresh.complete() {
                    SampleOutcome::Value(refresh.ms)
                } else {
                    SampleOutcome::Incomplete(refresh.ms)
                },
                format!(
                    "edited save of `{}` against {editor_base}, terminal state `{}`",
                    refresh.file, refresh.state
                ),
            ),
            Ok(None) => sample(
                metric,
                SampleOutcome::NotMeasured,
                format!("{editor_base}..HEAD changes no Rust file to open in the editor"),
            ),
            Err(err) => sample(metric, SampleOutcome::Failed, err.clone()),
        });
        // The server's memory after the ordinary edited save: a long-lived
        // editor process is judged on residency, not only on latency.
        if reply == editor_refresh::ProgressReply::Answer {
            samples.push(match &refresh {
                Ok(Some(refresh)) => match refresh.peak_rss_bytes {
                    Some(bytes) => {
                        let mb = bytes as f64 / (1024.0 * 1024.0);
                        sample(
                            "speed.editor_refresh_peak_rss_mb",
                            if refresh.complete() {
                                SampleOutcome::Value(mb)
                            } else {
                                SampleOutcome::Incomplete(mb)
                            },
                            format!(
                                "VmHWM of `ripr lsp --stdio` after the edited save of `{}`",
                                refresh.file
                            ),
                        )
                    }
                    None => sample(
                        "speed.editor_refresh_peak_rss_mb",
                        SampleOutcome::NotMeasured,
                        "peak memory sampling needs Linux /proc".to_string(),
                    ),
                },
                Ok(None) => sample(
                    "speed.editor_refresh_peak_rss_mb",
                    SampleOutcome::NotMeasured,
                    format!("{editor_base}..HEAD changes no Rust file to open in the editor"),
                ),
                Err(err) => sample(
                    "speed.editor_refresh_peak_rss_mb",
                    SampleOutcome::Failed,
                    err.clone(),
                ),
            });
        }
    }

    samples.push(
        match editor_refresh::measure_editor_resilience(
            binary,
            &checkout,
            &editor_base,
            &envs,
            timeout,
        ) {
            Ok(Some(resilience)) => sample(
                "trust.editor_resilience_failures",
                SampleOutcome::Value(resilience.failures.len() as f64),
                if resilience.failures.is_empty() {
                    format!(
                        "a burst of saves settled and a terminated server restarted cleanly on `{}`",
                        resilience.file
                    )
                } else {
                    resilience.failures.join("; ")
                },
            ),
            Ok(None) => sample(
                "trust.editor_resilience_failures",
                SampleOutcome::NotMeasured,
                format!("{editor_base}..HEAD changes no Rust file to open in the editor"),
            ),
            Err(err) => sample(
                "trust.editor_resilience_failures",
                SampleOutcome::Failed,
                err,
            ),
        },
    );

    let (outcome, detail) = contradiction_outcome(contradictions, &missing_sources);
    samples.push(sample("trust.self_contradictions", outcome, detail));
    let mut row = measured_corpus_entry(entry, &editor_base);
    row["terminal_evidence"] = json!({
        "schema_version": "1",
        "commands": ["pilot", "check"],
        "binary_identity_limitation": binary_sha256.is_none().then_some("binary_sha256_unavailable"),
        "binary_sha256_before_pilot": binary_sha256,
        "root_identity_sha256": crate::blind_journey::sha256_hex(subject.root.as_bytes()),
        "base": subject.base,
        "pilot_mode": "ready",
        "check_mode": WARM_CHECK_MODE,
        "invocations": invocations,
    });
    row
}

/// Retain the workload actually selected by the corpus producer. The effective
/// base is shared with the check/editor argv, not recovered from a later config.
pub(super) fn measured_corpus_entry(entry: &CorpusEntry, base: &str) -> Value {
    json!({
        "id": entry.id,
        "sha": entry.sha,
        "url": entry.url,
        "language": entry.language(),
        "base": base,
        "expected_partial": entry.expected_partial,
        "size_tier": entry.size_tier,
        "status": "measured",
    })
}

/// Measured `ripr check` argv for a warm-check sample. `--mode draft` is
/// explicit (same precedent as the corpus pilot's `--mode ready`) so the
/// producer cannot inherit a non-draft checkout `ripr.toml`.
pub(crate) fn warm_check_args(root: &str, base: &str) -> Vec<String> {
    vec![
        "check".to_string(),
        "--root".to_string(),
        root.to_string(),
        "--base".to_string(),
        base.to_string(),
        "--format".to_string(),
        "json".to_string(),
        "--mode".to_string(),
        WARM_CHECK_MODE.to_string(),
    ]
}

/// Environment for the warm-check pair: the corpus cache plus the unbounded
/// findings rendering the contradiction scan needs. Without the second entry
/// a large diff is cut to a prefix and the scan reports `incomplete`.
pub(crate) fn warm_check_envs(cache: &str) -> [(&str, &str); 2] {
    [(CACHE_ENV, cache), (FINDINGS_BYTES_ENV, "0")]
}

pub(crate) fn warm_check_subject(root: String, base: String, head: Option<String>) -> CheckSubject {
    CheckSubject {
        root,
        mode: WARM_CHECK_MODE.to_string(),
        base,
        head,
        expected_partial: None,
    }
}

/// Pre-#7273 argv: no `--mode`, so a checkout `ripr.toml` can retarget the
/// producer. Restoring this as `warm_check_args` must fail the discriminator.
#[cfg(test)]
pub(crate) fn check_args_without_explicit_mode(root: &str, base: &str) -> Vec<String> {
    vec![
        "check".to_string(),
        "--root".to_string(),
        root.to_string(),
        "--base".to_string(),
        base.to_string(),
        "--format".to_string(),
        "json".to_string(),
    ]
}

/// Warm-check speed metrics that share one duration series: `speed.warm_check_ms`
/// (the p50, kept so ceilings and baselines written for the single-sample
/// metric keep their meaning), then the explicit p50 and p95.
const WARM_MS_METRICS: [&str; 3] = [
    "speed.warm_check_ms",
    "speed.warm_check_p50_ms",
    "speed.warm_check_p95_ms",
];
const WARM_RSS_METRIC: &str = "speed.warm_check_peak_rss_mb";
/// Below this many samples the nearest-rank p95 is the maximum.
pub(crate) const P95_DISTINCT_FROM_MAX_AT: usize = 20;

/// The warm document of a row's declared expected partial outcome. It is
/// deliberately never contradiction-scanned, which is a declared scope, not a
/// measurement that stopped short (#12052, #10809).
pub(crate) const DECLARED_PARTIAL_WARM_JSON: &str =
    "warm check JSON (declared expected partial outcome)";

/// Nearest-rank percentile of an ascending series: the value at 1-based rank
/// `ceil(pct / 100 * n)`. With fewer than 20 samples the p95 rank is `n`, so
/// p95 is the maximum; this is stated in the report rather than interpolated.
pub(crate) fn nearest_rank(sorted: &[f64], pct: usize) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (pct * sorted.len()).div_ceil(100);
    sorted.get(rank.clamp(1, sorted.len()) - 1).copied()
}

fn push_warm_ms(
    sample: &dyn Fn(&str, SampleOutcome, String) -> Sample,
    samples: &mut Vec<Sample>,
    outcome: impl Fn(&str) -> SampleOutcome,
    detail: impl Fn(&str) -> String,
) {
    for metric in WARM_MS_METRICS {
        samples.push(sample(metric, outcome(metric), detail(metric)));
    }
}

/// Admit a warm-up plus a series of measured check runs. Incomplete children
/// keep raw duration/RSS; a measured capture error after warm-up is `Failed`
/// on every warm-check metric so `--gate` sees a broken instrument. Only a
/// successful warm-up and a series in which every run completed the intended
/// subject may enter the comparable complete-work population. An empty
/// series means the measured runs were not taken.
///
/// The series yields `speed.warm_check_p50_ms`, `speed.warm_check_p95_ms`
/// (nearest rank; the maximum below 20 samples), `speed.warm_check_ms` (the
/// p50) and `speed.warm_check_peak_rss_mb` (the maximum over the series).
pub(crate) fn record_warm_check(
    sample: &dyn Fn(&str, SampleOutcome, String) -> Sample,
    subject: &CheckSubject,
    warmup: Result<MeasuredOutput, String>,
    measured: Result<Vec<MeasuredOutput>, String>,
    samples: &mut Vec<Sample>,
    contradictions: &mut Option<(usize, Vec<String>)>,
    missing_sources: &mut Vec<&str>,
) {
    let warmup_admission = match &warmup {
        Ok(warmup) => admit_measured(warmup, subject),
        Err(_) => CheckAdmission::Rejected {
            reason: "warm-up capture failed".to_string(),
        },
    };
    let warmup_ok = warmup_admission.is_admitted();
    match (warmup, measured) {
        (Err(err), _) => {
            missing_sources.push("warm check JSON");
            push_warm_ms(
                sample,
                samples,
                |_| SampleOutcome::Failed,
                |_| format!("warm-up capture failed: {err}"),
            );
            samples.push(sample(WARM_RSS_METRIC, SampleOutcome::Failed, err));
        }
        (Ok(_), Err(err)) => {
            missing_sources.push("warm check JSON");
            push_warm_ms(
                sample,
                samples,
                |_| SampleOutcome::Failed,
                |_| {
                    format!(
                        "warm-up {}; measured capture failed: {err}",
                        warmup_admission.reason()
                    )
                },
            );
            samples.push(sample(WARM_RSS_METRIC, SampleOutcome::Failed, err));
        }
        (Ok(warmup), Ok(runs)) if runs.is_empty() => {
            missing_sources.push("warm check JSON");
            let ms = duration_ms(&warmup);
            push_warm_ms(
                sample,
                samples,
                |_| SampleOutcome::Incomplete(ms),
                |_| {
                    format!(
                        "exit {}, warm-up {}; measured run not taken",
                        exit_label(&warmup),
                        warmup_admission.reason()
                    )
                },
            );
            samples.push(rss_sample(sample, WARM_RSS_METRIC, &warmup, false));
        }
        (Ok(_warmup), Ok(runs)) => {
            let admissions: Vec<CheckAdmission> = runs
                .iter()
                .map(|run| admit_measured(run, subject))
                .collect();
            let first = &runs[0];
            let admission = &admissions[0];
            let all_admitted = admissions.iter().all(CheckAdmission::is_admitted);
            let complete = warmup_ok && all_admitted;
            let mut durations: Vec<f64> = runs.iter().map(duration_ms).collect();
            durations.sort_by(f64::total_cmp);
            let p50 = nearest_rank(&durations, 50).unwrap_or_default();
            let p95 = nearest_rank(&durations, 95).unwrap_or_default();
            let findings = admission
                .findings()
                .map(|count| count.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let mut detail = format!(
                "exit {}, {findings} finding(s) on {}..HEAD",
                exit_label(first),
                subject.base
            );
            if !warmup_ok {
                detail.push_str(&format!(
                    "; warm-up did not establish a valid warm population ({})",
                    warmup_admission.reason()
                ));
            }
            if !all_admitted {
                for (index, run_admission) in admissions.iter().enumerate() {
                    if !run_admission.is_admitted() {
                        detail.push_str(&format!(
                            "; sample {} of {} was not admitted ({})",
                            index + 1,
                            runs.len(),
                            run_admission.reason()
                        ));
                    }
                }
            } else if !admission.is_complete() {
                // An expected partial outcome is admitted but stays visibly
                // partial: its reason names the limit it stopped at.
                detail.push_str(&format!("; {}", admission.reason()));
            }
            if admissions.iter().any(CheckAdmission::rendering_truncated) {
                detail.push_str("; findings array rendering was truncated");
            }
            let series = durations
                .iter()
                .map(|ms| format!("{ms:.0}"))
                .collect::<Vec<_>>()
                .join(", ");
            let rank_note = if durations.len() < P95_DISTINCT_FROM_MAX_AT {
                format!("; p95 is the maximum with fewer than {P95_DISTINCT_FROM_MAX_AT} samples")
            } else {
                String::new()
            };
            detail.push_str(&format!(
                "; {} warm sample(s) ms sorted [{series}], nearest-rank p50 {p50:.0}, p95 {p95:.0}{rank_note}",
                durations.len()
            ));
            let value_of = |metric: &str| {
                let ms = if metric == "speed.warm_check_p95_ms" {
                    p95
                } else {
                    p50
                };
                if complete {
                    SampleOutcome::Value(ms)
                } else {
                    SampleOutcome::Incomplete(ms)
                }
            };
            push_warm_ms(sample, samples, value_of, |_| detail.clone());
            // The peak is the worst run: a ceiling on memory is a ceiling on
            // every run, not on the typical one.
            let peak_run = runs
                .iter()
                .max_by_key(|run| run.peak_rss_bytes)
                .unwrap_or(first);
            let mut rss = rss_sample(sample, WARM_RSS_METRIC, peak_run, complete);
            if runs.len() > 1 {
                rss.detail
                    .push_str(&format!("; maximum over {} warm samples", runs.len()));
            }
            samples.push(rss);
            // Trust may scan only an admitted complete document. A rejected
            // subject, an incomplete analysis or an expected partial outcome
            // cannot contribute a clean zero. A fully admitted declared
            // partial series is named apart from a missing document, so the
            // contradiction sample can say it was out of scope.
            if admission.is_complete() {
                match serde_json::from_str::<Value>(&first.output.stdout) {
                    Ok(json) => match check_contradictions(&json) {
                        Ok(found) => {
                            *contradictions =
                                Some(merge_contradictions(contradictions.take(), found));
                        }
                        Err(_) => missing_sources.push("warm check JSON"),
                    },
                    Err(_) => missing_sources.push("warm check JSON"),
                }
            } else if complete && matches!(admission, CheckAdmission::ExpectedPartial { .. }) {
                missing_sources.push(DECLARED_PARTIAL_WARM_JSON);
            } else {
                missing_sources.push("warm check JSON");
            }
        }
    }
}

fn admit_measured(measured: &MeasuredOutput, subject: &CheckSubject) -> CheckAdmission {
    admit_check_sample(
        measured.output.timed_out,
        exited_zero(measured),
        &measured.output.stdout,
        subject,
    )
}

/// Why earlier ripr state in `checkout` must not be cleared, if it must not.
/// A checkout that ships `target` or `target/ripr` as a symlink would point
/// the delete outside the checkout.
pub(crate) fn linked_target(checkout: &Path) -> Option<String> {
    let is_link =
        |path: &Path| fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
    (is_link(&checkout.join("target")) || is_link(&checkout.join("target/ripr"))).then(|| {
        "checkout has a symlinked target/ or target/ripr; refusing to clear it \
         (remove the link from the checkout or pin a SHA without it)"
            .to_string()
    })
}

/// The contradiction sample. Both documents must be scanned; a count from
/// one alone would undercount, so it is incomplete rather than a value.
///
/// One exception: when the only unscanned document is the warm check of a
/// row's declared expected partial outcome and the pilot scan found nothing,
/// the scan is out of the row's declared scope rather than stopped short, so
/// the sample is `not_measured` with that reason. Read as `incomplete`, every
/// new expected-partial row would fail the gate as a lost completion until a
/// baseline recorded it incomplete too (#10809). A contradiction the pilot
/// scan did find, or a pilot document that was not scanned, keeps the sample
/// incomplete, so it still fails closed.
pub(crate) fn contradiction_outcome(
    contradictions: Option<(usize, Vec<String>)>,
    missing_sources: &[&str],
) -> (SampleOutcome, String) {
    let declared_scope_only = !missing_sources.is_empty()
        && missing_sources
            .iter()
            .all(|source| *source == DECLARED_PARTIAL_WARM_JSON);
    match contradictions {
        Some((0, _)) if declared_scope_only => (
            SampleOutcome::NotMeasured,
            "not measured: the row's declared expected partial outcome is never \
             contradiction-scanned; pilot repo-exposure scanned, none found"
                .to_string(),
        ),
        Some((count, _)) if !missing_sources.is_empty() => (
            SampleOutcome::Incomplete(count as f64),
            format!("not scanned: {}", missing_sources.join(", ")),
        ),
        Some((count, examples)) => (
            SampleOutcome::Value(count as f64),
            if examples.is_empty() {
                "pilot repo-exposure and warm check JSON scanned".to_string()
            } else {
                format!("e.g. {}", examples.join("; "))
            },
        ),
        // A declared partial row never scans its warm document, so no count
        // means the pilot document itself was not scanned: that is stopped
        // short, not out of scope, and stays incomplete. A missing pilot
        // document likewise stays incomplete.
        None if missing_sources.contains(&PILOT_REPO_EXPOSURE_JSON)
            || missing_sources.contains(&DECLARED_PARTIAL_WARM_JSON) =>
        {
            (
                SampleOutcome::Incomplete(0.0),
                format!("not scanned: {}", missing_sources.join(", ")),
            )
        }
        None => (
            SampleOutcome::NotMeasured,
            "no pilot or check JSON to scan".to_string(),
        ),
    }
}

pub(crate) fn prepare_checkout(entry: &CorpusEntry, options: &Options) -> Result<PathBuf, String> {
    let dir = options.corpus_dir.join(&entry.id);
    if !dir.join(".git").exists() {
        if !options.clone {
            return Err(format!(
                "no checkout at {}; rerun with --clone to fetch the pinned corpus",
                dir.display()
            ));
        }
        fs::create_dir_all(&options.corpus_dir)
            .map_err(|err| format!("create {}: {err}", options.corpus_dir.display()))?;
        git(
            None,
            &["clone", "--quiet", &entry.url, &dir.display().to_string()],
        )?;
    }
    let dir = fs::canonicalize(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    verify_own_checkout(&dir)?;
    let dirty = git_no_lazy(
        Some(&dir),
        &["status", "--porcelain", "--untracked-files=no"],
    )?;
    if !dirty.trim().is_empty() {
        return Err(format!(
            "{} has local changes; the pinned corpus must be clean",
            dir.display()
        ));
    }
    if git_no_lazy(
        Some(&dir),
        &["cat-file", "-e", &format!("{}^{{commit}}", entry.sha)],
    )
    .is_err()
    {
        if !options.clone {
            return Err(format!(
                "{} lacks pin {}; rerun with --clone to fetch it",
                dir.display(),
                entry.sha
            ));
        }
        git(Some(&dir), &["fetch", "--quiet", "origin", &entry.sha])?;
    }
    let default_base = format!("{}~1", entry.sha);
    let base = entry.base_sha.as_deref().unwrap_or(&default_base);
    if let Err(reason) = verify_objects(&dir, &entry.sha, base) {
        if !options.clone {
            return Err(reason);
        }
        let mut args = vec![
            "fetch",
            "--quiet",
            "--refetch",
            "--no-filter",
            "origin",
            &entry.sha,
        ];
        if let Some(base_sha) = entry.base_sha.as_deref() {
            args.push(base_sha);
        }
        git(Some(&dir), &args)?;
        verify_objects(&dir, &entry.sha, base)?;
    }
    Ok(dir)
}

/// The producer and tests share this boundary; only an absent optional source
/// is not measured. Every failure after finding a source is an instrument failure.
pub(crate) fn prepare_measured_checkout(
    entry: &CorpusEntry,
    options: &Options,
    destination: &Path,
) -> Result<PathBuf, (bool, String)> {
    let source = prepare_checkout(entry, options).map_err(|reason| {
        let missing = !options.clone
            && matches!(
                fs::symlink_metadata(options.corpus_dir.join(&entry.id)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound
            );
        (missing, reason)
    })?;
    isolated_checkout(&source, &entry.sha, entry.base_sha.as_deref(), destination)
        .map_err(|reason| (false, reason))
}

fn verify_objects(dir: &Path, sha: &str, base: &str) -> Result<(), String> {
    git_no_lazy(
        Some(dir),
        &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
    )
    .map_err(|err| format!("cannot resolve base {base}: {err}"))?;
    let objects = git_no_lazy(
        Some(dir),
        &[
            "rev-list",
            "--objects",
            "--no-walk",
            "--missing=print",
            sha,
            base,
        ],
    )?;
    if objects.lines().any(|line| line.starts_with('?')) {
        return Err("checkout is missing objects required by its pin or base".to_string());
    }
    Ok(())
}

/// Path text safe to pass as a `git` argument. Windows `fs::canonicalize`
/// yields verbatim paths (`\\?\H:\...`, `\\?\UNC\server\...`); git parses
/// those as a remote host and refuses the clone, so strip the verbatim
/// prefix for argument use. Non-verbatim text passes through unchanged.
pub(crate) fn git_path_text(path: &Path) -> String {
    // Strict conversion first: the verbatim prefix is ASCII, so stripping
    // it from a UTF-8 path is exact. A non-UTF-8 path cannot be passed to
    // git as a text argument either way; keep the display text unchanged.
    let Some(text) = path.to_str().map(str::to_string) else {
        return path.display().to_string();
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

/// Copy Git objects and materialize only the pinned tree in run-owned scratch.
/// No worktree registration or shared checkout mutation survives this run.
fn isolated_checkout(
    source: &Path,
    sha: &str,
    base: Option<&str>,
    destination: &Path,
) -> Result<PathBuf, String> {
    git_no_lazy(
        None,
        &[
            "clone",
            "--quiet",
            // The pin is verified byte-for-byte; a host `core.autocrlf=true`
            // would materialize CRLF working files, and so would a corpus
            // `text=auto` attribute under the native `core.eol` on Windows.
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.eol=lf",
            "--no-checkout",
            "--dissociate",
            "--",
            &git_path_text(source),
            &git_path_text(destination),
        ],
    )?;
    if destination.join(".git/objects/info/alternates").exists() {
        return Err("isolated checkout retains an external object store".to_string());
    }
    git_no_lazy(Some(destination), &["checkout", "--quiet", "--detach", sha])?;
    if !git_no_lazy(Some(destination), &["rev-parse", "HEAD"])?
        .trim()
        .eq_ignore_ascii_case(sha)
    {
        return Err(format!("isolated checkout did not resolve to pin {sha}"));
    }
    verify_objects(destination, sha, base.unwrap_or("HEAD~1"))?;
    fs::canonicalize(destination).map_err(|err| format!("{}: {err}", destination.display()))
}

/// Refuse a corpus directory that is not the root of its own repository.
/// A `.git` left empty or partial (an interrupted clone, or a CI cache that
/// restored `target/` without the object store) makes git walk up to the
/// enclosing repository and use it as the corpus object source.
pub(crate) fn verify_own_checkout(dir: &Path) -> Result<(), String> {
    let output = git(Some(dir), &["rev-parse", "--show-toplevel"])?;
    // Strip only git's line ending; a directory name may end in spaces.
    let printed = output.trim_end_matches(['\n', '\r']);
    let toplevel = fs::canonicalize(printed).map_err(|err| format!("{printed}: {err}"))?;
    if toplevel == dir {
        Ok(())
    } else {
        Err(format!(
            "{} is not its own git checkout (git resolves it to {}); delete it and rerun with --clone",
            dir.display(),
            toplevel.display()
        ))
    }
}

/// Repository-location overrides a caller can leave in the environment (a git
/// hook sets `GIT_DIR`, for one). Corpus commands must resolve the corpus
/// checkout itself, never the caller's repository.
const GIT_ENV_REMOVE: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
];

pub(crate) fn git(cwd: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let output = capture_bytes_in_dir_with_timeout(
        Path::new("git"),
        &owned,
        cwd.unwrap_or_else(|| Path::new(".")),
        &[],
        &GIT_ENV_REMOVE,
        GIT_TIMEOUT,
        "git",
    )?;
    if output.timed_out {
        Err(format!(
            "git {} timed out after {} s",
            args.join(" "),
            GIT_TIMEOUT.as_secs()
        ))
    } else if output.status.is_some_and(|status| status.success()) {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn git_no_lazy(cwd: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut guarded = Vec::with_capacity(args.len() + 1);
    guarded.push("--no-lazy-fetch");
    guarded.extend_from_slice(args);
    git(cwd, &guarded)
}

/// Self-contradiction rules over one pilot `repo-exposure.json`:
/// `R1` a seam says reach is `no` while it lists a related test whose
/// relation establishes reach. Proximity relations (`same_test_file`,
/// `same_module`, `assertion_target_affinity` on a function owner, and the
/// other non-reaching relations) are listed
/// as suggestions beside `reach: no` by design (#5335, #6866), so they are
/// not a contradiction. A listed relation this scan cannot read, or a total
/// with no listed window to inspect, still counts: unknown is not clean.
pub(crate) fn repo_exposure_contradictions(exposure: &Value) -> (usize, Vec<String>) {
    let mut count = 0;
    let mut examples = Vec::new();
    for seam in exposure["seams"].as_array().into_iter().flatten() {
        let related = seam["related_tests_total"].as_u64().unwrap_or(0);
        if seam["evidence"]["reach"].as_str() == Some("no")
            && related > 0
            && listed_relation_may_establish_reach(seam)
        {
            count += 1;
            if examples.len() < 3 {
                examples.push(format!(
                    "R1 {}:{} reach `no` with {related} related tests",
                    seam["file"].as_str().unwrap_or("?"),
                    seam["line"]
                ));
            }
        }
    }
    (count, examples)
}

/// Whether any listed related test of a seam carries a relation that the
/// analyzer's own rule ([`RelationReason::establishes_reach`]) counts as a
/// path to the owner. The owner is read as a function, the strictest reading
/// for `assertion_target_affinity`; a module-level owner is not told apart.
fn listed_relation_may_establish_reach(seam: &Value) -> bool {
    let window = seam["related_tests"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    // The listed window is capped below the total and ranked by confidence
    // before relation, so an unlisted test may still be a reaching one.
    let total = seam["related_tests_total"].as_u64().unwrap_or(0);
    window.is_empty()
        || total > window.len() as u64
        || window.iter().any(|test| {
            serde_json::from_value::<RelationReason>(test["relation_reason"].clone())
                .map_or(true, |reason| reason.establishes_reach(true))
        })
}

/// Self-contradiction rules over one `ripr check --format json` result:
/// `R2` classification `no_static_path` while listing related tests;
/// `R3` evidence says related tests were found while listing none.
/// A missing findings array or a declared rendering prefix cannot be
/// scanned as a clean empty population.
pub(crate) fn check_contradictions(check: &Value) -> Result<(usize, Vec<String>), String> {
    scan_check_contradictions(check)
}

fn merge_contradictions(
    current: Option<(usize, Vec<String>)>,
    found: (usize, Vec<String>),
) -> (usize, Vec<String>) {
    let (mut count, mut examples) = current.unwrap_or((0, Vec::new()));
    count += found.0;
    for example in found.1 {
        if examples.len() < 4 {
            examples.push(example);
        }
    }
    (count, examples)
}

// ----------------------------------------------------------------- ci ----

fn measure_ci(binary: &Path, scratch: &Path) -> Vec<Sample> {
    let root = scratch.join("ci-init");
    let result = (|| -> Result<(usize, bool), String> {
        write_tiny_crate(&root)?;
        // `init --ci` refuses a root below a Git top level (#15389), and the
        // scratch dir lives under this checkout's `target/`, so the fixture is
        // its own repository, as a real adopter's checkout root would be.
        git(Some(&root), &["init", "-q"])?;
        let args = vec![
            "init".to_string(),
            "--root".to_string(),
            root.display().to_string(),
            "--ci".to_string(),
            "github".to_string(),
        ];
        let measured = capture_output_measured(
            &binary.display().to_string(),
            &args,
            Some(scratch),
            &[],
            SHORT_TIMEOUT,
            "dx-scoreboard init --ci github",
        )?;
        if !exited_zero(&measured) {
            return Err(format!(
                "ripr init --ci github exited {}: {}",
                exit_label(&measured),
                measured.output.stderr.trim()
            ));
        }
        let workflow = root.join(".github/workflows/ripr.yml");
        let text = fs::read_to_string(&workflow)
            .map_err(|err| format!("read {}: {err}", workflow.display()))?;
        Ok((text.lines().count(), builds_ripr_from_source(&text)))
    })();
    match result {
        Ok((lines, from_source)) => vec![
            Sample {
                metric: "ci.workflow_lines".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(lines as f64),
                detail: "lines in .github/workflows/ripr.yml from `ripr init --ci github`"
                    .to_string(),
            },
            Sample {
                metric: "ci.builds_ripr_from_source".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(if from_source { 1.0 } else { 0.0 }),
                detail: if from_source {
                    "workflow compiles ripr with `cargo install` and has no prebuilt download"
                        .to_string()
                } else {
                    "workflow downloads a prebuilt ripr release (`cargo install` only as fallback, if at all)".to_string()
                },
            },
        ],
        Err(err) => ["ci.workflow_lines", "ci.builds_ripr_from_source"]
            .iter()
            .map(|metric| Sample {
                metric: (*metric).to_string(),
                repo: None,
                outcome: SampleOutcome::Failed,
                detail: err.clone(),
            })
            .collect(),
    }
}

/// True when the workflow's only route to ripr is compiling it. A
/// `cargo install` kept as the fallback behind a prebuilt release download is
/// not counted: developers on supported runners never pay for it.
pub(crate) fn builds_ripr_from_source(workflow: &str) -> bool {
    let code = || {
        workflow
            .lines()
            .map(str::trim_start)
            .filter(|line| !line.starts_with('#'))
    };
    let compiles = code().any(|line| line.contains("cargo install ripr"));
    let downloads_prebuilt = code().any(|line| line.contains("/releases/download/"));
    compiles && !downloads_prebuilt
}

// -------------------------------------------------------------- trust ----

/// Commands pointed at a repository that does not exist. Each should refuse
/// with a nonzero exit; an exit of 0 is a false clean a developer or CI
/// script would read as success.
fn bad_input_commands(missing: &str, scratch: &str) -> Vec<Vec<String>> {
    let bad_pilot = format!("{scratch}/bad-pilot");
    let before = format!("{missing}/before.json");
    let after = format!("{missing}/after.json");
    let exposure = format!("{missing}/repo-exposure.json");
    let ledger = format!("{scratch}/bad-ledger.json");
    let rows: [&[&str]; 12] = [
        &["check", "--root", missing],
        &["check", "--root", missing, "--format", "json"],
        &["pilot", "--root", missing, "--out", &bad_pilot],
        &["first-pr", "--root", missing, "--head", "HEAD"],
        &["doctor", "--root", missing],
        &["init", "--root", missing, "--dry-run"],
        &["explain", "--root", missing, "probe:missing"],
        &["agent", "card", "--root", missing],
        &["outcome", "--before", &before, "--after", &after],
        &[
            "reports",
            "gap-ledger",
            "--root",
            missing,
            "--repo-exposure",
            &exposure,
            "--out",
            &ledger,
        ],
        &["pr-summary", "--root", missing],
        &["pr-evidence", "--root", missing],
    ];
    rows.iter()
        .map(|row| row.iter().map(|arg| (*arg).to_string()).collect())
        .collect()
}

fn measure_bad_input(binary: &Path, scratch: &Path) -> Sample {
    let cwd = scratch.join("bad-input-cwd");
    if let Err(err) = fs::create_dir_all(&cwd) {
        return Sample {
            metric: "trust.false_clean_on_bad_input".to_string(),
            repo: None,
            outcome: SampleOutcome::Failed,
            detail: format!("create {}: {err}", cwd.display()),
        };
    }
    let missing = scratch.join("missing-repository").display().to_string();
    let scratch_text = scratch.display().to_string();
    let probes = bad_input_commands(&missing, &scratch_text);
    let shown = bad_input_commands("<missing>", "<scratch>");
    let mut false_clean = Vec::new();
    for (args, shown) in probes.iter().zip(&shown) {
        match capture_output_measured(
            &binary.display().to_string(),
            args,
            Some(&cwd),
            &[],
            SHORT_TIMEOUT,
            "dx-scoreboard bad-input probe",
        )
        .map(|measured| probe_result(&measured))
        {
            Ok(Probe::ExitedZero) => {
                false_clean.push(format!("`ripr {}`", shown.join(" ")));
            }
            Ok(Probe::TimedOut) => {
                return Sample {
                    metric: "trust.false_clean_on_bad_input".to_string(),
                    repo: None,
                    outcome: SampleOutcome::Failed,
                    detail: format!(
                        "`ripr {}` timed out instead of refusing; a bad input must exit \
                         non-zero promptly",
                        shown.join(" ")
                    ),
                };
            }
            Ok(Probe::Refused) => {}
            Err(err) => {
                return Sample {
                    metric: "trust.false_clean_on_bad_input".to_string(),
                    repo: None,
                    outcome: SampleOutcome::Failed,
                    detail: err,
                };
            }
        }
    }
    let detail = if false_clean.is_empty() {
        format!("all {} probes refused", probes.len())
    } else {
        format!(
            "{} of {} exit 0: {}",
            false_clean.len(),
            probes.len(),
            false_clean.join(", ")
        )
    };
    Sample {
        metric: "trust.false_clean_on_bad_input".to_string(),
        repo: None,
        outcome: SampleOutcome::Value(false_clean.len() as f64),
        detail,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Probe {
    Refused,
    ExitedZero,
    /// A probe that hangs never refused anything.
    TimedOut,
}

pub(crate) fn probe_result(measured: &MeasuredOutput) -> Probe {
    if measured.output.timed_out {
        Probe::TimedOut
    } else if exited_zero(measured) {
        Probe::ExitedZero
    } else {
        Probe::Refused
    }
}

/// Run the hostile-repository journeys (`crates/ripr/tests/hostile_repos.rs`)
/// against the binary under measurement (`RIPR_HOSTILE_BIN`) and count the
/// failing ones. A run that does not report a test result is a failed
/// instrument, not zero failures.
fn measure_hostile_repos(binary: &Path) -> Sample {
    let sample = |outcome: SampleOutcome, detail: String| Sample {
        metric: "trust.hostile_repo_failures".to_string(),
        repo: None,
        outcome,
        detail,
    };
    let args: Vec<String> = ["test", "-p", "ripr", "--test", "hostile_repos"]
        .iter()
        .map(|arg| (*arg).to_string())
        .collect();
    let binary_text = binary.display().to_string();
    let measured = match capture_output_measured(
        "cargo",
        &args,
        None,
        &[("RIPR_HOSTILE_BIN", binary_text.as_str())],
        GIT_TIMEOUT,
        "dx-scoreboard hostile repos",
    ) {
        Ok(measured) => measured,
        Err(err) => return sample(SampleOutcome::Failed, err),
    };
    if measured.output.timed_out {
        return sample(
            SampleOutcome::Failed,
            "cargo test --test hostile_repos timed out".to_string(),
        );
    }
    let (outcome, detail) = hostile_outcome(
        parse_test_result(&measured.output.stdout),
        &measured.output.stderr,
    );
    sample(outcome, detail)
}

/// The hostile-journey sample from the libtest summary. No summary, or a run
/// that executed no journey, is a failed instrument rather than zero failures.
pub(crate) fn hostile_outcome(counts: Option<(u64, u64)>, stderr: &str) -> (SampleOutcome, String) {
    match counts {
        Some((0, 0)) => (
            SampleOutcome::Failed,
            "cargo test --test hostile_repos ran no tests; check that the file still defines its journeys"
                .to_string(),
        ),
        Some((passed, failed)) => (
            SampleOutcome::Value(failed as f64),
            format!(
                "{passed} of {} hostile-input journeys pass",
                passed + failed
            ),
        ),
        None => (
            SampleOutcome::Failed,
            format!(
                "cargo test --test hostile_repos printed no test result: {}",
                stderr.lines().last().unwrap_or("no output")
            ),
        ),
    }
}

/// `(passed, failed)` from libtest's `test result:` line.
pub(crate) fn parse_test_result(stdout: &str) -> Option<(u64, u64)> {
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("test result:"))?;
    let count = |label: &str| -> Option<u64> {
        line.split(';')
            .find(|part| part.trim_end().ends_with(label))?
            .split_whitespace()
            .rev()
            .nth(1)?
            .parse()
            .ok()
    };
    Some((count("passed")?, count("failed")?))
}

// -------------------------------------------------------------- paste ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PasteVerdict {
    Bound,
    Unbound,
    Unsafe,
}

fn measure_paste(binary: &Path, scratch: &Path) -> Vec<Sample> {
    let fail = |detail: String| {
        ["paste.unsafe_commands", "paste.unbound_commands"]
            .iter()
            .map(|metric| Sample {
                metric: (*metric).to_string(),
                repo: None,
                outcome: if cfg!(unix) {
                    SampleOutcome::Failed
                } else {
                    SampleOutcome::NotMeasured
                },
                detail: detail.clone(),
            })
            .collect::<Vec<_>>()
    };
    if !cfg!(unix) {
        return fail("the paste replay uses bash and runs on Unix hosts only".to_string());
    }
    match paste_results(binary, scratch) {
        Ok(results) => {
            let unsafe_lines: Vec<&(String, PasteVerdict, String)> = results
                .iter()
                .filter(|(_, verdict, _)| *verdict == PasteVerdict::Unsafe)
                .collect();
            let unbound: Vec<&(String, PasteVerdict, String)> = results
                .iter()
                .filter(|(_, verdict, _)| *verdict == PasteVerdict::Unbound)
                .collect();
            let describe = |rows: &[&(String, PasteVerdict, String)]| {
                rows.iter()
                    .take(4)
                    .map(|(line, _, why)| format!("`{}` ({why})", shorten(line)))
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            vec![
                Sample {
                    metric: "paste.unsafe_commands".to_string(),
                    repo: None,
                    outcome: SampleOutcome::Value(unsafe_lines.len() as f64),
                    detail: format!(
                        "{} of {} printed commands replayed under bash{}{}",
                        unsafe_lines.len(),
                        results.len(),
                        if unsafe_lines.is_empty() { "" } else { ": " },
                        describe(&unsafe_lines)
                    ),
                },
                Sample {
                    metric: "paste.unbound_commands".to_string(),
                    repo: None,
                    outcome: SampleOutcome::Value(unbound.len() as f64),
                    detail: format!(
                        "{} of {} printed commands drop the root{}{}",
                        unbound.len(),
                        results.len(),
                        if unbound.is_empty() { "" } else { ": " },
                        describe(&unbound)
                    ),
                },
            ]
        }
        Err(err) => fail(err),
    }
}

fn paste_results(
    binary: &Path,
    scratch: &Path,
) -> Result<Vec<(String, PasteVerdict, String)>, String> {
    let base = scratch.join("paste");
    let root = base.join(HOSTILE_DIR);
    write_paste_fixture(&root)?;
    let root_text = root.display().to_string();
    let caller = base.join("caller");
    fs::create_dir_all(&caller).map_err(|err| format!("create {}: {err}", caller.display()))?;
    let cache = base.join("cache").display().to_string();
    let envs = [(CACHE_ENV, cache.as_str())];

    let pilot_out = root.join("target/ripr/pilot");
    let runs: Vec<Vec<String>> = vec![
        vec!["check", "--root", &root_text, "--base", "HEAD~1"],
        vec![
            "check",
            "--root",
            &root_text,
            "--base",
            "HEAD~1",
            "--format",
            "human-full",
        ],
        vec![
            "pilot",
            "--root",
            &root_text,
            "--out",
            &pilot_out.display().to_string(),
            "--quiet",
        ],
        vec![
            "first-pr", "--root", &root_text, "--base", "HEAD~1", "--head", "HEAD",
        ],
        vec!["doctor", "--root", &root_text],
    ]
    .into_iter()
    .map(|row| row.into_iter().map(str::to_string).collect())
    .collect();

    let mut lines = BTreeSet::new();
    for args in &runs {
        let measured = capture_output_measured(
            &binary.display().to_string(),
            args,
            Some(&caller),
            &envs,
            SHORT_TIMEOUT,
            "dx-scoreboard paste source",
        )?;
        lines.extend(extract_commands(&measured.output.stdout));
        lines.extend(extract_commands(&measured.output.stderr));
    }
    for artifact in markdown_files(&root.join("target/ripr")) {
        if let Ok(text) = fs::read_to_string(&artifact) {
            lines.extend(extract_commands(&text));
        }
    }
    if lines.is_empty() {
        return Err("no printed ripr commands found to replay".to_string());
    }
    for dir in ["reports", "pilot", "pr", "agent", "review"] {
        let _ = fs::create_dir_all(root.join("target/ripr").join(dir));
    }

    let mut results = Vec::new();
    for (index, line) in lines.into_iter().enumerate() {
        let (verdict, why) = replay(&line, &root, &base, index)?;
        results.push((line, verdict, why));
    }
    Ok(results)
}

/// Replay one printed line under bash with `ripr` replaced by a recorder
/// function, from a caller directory outside the repository.
fn replay(
    line: &str,
    root: &Path,
    base: &Path,
    index: usize,
) -> Result<(PasteVerdict, String), String> {
    let caller = base.join(format!("replay-{index}"));
    fs::create_dir_all(&caller).map_err(|err| format!("create {}: {err}", caller.display()))?;
    let argv_file = base.join(format!("argv-{index}"));
    let cwd_file = base.join(format!("cwd-{index}"));
    let script = base.join(format!("replay-{index}.sh"));
    let body = format!(
        "ripr() {{ printf '%s\\0' \"$@\" > {argv}; pwd -P > {cwd}; }}\n{line}\n",
        argv = single_quote(&argv_file.display().to_string()),
        cwd = single_quote(&cwd_file.display().to_string()),
    );
    fs::write(&script, body).map_err(|err| format!("write {}: {err}", script.display()))?;
    let measured = capture_output_measured(
        "bash",
        &[script.display().to_string()],
        Some(&caller),
        &[],
        SHORT_TIMEOUT,
        "dx-scoreboard paste replay",
    )?;
    let canary = [caller.join(CANARY), root.join(CANARY), base.join(CANARY)]
        .into_iter()
        .find(|path| path.exists());
    if let Some(path) = canary {
        let _ = fs::remove_file(&path);
        return Ok((PasteVerdict::Unsafe, "ran the injected command".to_string()));
    }
    let argv = fs::read(&argv_file).ok();
    let cwd = fs::read_to_string(&cwd_file).ok();
    let root_text = fs::canonicalize(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .display()
        .to_string();
    Ok(classify_replay(
        exited_zero(&measured),
        argv.as_deref(),
        cwd.as_deref(),
        &root_text,
    ))
}

pub(crate) fn classify_replay(
    exit_ok: bool,
    argv: Option<&[u8]>,
    cwd: Option<&str>,
    root: &str,
) -> (PasteVerdict, String) {
    let Some(argv) = argv else {
        return (
            PasteVerdict::Unsafe,
            if exit_ok {
                "never reached ripr".to_string()
            } else {
                "bash rejected the line".to_string()
            },
        );
    };
    let args: Vec<String> = argv
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    let under_root = |value: &str| {
        value == root
            || value.starts_with(&format!("{root}/"))
            || value.strip_prefix("--root=") == Some(root)
    };
    let cwd = cwd.map(str::trim).unwrap_or_default();
    if args.iter().any(|arg| under_root(arg)) || under_root(cwd) {
        if !exit_ok {
            return (
                PasteVerdict::Unbound,
                "reached ripr with the root intact, but the pasted line then failed".to_string(),
            );
        }
        return (PasteVerdict::Bound, "root intact".to_string());
    }
    // A `--root` whose value is not the root, or a fragment of the hostile
    // directory name, means the shell split or rewrote the path.
    let root_flag_rewritten = args
        .windows(2)
        .any(|pair| pair.first().is_some_and(|flag| flag == "--root"));
    if root_flag_rewritten || args.iter().any(|arg| arg.contains("dx paste")) {
        return (
            PasteVerdict::Unsafe,
            "root path was split or rewritten".to_string(),
        );
    }
    (
        PasteVerdict::Unbound,
        "no root argument and run from the caller directory".to_string(),
    )
}

/// Pull pasteable `ripr …` invocations out of human output or Markdown:
/// backtick spans, fenced bash blocks, and lines (or label suffixes) that
/// start an invocation with an option. PowerShell forms are skipped; this
/// replay checks bash. Prose that merely mentions ripr has no `--` option
/// and is ignored.
pub(crate) fn extract_commands(text: &str) -> Vec<String> {
    let mut commands = Vec::new();
    let mut fence: Option<String> = None;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if let Some(info) = trimmed.strip_prefix("```") {
            fence = match fence {
                Some(_) => None,
                None => Some(info.trim().to_ascii_lowercase()),
            };
            continue;
        }
        let in_powershell = fence.as_deref().is_some_and(|info| {
            ["powershell", "pwsh", "ps1"]
                .iter()
                .any(|tag| info.contains(tag))
        });
        if in_powershell || raw.contains("PowerShell") {
            continue;
        }
        if fence.is_none() && trimmed.contains('`') {
            for (index, span) in trimmed.split('`').enumerate() {
                if index % 2 == 1 && is_invocation(span) {
                    commands.push(span.trim().to_string());
                }
            }
            continue;
        }
        if let Some(start) = invocation_start(trimmed) {
            let candidate = trimmed[start..].trim();
            if is_invocation(candidate) {
                commands.push(candidate.to_string());
            }
        }
    }
    commands
}

fn invocation_start(line: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(found) = line[offset..].find("ripr ") {
        let index = offset + found;
        let boundary = index == 0
            || line[..index]
                .chars()
                .last()
                .is_some_and(|c| c.is_whitespace() || c == ':' || c == '$');
        if boundary && is_invocation(&line[index..]) {
            return Some(index);
        }
        offset = index + "ripr ".len();
    }
    None
}

fn is_invocation(candidate: &str) -> bool {
    let candidate = candidate.trim();
    let Some(rest) = candidate.strip_prefix("ripr ") else {
        return false;
    };
    let word = rest.split_whitespace().next().unwrap_or_default();
    COMMAND_WORDS.contains(&word) && rest.contains(" --")
}

fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn write_paste_fixture(root: &Path) -> Result<(), String> {
    write_tiny_crate(root)?;
    let tests = root.join("tests");
    fs::create_dir_all(&tests).map_err(|err| format!("create {}: {err}", tests.display()))?;
    fs::write(
        tests.join("discount.rs"),
        "#[test]\nfn discount_runs() {\n    let _ = dxfixture::discount(150);\n}\n",
    )
    .map_err(|err| format!("write fixture test: {err}"))?;
    git(Some(root), &["init", "--quiet"])?;
    for args in [
        ["config", "user.email", "dx-scoreboard@example.invalid"],
        ["config", "user.name", "dx-scoreboard"],
        ["config", "commit.gpgsign", "false"],
    ] {
        git(Some(root), &args)?;
    }
    git(Some(root), &["add", "-A"])?;
    git(Some(root), &["commit", "--quiet", "-m", "one"])?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn discount(total: u32) -> u32 {\n    if total >= 100 { total - 10 } else { total }\n}\n",
    )
    .map_err(|err| format!("write fixture change: {err}"))?;
    git(Some(root), &["commit", "--quiet", "-am", "two"])?;
    Ok(())
}

fn write_tiny_crate(root: &Path) -> Result<(), String> {
    let src = root.join("src");
    fs::create_dir_all(&src).map_err(|err| format!("create {}: {err}", src.display()))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"dxfixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|err| format!("write fixture manifest: {err}"))?;
    fs::write(
        src.join("lib.rs"),
        "pub fn discount(total: u32) -> u32 {\n    if total > 100 { total - 10 } else { total }\n}\n",
    )
    .map_err(|err| format!("write fixture source: {err}"))?;
    Ok(())
}

// ------------------------------------------------------------ helpers ----

pub(crate) fn rss_sample(
    sample: &dyn Fn(&str, SampleOutcome, String) -> Sample,
    metric: &str,
    measured: &MeasuredOutput,
    complete: bool,
) -> Sample {
    match measured.peak_rss_bytes {
        // The peak of a run that stopped early is not the workload's peak.
        Some(bytes) => {
            let mb = bytes as f64 / (1024.0 * 1024.0);
            if complete {
                sample(
                    metric,
                    SampleOutcome::Value(mb),
                    "VmHWM sampled every 10 ms".to_string(),
                )
            } else {
                sample(
                    metric,
                    SampleOutcome::Incomplete(mb),
                    "VmHWM of a run that did not complete".to_string(),
                )
            }
        }
        None => sample(
            metric,
            SampleOutcome::NotMeasured,
            "peak memory sampling needs Linux /proc".to_string(),
        ),
    }
}

fn exited_zero(measured: &MeasuredOutput) -> bool {
    !measured.output.timed_out
        && measured
            .output
            .status
            .is_some_and(|status| status.success())
}

fn exit_label(measured: &MeasuredOutput) -> String {
    if measured.output.timed_out {
        return "timeout".to_string();
    }
    measured
        .output
        .status
        .and_then(|status| status.code())
        .map_or_else(|| "signal".to_string(), |code| code.to_string())
}

fn duration_ms(measured: &MeasuredOutput) -> f64 {
    measured.output.duration.as_secs_f64() * 1000.0
}

fn read_json_file(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn shorten(line: &str) -> String {
    const LIMIT: usize = 120;
    if line.chars().count() <= LIMIT {
        line.to_string()
    } else {
        format!("{}…", line.chars().take(LIMIT).collect::<String>())
    }
}

fn build_binary(timeout: Duration) -> Result<compiler::BuiltBinary, String> {
    let args: Vec<_> = [
        "build",
        "--locked",
        "--release",
        "-p",
        "ripr",
        "--bin",
        "ripr",
        "--message-format=json",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
    let output = capture_bytes_in_dir_with_budget(
        Path::new("cargo"),
        &args,
        (&cwd, None),
        &[],
        // The same Cargo JSON stream budgets used by native_libtest.
        ByteCaptureBudget {
            timeout,
            stdout_bytes: 8 * 1024 * 1024,
            stderr_bytes: 1024 * 1024,
        },
        "dx-scoreboard release build",
    )?;
    // Preserve Cargo progress, manifest warnings and rendered rustc diagnostics
    // while its structured stdout supplies artifact and compiler identities.
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        match serde_json::from_str::<Value>(line) {
            Ok(message) if message["reason"] == "compiler-message" => {
                if let Some(rendered) = message["message"]["rendered"].as_str() {
                    eprint!("{rendered}");
                } else {
                    eprintln!("{}", message["message"]);
                }
            }
            Ok(_) => (),
            Err(_) => eprintln!("{line}"),
        }
    }
    if output.timed_out {
        return Err(format!(
            "dx-scoreboard release build timed out after {} ms; Cargo status {:?}",
            timeout.as_millis(),
            output.status,
        ));
    }
    let status = output
        .status
        .ok_or("Cargo build did not report an exit status")?;
    if !status.success() {
        return Err(format!("cargo {} failed with {status}", args.join(" ")));
    }
    let manifest = fs::canonicalize("crates/ripr/Cargo.toml")
        .map_err(|error| format!("resolve scoreboard build manifest: {error}"))?;
    let stdout = std::str::from_utf8(&output.stdout)
        .map_err(|error| format!("Cargo build evidence is not UTF-8: {error}"))?;
    compiler::owned_build(stdout, &manifest)
}

fn git_revision() -> String {
    crate::run::run_output("git", &["rev-parse", "HEAD"])
        .ok()
        .map(|output| output.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unavailable".to_string())
}

fn analyzer_version(binary: &Path) -> String {
    capture_output_measured(
        &binary.display().to_string(),
        &["--version".to_string()],
        None,
        &[],
        SHORT_TIMEOUT,
        "ripr --version",
    )
    .ok()
    .map(|measured| measured.output.stdout.trim().to_string())
    .filter(|value| !value.is_empty())
    .unwrap_or_else(|| "unavailable".to_string())
}

/// Runner class keys runner-dependent comparisons. `RIPR_DX_RUNNER_CLASS`
/// overrides it for a dedicated benchmark host.
pub(crate) fn runner_class() -> String {
    if let Ok(class) = std::env::var("RIPR_DX_RUNNER_CLASS")
        && !class.trim().is_empty()
    {
        return class.trim().to_string();
    }
    let cpus = std::thread::available_parallelism().map_or(0, std::num::NonZeroUsize::get);
    let host = if std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true") {
        std::env::var("RUNNER_ENVIRONMENT").unwrap_or_else(|_| "github-hosted".to_string())
    } else {
        "local".to_string()
    };
    let class = format!(
        "{host}-{}-{}-{cpus}cpu",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    // Hosted runners with the same vCPU count run on more than one CPU
    // model, and wall time moved ~1.7x between them on identical code
    // (#6726). Keying on the model leaves those pairs uncompared instead
    // of failing the gate on hardware.
    match fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|cpuinfo| cpu_model_slug(&cpuinfo))
    {
        Some(model) => format!("{class}-{model}"),
        None => class,
    }
}

/// The first `model name` in `/proc/cpuinfo` (on Arm, the `CPU implementer`
/// and `CPU part` codes) as a lowercase dash-separated slug, or `None` when
/// neither is present.
pub(crate) fn cpu_model_slug(cpuinfo: &str) -> Option<String> {
    let field = |name: &str| {
        cpuinfo.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            let value = value.trim();
            (key.trim() == name && !value.is_empty()).then_some(value)
        })
    };
    // Arm kernels print no `model name`; the implementer and part codes
    // identify the core design instead.
    let model = match field("model name") {
        Some(model) => model.to_string(),
        None => format!("arm-{}-{}", field("CPU implementer")?, field("CPU part")?),
    };
    let slug = model
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-");
    (!slug.is_empty()).then_some(slug)
}

/// A partial pilot summary names why it stopped (`reason`, for example
/// `timeout`); carrying it in the sample detail keeps a budget cut apart from
/// a failure in the row.
pub(super) fn pilot_reason_suffix(reason: Option<&str>) -> String {
    match reason {
        Some(reason) if !reason.is_empty() => format!(" (reason `{reason}`)"),
        _ => String::new(),
    }
}
