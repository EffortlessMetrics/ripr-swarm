//! Arg-parsing and dispatch for `ripr review-comments`.
//!
//! This is the CLI adapter layer only. Review-comment classification,
//! placement, rendering, identity, receipt DTOs, and analysis live in
//! `crate::output::review_comments*`, `crate::analysis`, and `crate::app`.
//! This module owns the current CLI transaction: argv/options, input
//! preparation, deadline checks, and output-path handling. Phase receipt
//! lifecycle policy lives in [`crate::app::review_comments_receipt`].

use crate::analysis;
use crate::app::CheckInput;
use crate::app::agent_brief::{
    AgentBriefLine, AgentBriefPolicy, AgentBriefResolvedWorkingSet, BoundedAgentBrief,
};
use crate::app::review_comments_receipt::ReviewCommentsReceiptRun;
use crate::cli::commands_agent_support::{
    AgentBriefOwnerAttribution, agent_brief_lines_from_diff,
    agent_brief_owner_attribution_for_lines,
};
use crate::cli::commands_numeric::parse_positive_u64;
use crate::cli::commands_options::ReviewCommentsOptions;
use crate::cli::help;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::unknown_argument;
use crate::config::{CheckInputExplicit, RiprConfig, apply_to_check_input, load_for_root};
use crate::domain::LanguageId;
use crate::output;
use crate::output::review_comments_receipt::attach_to_json;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::review_guidance_index_handoff::{
    ReviewGuidancePreparedWorkspace, resolve_review_guidance_prepared_workspace,
    should_record_index_recompute_compatibility, took_index_recompute_compatibility_route,
};
use super::write_text_file;

/// Default cooperative budget: `ripr check`'s 600 s analysis default (#12940).
/// At 120 s a 87-file diff on ripr-swarm (2,646 indexed files) timed out in
/// canonical analysis; with 600 s diffs of 3 to 238 files completed in
/// 43 to 381 s on 4 vCPU.
const DEFAULT_REVIEW_COMMENTS_TIMEOUT_MS: u64 = 600_000;

/// Default ceiling on the union of analyzable workspace files and changed
/// owner-attribution inputs. It was 1,200 while the guidance second stage
/// evaluated every caller-file seam, which drove the 1,600–1,700-file
/// failures in #3768 and a 13.9 GB OOM on this repository (#12940). Since
/// #13919 bounds that stage, ripr-swarm (2,646 indexed files) peaks at
/// 0.99–1.87 GB for diffs of 3 to 238 files, so the default admits about
/// twice that workspace (#12940). Guidance indexes the whole workspace, so
/// it does not follow the 10,000-file diff memory guard.
/// This is input admission, not an RSS bound or evidence that admitted
/// execution will complete on every runner.
const REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT: usize = 5000;

/// Env override for [`REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT`], in the
/// `RIPR_MAX_DIFF_INDEX_FILES` family. Operators on larger, well-resourced
/// runners raise it; CI can lower it to exercise the guard.
const REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV: &str = "RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES";

/// Default byte budget on the guidance payload: the changed diff text plus
/// the closure corpus an admitted dispatch would load. This is the
/// few-giant-files guard; the measured closure scale is bounded by the file
/// count above, because source bytes alone are small next to the index
/// structures they expand into (the #4388 measurement: a 1,700-file
/// synthetic closure carries a ~1.3 MB payload yet ~102 MB peak working
/// set). 256 MiB matches the shared single-input bound
/// (`bounded_input::MAX_CLI_INPUT_BYTES`).
const REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT: u64 = 256 * 1024 * 1024;

/// Env override for [`REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT`].
const REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV: &str = "RIPR_REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES";

/// Named, matchable prefix for the guidance-payload ceiling error (#4388),
/// in the style of `diff_scope_oversized` (#1023): the xtask dispatch
/// wrapper matches this prefix to classify the failure as an
/// instrument-limited pass in its own receipt.
const REVIEW_GUIDANCE_OVERSIZED_PREFIX: &str = "review_guidance_oversized";

/// Per-dispatch memory ceiling over the review-guidance payload (#4388).
/// Both axes are measured before the closure corpus is materialized, so an
/// over-ceiling dispatch never pays the memory the ceiling exists to bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GuidancePayloadCeiling {
    max_index_files: usize,
    max_payload_bytes: u64,
}

impl GuidancePayloadCeiling {
    fn from_env() -> Result<Self, String> {
        Self::parse(
            std::env::var(REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV),
            std::env::var(REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV),
        )
    }

    /// Parse both family overrides. Takes the raw env results as parameters
    /// so tests exercise validation without mutating process state.
    fn parse(
        max_index_files: Result<String, std::env::VarError>,
        max_payload_bytes: Result<String, std::env::VarError>,
    ) -> Result<Self, String> {
        Ok(Self {
            max_index_files: positive_usize_limit_from_env(
                REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV,
                REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT,
                max_index_files,
            )?,
            max_payload_bytes: positive_u64_limit_from_env(
                REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV,
                REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT,
                max_payload_bytes,
            )?,
        })
    }

    /// Fail closed with a named `review_guidance_oversized` error when the
    /// measured payload exceeds either axis. The error names the exceeded
    /// count or byte total, the owning environment variable, and the repair
    /// route; nothing is truncated silently.
    fn enforce(
        &self,
        corpus: analysis::CorpusPayloadSize,
        payload_bytes: u64,
    ) -> Result<(), String> {
        if corpus.file_count > self.max_index_files {
            return Err(format!(
                "{REVIEW_GUIDANCE_OVERSIZED_PREFIX}: {count} closure input files exceed the \
                 review-guidance ceiling ({env}={limit}); the guidance pass was not run to \
                 protect runner memory. Repair route: raise the limit via {env}=<number> on a \
                 runner with enough memory, or reduce the workspace input set. Narrowing only \
                 the diff does not reduce the workspace file count.",
                count = corpus.file_count,
                env = REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV,
                limit = self.max_index_files,
            ));
        }
        if payload_bytes > self.max_payload_bytes {
            return Err(format!(
                "{REVIEW_GUIDANCE_OVERSIZED_PREFIX}: {bytes} guidance payload bytes (changed \
                 diff plus closure corpus) exceed the review-guidance ceiling ({env}={limit}); \
                 the guidance pass was not run to protect runner memory. Repair route: raise \
                 the limit via {env}=<number> on a runner with enough memory, or reduce the \
                 workspace corpus bytes and/or diff bytes.",
                bytes = payload_bytes,
                env = REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV,
                limit = self.max_payload_bytes,
            ));
        }
        Ok(())
    }
}

fn positive_usize_limit_from_env(
    env_name: &str,
    default: usize,
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    let parsed = positive_u64_limit_from_env(env_name, default as u64, value)?;
    usize::try_from(parsed).map_err(|err| {
        format!("{env_name} must be a positive integer within the platform range: {err}")
    })
}

fn positive_u64_limit_from_env(
    env_name: &str,
    default: u64,
    value: Result<String, std::env::VarError>,
) -> Result<u64, String> {
    match value {
        Ok(raw) => {
            let parsed = raw
                .trim()
                .parse::<u64>()
                .map_err(|err| format!("{env_name} must be a positive integer: {err}; set it to a whole number of 1 or more, or unset it"))?;
            if parsed == 0 {
                return Err(format!(
                    "{env_name} must be a positive integer; set it to a whole number of 1 or more, or unset it"
                ));
            }
            Ok(parsed)
        }
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{env_name} must be valid UTF-8; set it to plain digits, or unset it"
        )),
    }
}

fn record_review_comments_oversized(
    receipt: &mut crate::app::review_comments_receipt::ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
    error: String,
) -> String {
    receipt.oversized(phase, &error);
    match receipt.write_atomic(receipt_path) {
        Ok(()) => error,
        Err(receipt_error) => {
            format!("{error}; failed to persist terminal receipt: {receipt_error}")
        }
    }
}

fn record_review_comments_error(
    receipt: &mut crate::app::review_comments_receipt::ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
    error: String,
) -> String {
    record_review_comments_failure(receipt, receipt_path, phase, "analysis_failed", error)
}

fn record_review_comments_failure(
    receipt: &mut ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
    category: &'static str,
    error: String,
) -> String {
    receipt.failed(phase, category, &error);
    match receipt.write_atomic(receipt_path) {
        Ok(()) => error,
        Err(receipt_error) => {
            format!("{error}; failed to persist terminal receipt: {receipt_error}")
        }
    }
}

fn enforce_review_comments_deadline(
    receipt: &mut crate::app::review_comments_receipt::ReviewCommentsReceiptRun,
    receipt_path: &Path,
    started: Instant,
    now: Instant,
    timeout_ms: u64,
    phase: &str,
) -> Result<(), String> {
    if now.saturating_duration_since(started) < Duration::from_millis(timeout_ms) {
        return Ok(());
    }
    Err(record_review_comments_timeout(receipt, receipt_path, phase))
}

fn record_review_comments_timeout(
    receipt: &mut ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
) -> String {
    receipt.limited_timeout(phase);
    let error = if phase == "canonical_analysis" {
        // #12940: name the recovery routes instead of failing bare.
        format!(
            "review-comments timed out during {phase}. Next step: {}",
            receipt.timeout_repair_route(phase)
        )
    } else {
        format!("review-comments timed out during {phase}")
    };
    match receipt.write_atomic(receipt_path) {
        Ok(()) => error,
        Err(receipt_error) => {
            format!("{error}; failed to persist terminal receipt: {receipt_error}")
        }
    }
}

/// Early producer-refusal probe (#11161): a producer refusal envelope carries
/// no `analysis_outcome`, so it needs neither the diff nor the inventory.
/// Reading it before that work keeps an earlier diff/inventory/deadline
/// failure from hiding the refusal and its repair route. Anything that is not
/// a refusal (unreadable, malformed, bounded, carrying an outcome) returns
/// `None` and keeps the loader's own validation and error ordering.
fn early_producer_refusal_error(path: Option<&Path>) -> Option<String> {
    let path = path?;
    let text = crate::bounded_input::read_artifact_text(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if value.get("analysis_outcome").is_some()
        || crate::output::gate::discloses_limited_findings_bound(&value)
        || crate::output::gate::discloses_bounded_analysis_document(&value)
    {
        return None;
    }
    let refusal = crate::output::gate::producer_refusal(&value)?;
    Some(review_comments_refusal_error(path, &refusal))
}

/// The named refusal error for a producer-refusal check document (#11161):
/// the typed run status when known, the producer's own message, and the
/// next step. A refusal envelope carries no `analysis_outcome` at all —
/// nothing was analyzed — so the generic missing-outcome error would hide
/// the cause.
fn review_comments_refusal_error(
    path: &Path,
    refusal: &crate::output::gate::ProducerRefusal,
) -> String {
    let status = refusal
        .status
        .as_deref()
        .unwrap_or("unknown producer refusal");
    format!(
        "review-comments --check-output {} is invalid: producer refusal (run_status: {status}); \
         nothing was analyzed. Producer message: {}. Next step: {}",
        path.display(),
        refusal.message,
        refusal.repair_route,
    )
}

fn load_review_comments_analysis_outcome(
    path: Option<&Path>,
    root: &Path,
    base: &str,
    diff_text: &str,
) -> Result<Option<crate::analysis_outcome::AnalysisOutcome>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let text = crate::bounded_input::read_artifact_text(path).map_err(|error| {
        format!(
            "review-comments --check-output {} {}",
            path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &error,
                "pass the file written by `ripr check --json`"
            )
        )
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "review-comments --check-output {} is not valid JSON ({error}); pass the file written by `ripr check --json`",
            path.display()
        )
    })?;
    let _producer_schema_version = value
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        .filter(|version| !version.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "review-comments --check-output {} is invalid: missing producer schema_version; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            )
        })?;
    if value.get("tool").and_then(serde_json::Value::as_str) != Some("ripr") {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer tool must be ripr; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    for field in ["mode", "root", "base"] {
        if value
            .get(field)
            .and_then(serde_json::Value::as_str)
            .is_none()
        {
            return Err(format!(
                "review-comments --check-output {} is invalid: producer envelope is missing string field {field}; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            ));
        }
    }
    if value.get("root").and_then(serde_json::Value::as_str)
        != Some(output::outcome::display_path(root).as_str())
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer root does not match requested root; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if value.get("base").and_then(serde_json::Value::as_str) != Some(base) {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer base does not match requested base; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if !value
        .get("summary")
        .is_some_and(serde_json::Value::is_object)
        || !value
            .get("findings")
            .is_some_and(serde_json::Value::is_array)
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer envelope requires summary and findings; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    // #9010: a findings-bounded check document is a bounded subset, never a complete
    // outcome; present non-`true` (including malformed) fails closed. Runs
    // before the outcome checks so a bounded document keeps its own repair
    // route even when its outcome is absent — a bounded envelope also
    // carries an explicit non-consumable record, exactly as in the gate
    // ordering (#11161).
    if crate::output::gate::discloses_limited_findings_bound(&value)
        || crate::output::gate::discloses_bounded_analysis_document(&value)
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: findings-bounded check document (document_complete is not true or run_limitations names limited_findings_bound); re-run with RIPR_CHECK_FINDINGS_BYTES=0",
            path.display()
        ));
    }
    let Some(envelope) = value.get("analysis_outcome") else {
        // #11161: a producer refusal envelope carries no `analysis_outcome`
        // at all — nothing was analyzed — so name the refusal (its run
        // status, the producer's own message, and the next step) instead of
        // the generic missing-outcome error. A consumable envelope without
        // an outcome keeps the generic error below.
        if let Some(refusal) = crate::output::gate::producer_refusal(&value) {
            return Err(review_comments_refusal_error(path, &refusal));
        }
        return Err(format!(
            "review-comments --check-output {} is invalid: missing analysis_outcome; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    };
    if envelope.is_null() {
        return Err(format!(
            "review-comments --check-output {} is invalid: analysis_outcome is null; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    let declared_complete = envelope
        .get("analysis_complete")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| {
            format!(
                "review-comments --check-output {} is invalid: analysis_complete is missing or not boolean; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            )
        })?;
    let outcome = envelope.get("outcome").cloned().ok_or_else(|| {
        format!(
            "review-comments --check-output {} is invalid: analysis_outcome.outcome is missing; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        )
    })?;
    let outcome: crate::analysis_outcome::AnalysisOutcome =
        serde_json::from_value(outcome).map_err(|error| {
            format!(
                "review-comments --check-output {} is invalid: typed outcome failed validation: {error}; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            )
        })?;
    let expected_input_identity = format!(
        "sha256:{}",
        Sha256::digest(diff_text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    if outcome.identity.input_identity.as_deref() != Some(expected_input_identity.as_str()) {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer input identity does not match the requested diff; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if outcome
        .identity
        .base_revision
        .as_deref()
        .is_some_and(|revision| revision != base)
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: typed outcome base revision does not match requested base; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if declared_complete != outcome.kind.is_complete() {
        return Err(format!(
            "review-comments --check-output {} is invalid: analysis_complete does not match typed outcome kind; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    Ok(Some(outcome))
}

/// Findings a validated `ripr check --json` document marks suppressed (#13895).
fn load_check_output_suppressed_findings(
    path: &Path,
) -> Result<Vec<output::review_comments::CheckOutputSuppressedFinding>, String> {
    let text = crate::bounded_input::read_artifact_text(path).map_err(|error| {
        format!(
            "review-comments --check-output {} {}",
            path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &error,
                "pass the file written by `ripr check --json`"
            )
        )
    })?;
    let document: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "review-comments --check-output {} is not valid JSON ({error}); pass the file written by `ripr check --json`",
            path.display()
        )
    })?;
    Ok(output::review_comments::check_output_suppressed_findings(
        &document,
    ))
}

pub(in crate::cli) fn review_comments(args: &[String]) -> Result<(), String> {
    // review-comments takes no `--diff`, so the missing-git message must not
    // name it (#15257).
    review_comments_with_diff_loader(args, load_review_comments_diff)
        .map_err(|error| crate::git::without_saved_diff_route(&error))
}

fn review_comments_with_diff_loader(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
) -> Result<(), String> {
    review_comments_with_diff_loader_at(args, load_diff, Instant::now)
}

fn review_comments_with_diff_loader_at(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
    now: impl Fn() -> Instant + Send + Sync + 'static,
) -> Result<(), String> {
    review_comments_with_admission(
        args,
        load_diff,
        now,
        GuidancePayloadCeiling::from_env,
        agent_brief_owner_attribution_for_lines,
    )
}

#[cfg(test)]
fn review_comments_with_diff_loader_at_with_ceiling(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
    now: impl Fn() -> Instant + Send + Sync + 'static,
    ceiling: GuidancePayloadCeiling,
) -> Result<(), String> {
    review_comments_with_admission(
        args,
        load_diff,
        now,
        || Ok(ceiling),
        agent_brief_owner_attribution_for_lines,
    )
}

fn review_comments_with_admission(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
    now: impl Fn() -> Instant + Send + Sync + 'static,
    load_ceiling: impl FnOnce() -> Result<GuidancePayloadCeiling, String>,
    attribute_owners: impl FnOnce(&Path, &[AgentBriefLine]) -> AgentBriefOwnerAttribution,
) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_review_comments_help();
        return Ok(());
    }
    // Help must stay available even when an operator needs it to repair a
    // malformed runtime limit. Real dispatches still validate both values.
    let ceiling = load_ceiling()?;

    let options = parse_review_comments_options(args)?;
    if !options.root.is_dir() {
        return Err(format!(
            "review-comments root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            options.root.display()
        ));
    }

    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let config = load_for_root(&options.root)?;
    let mut input = CheckInput {
        root: options.root.clone(),
        ..CheckInput::default()
    };
    apply_to_check_input(&mut input, &config, CheckInputExplicit::default());
    let receipt_path = ReviewCommentsReceiptRun::path_for_output(&options.out);
    let markdown_path = review_comments_markdown_path(&options.out);
    let artifacts = vec![
        output::outcome::display_path(&options.out),
        output::outcome::display_path(&markdown_path),
    ];
    let now: analysis::cancellation::AnalysisClock = std::sync::Arc::new(now);
    let started = now();
    let cancellation = analysis::cancellation::AnalysisCancellationToken::with_budget(
        started,
        Duration::from_millis(options.timeout_ms),
        std::sync::Arc::clone(&now),
    );
    // #4363 review: the receipt's revision probes must respect this run's
    // `--timeout-ms` budget, not a fixed one-minute ceiling per probe — the
    // run's own deadline is only enforced after construction. The constructor
    // runs both probes itself and re-derives the remaining budget between
    // them on its own clock, so no pre-construction subtraction is needed
    // here: a fresh observation would break the run's single clock-observation
    // contract in the source-failure flow
    // (`review_comments_source_error_wins_over_later_clock_expiry`), and
    // `started` is observed immediately before admission, making the run's
    // full budget the remaining budget at this point.
    let revision_budget = Some(Duration::from_millis(options.timeout_ms));
    let mut receipt = ReviewCommentsReceiptRun::new(
        &input.root,
        &options.base,
        &options.head,
        options.timeout_ms,
        &artifacts,
        revision_budget,
    );
    receipt.write_atomic(&receipt_path)?;
    receipt.phase("input_validation", "configuration");
    receipt.write_atomic(&receipt_path)?;

    if let Some(gap_ledger) = &options.gap_ledger {
        if options.suppression_policy.is_some() {
            // The gap-ledger route renders ledger records, whose policy state
            // is already recorded in the ledger. Ignoring the flag would let
            // a caller believe a policy was applied.
            return Err("review-comments --suppression-policy applies to the base/head seam route, not --gap-ledger (ledger records carry their own policy_state); drop one of the two flags".to_string());
        }
        if options.check_output.is_some() {
            return Err(
                "review-comments accepts at most one of --gap-ledger or --check-output".to_string(),
            );
        }
        let gap_ledger_text =
            crate::bounded_input::read_artifact_text(gap_ledger).map_err(|err| {
                record_review_comments_error(
                    &mut receipt,
                    &receipt_path,
                    "configuration",
                    format!(
                        "review-comments --gap-ledger {} {}",
                        output::pr_inline_comment_publish_plan::display_path(gap_ledger),
                        crate::bounded_input::unreadable_input_phrase(
                            &err,
                            "pass the file written by `ripr reports gap-ledger`"
                        )
                    ),
                )
            })?;
        let records = output::gap_decision_ledger::parse_gap_records_json(&gap_ledger_text)
            .map_err(|err| {
                record_review_comments_error(
                    &mut receipt,
                    &receipt_path,
                    "configuration",
                    format!(
                        "review-comments --gap-ledger {} is invalid: {err}",
                        output::pr_inline_comment_publish_plan::display_path(gap_ledger)
                    ),
                )
            })?;
        enforce_review_comments_deadline(
            &mut receipt,
            &receipt_path,
            started,
            now(),
            options.timeout_ms,
            "configuration",
        )?;
        receipt.phase("configuration", "static_rendering");
        receipt.write_atomic(&receipt_path)?;
        let gap_ledger_path = output::pr_inline_comment_publish_plan::display_path(gap_ledger);
        let rendered_json = output::review_comments::render_gap_record_review_comments_json(
            &input.root,
            &options.base,
            &options.head,
            &input.mode,
            &gap_ledger_path,
            &records,
        )
        .map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
        })?;
        let rendered_md = output::review_comments::render_gap_record_review_comments_markdown(
            &input.root,
            &options.base,
            &options.head,
            &input.mode,
            &gap_ledger_path,
            &records,
        );
        enforce_review_comments_deadline(
            &mut receipt,
            &receipt_path,
            started,
            now(),
            options.timeout_ms,
            "static_rendering",
        )?;
        receipt.phase("static_rendering", "artifact_io");
        receipt.write_atomic(&receipt_path)?;
        let rendered_json = attach_to_json(&rendered_json, &receipt)?;
        write_text_file(&options.out, &rendered_json).map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "artifact_io", error)
        })?;
        write_text_file(&markdown_path, &rendered_md).map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "artifact_io", error)
        })?;
        enforce_review_comments_deadline(
            &mut receipt,
            &receipt_path,
            started,
            now(),
            options.timeout_ms,
            "artifact_io",
        )?;
        receipt.complete(&artifacts);
        let rendered_json = attach_to_json(&rendered_json, &receipt)?;
        write_text_file(&options.out, &rendered_json)?;
        receipt.write_atomic(&receipt_path)?;
        println!("Wrote {}", output::path::human_path(&options.out));
        println!("Wrote {}", output::path::human_path(&markdown_path));
        return Ok(());
    }

    if let Some(error) = early_producer_refusal_error(options.check_output.as_deref()) {
        return Err(record_review_comments_error(
            &mut receipt,
            &receipt_path,
            "configuration",
            error,
        ));
    }
    // #13895: an explicit policy fails closed (missing or malformed is an
    // error), exactly like `ripr check --suppression-policy`. The default
    // `.ripr/suppressions.toml` stays opt-in (#7998); disclose it the way
    // `ripr check` does instead of applying it silently.
    let suppression_policy = match &options.suppression_policy {
        Some(policy) => {
            let resolved = if policy.is_absolute() {
                policy.clone()
            } else {
                input.root.join(policy)
            };
            let entries = output::suppressions::load_check_suppression_policy(&resolved).map_err(
                |error| {
                    record_review_comments_error(
                        &mut receipt,
                        &receipt_path,
                        "configuration",
                        error,
                    )
                },
            )?;
            Some((policy.display().to_string(), entries))
        }
        None => {
            if input
                .root
                .join(output::suppressions::SUPPRESSIONS_PATH)
                .is_file()
            {
                eprintln!(
                    "ripr: detected .ripr/suppressions.toml under the analyzed root; it was not applied to this review-comments run. Rerun with --suppression-policy .ripr/suppressions.toml to apply it."
                );
            }
            None
        }
    };
    receipt.phase("configuration", "diff_discovery");
    receipt.write_atomic(&receipt_path)?;
    let diff_text = analysis::cancellation::with_token(&cancellation, || {
        load_diff(&input.root, &options.base, &options.head)
    })
    .map_err(|error| {
        if error.is_git_invocation_timeout()
            || cancellation.observed_abort()
                == Some(analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
        {
            record_review_comments_timeout(&mut receipt, &receipt_path, "diff_discovery")
        } else {
            let message = error.to_string();
            if message.starts_with(REVIEW_GUIDANCE_OVERSIZED_PREFIX) {
                record_review_comments_oversized(
                    &mut receipt,
                    &receipt_path,
                    "diff_discovery",
                    message,
                )
            } else {
                record_review_comments_error(&mut receipt, &receipt_path, "diff_discovery", message)
            }
        }
    })?;
    if analysis::working_tree_has_tracked_changes(&input.root) {
        eprintln!(
            "ripr: warning: working tree has uncommitted tracked changes; \
             the committed diff at {}...{} does not include them.",
            options.base, options.head
        );
    }
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "diff_discovery",
    )?;
    receipt.phase("diff_discovery", "language_facts");
    receipt.write_atomic(&receipt_path)?;
    let changed_lines = agent_brief_lines_from_diff(&input.root, &diff_text);
    // Admit before either owner attribution or canonical inventory builds
    // an index. Changed paths can include generated/excluded files the
    // canonical corpus skips, so count their union without dropping owners.
    // The annotation working set contains added lines only. A removal or a
    // pure rename still needs a language disclosure in the human report.
    let parsed = analysis::parse_unified_diff_with_metadata(&diff_text);
    let python_changed = parsed
        .changed_files
        .iter()
        .map(|file| &file.path)
        .chain(&parsed.deleted_paths)
        .chain(&parsed.pure_rename_paths)
        .chain(&parsed.copy_destination_paths)
        .chain(&parsed.binary_paths)
        .any(|path| analysis::language::route(path) == Some(LanguageId::Python));
    let owner_files = changed_lines
        .iter()
        .map(|line| line.file.clone())
        // Test-edit disclosure also reads removed-only Rust paths. Admit
        // those inputs without adding them to current placement/selection.
        .chain(parsed.changed_files.into_iter().filter_map(|file| {
            (file
                .path
                .extension()
                .is_some_and(|extension| extension == "rs")
                && (!file.added_lines.is_empty() || !file.removed_lines.is_empty()))
            .then_some(file.path)
        }))
        .collect::<Vec<_>>();
    receipt.step("corpus_admission");
    receipt.write_atomic(&receipt_path)?;
    let corpus_payload = analysis::cancellation::with_token(&cancellation, || {
        analysis::analyzable_corpus_payload_size(&input.root, &config, &owner_files)
    })
    .map_err(|error| {
        if cancellation.observed_abort()
            == Some(analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
        {
            record_review_comments_timeout(&mut receipt, &receipt_path, "language_facts")
        } else {
            record_review_comments_failure(
                &mut receipt,
                &receipt_path,
                "language_facts",
                error.category,
                error.detail,
            )
        }
    })?;
    let payload_bytes = corpus_payload
        .total_bytes
        .saturating_add(diff_text.len() as u64);
    if let Err(error) = ceiling.enforce(corpus_payload, payload_bytes) {
        return Err(record_review_comments_oversized(
            &mut receipt,
            &receipt_path,
            "language_facts",
            error,
        ));
    }
    receipt.step("test_change_detection");
    receipt.write_atomic(&receipt_path)?;
    let changed_tests = analysis::cancellation::with_token(&cancellation, || {
        analysis::diff_test_changes(
            &input.root,
            &options.head,
            &diff_text,
            &config,
            ceiling
                .max_index_files
                .saturating_sub(corpus_payload.file_count),
            ceiling.max_payload_bytes.saturating_sub(payload_bytes),
        )
    });
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "language_facts",
    )?;
    // Owner attribution builds a Rust index over every changed file. Run it
    // under the same token as the other analysis phases so a large diff
    // cannot spend the budget here with no interior checkpoint to stop it
    // (#1604); an expiry inside it surfaces at the deadline check below.
    receipt.step("owner_attribution");
    receipt.write_atomic(&receipt_path)?;
    let AgentBriefOwnerAttribution {
        changed_owners,
        enclosing_owners,
        edited_function_headers,
    } = analysis::cancellation::with_token(&cancellation, || {
        attribute_owners(&input.root, &changed_lines)
    });
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "language_facts",
    )?;
    receipt.phase("language_facts", "canonical_analysis");
    receipt.write_atomic(&receipt_path)?;
    let working_set = AgentBriefResolvedWorkingSet::base(options.base.clone(), changed_lines)
        .with_changed_tests(changed_tests)
        .with_changed_owners(changed_owners)
        .with_enclosing_owners(enclosing_owners)
        .with_edited_function_headers(edited_function_headers);
    let changed_owner_names = working_set
        .changed_owners
        .iter()
        .map(|owner| owner.owner.clone())
        .collect::<Vec<_>>();
    let policy = AgentBriefPolicy::from_config(&config);
    let mut selection_builder = BoundedAgentBrief::new(
        &working_set,
        output::review_comments::DEFAULT_REVIEW_MAX_SUMMARY_ITEMS,
        policy,
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
    })?;
    let prepared_workspace_decision = resolve_review_guidance_prepared_workspace(
        options.check_output.as_deref(),
        &input.root,
        &options.base,
        &options.head,
        &config,
        None,
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
    })?;
    let index_recompute_compatibility = took_index_recompute_compatibility_route(
        &prepared_workspace_decision,
        options.check_output.as_deref(),
    );
    let optional_prepared = match &prepared_workspace_decision {
        ReviewGuidancePreparedWorkspace::Reuse { prepared } => Some(*prepared),
        ReviewGuidancePreparedWorkspace::Recompute { .. } => None,
    };
    let scoped_inventory = analysis::cancellation::with_token(&cancellation, || {
        if let Some(prepared) = optional_prepared {
            analysis::inventory_diff_scoped_streamed_seams_with_optional_prepared(
                &input.root,
                &config,
                &working_set.files,
                &changed_owner_names,
                &mut selection_builder,
                Some(prepared),
            )
        } else {
            analysis::inventory_diff_scoped_streamed_seams_at_with_config(
                &input.root,
                &config,
                &working_set.files,
                &changed_owner_names,
                &mut selection_builder,
            )
        }
    })
    .map_err(|error| {
        if cancellation.observed_abort()
            == Some(analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
        {
            receipt.canonical_analysis_progress(selection_builder.observed_seams());
            record_review_comments_timeout(&mut receipt, &receipt_path, "canonical_analysis")
        } else {
            record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
        }
    })?;
    receipt.canonical_analysis_progress(selection_builder.observed_seams());
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "canonical_analysis",
    )?;
    // #13340: a failed seam-evidence warm leaves every streamed seam an opaque
    // stand-in; refuse rather than rank them as ordinary review seams.
    scoped_inventory
        .require_complete_evidence("review-comments")
        .map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
        })?;
    receipt.phase("canonical_analysis", "route_construction");
    receipt.write_atomic(&receipt_path)?;
    let mut selection = selection_builder.selection().map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "route_construction", error)
    })?;
    if !scoped_inventory.absent_changed_files.is_empty() {
        let listed = scoped_inventory
            .absent_changed_files
            .iter()
            .map(|path| path.display().to_string().replace('\\', "/"))
            .collect::<Vec<_>>()
            .join(", ");
        selection.warnings.push(format!(
            "changed_file_absent_from_worktree: {listed} is absent from the working tree (sparse checkout or local delete); check out the file, or disable sparse checkout for it"
        ));
    }
    if scoped_inventory.unevaluated_seams > 0 {
        // The cap count covers only evaluated seams, so it is a floor.
        for warning in &mut selection.warnings {
            if warning.ends_with("omitted by the brief cap") {
                *warning = format!("at least {warning}");
            }
        }
        let skipped = scoped_inventory.unevaluated_seams;
        let (noun, verb) = if skipped == 1 {
            ("seam", "was")
        } else {
            ("seams", "were")
        };
        selection.warnings.push(format!(
            "{skipped} scoped {noun} outside changed lines and changed owner functions {verb} \
             not evaluated: seams on changed lines and in changed owners already filled all {} \
             review slots",
            output::review_comments::DEFAULT_REVIEW_MAX_SUMMARY_ITEMS
        ));
    }
    // #6832 disclosure: the base/head review-comments path is seam-scoped.
    // Preview-language findings are not seams, so they are never projected as
    // comments here; without this warning an empty report is indistinguishable
    // from "no findings". Name the working gap-ledger route so the exclusion
    // is actionable. The `--gap-ledger` route itself renders those records and
    // returns above, so it never carries this warning.
    let preview_language_files = preview_language_changed_files(&working_set, &config);
    if !preview_language_files.is_empty() {
        let listed = preview_language_files
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>();
        let extra = preview_language_files.len().saturating_sub(listed.len());
        selection.warnings.push(format!(
            "preview_language_findings_not_projected: the base/head review-comments path is \
             seam-scoped (Rust); findings for the changed preview-language files ({}{}) are not \
             projected as comments here, so zero comments does not mean no findings for them. \
             Run `ripr check --base <base-ref> --json` at the head checkout for preview-language \
             evidence, then `ripr reports gap-ledger --check-output <check-output.json> --root .` \
             and rerun review-comments with `--gap-ledger` to render preview-language repair cards.",
            listed.join(", "),
            if extra > 0 {
                format!(", and {extra} more")
            } else {
                String::new()
            }
        ));
    }
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "route_construction",
    )?;
    receipt.phase("route_construction", "static_rendering");
    receipt.write_atomic(&receipt_path)?;
    let analysis_scope = output::review_comments::ReviewCommentsAnalysisScope::limited_diff_scope(
        &working_set,
        &scoped_inventory,
    );
    let analysis_outcome = load_review_comments_analysis_outcome(
        options.check_output.as_deref(),
        &input.root,
        &options.base,
        &diff_text,
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
    })?;
    // The `--check-output` document was validated above as a consumable
    // producer envelope; honor the suppressions its run recorded. With an
    // explicit policy as well, the union applies.
    let check_output_suppressed = match options.check_output.as_deref() {
        Some(path) => load_check_output_suppressed_findings(path).map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
        })?,
        None => Vec::new(),
    };
    // Uniqueness of a finding id is judged over every seam the streamed
    // inventory observed, never over the capped selection (#13895).
    let shared_ids = selection_builder.shared_named_ids();
    let suppression = match suppression_policy {
        Some((path, entries)) => Some(output::review_comments::ReviewCommentsSuppression::new(
            Some(path),
            entries,
            check_output_suppressed,
        )),
        None if !check_output_suppressed.is_empty() => {
            Some(output::review_comments::ReviewCommentsSuppression::new(
                None,
                Vec::new(),
                check_output_suppressed,
            ))
        }
        None => None,
    }
    .map(|suppression| suppression.with_inventory_shared_ids(shared_ids));
    let render_context = output::review_comments::ReviewCommentsRenderContext {
        root: &input.root,
        base: &options.base,
        head: &options.head,
        mode: &input.mode,
        config: &config,
        suppression: suppression.as_ref(),
    };
    let rendered_json = output::review_comments::render_review_comments_json_with_scope(
        &render_context,
        &working_set,
        &selection,
        &analysis_scope,
        analysis_outcome.as_ref(),
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
    })?;
    let rendered_md = output::review_comments::render_review_comments_markdown_from_json(
        &render_context,
        &rendered_json,
        python_changed,
    );
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "static_rendering",
    )?;
    receipt.phase("static_rendering", "artifact_io");
    receipt.write_atomic(&receipt_path)?;
    let rendered_json = attach_to_json(&rendered_json, &receipt)?;
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&markdown_path, &rendered_md)?;
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "artifact_io",
    )?;
    if should_record_index_recompute_compatibility(index_recompute_compatibility, &scoped_inventory)
        && let ReviewGuidancePreparedWorkspace::Recompute { reason } = &prepared_workspace_decision
    {
        receipt.index_recompute_compatibility(reason);
    }
    receipt.complete(&artifacts);
    let rendered_json = attach_to_json(&rendered_json, &receipt)?;
    write_text_file(&options.out, &rendered_json)?;
    receipt.write_atomic(&receipt_path)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&markdown_path));
    Ok(())
}

/// Changed working-set files that belong to an ENABLED preview language
/// (Python, TypeScript/JavaScript), displayed with forward slashes.
///
/// The base/head review-comments path is seam-scoped: findings for
/// preview-language files are never projected as comments, because preview
/// findings are not seams (#6832). The caller discloses this exclusion so an
/// empty report is distinguishable from "no findings"; a file of a DISABLED
/// preview language is not listed (the run never claimed that language).
fn preview_language_changed_files(
    working_set: &AgentBriefResolvedWorkingSet,
    config: &RiprConfig,
) -> Vec<String> {
    let enabled = config.languages().enabled();
    let python_enabled = enabled.contains(&LanguageId::Python);
    let typescript_enabled =
        enabled.contains(&LanguageId::TypeScript) || enabled.contains(&LanguageId::JavaScript);
    if !python_enabled && !typescript_enabled {
        return Vec::new();
    }
    working_set
        .files
        .iter()
        .filter(|file| {
            let ext = file.extension().and_then(|ext| ext.to_str());
            let is_python = ext == Some("py");
            let is_typescript = matches!(
                ext,
                Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts")
            );
            (is_python && python_enabled) || (is_typescript && typescript_enabled)
        })
        .map(|path| path.display().to_string().replace('\\', "/"))
        .collect()
}

fn parse_review_comments_options(args: &[String]) -> Result<ReviewCommentsOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut gap_ledger = None;
    let mut check_output = None;
    let mut suppression_policy = None;
    let mut out = None;
    let mut timeout_ms = DEFAULT_REVIEW_COMMENTS_TIMEOUT_MS;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "review-comments",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--base" => {
                i += 1;
                let value = expect_value(args, i, "--base")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--base",
                        "review-comments --base requires a non-empty revision",
                    ));
                }
                base = Some(value.to_string());
            }
            "--head" => {
                i += 1;
                let value = expect_value(args, i, "--head")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--head",
                        "review-comments --head requires a non-empty revision",
                    ));
                }
                head = Some(value.to_string());
            }
            "--gap-ledger" => {
                i += 1;
                let value = expect_value(args, i, "--gap-ledger")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap-ledger",
                        "review-comments --gap-ledger requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                gap_ledger = Some(PathBuf::from(value));
            }
            "--check-output" => {
                i += 1;
                let value = expect_value(args, i, "--check-output")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--check-output",
                        "review-comments --check-output requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                check_output = Some(PathBuf::from(value));
            }
            "--suppression-policy" => {
                i += 1;
                let value = expect_value(args, i, "--suppression-policy")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--suppression-policy",
                        "review-comments --suppression-policy requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                suppression_policy = Some(PathBuf::from(value));
            }
            "--out" => {
                i += 1;
                let value = expect_value(args, i, "--out")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--out",
                        "review-comments --out requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                out = Some(PathBuf::from(value));
            }
            "--timeout-ms" => {
                i += 1;
                timeout_ms =
                    parse_positive_u64(expect_value(args, i, "--timeout-ms")?, "--timeout-ms")?;
            }
            other => return Err(unknown_argument("review-comments", other)),
        }
        i += 1;
    }

    // #15378: the default guidance lands under --root, where the gate,
    // `reports ci-summary --root` and the report hints read it.
    let out = out.unwrap_or_else(|| {
        crate::cli::parse::default_output_under_root(&root, "target/ripr/review/comments.json")
    });
    Ok(ReviewCommentsOptions {
        root,
        base: base.ok_or_else(|| crate::cli::usage_refusal::missing_required("--base", "review-comments requires --base <sha>; pass the pull request's base commit, for example `--base origin/main --head HEAD`"))?,
        head: head.ok_or_else(|| crate::cli::usage_refusal::missing_required("--head", "review-comments requires --head <sha>; pass the pull request's head commit, for example `--base origin/main --head HEAD`"))?,
        gap_ledger,
        check_output,
        suppression_policy,
        out,
        timeout_ms,
    })
}

/// Review-comments diff through the shared range authority (#4538): the base
/// and head are verified like `ripr check` verifies its base, and the range
/// uses the pinned diff presentation, so ambient `color.diff` or
/// `diff.submodule` config cannot empty or widen the changed-line set.
fn load_review_comments_diff(
    root: &Path,
    base: &str,
    head: &str,
) -> Result<String, crate::core_error::CoreError> {
    let max_git_stdout_bytes =
        GuidancePayloadCeiling::from_env().map_err(crate::core_error::CoreError::message)?;
    let max_git_stdout_bytes = usize::try_from(max_git_stdout_bytes.max_payload_bytes).map_err(
        |error| {
            crate::core_error::CoreError::message(format!(
                "{REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV}={} is too large for this platform: {error}",
                max_git_stdout_bytes.max_payload_bytes
            ))
        },
    )?;
    let base = analysis::resolve_effective_base(
        root,
        Some(base),
        analysis::cancellation::remaining_budget(),
    )?;
    analysis::load_diff_range_with_deadline_and_git_stdout_limit_core(
        root,
        &base,
        head,
        analysis::cancellation::remaining_budget(),
        Some(max_git_stdout_bytes),
    )
    .map_err(map_review_comments_git_diff_ingress_error)
}

fn map_review_comments_git_diff_ingress_error(
    error: crate::core_error::CoreError,
) -> crate::core_error::CoreError {
    let message = error.to_string();
    let ingress = message
        .strip_prefix("failed to run git diff: ")
        .unwrap_or(&message);
    if ingress.starts_with("git_output_limit_exceeded:") {
        return crate::core_error::CoreError::message(format!(
            "{REVIEW_GUIDANCE_OVERSIZED_PREFIX}: git diff stdout exceeds the review-guidance \
             byte ceiling ({env}={limit}); the guidance pass was not run to protect runner \
             memory. Repair route: raise the limit via {env}=<number> on a runner with enough \
             memory, or invoke review-comments on a smaller base/head range.",
            env = REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV,
            limit = GuidancePayloadCeiling::from_env()
                .map(|ceiling| ceiling.max_payload_bytes.to_string())
                .unwrap_or_else(|_| REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT.to_string()),
        ));
    }
    error
}

pub(super) fn review_comments_markdown_path(json_path: &Path) -> PathBuf {
    let mut path = json_path.to_path_buf();
    path.set_extension("md");
    path
}

#[cfg(test)]
mod tests {
    use super::super::tests::{args, unique_command_test_dir};
    use super::*;
    use crate::output::review_comments_receipt::CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM;
    use sha2::{Digest, Sha256};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    struct OwnedDeadlineFixture(PathBuf);
    impl Drop for OwnedDeadlineFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn check_output_loader_rejects_bounded_document_but_admits_control() -> Result<(), String> {
        let dir = unique_command_test_dir("review-comments-bounded-check-output");
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let _cleanup = OwnedDeadlineFixture(dir.clone());
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let diff_text = "diff";
        let digest = Sha256::digest(diff_text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let identity = crate::analysis_outcome::AnalysisIdentity {
            input_identity: Some(format!("sha256:{digest}")),
            base_revision: Some("main".to_string()),
            ..crate::analysis_outcome::AnalysisIdentity::default()
        };
        let outcome = crate::analysis_outcome::AnalysisOutcome::new(
            crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings,
            identity,
            crate::analysis_outcome::AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                candidate_line_count: 1,
                probe_count: 1,
                finding_count: 0,
            },
            Vec::new(),
        )?;
        // `shape`: None = unbounded control; otherwise a bounded peer.
        let write = |name: &str, shape: Option<&str>| -> Result<PathBuf, String> {
            let mut envelope = serde_json::json!({
                "analysis_complete": true,
                "outcome": outcome
            });
            let mut document = serde_json::json!({
                "schema_version": "0.2", "tool": "ripr", "mode": "draft",
                "root": output::outcome::display_path(&root),
                "base": "main", "summary": {}, "findings": []
            });
            match shape {
                Some("false") => envelope["document_complete"] = serde_json::json!(false),
                Some("string") => envelope["document_complete"] = serde_json::json!("false"),
                Some("null") => envelope["document_complete"] = serde_json::Value::Null,
                Some("legacy") => {
                    document["run_limitations"] = serde_json::json!([
                        {"category": "limited_findings_bound",
                         "run_status": "limited_findings_bound"}
                    ]);
                }
                _ => {}
            }
            document["analysis_outcome"] = envelope;
            let path = dir.join(name);
            std::fs::write(&path, document.to_string()).map_err(|error| error.to_string())?;
            Ok(path)
        };
        let control = write("control.json", None)?;
        assert!(
            load_review_comments_analysis_outcome(Some(&control), &root, "main", diff_text)?
                .is_some()
        );
        for shape in ["false", "string", "null", "legacy"] {
            let path = write(&format!("bounded-{shape}.json"), Some(shape))?;
            let error =
                load_review_comments_analysis_outcome(Some(&path), &root, "main", diff_text)
                    .err()
                    .ok_or_else(|| format!("{shape}: a bounded check document must be refused"))?;
            assert!(error.contains("findings-bounded"), "{shape}: {error}");
        }
        Ok(())
    }

    #[test]
    fn check_output_loader_names_producer_refusal_but_keeps_generic_error() -> Result<(), String> {
        // #11161: a producer-refusal envelope carries no `analysis_outcome`
        // at all — nothing was analyzed — so the loader must name the
        // refusal (typed status, producer message, next step) instead of
        // the generic missing-outcome error. A consumable envelope without
        // an outcome keeps the generic error.
        let dir = unique_command_test_dir("review-comments-refusal-check-output");
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let _cleanup = OwnedDeadlineFixture(dir.clone());
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let diff_text = "diff";
        let envelope = |refusal: bool| {
            let mut document = serde_json::json!({
                "schema_version": "0.2", "tool": "ripr", "mode": "draft",
                "root": output::outcome::display_path(&root),
                "base": "main", "summary": {}, "findings": []
            });
            if refusal {
                document["analysis_scope"] = serde_json::json!({
                    "scope": "diff",
                    "run_status": "diff_scope_oversized",
                    "downstream_consumable": false,
                    "repair_route": "analysis/diff-scope-budget"
                });
                document["run_limitations"] = serde_json::json!([{
                    "category": "diff_scope_oversized",
                    "run_status": "diff_scope_oversized",
                    "downstream_consumable": false,
                    "message": "diff_scope_oversized: 2878 changed Rust lines exceed the limit (2000); analysis was not run.",
                    "repair_route": "analysis/diff-scope-budget"
                }]);
            }
            document
        };
        let refusal_path = dir.join("refusal.json");
        std::fs::write(&refusal_path, envelope(true).to_string())
            .map_err(|error| error.to_string())?;
        let error =
            load_review_comments_analysis_outcome(Some(&refusal_path), &root, "main", diff_text)
                .err()
                .ok_or_else(|| "a refusal envelope must be refused".to_string())?;
        assert!(error.contains("producer refusal"), "{error}");
        assert!(error.contains("diff_scope_oversized"), "{error}");
        assert!(
            error.contains("2878 changed Rust lines"),
            "the producer's own message must survive: {error}"
        );
        assert!(
            error.contains("analysis/diff-scope-budget"),
            "the next step must survive: {error}"
        );
        assert!(
            !error.contains("missing analysis_outcome"),
            "the generic missing-outcome error must not hide the refusal: {error}"
        );
        let plain_path = dir.join("plain.json");
        std::fs::write(&plain_path, envelope(false).to_string())
            .map_err(|error| error.to_string())?;
        let error =
            load_review_comments_analysis_outcome(Some(&plain_path), &root, "main", diff_text)
                .err()
                .ok_or_else(|| "an envelope without an outcome must be refused".to_string())?;
        assert!(
            error.contains("missing analysis_outcome"),
            "a non-refusal envelope without an outcome keeps the generic error: {error}"
        );
        // #11161 review: a bounded document that also discloses a refusal
        // keeps the findings-bounded error — the bounded check runs before
        // the outcome/refusal checks. Moving the bounded check after the
        // refusal branch would name the refusal here and fail this
        // assertion. (The producer never emits this mix; it pins guard
        // order while preserving fail-closed bounded handling.)
        let mut mixed = envelope(true);
        mixed["run_limitations"] = serde_json::json!([
            {
                "category": "limited_findings_bound",
                "run_status": "limited_findings_bound",
                "downstream_consumable": false,
                "message": "findings array was cut by the byte budget",
                "repair_route": "analysis/findings-budget"
            },
            {
                "category": "diff_scope_oversized",
                "run_status": "diff_scope_oversized",
                "downstream_consumable": false,
                "message": "diff_scope_oversized: 2878 changed Rust lines exceed the limit (2000); analysis was not run.",
                "repair_route": "analysis/diff-scope-budget"
            }
        ]);
        let mixed_path = dir.join("mixed-bounded-refusal.json");
        std::fs::write(&mixed_path, mixed.to_string()).map_err(|error| error.to_string())?;
        let error =
            load_review_comments_analysis_outcome(Some(&mixed_path), &root, "main", diff_text)
                .err()
                .ok_or_else(|| "a bounded envelope must be refused".to_string())?;
        assert!(
            error.contains("findings-bounded"),
            "bounded-plus-refusal keeps the bounded repair route: {error}"
        );
        assert!(
            !error.contains("producer refusal"),
            "the bounded guard must win over the refusal branch: {error}"
        );
        Ok(())
    }

    #[test]
    fn review_comments_parses_required_revisions_and_out() {
        assert_eq!(
            parse_review_comments_options(&args(&[
                "--root",
                "repo",
                "--base",
                "origin/main",
                "--head",
                "HEAD",
                "--out",
                "target/ripr/review/comments.json",
            ])),
            Ok(ReviewCommentsOptions {
                root: PathBuf::from("repo"),
                base: "origin/main".to_string(),
                head: "HEAD".to_string(),
                gap_ledger: None,
                check_output: None,
                suppression_policy: None,
                out: PathBuf::from("target/ripr/review/comments.json"),
                timeout_ms: DEFAULT_REVIEW_COMMENTS_TIMEOUT_MS,
            })
        );
        assert_eq!(
            parse_review_comments_options(&args(&[
                "--base",
                "origin/main",
                "--head",
                "HEAD",
                "--gap-ledger",
                "target/ripr/reports/gap-decision-ledger.json",
            ])),
            Ok(ReviewCommentsOptions {
                root: PathBuf::from("."),
                base: "origin/main".to_string(),
                head: "HEAD".to_string(),
                gap_ledger: Some(PathBuf::from(
                    "target/ripr/reports/gap-decision-ledger.json"
                )),
                check_output: None,
                suppression_policy: None,
                out: PathBuf::from("target/ripr/review/comments.json"),
                timeout_ms: DEFAULT_REVIEW_COMMENTS_TIMEOUT_MS,
            })
        );
    }

    #[test]
    fn review_comments_parses_suppression_policy_and_rejects_an_empty_value() {
        let parsed = parse_review_comments_options(&args(&[
            "--base",
            "main",
            "--head",
            "HEAD",
            "--suppression-policy",
            ".ripr/suppressions.toml",
        ]));
        assert_eq!(
            parsed.map(|options| options.suppression_policy),
            Ok(Some(PathBuf::from(".ripr/suppressions.toml")))
        );
        assert_eq!(
            parse_review_comments_options(&args(&[
                "--base",
                "main",
                "--head",
                "HEAD",
                "--suppression-policy",
                " ",
            ]))
            .map(|_| ()),
            Err("review-comments --suppression-policy requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)".to_string())
        );
    }

    #[test]
    fn review_comments_requires_base_and_head() {
        assert_eq!(
            parse_review_comments_options(&args(&["--head", "HEAD"])),
            Err("review-comments requires --base <sha>; pass the pull request's base commit, for example `--base origin/main --head HEAD`".to_string())
        );
        assert_eq!(
            parse_review_comments_options(&args(&["--base", "main"])),
            Err("review-comments requires --head <sha>; pass the pull request's head commit, for example `--base origin/main --head HEAD`".to_string())
        );
        assert_eq!(
            parse_review_comments_options(&args(&["--base"])),
            Err("missing value for --base; pass a value right after it".to_string())
        );
    }

    #[test]
    fn review_comments_rejects_empty_values_and_unknown_args() {
        assert_eq!(
            parse_review_comments_options(&args(&["--base", "", "--head", "HEAD"])),
            Err("review-comments --base requires a non-empty revision".to_string())
        );
        assert_eq!(
            parse_review_comments_options(&args(&["--base", "main", "--head", ""])),
            Err("review-comments --head requires a non-empty revision".to_string())
        );
        assert_eq!(
            parse_review_comments_options(&args(&[
                "--base", "main", "--head", "HEAD", "--out", "",
            ])),
            Err("review-comments --out requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)".to_string())
        );
        assert_eq!(
            parse_review_comments_options(&args(&[
                "--base",
                "main",
                "--head",
                "HEAD",
                "--gap-ledger",
                "",
            ])),
            Err("review-comments --gap-ledger requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)".to_string())
        );
        assert_eq!(
            parse_review_comments_options(&args(&[
                "--base",
                "main",
                "--head",
                "HEAD",
                "--check-output",
                "",
            ])),
            Err("review-comments --check-output requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)".to_string())
        );
        assert_eq!(
            parse_review_comments_options(&args(&["--base", "main", "--head", "HEAD", "--bad"])),
            Err(
                "unknown review-comments argument \"--bad\". Run `ripr review-comments --help`."
                    .to_string()
            )
        );
    }

    #[test]
    fn review_comments_loads_typed_outcome_from_check_artifact() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-check-output");
        std::fs::create_dir_all(&root).map_err(|err| format!("create temp root: {err}"))?;
        let path = root.join("check.json");
        let diff_text = "fixture diff";
        let input_identity = format!(
            "sha256:{}",
            Sha256::digest(diff_text.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        let mut artifact = serde_json::json!({
            "schema_version": "0.2",
            "tool": "ripr",
            "mode": "draft",
            "root": ".",
            "base": "main",
            "summary": {},
            "findings": [],
            "analysis_outcome": {
                "analysis_complete": false,
                "outcome": {
                    "schema_version": "0.1",
                    "kind": "partial_with_limitations",
                    "identity": {
                        "repository_identity": null,
                        "root_identity": null,
                        "config_identity": null,
                        "base_revision": "main",
                        "input_identity": input_identity,
                        "snapshot_identity": null,
                        "git_candidate_subject": null
                    },
                    "counts": {
                        "changed_file_count": 0,
                        "changed_line_count": 0,
                        "candidate_line_count": 0,
                        "probe_count": 0,
                        "finding_count": 0
                    },
                    "limitations": [{
                        "kind": "producer_timeout",
                        "producer_stage": "analysis_pipeline",
                        "path": null,
                        "affected_items": null,
                        "bounded_detail": null,
                        "recovery": {
                            "kind": "retry",
                            "detail": "rerun the producer"
                        }
                    }],
                    "claim_boundary": crate::analysis_outcome::ANALYSIS_OUTCOME_CLAIM_BOUNDARY
                }
            }
        });
        std::fs::write(
            &path,
            serde_json::to_vec(&artifact).map_err(|err| err.to_string())?,
        )
        .map_err(|err| format!("write check artifact: {err}"))?;
        let outcome =
            load_review_comments_analysis_outcome(Some(&path), Path::new("."), "main", diff_text)?
                .ok_or_else(|| "expected typed outcome".to_string())?;
        assert_eq!(outcome.kind.as_str(), "partial_with_limitations");
        assert_eq!(outcome.limitations[0].recovery.kind.as_str(), "retry");
        artifact["analysis_outcome"]["analysis_complete"] = serde_json::json!(true);
        std::fs::write(
            &path,
            serde_json::to_vec(&artifact).map_err(|err| err.to_string())?,
        )
        .map_err(|err| format!("rewrite mismatched check artifact: {err}"))?;
        let mismatch = match load_review_comments_analysis_outcome(
            Some(&path),
            Path::new("."),
            "main",
            diff_text,
        ) {
            Ok(_) => return Err("mismatched completeness must fail closed".to_string()),
            Err(error) => error,
        };
        assert!(mismatch.contains("does not match typed outcome kind"));
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_markdown_path_replaces_json_extension() {
        assert_eq!(
            review_comments_markdown_path(Path::new("target/ripr/review/comments.json")),
            PathBuf::from("target/ripr/review/comments.md")
        );
    }

    #[test]
    fn review_comments_rejects_missing_root_before_loading_diff() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-missing-root");
        let root_arg = root.display().to_string();
        let result = review_comments_with_diff_loader(
            &args(&["--root", &root_arg, "--base", "main", "--head", "HEAD"]),
            |_root, _base, _head| Ok(String::new()),
        );

        let err = match result {
            Ok(_) => return Err("missing root should be rejected".to_string()),
            Err(err) => err,
        };
        assert!(err.contains("is not a directory"));
        Ok(())
    }

    #[test]
    fn review_comments_diff_uses_the_pinned_range_authority() -> Result<(), String> {
        // #4538: the production review-comments loader must go through the
        // shared range authority. The raw control proves the fixture
        // discriminates: ambient `color.diff=always` colors a plain
        // `git diff`, and the old private loader parsed that as zero changed
        // lines. The same loader must name unresolvable revisions in ripr's
        // own voice instead of git's `ambiguous argument` advice.
        use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
        let root = unique_command_test_dir("review-comments-pinned-diff");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        let lib = root.join("src/lib.rs");
        fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
        for (key, value) in [
            ("user.name", "Review Comments"),
            ("user.email", "review-comments@example.com"),
            ("commit.gpgsign", "false"),
            ("color.diff", "always"),
        ] {
            fixture_git_ok(&root, &["config", "--local", key, value])?;
        }
        std::fs::write(&lib, "pub fn f(x: i32) -> bool { x > 1 }\n")
            .map_err(|err| format!("write base lib: {err}"))?;
        fixture_git_ok(&root, &["add", "."])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
        std::fs::write(&lib, "pub fn f(x: i32) -> bool { x >= 1 }\n")
            .map_err(|err| format!("write head lib: {err}"))?;
        fixture_git_ok(&root, &["commit", "-q", "-am", "head"])?;

        let raw = crate::git::run_git_output_with_deadline(
            &root,
            &["diff", "--unified=0", "--no-ext-diff", "HEAD~1...HEAD"],
            None,
        )?;
        let raw = String::from_utf8_lossy(&raw.stdout).into_owned();
        assert!(
            raw.contains('\u{1b}'),
            "color.diff=always control did not color the raw diff, so the fixture does not discriminate:\n{raw}"
        );
        assert!(analysis::parse_unified_diff(&raw).is_empty());

        let diff = load_review_comments_diff(&root, "HEAD~1", "HEAD")?;
        assert!(
            !diff.contains('\u{1b}'),
            "pinned diff kept ANSI color:\n{diff}"
        );
        let changed = analysis::parse_unified_diff(&diff);
        assert_eq!(changed.len(), 1, "expected one changed file: {diff}");

        let Err(err) = load_review_comments_diff(&root, "no-such-base", "HEAD") else {
            return Err("an unresolvable base must fail".to_string());
        };
        assert!(
            err.to_string()
                .contains("the base `no-such-base` does not resolve to a commit")
                && !err.to_string().contains("ambiguous argument"),
            "base failure must be named by ripr, got: {err}"
        );
        let Err(err) = load_review_comments_diff(&root, "HEAD~1", "no-such-head") else {
            return Err("an unresolvable head must fail".to_string());
        };
        assert!(
            err.to_string()
                .contains("the head `no-such-head` does not resolve to a commit")
                && err.to_string().contains("--head <ref>")
                && !err.to_string().contains("ambiguous argument"),
            "head failure must be named by ripr, got: {err}"
        );
        remove_fixture_tree(&root)
    }

    #[test]
    fn review_comments_git_diff_ingress_maps_stdout_limit_to_oversized() -> Result<(), String> {
        use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
        let root = unique_command_test_dir("review-comments-git-diff-ingress-limit");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        let lib = root.join("src/lib.rs");
        fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
        for (key, value) in [
            ("user.name", "Review Comments"),
            ("user.email", "review-comments@example.com"),
            ("commit.gpgsign", "false"),
        ] {
            fixture_git_ok(&root, &["config", "--local", key, value])?;
        }
        std::fs::write(&lib, "pub fn f(x: i32) -> bool { x > 1 }\n")
            .map_err(|err| format!("write base lib: {err}"))?;
        fixture_git_ok(&root, &["add", "."])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
        std::fs::write(&lib, "pub fn f(x: i32) -> bool { x >= 1 }\n")
            .map_err(|err| format!("write head lib: {err}"))?;
        fixture_git_ok(&root, &["commit", "-q", "-am", "head"])?;
        let base = analysis::resolve_effective_base(&root, Some("HEAD~1"), None)
            .map_err(|err| err.to_string())?;
        let Err(err) = analysis::load_diff_range_with_deadline_and_git_stdout_limit_core(
            &root,
            &base,
            "HEAD",
            None,
            Some(1),
        ) else {
            return Err(
                "a one-byte Git stdout limit must fail before an unbounded capture".to_string(),
            );
        };
        let err = map_review_comments_git_diff_ingress_error(err);
        let message = err.to_string();
        assert!(
            message.starts_with("review_guidance_oversized:")
                && message.contains(REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV),
            "{message}"
        );
        remove_fixture_tree(&root)
    }

    #[test]
    fn review_comments_diff_discovery_oversized_git_ingress_receipt() -> Result<(), String> {
        use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
        let root = unique_command_test_dir("review-comments-git-diff-receipt");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        let lib = root.join("src/lib.rs");
        fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
        for (key, value) in [
            ("user.name", "Review Comments"),
            ("user.email", "review-comments@example.com"),
            ("commit.gpgsign", "false"),
        ] {
            fixture_git_ok(&root, &["config", "--local", key, value])?;
        }
        std::fs::write(&lib, "pub fn f(x: i32) -> bool { x > 1 }\n")
            .map_err(|err| format!("write base lib: {err}"))?;
        fixture_git_ok(&root, &["add", "."])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
        std::fs::write(&lib, "pub fn f(x: i32) -> bool { x >= 1 }\n")
            .map_err(|err| format!("write head lib: {err}"))?;
        fixture_git_ok(&root, &["commit", "-q", "-am", "head"])?;
        let out = root.join("target/ripr/review/comments.json");
        let load_bounded_git_diff = |root: &Path, base: &str, head: &str| {
            let base = analysis::resolve_effective_base(root, Some(base), None)?;
            analysis::load_diff_range_with_deadline_and_git_stdout_limit_core(
                root,
                &base,
                head,
                None,
                Some(1),
            )
            .map_err(map_review_comments_git_diff_ingress_error)
        };
        let result = review_comments_with_diff_loader_at_with_ceiling(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "HEAD~1",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            load_bounded_git_diff,
            Instant::now,
            GuidancePayloadCeiling {
                max_index_files: REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT,
                max_payload_bytes: REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT,
            },
        );
        let err = match result {
            Ok(()) => {
                return Err("an oversized Git diff must be refused at diff discovery".to_string());
            }
            Err(err) => err,
        };
        assert!(
            err.starts_with("review_guidance_oversized")
                && err.contains(REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV),
            "refusal must carry the named ceiling error: {err}"
        );
        let receipt = read_receipt(&out)?;
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["active_phase"], "diff_discovery");
        assert_eq!(
            receipt["limitations"][0]["category"],
            "review_guidance_oversized"
        );
        assert!(
            !out.exists() && !out.with_extension("md").exists(),
            "a refused dispatch must not publish review guidance artifacts"
        );
        remove_fixture_tree(&root)
    }

    #[test]
    fn review_comments_stderr_overflow_is_not_an_oversized_diff() -> Result<(), String> {
        const CHILD_ENV: &str = "RIPR_TEST_REVIEW_STDERR_OVERFLOW";
        if std::env::var_os(CHILD_ENV).is_some() {
            use std::io::Write as _;
            let mut stderr = std::io::stderr();
            stderr
                .write_all(b"fatal: fixture \x1bgit_output_limit_exceeded: marker\n")
                .map_err(|error| error.to_string())?;
            stderr
                .write_all(&[b'x'; 8192])
                .map_err(|error| error.to_string())?;
            return Err("controlled nonzero child".to_string());
        }
        let root = unique_command_test_dir("review-comments-stderr-overflow");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let _cleanup = OwnedDeadlineFixture(root.clone());
        let out = root.join("comments.json");
        let root_arg = root.display().to_string();
        let out_arg = out.display().to_string();
        let result = review_comments_with_diff_loader(
            &args(&[
                "--root", &root_arg, "--base", "main", "--head", "HEAD", "--out", &out_arg,
            ]),
            |_root, _base, _head| {
                let exe = std::env::current_exe().map_err(|error| error.to_string())?;
                let mut child = std::process::Command::new(exe);
                child.args([
                    "cli::commands::review_comments::tests::review_comments_stderr_overflow_is_not_an_oversized_diff",
                    "--exact", "--nocapture",
                ]).env(CHILD_ENV, "1");
                let error = crate::git::collect_output_with_deadline_and_limit(
                    child,
                    Duration::from_secs(30),
                    4096,
                    "controlled git diff",
                )
                .err()
                .ok_or("stderr-overflow child unexpectedly succeeded")?;
                let wrapped = crate::core_error::CoreError::message(format!(
                    "failed to run git diff: {error}"
                ));
                Err(map_review_comments_git_diff_ingress_error(wrapped))
            },
        );
        let error = result
            .err()
            .ok_or("stderr overflow unexpectedly succeeded")?;
        assert!(
            error.contains("git_stderr_limit_exceeded:") && error.contains("fatal: fixture"),
            "{error}"
        );
        assert!(
            error.contains("101") && error.contains("\\u{1b}") && !error.contains('\u{1b}'),
            "{error}"
        );
        assert!(error.len() < 1200 && error.contains('…'), "{error}");
        let spoof =
            map_review_comments_git_diff_ingress_error(crate::core_error::CoreError::message(
                "git diff failed: git_output_limit_exceeded: hostile text",
            ));
        assert!(
            !spoof.to_string().starts_with("review_guidance_oversized"),
            "{spoof}"
        );
        assert!(!error.starts_with("review_guidance_oversized"), "{error}");
        let receipt = read_receipt(&out)?;
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["active_phase"], "diff_discovery");
        assert_eq!(receipt["limitations"][0]["category"], "analysis_failed");
        assert!(!out.exists() && !out.with_extension("md").exists());
        Ok(())
    }

    #[test]
    fn review_comments_real_git_trace_stderr_is_not_an_oversized_diff() -> Result<(), String> {
        const CHILD_ENV: &str = "RIPR_TEST_REVIEW_GIT_TRACE";
        if std::env::var_os(CHILD_ENV).is_none() {
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            let mut child = std::process::Command::new(exe);
            let null_config = if cfg!(windows) { "NUL" } else { "/dev/null" };
            child.args([
                "cli::commands::review_comments::tests::review_comments_real_git_trace_stderr_is_not_an_oversized_diff",
                "--exact", "--nocapture",
            ]).env(CHILD_ENV, "1")
                .env("GIT_TRACE", "1")
                .env(REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV, "16")
                .env("GIT_CONFIG_GLOBAL", null_config)
                .env("GIT_CONFIG_SYSTEM", null_config)
                .env_remove("GIT_CONFIG_COUNT")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_COMMON_DIR")
                .env_remove("GIT_INDEX_FILE");
            let output = crate::git::collect_output_with_deadline_and_limit(
                child,
                Duration::from_mins(2),
                1024 * 1024,
                "trace test child",
            )
            .map_err(|error| error.to_string())?;
            if !output.status.success() {
                return Err(format!(
                    "trace test child failed: {}\nstdout: {}\nstderr: {}",
                    output.status,
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            return Ok(());
        }
        use crate::testing::fixture_git::fixture_git_ok;
        let root = unique_command_test_dir("review-comments-real-git-stderr");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let _cleanup = OwnedDeadlineFixture(root.clone());
        fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
        for (key, value) in [
            ("user.name", "Review Comments"),
            ("user.email", "review@example.com"),
            ("commit.gpgsign", "false"),
        ] {
            fixture_git_ok(&root, &["config", "--local", key, value])?;
        }
        std::fs::write(root.join("input"), "one\n").map_err(|error| error.to_string())?;
        fixture_git_ok(&root, &["add", "."])?;
        fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
        let probe = crate::git::run_git_output_with_deadline(
            &root,
            &["diff", "HEAD...HEAD"],
            Some(Duration::from_secs(30)),
        )
        .map_err(|error| error.to_string())?;
        assert!(
            probe.status.success()
                && probe.stdout.is_empty()
                && probe.stderr.len() > 16
                && String::from_utf8_lossy(&probe.stderr).contains("trace:"),
            "real git trace setup did not emit only oversized stderr"
        );
        let out = root.join("comments.json");
        let root_arg = root.display().to_string();
        let out_arg = out.display().to_string();
        let error = review_comments_with_diff_loader(
            &args(&[
                "--root", &root_arg, "--base", "HEAD", "--head", "HEAD", "--out", &out_arg,
            ]),
            load_review_comments_diff,
        )
        .err()
        .ok_or("trace stderr overflow unexpectedly succeeded")?;
        assert!(
            error.contains("stderr") && !error.starts_with("review_guidance_oversized"),
            "{error}"
        );
        let receipt = read_receipt(&out)?;
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["active_phase"], "diff_discovery");
        assert_eq!(receipt["limitations"][0]["category"], "analysis_failed");
        assert!(!out.exists() && !out.with_extension("md").exists());
        Ok(())
    }

    #[test]
    fn bounded_stderr_accepts_boundary_and_preserves_stdout_precedence() -> Result<(), String> {
        const CHILD_ENV: &str = "RIPR_TEST_BOUNDED_STDERR_BYTES";
        if let Ok(mode) = std::env::var(CHILD_ENV) {
            use std::io::Write as _;
            let count = if mode == "both" {
                8192
            } else {
                mode.parse::<usize>().map_err(|error| error.to_string())?
            };
            std::io::stderr()
                .write_all(&vec![b'e'; count])
                .map_err(|error| error.to_string())?;
            if mode == "both" {
                std::io::stdout()
                    .write_all(&[b'o'; 8192])
                    .map_err(|error| error.to_string())?;
            }
            return Ok(());
        }
        let run = |mode: &str| -> Result<std::process::Output, crate::core_error::CoreError> {
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            let mut child = std::process::Command::new(exe);
            child.args([
                "cli::commands::review_comments::tests::bounded_stderr_accepts_boundary_and_preserves_stdout_precedence",
                "--exact", "--nocapture",
            ]).env(CHILD_ENV, mode);
            crate::git::collect_output_with_deadline_and_limit(
                child,
                Duration::from_secs(30),
                4096,
                "stderr boundary child",
            )
        };
        for count in [4095, 4096] {
            let output = run(&count.to_string()).map_err(|error| error.to_string())?;
            assert!(output.status.success());
            assert_eq!(output.stderr, vec![b'e'; count]);
        }
        let over = run("4097")
            .err()
            .ok_or("one-byte-over stderr unexpectedly succeeded")?;
        assert!(
            over.to_string().starts_with("git_stderr_limit_exceeded:"),
            "{over}"
        );
        let both = run("both")
            .err()
            .ok_or("both streams unexpectedly succeeded")?;
        assert!(
            both.to_string().starts_with("git_output_limit_exceeded:"),
            "{both}"
        );
        Ok(())
    }

    #[test]
    fn review_comments_returns_diff_loader_errors() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-diff-error");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let root_arg = root.display().to_string();
        let out = root.join("comments.json");
        let out_arg = out.display().to_string();
        let result = review_comments_with_diff_loader(
            &args(&[
                "--root", &root_arg, "--base", "main", "--head", "HEAD", "--out", &out_arg,
            ]),
            |_root, _base, _head| Err("synthetic diff failure".into()),
        );

        assert_eq!(result, Err("synthetic diff failure".to_string()));
        let receipt_path = out.with_file_name("run-receipt.json");
        let receipt_json = std::fs::read_to_string(&receipt_path)
            .map_err(|err| format!("read failed receipt: {err}"))?;
        let receipt: serde_json::Value = serde_json::from_str(&receipt_json)
            .map_err(|err| format!("parse failed receipt: {err}"))?;
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["active_phase"], "diff_discovery");
        assert_eq!(receipt["limitations"][0]["category"], "analysis_failed");
        assert_eq!(
            receipt["limitations"][0]["repair_route"],
            "synthetic diff failure"
        );
        assert_eq!(receipt["non_claims"][1], "no complete route inventory");
        assert_eq!(receipt["non_claims"][2], "no all-clear");
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_writes_json_and_markdown_from_loaded_diff() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_comments_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn discounted_total(amount: i32) -> i32 {\n    if amount > 10 { amount - 1 } else { amount }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn above_threshold_gets_discount() {\n        assert_eq!(discounted_total(11), 10);\n    }\n}\n",
        )
        .map_err(|err| format!("write src/lib.rs: {err}"))?;

        let out = root.join("target/ripr/review/comments.json");
        let root_arg = root.display().to_string();
        let out_arg = out.display().to_string();
        review_comments_with_diff_loader(
            &args(&[
                "--root", &root_arg, "--base", "HEAD~1", "--head", "HEAD", "--out", &out_arg,
            ]),
            |diff_root, base, head| {
                assert_eq!(diff_root, root.as_path());
                assert_eq!(base, "HEAD~1");
                assert_eq!(head, "HEAD");
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    if amount >= 10 { amount - 1 } else { amount }\n+    if amount > 10 { amount - 1 } else { amount }\n".to_string())
            },
        )?;

        let rendered_json = std::fs::read_to_string(&out)
            .map_err(|err| format!("read review comments JSON: {err}"))?;
        let rendered_md = std::fs::read_to_string(out.with_extension("md"))
            .map_err(|err| format!("read review comments Markdown: {err}"))?;
        assert!(rendered_json.contains("\"schema_version\": \"0.1\""));
        assert!(rendered_json.contains("\"status\": \"advisory\""));
        assert!(rendered_json.contains("\"base\": \"HEAD~1\""));
        assert!(rendered_json.contains("\"head\": \"HEAD\""));
        let value: serde_json::Value = serde_json::from_str(&rendered_json)
            .map_err(|err| format!("parse review comments JSON: {err}"))?;
        assert_eq!(value["analysis_scope"]["run_status"], "limited_diff_scope");
        assert_eq!(
            value["analysis_scope"]["limitation"],
            "review_comments_diff_scope_only"
        );
        assert!(rendered_md.contains("# RIPR PR Guidance"));
        assert!(rendered_md.contains("run status: `limited_diff_scope`"));
        assert!(rendered_md.contains("Advisory static evidence only"));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    /// #13340: a failed seam-evidence warm leaves every streamed seam an opaque
    /// stand-in; review-comments refuses instead of ranking them. The unarmed
    /// control runs on a separate root first (the cache replays healthy walks).
    #[test]
    fn review_comments_refuses_a_failed_seam_evidence_warm() -> Result<(), String> {
        fn run(
            label: &str,
            armed: Option<u8>,
        ) -> Result<(OwnedDeadlineFixture, Result<(), String>), String> {
            let root = unique_command_test_dir(label);
            let cleanup = OwnedDeadlineFixture(root.clone());
            std::fs::create_dir_all(root.join("src"))
                .map_err(|err| format!("create src: {err}"))?;
            std::fs::write(
                root.join("Cargo.toml"),
                "[package]\nname = \"review_comments_failed_warm\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )
            .map_err(|err| format!("write Cargo.toml: {err}"))?;
            std::fs::write(
                root.join("src/lib.rs"),
                "pub fn discounted_total(amount: i32) -> i32 {\n    if amount > 10 { amount - 1 } else { amount }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn above_threshold_gets_discount() {\n        assert_eq!(discounted_total(11), 10);\n    }\n}\n",
            )
            .map_err(|err| format!("write src/lib.rs: {err}"))?;
            let out = root.join("target/ripr/review/comments.json");
            let call_args = args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "HEAD~1",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]);
            let loader = |_root: &Path, _base: &str, _head: &str| {
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    if amount >= 10 { amount - 1 } else { amount }\n+    if amount > 10 { amount - 1 } else { amount }\n".to_string())
            };
            let result = match armed {
                Some(n) => {
                    let _guard = crate::analysis::test_grip_evidence::WarmPanicGuard::arm(n);
                    review_comments_with_diff_loader(&call_args, loader)
                }
                None => review_comments_with_diff_loader(&call_args, loader),
            };
            Ok((cleanup, result))
        }

        let (control_root, control) = run("review-failed-warm-control", None)?;
        control?;
        let control_out = control_root.0.join("target/ripr/review/comments.json");
        if !control_out.exists() {
            return Err("healthy control must publish review artifacts".to_string());
        }

        for n in [1, 2] {
            let (fixture, result) = run(&format!("review-failed-warm-{n}"), Some(n))?;
            let out = fixture.0.join("target/ripr/review/comments.json");
            let error = match result {
                Ok(()) => {
                    return Err(format!("arm({n}) must refuse a failed evidence warm"));
                }
                Err(error) => error,
            };
            if !error.contains("review-comments refused")
                || !error.contains("producer_failure")
                || !error.contains("pass-wide")
            {
                return Err(format!("arm({n}) refusal wording: {error}"));
            }
            if out.exists() || out.with_extension("md").exists() {
                return Err(format!("arm({n}) published review artifacts"));
            }
            let receipt: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(out.with_file_name("run-receipt.json"))
                    .map_err(|err| format!("read receipt: {err}"))?,
            )
            .map_err(|err| format!("parse receipt: {err}"))?;
            if receipt["status"] != "failed" || receipt["active_phase"] != "canonical_analysis" {
                return Err(format!(
                    "arm({n}) receipt must record the failure: {receipt}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn preview_language_changed_files_filters_by_enabled_language_and_extension() {
        // Feature-independent discriminator pin (#6832): the disclosure lists
        // only changed files whose EXTENSION belongs to an ENABLED preview
        // language; disabled-language files and non-preview files stay out.
        let working_set = AgentBriefResolvedWorkingSet {
            source: crate::app::agent_brief::AgentBriefWorkingSetSource::Base,
            files: vec![
                PathBuf::from("src/pricing.py"),
                PathBuf::from("src/lib.ts"),
                PathBuf::from("src/app.mjs"),
                PathBuf::from("src/lib.rs"),
                PathBuf::from("README.md"),
            ],
            changed_lines: Vec::new(),
            changed_tests: Default::default(),
            changed_owners: Vec::new(),
            enclosing_owners: Vec::new(),
            edited_function_headers: None,
            base: Some("HEAD~1".to_string()),
            diff: None,
            seam_id: None,
            changed_paths: None,
        };

        let python_only = RiprConfig {
            languages: crate::config::LanguagesConfig {
                enabled: vec![LanguageId::Python],
                ..Default::default()
            },
            ..RiprConfig::default()
        };
        assert_eq!(
            preview_language_changed_files(&working_set, &python_only),
            vec!["src/pricing.py".to_string()]
        );

        let typescript_only = RiprConfig {
            languages: crate::config::LanguagesConfig {
                enabled: vec![LanguageId::TypeScript],
                ..Default::default()
            },
            ..RiprConfig::default()
        };
        assert_eq!(
            preview_language_changed_files(&working_set, &typescript_only),
            vec!["src/lib.ts".to_string(), "src/app.mjs".to_string()]
        );

        // Default config enables Rust only: nothing to disclose.
        assert!(preview_language_changed_files(&working_set, &RiprConfig::default()).is_empty());
    }

    #[test]
    #[cfg(feature = "lang-python")]
    fn review_comments_discloses_preview_language_exclusion_on_python_diffs() -> Result<(), String>
    {
        // #6832: the base/head review-comments path is seam-scoped, so a
        // Python diff produces zero comments even when the diff-scoped check
        // has actionable evidence. The empty report must disclose WHY (the
        // preview exclusion) and name the working gap-ledger route instead of
        // reading as "no findings".
        let root = unique_command_test_dir("review-comments-preview-disclosure");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        std::fs::write(
            root.join("ripr.toml"),
            "[languages]\nenabled = [\"python\"]\n",
        )
        .map_err(|err| format!("write ripr.toml: {err}"))?;
        std::fs::write(
            root.join("src/pricing.py"),
            "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
        )
        .map_err(|err| format!("write src/pricing.py: {err}"))?;

        let out = root.join("target/ripr/review/comments.json");
        review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "HEAD~1",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_diff_root, _base, _head| {
                Ok("diff --git a/src/pricing.py b/src/pricing.py\n--- a/src/pricing.py\n+++ b/src/pricing.py\n@@ -2 +2 @@\n-    if amount > threshold:\n+    if amount >= threshold:\n".to_string())
            },
        )?;

        let rendered_json = std::fs::read_to_string(&out)
            .map_err(|err| format!("read review comments JSON: {err}"))?;
        let value: serde_json::Value = serde_json::from_str(&rendered_json)
            .map_err(|err| format!("parse review comments JSON: {err}"))?;
        assert_eq!(value["summary"]["comments"], 0);
        let warnings = value["warnings"]
            .as_array()
            .ok_or("warnings must be an array")?;
        let disclosure = warnings
            .iter()
            .find(|warning| {
                warning["message"].as_str().is_some_and(|message| {
                    message.starts_with("preview_language_findings_not_projected:")
                })
            })
            .ok_or("expected a preview_language_findings_not_projected warning on a Python diff")?;
        let message = disclosure["message"]
            .as_str()
            .ok_or("warning message must be a string")?;
        assert!(
            message.contains("src/pricing.py"),
            "the disclosure must name the changed preview-language file: {message}"
        );
        assert!(
            message.contains("seam-scoped"),
            "the disclosure must name the seam-scoped cause: {message}"
        );
        assert!(
            message.contains("reports gap-ledger --check-output")
                && message.contains("--gap-ledger"),
            "the disclosure must name the working ledger route: {message}"
        );

        // The markdown surface shares the pre-existing warnings-omission
        // property of every review-comments warning kind (pinned by the
        // boundary_gap pr-guidance goldens), so the JSON `warnings` array is
        // the disclosure contract here.

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_no_preview_disclosure_without_enabled_preview_language_changed()
    -> Result<(), String> {
        // Controls (#6832): the disclosure fires only when an ENABLED preview
        // language has a changed file. A Rust-only repo with a Rust diff, and
        // a Rust repo whose diff touches a .py file it never enabled, must
        // stay free of the warning.
        let run_case = |label: &str,
                        config_text: Option<&str>,
                        source: (&str, &str),
                        diff: &str|
         -> Result<serde_json::Value, String> {
            let root = unique_command_test_dir(label);
            std::fs::create_dir_all(root.join("src"))
                .map_err(|err| format!("create src: {err}"))?;
            if let Some(config_text) = config_text {
                std::fs::write(root.join("ripr.toml"), config_text)
                    .map_err(|err| format!("write ripr.toml: {err}"))?;
            }
            std::fs::write(root.join(source.0), source.1)
                .map_err(|err| format!("write {}: {err}", source.0))?;
            let out = root.join("target/ripr/review/comments.json");
            review_comments_with_diff_loader(
                &args(&[
                    "--root",
                    &root.display().to_string(),
                    "--base",
                    "HEAD~1",
                    "--head",
                    "HEAD",
                    "--out",
                    &out.display().to_string(),
                ]),
                |_diff_root, _base, _head| Ok(diff.to_string()),
            )?;
            let rendered = std::fs::read_to_string(&out)
                .map_err(|err| format!("read review comments JSON: {err}"))?;
            let value: serde_json::Value = serde_json::from_str(&rendered)
                .map_err(|err| format!("parse review comments JSON: {err}"))?;
            std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
            Ok(value)
        };

        // Control 1: Rust-only repo, Rust diff — default config, no warning.
        let rust_case = run_case(
            "review-comments-no-preview-rust",
            None,
            (
                "src/lib.rs",
                "pub fn discounted_total(amount: i32) -> i32 {\n    if amount > 10 { amount - 1 } else { amount }\n}\n",
            ),
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    if amount >= 10 { amount - 1 } else { amount }\n+    if amount > 10 { amount - 1 } else { amount }\n",
        )?;
        let rust_warnings = rust_case["warnings"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            !rust_warnings.iter().any(|warning| {
                warning["message"].as_str().is_some_and(|message| {
                    message.contains("preview_language_findings_not_projected")
                })
            }),
            "a Rust-only diff must not carry the preview disclosure: {rust_warnings:?}"
        );

        // Control 2: Python file changed but Python is NOT enabled — the run
        // never claimed that language, so no disclosure.
        let disabled_case = run_case(
            "review-comments-no-preview-disabled",
            Some("[languages]\nenabled = [\"rust\"]\n"),
            (
                "src/pricing.py",
                "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
            ),
            "diff --git a/src/pricing.py b/src/pricing.py\n--- a/src/pricing.py\n+++ b/src/pricing.py\n@@ -2 +2 @@\n-    if amount > threshold:\n+    if amount >= threshold:\n",
        )?;
        let disabled_warnings = disabled_case["warnings"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            !disabled_warnings.iter().any(|warning| {
                warning["message"].as_str().is_some_and(|message| {
                    message.contains("preview_language_findings_not_projected")
                })
            }),
            "a diff in a DISABLED preview language must not carry the disclosure: {disabled_warnings:?}"
        );

        Ok(())
    }

    #[test]
    fn review_comments_scopes_diff_fast_path_to_changed_files_and_immediate_callers()
    -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-diff-scope");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_comments_scope_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn discounted_total(amount: i32) -> i32 {\n    if amount > 10 { amount - 1 } else { amount }\n}\n",
        )
        .map_err(|err| format!("write src/lib.rs: {err}"))?;
        std::fs::write(
            root.join("src/wrapper.rs"),
            "pub fn quote(amount: i32) -> i32 {\n    if discounted_total(amount) > 0 { discounted_total(amount) } else { 0 }\n}\n",
        )
        .map_err(|err| format!("write src/wrapper.rs: {err}"))?;
        std::fs::write(
            root.join("src/unrelated.rs"),
            "pub fn unrelated(value: i32) -> i32 {\n    if value > 0 { value } else { 0 }\n}\n",
        )
        .map_err(|err| format!("write src/unrelated.rs: {err}"))?;

        let out = root.join("target/ripr/review/comments.json");
        review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "HEAD~1",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_diff_root, _base, _head| {
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    if amount >= 10 { amount - 1 } else { amount }\n+    if amount > 10 { amount - 1 } else { amount }\n".to_string())
            },
        )?;

        let rendered_json = std::fs::read_to_string(&out)
            .map_err(|err| format!("read review comments JSON: {err}"))?;
        let value: serde_json::Value = serde_json::from_str(&rendered_json)
            .map_err(|err| format!("parse review comments JSON: {err}"))?;
        let scope = &value["analysis_scope"];
        assert_eq!(scope["scope"], "diff_scoped_changed_files");
        assert_eq!(scope["run_status"], "limited_diff_scope");
        assert_eq!(
            scope["basis"],
            "changed_production_files_plus_immediate_callers"
        );
        assert_eq!(scope["total_production_files"], 3);
        assert_eq!(scope["production_files_considered"], 2);
        assert_eq!(
            scope["changed_production_files"],
            serde_json::json!(["src/lib.rs"])
        );
        assert_eq!(
            scope["immediate_caller_files"],
            serde_json::json!(["src/wrapper.rs"])
        );
        assert_eq!(
            scope["scoped_production_files"],
            serde_json::json!(["src/lib.rs", "src/wrapper.rs"])
        );
        assert!(
            !rendered_json.contains("src/unrelated.rs"),
            "unrelated production files must stay out of the scoped review report"
        );

        let rendered_md = std::fs::read_to_string(out.with_extension("md"))
            .map_err(|err| format!("read review comments Markdown: {err}"))?;
        assert!(rendered_md.contains("analysis scope: `diff_scoped_changed_files`"));
        assert!(rendered_md.contains("scoped production files: 2/3"));
        assert!(rendered_md.contains("review_comments_diff_scope_only"));
        assert!(
            !rendered_json.contains("not evaluated") && scope.get("unevaluated_seams").is_none(),
            "a scope the changed lines cannot fill is evaluated in full"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_skips_evidence_outside_changed_lines_once_they_fill_the_review_slots()
    -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-staged-scope");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_comments_staged_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
        // Twelve changed one-line predicates fill the ten review slots;
        // the unchanged thirteenth function is never evaluated.
        let changed = (1..=12)
            .map(|n| format!("pub fn changed_{n}(value: i32) -> i32 {{ if value > {n} {{ 1 }} else {{ 0 }} }}\n"))
            .collect::<String>();
        std::fs::write(
            root.join("src/lib.rs"),
            format!("{changed}pub fn untouched(value: i32) -> i32 {{ if value > 99 {{ 1 }} else {{ 0 }} }}\n"),
        )
        .map_err(|err| format!("write src/lib.rs: {err}"))?;
        let removed = (1..=12)
            .map(|n| format!("-pub fn changed_{n}(value: i32) -> i32 {{ if value >= {n} {{ 1 }} else {{ 0 }} }}\n"))
            .collect::<String>();
        let added = changed
            .lines()
            .map(|line| format!("+{line}\n"))
            .collect::<String>();
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,12 +1,12 @@\n{removed}{added}"
        );

        let out = root.join("target/ripr/review/comments.json");
        review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "HEAD~1",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            move |_diff_root, _base, _head| Ok(diff.clone()),
        )?;

        let rendered_json = std::fs::read_to_string(&out)
            .map_err(|err| format!("read review comments JSON: {err}"))?;
        let value: serde_json::Value = serde_json::from_str(&rendered_json)
            .map_err(|err| format!("parse review comments JSON: {err}"))?;
        let returned = value["comments"].as_array().map_or(0, Vec::len)
            + value["summary_only"].as_array().map_or(0, Vec::len);
        assert_eq!(
            returned,
            output::review_comments::DEFAULT_REVIEW_MAX_SUMMARY_ITEMS
        );
        assert!(
            !rendered_json.contains("untouched"),
            "the unchanged function's seam must not be evaluated or rendered"
        );
        assert_eq!(value["analysis_scope"]["unevaluated_seams"], 1);
        let messages = value["warnings"]
            .as_array()
            .ok_or("warnings must be an array")?
            .iter()
            .filter_map(|warning| warning["message"].as_str())
            .collect::<Vec<_>>();
        assert!(
            messages.contains(
                &"1 scoped seam outside changed lines and changed owner functions was not \
                  evaluated: seams on changed lines and in changed owners already filled all 10 \
                  review slots"
            ),
            "missing staged-scope warning in {messages:?}"
        );
        assert!(
            messages
                .iter()
                .filter(|message| message.contains("omitted by the brief cap"))
                .all(|message| message.starts_with("at least ")),
            "a cap count over evaluated seams only is a floor: {messages:?}"
        );
        let rendered_md = std::fs::read_to_string(out.with_extension("md"))
            .map_err(|err| format!("read review comments Markdown: {err}"))?;
        assert!(rendered_md.contains("- scoped seams not evaluated: 1"));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_gap_ledger_writes_repair_cards_without_loading_diff() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-gap-ledger");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let gap_ledger = root.join("gap-ledger.json");
        let out = root.join("target/ripr/review/comments.json");
        std::fs::write(
            &gap_ledger,
            r#"{"records":[{"gap_id":"gap:pr:pricing","source_currentness":"candidate_current","seam_id":"seam:pricing:threshold-boundary","kind":"MissingBoundaryAssertion","language":"rust","language_status":"stable","scope":"pr_local","evidence_class":"predicate_boundary","gap_state":"actionable","policy_state":"new","repairability":"repairable","anchor":{"file":"src/pricing.rs","line":42,"dedupe_fingerprint":"gap:pricing"},"repair_route":{"route_kind":"AddBoundaryAssertion","target_file":"tests/pricing.rs","assertion_shape":"assert_eq!(discount(100, 100), 90)","changed_behavior":"amount == threshold"},"verification_commands":["cargo xtask fixtures boundary_gap"],"projection_eligibility":{"pr_comment":{"eligible":true,"reason":"stable_anchor_and_repair_route"}}}]}"#,
        )
        .map_err(|err| format!("write gap ledger: {err}"))?;

        review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "main",
                "--head",
                "HEAD",
                "--gap-ledger",
                &gap_ledger.display().to_string(),
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Err("gap-ledger path should not load git diff".into()),
        )?;

        let rendered_json = std::fs::read_to_string(&out)
            .map_err(|err| format!("read gap-ledger review comments JSON: {err}"))?;
        let rendered_md = std::fs::read_to_string(out.with_extension("md"))
            .map_err(|err| format!("read gap-ledger review comments Markdown: {err}"))?;
        assert!(rendered_json.contains(r#""source": "gap_decision_ledger""#));
        assert!(rendered_json.contains(r#""repair_card""#));
        let value: serde_json::Value = serde_json::from_str(&rendered_json)
            .map_err(|err| format!("parse gap-ledger review comments JSON: {err}"))?;
        assert_eq!(value["analysis_scope"]["scope"], "gap_ledger_artifact");
        assert_eq!(value["analysis_scope"]["run_status"], "artifact_scope");
        assert_eq!(
            value["analysis_scope"]["basis"],
            "supplied_gap_decision_ledger"
        );
        assert_eq!(
            value["analysis_scope"]["changed_files"],
            serde_json::json!(["src/pricing.rs"])
        );
        assert!(rendered_md.contains("ripr first-action"));
        assert!(rendered_md.contains("analysis scope: `gap_ledger_artifact`"));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_producer_refusal_wins_over_diff_failure() -> Result<(), String> {
        // #11161: the refusal envelope needs neither diff nor inventory, so an
        // earlier diff failure must not hide the refusal and its repair route.
        let root = unique_command_test_dir("review-comments-refusal-before-diff");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let refusal = root.join("refusal.json");
        std::fs::write(
            &refusal,
            serde_json::json!({
                "schema_version": "0.2", "tool": "ripr", "mode": "draft",
                "root": ".", "base": "main", "summary": {}, "findings": [],
                "analysis_scope": {
                    "run_status": "diff_scope_oversized",
                    "downstream_consumable": false,
                    "repair_route": "analysis/diff-scope-budget"
                },
                "run_limitations": [{
                    "run_status": "diff_scope_oversized",
                    "downstream_consumable": false,
                    "message": "diff_scope_oversized: too many lines",
                    "repair_route": "analysis/diff-scope-budget"
                }]
            })
            .to_string(),
        )
        .map_err(|err| format!("write refusal: {err}"))?;
        let out = root.join("target/ripr/review/comments.json");
        let error = match review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "main",
                "--head",
                "HEAD",
                "--check-output",
                &refusal.display().to_string(),
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Err("diff failure must not hide the refusal".into()),
        ) {
            Ok(()) => return Err("a refusal envelope must fail".to_string()),
            Err(err) => err,
        };
        assert!(error.contains("producer refusal"), "{error}");
        assert!(error.contains("analysis/diff-scope-budget"), "{error}");
        assert!(!error.contains("diff failure"), "{error}");
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_gap_ledger_reports_read_and_parse_errors() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-gap-ledger-errors");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let missing_ledger = root.join("missing-gap-ledger.json");
        let out = root.join("target/ripr/review/comments.json");

        let read_err = match review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "main",
                "--head",
                "HEAD",
                "--gap-ledger",
                &missing_ledger.display().to_string(),
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Err("gap-ledger path should not load git diff".into()),
        ) {
            Ok(()) => return Err("missing gap ledger should fail before diff loading".to_string()),
            Err(err) => err,
        };
        assert!(read_err.contains("review-comments --gap-ledger"));
        assert!(read_err.contains("does not exist"), "{read_err}");
        assert!(!read_err.contains("os error"), "{read_err}");

        // Pin the read-failure receipt before the next run overwrites it.
        let receipt_path = out.with_file_name("run-receipt.json");
        let read_receipt: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&receipt_path)
                .map_err(|err| format!("read read-failure receipt: {err}"))?,
        )
        .map_err(|err| format!("parse read-failure receipt: {err}"))?;
        assert_eq!(read_receipt["status"], "failed");
        assert_eq!(read_receipt["active_phase"], "configuration");

        let malformed_ledger = root.join("malformed-gap-ledger.json");
        std::fs::write(&malformed_ledger, "{not json")
            .map_err(|err| format!("write malformed gap ledger: {err}"))?;
        let parse_err = match review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "main",
                "--head",
                "HEAD",
                "--gap-ledger",
                &malformed_ledger.display().to_string(),
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Err("gap-ledger path should not load git diff".into()),
        ) {
            Ok(()) => {
                return Err("malformed gap ledger should fail before diff loading".to_string());
            }
            Err(err) => err,
        };
        assert!(parse_err.contains("review-comments --gap-ledger"));
        assert!(parse_err.contains("invalid"));

        // Both failure routes must publish a terminal failed receipt so a
        // reader of the run receipt never mistakes the run for in-progress.
        let receipt_path = out.with_file_name("run-receipt.json");
        let receipt_json = std::fs::read_to_string(&receipt_path)
            .map_err(|err| format!("read failed receipt: {err}"))?;
        let receipt: serde_json::Value = serde_json::from_str(&receipt_json)
            .map_err(|err| format!("parse failed receipt: {err}"))?;
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["active_phase"], "configuration");
        assert_eq!(receipt["limitations"][0]["category"], "analysis_failed");
        assert!(
            receipt["limitations"][0]["repair_route"]
                .as_str()
                .is_some_and(|route| route.contains("--gap-ledger")),
            "receipt must carry the gap-ledger failure route: {receipt_json}"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    /// Owner attribution builds a Rust index over every changed file, so it
    /// must run under the run's cancellation token like the other analysis
    /// phases (#1604). Without the token its interior checkpoints are inert
    /// and a large diff can spend the whole budget here before any phase
    /// boundary notices.
    #[test]
    fn review_comments_owner_attribution_runs_under_the_run_token() -> Result<(), String> {
        use std::sync::atomic::{AtomicBool, Ordering};

        let fixture_path = unique_command_test_dir("review-owner-attribution-token");
        std::fs::create_dir(&fixture_path)
            .map_err(|error| format!("claim attribution fixture root: {error}"))?;
        let fixture = OwnedDeadlineFixture(fixture_path);
        let root = &fixture.0;
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create attribution fixture: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_owner_attribution\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .map_err(|error| format!("write attribution fixture manifest: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), "pub fn value() -> i32 { 1 }\n")
            .map_err(|error| format!("write attribution fixture source: {error}"))?;

        let out = root.join("target/ripr/review/comments.json");
        let saw_token = AtomicBool::new(false);
        let start = Instant::now();
        let _ = review_comments_with_admission(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| {
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn value() -> i32 { 0 }\n+pub fn value() -> i32 { 1 }\n".to_string())
            },
            move || start,
            GuidancePayloadCeiling::from_env,
            |_root, _lines| {
                saw_token.store(
                    analysis::cancellation::current_token().is_some(),
                    Ordering::SeqCst,
                );
                AgentBriefOwnerAttribution::unknown()
            },
        );
        if !saw_token.load(Ordering::SeqCst) {
            return Err(
                "owner attribution ran without the run's cancellation token installed".to_string(),
            );
        }
        Ok(())
    }

    /// An expiry observed during owner attribution comes back as empty owners
    /// (the helper swallows the abort), so the guarantee that it cannot be
    /// published as a complete run rests on the deadline check that follows.
    /// Pin it: a budget spent inside attribution is a typed timeout and no
    /// artifacts are written (#1604).
    #[test]
    fn review_comments_budget_spent_in_owner_attribution_records_timeout() -> Result<(), String> {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let fixture_path = unique_command_test_dir("review-owner-attribution-expiry");
        std::fs::create_dir(&fixture_path)
            .map_err(|error| format!("claim attribution fixture root: {error}"))?;
        let fixture = OwnedDeadlineFixture(fixture_path);
        let root = &fixture.0;
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create attribution fixture: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_owner_attribution_expiry\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .map_err(|error| format!("write attribution fixture manifest: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), "pub fn value() -> i32 { 1 }\n")
            .map_err(|error| format!("write attribution fixture source: {error}"))?;

        let out = root.join("target/ripr/review/comments.json");
        let attributed = Arc::new(AtomicBool::new(false));
        let clock_flag = Arc::clone(&attributed);
        let start = Instant::now();
        let result = review_comments_with_admission(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--timeout-ms",
                "1000",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| {
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn value() -> i32 { 0 }\n+pub fn value() -> i32 { 1 }\n".to_string())
            },
            move || {
                if clock_flag.load(Ordering::SeqCst) {
                    start + Duration::from_secs(1)
                } else {
                    start
                }
            },
            GuidancePayloadCeiling::from_env,
            move |_root, _lines| {
                attributed.store(true, Ordering::SeqCst);
                AgentBriefOwnerAttribution::unknown()
            },
        );
        let receipt: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(out.with_file_name("run-receipt.json"))
                .map_err(|error| format!("read attribution expiry receipt: {error}"))?,
        )
        .map_err(|error| format!("parse attribution expiry receipt: {error}"))?;
        if receipt.get("status").and_then(serde_json::Value::as_str) != Some("limited_timeout") {
            return Err(format!(
                "budget spent in owner attribution must be a typed timeout: {receipt}; result {result:?}"
            ));
        }
        if result.is_ok() {
            return Err("run completed after its budget expired in attribution".to_string());
        }
        if receipt
            .get("active_step")
            .and_then(serde_json::Value::as_str)
            != Some("owner_attribution")
        {
            return Err(format!(
                "timeout receipt must name the owner_attribution pass: {receipt}"
            ));
        }
        if out.exists() || out.with_extension("md").exists() {
            return Err("expired attribution published review artifacts".to_string());
        }
        Ok(())
    }

    #[test]
    fn review_comments_canonical_deadline_cancellation_records_timeout() -> Result<(), String> {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        // The owned CLI clock expires after canonical admission, so the
        // installed token must interrupt real inventory work before its
        // ordinary posthoc phase clock is consulted.
        let fixture_path = unique_command_test_dir("review-canonical-cancellation");
        std::fs::create_dir(&fixture_path)
            .map_err(|error| format!("claim canonical fixture root: {error}"))?;
        let fixture = OwnedDeadlineFixture(fixture_path);
        let root = &fixture.0;
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create canonical fixture: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_canonical_cancellation\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .map_err(|error| format!("write canonical fixture manifest: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), "pub fn value() -> i32 { 1 }\n")
            .map_err(|error| format!("write canonical fixture source: {error}"))?;

        let out = root.join("target/ripr/review/comments.json");
        let calls = Arc::new(AtomicUsize::new(0));
        let clock_calls = Arc::clone(&calls);
        let start = Instant::now();
        let clock_receipt_path = out.with_file_name("run-receipt.json");
        let result = review_comments_with_diff_loader_at(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--timeout-ms",
                "1000",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| {
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn value() -> i32 { 0 }\n+pub fn value() -> i32 { 1 }\n".to_string())
            },
            move || {
                let in_canonical = std::fs::read_to_string(&clock_receipt_path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                    .is_some_and(|receipt| receipt["active_phase"] == "canonical_analysis");
                // Census now observes the same budget. Select canonical
                // admission explicitly instead of counting earlier probes.
                if in_canonical && clock_calls.fetch_add(1, Ordering::SeqCst) >= 1 {
                    start + Duration::from_secs(1)
                } else {
                    start
                }
            },
        );
        if calls.load(Ordering::SeqCst) != 2 {
            return Err(
                "canonical work did not stop at its first expired interior checkpoint".to_string(),
            );
        }

        let receipt_path = out.with_file_name("run-receipt.json");
        let receipt: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&receipt_path)
                .map_err(|error| format!("read canonical cancellation receipt: {error}"))?,
        )
        .map_err(|error| format!("parse canonical cancellation receipt: {error}"))?;
        if receipt
            .get("active_phase")
            .and_then(serde_json::Value::as_str)
            != Some("canonical_analysis")
        {
            return Err(format!(
                "cancellation did not reach canonical inventory: {receipt}"
            ));
        }
        if receipt.get("status").and_then(serde_json::Value::as_str) != Some("limited_timeout") {
            return Err(format!(
                "deadline cancellation must be a typed timeout: {receipt}"
            ));
        }
        // #12940: the error and the receipt name the same recovery routes,
        // `ripr check` on the same root and base over committed history, and a
        // narrower diff, at the base the receipt recorded (this fixture has no
        // Git, so the raw revision).
        let base = receipt["base_sha"].as_str().unwrap_or_default();
        let head = receipt["head_sha"].as_str().unwrap_or_default();
        let check_root = crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::bound_root(&root.display().to_string()),
        );
        let route = format!(
            "run `ripr check --root {check_root} --base {base} --committed --json` at the head \
             checkout ({head}) for findings \
             without review guidance, or narrow --base/--head to a smaller diff; a larger \
             --timeout-ms restarts canonical_analysis from the beginning"
        );
        if base.is_empty() || head.is_empty() {
            return Err(format!(
                "canonical timeout receipt lost base/head: {receipt}"
            ));
        }
        if result
            != Err(format!(
                "review-comments timed out during canonical_analysis. Next step: {route}"
            ))
        {
            return Err(format!("unexpected canonical timeout result: {result:?}"));
        }
        if receipt["limitations"][0]["repair_route"].as_str() != Some(route.as_str()) {
            return Err(format!(
                "canonical timeout receipt must carry the same repair route: {receipt}"
            ));
        }
        // Work done is disclosed (none: the budget expired at the first
        // interior checkpoint) and the receipt says nothing was kept (#11107).
        if receipt.get("canonical_analysis_evaluated_seams") != Some(&serde_json::json!(0)) {
            return Err(format!(
                "canonical timeout must report evaluated seams: {receipt}"
            ));
        }
        let kept_nothing = receipt["non_claims"].as_array().is_some_and(|claims| {
            claims
                .iter()
                .any(|claim| claim == CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM)
        });
        if !kept_nothing {
            return Err(format!(
                "canonical timeout must disclose that nothing is persisted: {receipt}"
            ));
        }
        if out.exists() || out.with_extension("md").exists() {
            return Err("cancelled inventory published review artifacts".to_string());
        }
        Ok(())
    }

    /// Pair of `review_comments_canonical_deadline_cancellation_records_timeout`.
    /// That test pins `DeadlineExceeded` → `limited_timeout` at this phase.
    /// This one pins an ordinary inventory builder error at the same phase to
    /// `failed`, so a regression that labels every `canonical_analysis` error
    /// as a timeout cannot hide behind the timeout suite (#6804).
    #[cfg(unix)]
    #[test]
    fn review_comments_ordinary_canonical_analysis_failure_records_failed() -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt as _;

        let root = unique_command_test_dir("review-canonical-ordinary-failure");
        let unreadable = root.join("src/unreadable.rs");

        struct Fixture {
            root: PathBuf,
            unreadable: PathBuf,
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(
                    &self.unreadable,
                    std::fs::Permissions::from_mode(0o644),
                );
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
        let fixture = Fixture { root, unreadable };

        std::fs::create_dir_all(fixture.root.join("src"))
            .map_err(|error| format!("create canonical ordinary-failure fixture: {error}"))?;
        std::fs::write(
            fixture.root.join("Cargo.toml"),
            "[package]\nname = \"review_canonical_ordinary_failure\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .map_err(|error| format!("write canonical ordinary-failure manifest: {error}"))?;
        std::fs::write(
            fixture.root.join("src/lib.rs"),
            "pub fn value() -> i32 { 1 }\n",
        )
        .map_err(|error| format!("write canonical ordinary-failure source: {error}"))?;
        std::fs::write(&fixture.unreadable, "pub fn unused() -> i32 { 0 }\n")
            .map_err(|error| format!("write unreadable workspace source: {error}"))?;
        std::fs::set_permissions(&fixture.unreadable, std::fs::Permissions::from_mode(0o000))
            .map_err(|error| format!("chmod unreadable workspace source: {error}"))?;

        std::fs::metadata(&fixture.unreadable).map_err(|error| {
            format!("census uses metadata; unreadable fixture must still be stattable: {error}")
        })?;
        // Mode 000 that remains readable (typically euid 0) cannot produce
        // the builder error. The skip prints, so it is not a silent green.
        if crate::testing::access_denial::skip_unless_denied(
            "review_comments_ordinary_canonical_analysis_failure_records_failed",
            crate::testing::access_denial::file_read_denied(&fixture.unreadable)?,
        ) {
            return Ok(());
        }

        // The changed file stays readable so language_facts census and
        // owner attribution complete. The sibling workspace file is still
        // discovered, so canonical inventory's builder is the first read
        // that fails. No injected clock; the failure is the chmod.
        let out = fixture.root.join("target/ripr/review/comments.json");
        let result = review_comments_with_diff_loader(
            &args(&[
                "--root",
                &fixture.root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| {
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn value() -> i32 { 0 }\n+pub fn value() -> i32 { 1 }\n".to_string())
            },
        );
        let error = match result {
            Ok(()) => {
                return Err(
                    "ordinary canonical_analysis builder error completed instead of failing"
                        .to_string(),
                );
            }
            Err(error) => error,
        };
        if !error.contains("read src/unreadable.rs failed") || error.contains("timed out") {
            return Err(format!(
                "canonical_analysis must surface the builder read error, got: {error}"
            ));
        }

        let receipt_path = out.with_file_name("run-receipt.json");
        let receipt: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&receipt_path)
                .map_err(|error| format!("read ordinary canonical failure receipt: {error}"))?,
        )
        .map_err(|error| format!("parse ordinary canonical failure receipt: {error}"))?;
        if receipt.get("status").and_then(serde_json::Value::as_str) != Some("failed") {
            return Err(format!(
                "ordinary canonical_analysis failure must record status failed, not a timeout: {receipt}"
            ));
        }
        if receipt
            .get("active_phase")
            .and_then(serde_json::Value::as_str)
            != Some("canonical_analysis")
        {
            return Err(format!(
                "ordinary builder error must stay on canonical_analysis: {receipt}"
            ));
        }
        if receipt
            .get("last_completed_phase")
            .and_then(serde_json::Value::as_str)
            != Some("language_facts")
        {
            return Err(format!(
                "ordinary builder error must follow completed language_facts: {receipt}"
            ));
        }
        if receipt["limitations"][0]["category"] != "analysis_failed" {
            return Err(format!(
                "ordinary failure limitation must stay analysis_failed: {receipt}"
            ));
        }
        let Some(repair_route) = receipt["limitations"][0]["repair_route"].as_str() else {
            return Err(format!(
                "ordinary failure receipt must carry the builder error: {receipt}"
            ));
        };
        if !repair_route.contains("read src/unreadable.rs failed")
            || repair_route.contains("timed out")
        {
            return Err(format!("receipt must carry the builder error: {receipt}"));
        }
        if repair_route != error {
            return Err(format!(
                "returned error and receipt repair_route diverged: {error} vs {repair_route}"
            ));
        }
        // A failure is not a timeout: it must not claim the timeout-only
        // retry disclosure or timeout progress field (#11107).
        if receipt.get("canonical_analysis_evaluated_seams").is_some()
            || receipt["non_claims"].as_array().is_some_and(|claims| {
                claims
                    .iter()
                    .any(|claim| claim == CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM)
            })
        {
            return Err(format!(
                "ordinary failure must not carry the timeout retry disclosure: {receipt}"
            ));
        }
        if out.exists() || out.with_extension("md").exists() {
            return Err(
                "ordinary canonical_analysis failure published review artifacts".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn review_comments_source_error_wins_over_later_clock_expiry() -> Result<(), String> {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let path = unique_command_test_dir("review-error-before-expiry");
        std::fs::create_dir(&path).map_err(|error| format!("claim error fixture: {error}"))?;
        let fixture = OwnedDeadlineFixture(path);
        let out = fixture.0.join("comments.json");
        let calls = Arc::new(AtomicUsize::new(0));
        let owned_calls = Arc::clone(&calls);
        let started = Instant::now();
        let result = review_comments_with_diff_loader_at(
            &args(&[
                "--root",
                &fixture.0.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--timeout-ms",
                "1000",
                "--out",
                &out.display().to_string(),
            ]),
            |_, _, _| Err("source failure before the next deadline observation".into()),
            move || {
                if owned_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    started
                } else {
                    started + Duration::from_secs(1)
                }
            },
        );
        if result != Err("source failure before the next deadline observation".to_string())
            || calls.load(Ordering::SeqCst) != 1
        {
            return Err(
                "ordinary source failure was replaced by a later deadline observation".to_string(),
            );
        }
        let receipt: serde_json::Value = serde_json::from_slice(
            &std::fs::read(out.with_file_name("run-receipt.json"))
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        if receipt.get("status").and_then(serde_json::Value::as_str) != Some("failed")
            || receipt
                .get("active_phase")
                .and_then(serde_json::Value::as_str)
                != Some("diff_discovery")
            || out.exists()
            || out.with_extension("md").exists()
        {
            return Err(format!(
                "ordinary failure changed its receipt/output contract: {receipt}"
            ));
        }
        Ok(())
    }

    #[test]
    fn review_comments_diff_route_records_timeout_at_injected_deadline() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-clock-diff");
        std::fs::create_dir_all(root.join("src"))
            .map_err(|err| format!("create fixture source: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_comments_clock_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|err| format!("write fixture manifest: {err}"))?;
        std::fs::write(root.join("src/lib.rs"), "pub fn value() -> i32 { 1 }\n")
            .map_err(|err| format!("write fixture source: {err}"))?;

        let out = root.join("target/ripr/review/comments.json");
        let start = Instant::now();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result = review_comments_with_diff_loader_at(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--timeout-ms",
                "1000",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Ok(String::new()),
            move || {
                let call = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if call == 0 {
                    start
                } else {
                    start + Duration::from_secs(1)
                }
            },
        );
        if result != Err("review-comments timed out during diff_discovery".to_string()) {
            return Err(format!(
                "diff route must expose the injected timeout: {result:?}"
            ));
        }

        let receipt_path = out.with_file_name("run-receipt.json");
        let receipt: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&receipt_path)
                .map_err(|err| format!("read timeout receipt: {err}"))?,
        )
        .map_err(|err| format!("parse timeout receipt: {err}"))?;
        if receipt["status"] != "limited_timeout" || receipt["active_phase"] != "diff_discovery" {
            return Err(format!("unexpected diff timeout receipt: {receipt}"));
        }
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_gap_ledger_records_timeout_at_injected_deadline() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-clock-gap-ledger");
        std::fs::create_dir_all(&root).map_err(|err| format!("create fixture: {err}"))?;
        let gap_ledger = root.join("gap-ledger.json");
        let out = root.join("target/ripr/review/comments.json");
        std::fs::write(&gap_ledger, r#"{"records":[]}"#)
            .map_err(|err| format!("write gap ledger: {err}"))?;

        let start = Instant::now();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result = review_comments_with_diff_loader_at(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--gap-ledger",
                &gap_ledger.display().to_string(),
                "--timeout-ms",
                "1000",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Err("diff loader must not run".into()),
            move || {
                let call = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if call == 0 {
                    start
                } else {
                    start + Duration::from_secs(1)
                }
            },
        );
        if result != Err("review-comments timed out during configuration".to_string()) {
            return Err(format!(
                "gap-ledger route must expose the injected timeout: {result:?}"
            ));
        }

        let receipt_path = out.with_file_name("run-receipt.json");
        let receipt: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&receipt_path)
                .map_err(|err| format!("read timeout receipt: {err}"))?,
        )
        .map_err(|err| format!("parse timeout receipt: {err}"))?;
        if receipt["status"] != "limited_timeout" || receipt["active_phase"] != "configuration" {
            return Err(format!("unexpected gap-ledger timeout receipt: {receipt}"));
        }
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        Ok(())
    }

    // Guidance-payload memory ceiling (#4388): the reduced-scale bound
    // proofs. The fixture closures are tiny; the ceiling is injected at the
    // same boundary the production env parse feeds, so the refusal path,
    // its named error, and its receipt disclosure are exercised without
    // materializing an oversized corpus.

    fn over_ceiling_fixture(label: &str) -> Result<std::path::PathBuf, String> {
        let root = unique_command_test_dir(label);
        std::fs::create_dir_all(root.join("src"))
            .map_err(|err| format!("create fixture src: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_ceiling_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|err| format!("write fixture manifest: {err}"))?;
        for unit in 1..=3 {
            std::fs::write(
                root.join("src").join(format!("unit_{unit}.rs")),
                format!("pub fn ceiling_value_{unit}(amount: i32) -> i32 {{\n    if amount >= 10 {{ amount - 1 }} else {{ amount }}\n}}\n"),
            )
            .map_err(|err| format!("write fixture unit {unit}: {err}"))?;
        }
        Ok(root)
    }

    fn ceiling_diff() -> String {
        "diff --git a/src/unit_1.rs b/src/unit_1.rs\n--- a/src/unit_1.rs\n+++ b/src/unit_1.rs\n@@ -2 +2 @@\n-    if amount >= 10 { amount - 1 } else { amount }\n+    if amount > 10 { amount - 1 } else { amount }\n".to_string()
    }

    fn read_receipt(out: &std::path::Path) -> Result<serde_json::Value, String> {
        let receipt_path = out.with_file_name("run-receipt.json");
        serde_json::from_str(
            &std::fs::read_to_string(&receipt_path)
                .map_err(|err| format!("read ceiling receipt: {err}"))?,
        )
        .map_err(|err| format!("parse ceiling receipt: {err}"))
    }

    #[test]
    fn review_comments_admission_precedes_changed_owner_indexing() -> Result<(), String> {
        // All three files change: the old guard ran the full owner index
        // before refusing. Observe the actual attribution call, including a
        // successful control, rather than asserting source-code ordering.
        for (label, ceiling, admitted) in [
            (
                "files",
                GuidancePayloadCeiling {
                    max_index_files: 2,
                    max_payload_bytes: u64::MAX,
                },
                false,
            ),
            (
                "bytes",
                GuidancePayloadCeiling {
                    max_index_files: usize::MAX,
                    max_payload_bytes: 8,
                },
                false,
            ),
            (
                "admitted",
                GuidancePayloadCeiling {
                    max_index_files: 3,
                    max_payload_bytes: u64::MAX,
                },
                true,
            ),
        ] {
            let root = over_ceiling_fixture(&format!("review-admission-order-{label}"))?;
            let out = root.join("target/ripr/review/comments.json");
            let calls = std::cell::Cell::new(0usize);
            let diff = (1..=3)
                .map(|unit| ceiling_diff().replace("unit_1.rs", &format!("unit_{unit}.rs")))
                .collect::<String>();
            let result = review_comments_with_admission(
                &args(&[
                    "--root",
                    &root.display().to_string(),
                    "--base",
                    "BASE",
                    "--head",
                    "HEAD",
                    "--out",
                    &out.display().to_string(),
                ]),
                |_root, _base, _head| Ok(diff.clone()),
                Instant::now,
                || Ok(ceiling),
                |root, lines| {
                    calls.set(calls.get() + 1);
                    assert_eq!(
                        lines.len(),
                        3,
                        "all changed inputs must reach attribution when admitted"
                    );
                    let owners = agent_brief_owner_attribution_for_lines(root, lines);
                    assert_eq!(
                        owners.changed_owners.len(),
                        3,
                        "positive control must build a real owner index"
                    );
                    owners
                },
            );
            assert_eq!(
                calls.get(),
                usize::from(admitted),
                "{label}: refused inputs must never build the owner index"
            );
            let receipt = read_receipt(&out)?;
            if admitted {
                result?;
                assert_eq!(receipt["status"], "complete");
                assert!(out.exists() && out.with_extension("md").exists());
            } else {
                let error = result.err().ok_or("oversized inputs were admitted")?;
                assert!(error.starts_with(REVIEW_GUIDANCE_OVERSIZED_PREFIX));
                assert_eq!(receipt["status"], "failed");
                assert_eq!(receipt["active_phase"], "language_facts");
                assert_eq!(receipt["last_completed_phase"], "diff_discovery");
                assert_eq!(
                    receipt["limitations"][0]["category"],
                    REVIEW_GUIDANCE_OVERSIZED_PREFIX
                );
                assert!(!out.exists() && !out.with_extension("md").exists());
            }
            std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        }
        Ok(())
    }

    #[test]
    fn review_comments_admission_deadline_records_timeout_before_owner_indexing()
    -> Result<(), String> {
        let root = over_ceiling_fixture("review-admission-deadline")?;
        let out = root.join("target/ripr/review/comments.json");
        let clock_receipt_path = out.with_file_name("run-receipt.json");
        let calls = std::cell::Cell::new(0usize);
        let start = Instant::now();
        let result = review_comments_with_admission(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--timeout-ms",
                "1000",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Ok(ceiling_diff()),
            move || {
                let in_admission = std::fs::read_to_string(&clock_receipt_path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                    .is_some_and(|receipt| receipt["active_phase"] == "language_facts");
                if in_admission {
                    start + Duration::from_secs(1)
                } else {
                    start
                }
            },
            || {
                Ok(GuidancePayloadCeiling {
                    max_index_files: usize::MAX,
                    max_payload_bytes: u64::MAX,
                })
            },
            |root, lines| {
                calls.set(calls.get() + 1);
                agent_brief_owner_attribution_for_lines(root, lines)
            },
        );
        assert_eq!(
            result,
            Err("review-comments timed out during language_facts".to_string())
        );
        assert_eq!(calls.get(), 0);
        let receipt = read_receipt(&out)?;
        assert_eq!(receipt["status"], "limited_timeout");
        assert_eq!(receipt["active_phase"], "language_facts");
        assert_eq!(receipt["last_completed_phase"], "diff_discovery");
        assert!(!out.exists() && !out.with_extension("md").exists());
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_admission_counts_changed_inputs_outside_corpus_once() -> Result<(), String> {
        let root = over_ceiling_fixture("review-admission-generated-input")?;
        let generated = root.join("src/bindings.rs");
        std::fs::write(&generated, "pub fn generated() {}\n")
            .map_err(|err| format!("write generated source: {err}"))?;
        let config = crate::config::RiprConfig::default();
        let corpus = analysis::analyzable_corpus_payload_size(&root, &config, &[])?;
        assert_eq!(
            corpus.file_count, 3,
            "fixture must exclude the generated file from inventory"
        );
        let admitted = analysis::analyzable_corpus_payload_size(
            &root,
            &config,
            &[
                PathBuf::from("src/unit_1.rs"),
                PathBuf::from("src/unit_1.rs"),
                PathBuf::from("src/bindings.rs"),
                PathBuf::from("src/absent.rs"),
            ],
        )?;
        assert_eq!(admitted.file_count, 4);
        assert_eq!(
            admitted.total_bytes,
            corpus.total_bytes
                + std::fs::metadata(generated)
                    .map_err(|err| err.to_string())?
                    .len()
        );
        let err = GuidancePayloadCeiling {
            max_index_files: 3,
            max_payload_bytes: u64::MAX,
        }
        .enforce(admitted, admitted.total_bytes)
        .err()
        .ok_or("changed generated input escaped admission")?;
        assert!(err.starts_with(REVIEW_GUIDANCE_OVERSIZED_PREFIX));
        // Also exercise the real dispatch wiring: counting the union only
        // in this helper would not protect a caller passing no owner files.
        let out = root.join("target/ripr/review/comments.json");
        let owner_calls = std::cell::Cell::new(0usize);
        let result = review_comments_with_admission(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Ok(ceiling_diff().replace("unit_1.rs", "bindings.rs")),
            Instant::now,
            || {
                Ok(GuidancePayloadCeiling {
                    max_index_files: 3,
                    max_payload_bytes: u64::MAX,
                })
            },
            |root, lines| {
                owner_calls.set(owner_calls.get() + 1);
                agent_brief_owner_attribution_for_lines(root, lines)
            },
        );
        assert_eq!(
            owner_calls.get(),
            0,
            "generated owner input escaped dispatch admission"
        );
        assert!(result.is_err_and(|error| error.starts_with(REVIEW_GUIDANCE_OVERSIZED_PREFIX)));
        assert_eq!(read_receipt(&out)?["status"], "failed");
        assert!(!out.exists() && !out.with_extension("md").exists());
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        Ok(())
    }

    #[test]
    fn guidance_payload_default_admits_this_workspace_but_refuses_past_the_ceiling()
    -> Result<(), String> {
        // #12940: ripr-swarm indexes 2,646 files and completes under the
        // bounded second stage, so the default admits it with headroom and
        // still refuses one file past the ceiling.
        let ceiling = GuidancePayloadCeiling::parse(
            Err(std::env::VarError::NotPresent),
            Err(std::env::VarError::NotPresent),
        )?;
        assert_eq!(ceiling.max_index_files, 5000);
        ceiling.enforce(
            analysis::CorpusPayloadSize {
                file_count: 2646,
                total_bytes: 2646,
            },
            2646,
        )?;
        ceiling.enforce(
            analysis::CorpusPayloadSize {
                file_count: 5000,
                total_bytes: 5000,
            },
            5000,
        )?;
        let error = ceiling
            .enforce(
                analysis::CorpusPayloadSize {
                    file_count: 5001,
                    total_bytes: 5001,
                },
                5001,
            )
            .err()
            .ok_or("a corpus past the default ceiling must remain refused")?;
        assert!(error.contains("=5000"));
        assert!(error.contains("Narrowing only the diff does not reduce the workspace file count"));
        Ok(())
    }

    #[test]
    fn guidance_payload_ceiling_defaults_and_validates_env_family_values() -> Result<(), String> {
        let absent = Err(std::env::VarError::NotPresent);
        let defaults = GuidancePayloadCeiling::parse(absent.clone(), absent)
            .map_err(|err| format!("absent env must fall back to defaults: {err}"))?;
        assert_eq!(
            defaults,
            GuidancePayloadCeiling {
                max_index_files: REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT,
                max_payload_bytes: REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT,
            }
        );

        let parsed = GuidancePayloadCeiling::parse(Ok("1200".to_string()), Ok("4096".to_string()))
            .map_err(|err| format!("valid values must parse: {err}"))?;
        assert_eq!(parsed.max_index_files, 1200);
        assert_eq!(parsed.max_payload_bytes, 4096);

        for (name, value) in [
            (REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV, Ok("0".to_string())),
            (REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV, Ok("many".to_string())),
            (REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV, Ok("0".to_string())),
            (REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV, Ok("-1".to_string())),
        ] {
            let (files, bytes) = if name == REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV {
                (value, Err(std::env::VarError::NotPresent))
            } else {
                (Err(std::env::VarError::NotPresent), value)
            };
            let err = match GuidancePayloadCeiling::parse(files, bytes) {
                Ok(parsed) => {
                    return Err(format!(
                        "invalid ceiling values must fail closed, parsed {parsed:?}"
                    ));
                }
                Err(err) => err,
            };
            assert!(
                err.contains(name) && err.contains("must be a positive integer"),
                "{name} failure must name the variable: {err}"
            );
        }
        Ok(())
    }

    #[test]
    fn guidance_payload_ceiling_names_the_exceeded_axis() -> Result<(), String> {
        let ceiling = GuidancePayloadCeiling {
            max_index_files: 2,
            max_payload_bytes: REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT,
        };
        let count_err = match ceiling.enforce(
            analysis::CorpusPayloadSize {
                file_count: 3,
                total_bytes: 10,
            },
            20,
        ) {
            Ok(()) => return Err("an over-count payload must be refused".to_string()),
            Err(err) => err,
        };
        assert!(count_err.starts_with("review_guidance_oversized"));
        assert!(
            count_err.contains("3 closure input files")
                && count_err.contains(REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV)
                && count_err.contains("=2"),
            "count refusal must name the count and its env ceiling: {count_err}"
        );

        let byte_ceiling = GuidancePayloadCeiling {
            max_index_files: usize::MAX,
            max_payload_bytes: 16,
        };
        let byte_err = match byte_ceiling.enforce(
            analysis::CorpusPayloadSize {
                file_count: 1,
                total_bytes: 4,
            },
            20,
        ) {
            Ok(()) => return Err("an over-bytes payload must be refused".to_string()),
            Err(err) => err,
        };
        assert!(byte_err.starts_with("review_guidance_oversized"));
        assert!(
            byte_err.contains("20 guidance payload bytes")
                && byte_err.contains(REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV)
                && byte_err.contains("=16"),
            "bytes refusal must name the bytes and their env ceiling: {byte_err}"
        );

        byte_ceiling
            .enforce(
                analysis::CorpusPayloadSize {
                    file_count: 1,
                    total_bytes: 4,
                },
                16,
            )
            .map_err(|err| format!("payload at exactly the ceiling must be admitted: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_refuses_over_ceiling_closure_with_named_receipt() -> Result<(), String> {
        let root = over_ceiling_fixture("review-comments-ceiling-count")?;
        let out = root.join("target/ripr/review/comments.json");
        let result = review_comments_with_diff_loader_at_with_ceiling(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Ok(ceiling_diff()),
            Instant::now,
            GuidancePayloadCeiling {
                max_index_files: 2,
                max_payload_bytes: u64::MAX,
            },
        );

        let err = match result {
            Ok(()) => return Err("an over-ceiling closure must be refused".to_string()),
            Err(err) => err,
        };
        assert!(
            err.starts_with("review_guidance_oversized")
                && err.contains(REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV),
            "refusal must carry the named ceiling error: {err}"
        );

        // The refused dispatch discloses the named limitation in its receipt
        // and publishes no review artifacts (fail closed, never truncated).
        let receipt = read_receipt(&out)?;
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["active_phase"], "language_facts");
        assert_eq!(receipt["last_completed_phase"], "diff_discovery");
        assert_eq!(receipt["active_step"], "corpus_admission");
        assert_eq!(
            receipt["limitations"][0]["category"],
            "review_guidance_oversized"
        );
        assert!(
            receipt["limitations"][0]["repair_route"]
                .as_str()
                .is_some_and(|route| route.contains(REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV)),
            "receipt repair route must name the ceiling env: {receipt}"
        );
        assert!(
            !out.exists() && !out.with_extension("md").exists(),
            "a refused dispatch must not publish review guidance artifacts"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_refuses_over_ceiling_payload_bytes_with_named_receipt() -> Result<(), String>
    {
        let root = over_ceiling_fixture("review-comments-ceiling-bytes")?;
        let out = root.join("target/ripr/review/comments.json");
        let result = review_comments_with_diff_loader_at_with_ceiling(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Ok(ceiling_diff()),
            Instant::now,
            GuidancePayloadCeiling {
                max_index_files: usize::MAX,
                max_payload_bytes: 8,
            },
        );

        let err = match result {
            Ok(()) => return Err("an over-bytes payload must be refused".to_string()),
            Err(err) => err,
        };
        assert!(
            err.contains(REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV),
            "bytes refusal must name the bytes env: {err}"
        );
        let receipt = read_receipt(&out)?;
        assert_eq!(receipt["status"], "failed");
        assert_eq!(
            receipt["limitations"][0]["category"],
            "review_guidance_oversized"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_admits_the_same_closure_under_a_generous_ceiling() -> Result<(), String> {
        // The negative control: the identical fixture and diff complete
        // once the injected ceiling admits them, so the refusals above are
        // caused by the ceiling and not by a broken fixture.
        let root = over_ceiling_fixture("review-comments-ceiling-admits")?;
        let out = root.join("target/ripr/review/comments.json");
        review_comments_with_diff_loader_at_with_ceiling(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "BASE",
                "--head",
                "HEAD",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| Ok(ceiling_diff()),
            Instant::now,
            GuidancePayloadCeiling {
                max_index_files: usize::MAX,
                max_payload_bytes: u64::MAX,
            },
        )?;
        let receipt = read_receipt(&out)?;
        assert_eq!(receipt["status"], "complete");
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
        Ok(())
    }

    #[test]
    fn review_comments_disclosure_keeps_test_named_production_source_in_its_role()
    -> Result<(), String> {
        use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
        let root = over_ceiling_fixture("review-disclosure-production-role")?;
        let path = root.join("src/unit_tests.rs");
        std::fs::rename(root.join("src/unit_1.rs"), &path).map_err(|err| err.to_string())?;
        fixture_git_ok(&root, &["init", "-q"])?;
        for (key, value) in [
            ("user.name", "Review fixture"),
            ("user.email", "review@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            fixture_git_ok(&root, &["config", "--local", key, value])?;
        }
        fixture_git_ok(&root, &["add", "."])?;
        fixture_git_ok(&root, &["commit", "-qm", "before"])?;
        let before = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
        std::fs::write(&path, before.replace("amount >= 10", "amount > 10"))
            .map_err(|err| err.to_string())?;
        fixture_git_ok(&root, &["commit", "-qam", "after"])?;
        let diff = load_review_comments_diff(&root, "HEAD^", "HEAD")?;
        let changes = analysis::diff_test_changes(
            &root,
            "HEAD",
            &diff,
            &crate::config::RiprConfig::default(),
            1,
            u64::MAX,
        );
        assert!(!changes.unresolved, "production source must be resolved");
        assert!(
            changes.files.is_empty(),
            "a filename alone cannot create test-role evidence: {changes:?}"
        );
        remove_fixture_tree(&root)
    }

    #[test]
    fn review_comments_disclosure_bounds_head_blobs_beyond_dirty_worktree() -> Result<(), String> {
        use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
        let root = unique_command_test_dir("review-test-disclosure-head-budget");
        std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname=\"head_budget\"\nversion=\"0.1.0\"\nedition=\"2024\"\n[workspace]\n",
        )
        .map_err(|err| err.to_string())?;
        fixture_git_ok(&root, &["init", "-q"])?;
        for (key, value) in [
            ("user.name", "Review fixture"),
            ("user.email", "review@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            fixture_git_ok(&root, &["config", "--local", key, value])?;
        }
        let before = "pub fn price(points: u32) -> u32 {\n    if points > 10 { 20 } else { 10 }\n}\n#[cfg(test)]\nmod tests {\n    use super::price;\n    #[test]\n    fn above_threshold() { assert_eq!(price(11), 20); }\n}\n";
        let padding = format!("// {}\n", "large head blob ".repeat(1024));
        let lib = root.join("src/lib.rs");
        std::fs::write(&lib, format!("{before}{padding}")).map_err(|err| err.to_string())?;
        fixture_git_ok(&root, &["add", "."])?;
        fixture_git_ok(&root, &["commit", "-qm", "before"])?;
        let after = before.replace("points > 10", "points >= 10");
        let head_source = format!("{after}{padding}");
        std::fs::write(&lib, &head_source).map_err(|err| err.to_string())?;
        fixture_git_ok(&root, &["commit", "-qam", "after"])?;
        // Admission sees the current worktree; disclosure must separately
        // bound the larger requested-head source rather than trust that stat.
        std::fs::write(&lib, &after).map_err(|err| err.to_string())?;
        let config = crate::config::RiprConfig::default();
        let census = analysis::analyzable_corpus_payload_size(&root, &config, &[])?;
        assert_eq!(census.file_count, 1);
        let diff = load_review_comments_diff(&root, "HEAD^", "HEAD")?;
        let payload = census.total_bytes + diff.len() as u64;
        let mut control = None;
        for (label, files, bytes, unchanged) in [
            ("admitted", 2, payload + head_source.len() as u64, true),
            ("bytes", 2, payload + head_source.len() as u64 - 1, false),
            ("files", 1, u64::MAX, false),
        ] {
            let out = root.join(format!("target/{label}/review.json"));
            review_comments_with_diff_loader_at_with_ceiling(
                &args(&[
                    "--root",
                    &root.display().to_string(),
                    "--base",
                    "HEAD^",
                    "--head",
                    "HEAD",
                    "--out",
                    &out.display().to_string(),
                ]),
                load_review_comments_diff,
                Instant::now,
                GuidancePayloadCeiling {
                    max_index_files: files,
                    max_payload_bytes: bytes,
                },
            )?;
            let report: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&out).map_err(|err| err.to_string())?)
                    .map_err(|err| err.to_string())?;
            assert_eq!(report["summary"]["unchanged_tests"], unchanged, "{label}");
            assert_eq!(read_receipt(&out)?["status"], "complete", "{label}");
            let cards = report["comments"].as_array().ok_or("missing comments")?;
            assert_eq!(cards.len(), 1, "fixture must retain its unresolved card");
            if unchanged {
                control = Some(report["comments"].clone());
            } else {
                assert_eq!(Some(&report["comments"]), control.as_ref(), "{label}");
                assert!(
                    report["warnings"].as_array().is_some_and(|warnings| {
                        warnings.iter().any(|warning| {
                            warning["message"].as_str().is_some_and(|text| {
                                text.contains("Test-edit attribution is unresolved")
                            })
                        })
                    }),
                    "{label}: {report}"
                );
            }
        }
        remove_fixture_tree(&root)
    }

    /// #4586: review-comments must name a changed production file that
    /// the working tree does not contain. `0/0` scoped production files
    /// without that disclosure is the false-clean the issue forbids.
    #[test]
    fn review_comments_discloses_changed_file_absent_from_worktree() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-absent-worktree");
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|err| format!("create tests: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"review_comments_absent\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
        std::fs::write(
            root.join("tests/t.rs"),
            "#[test]\nfn high_total_gets_discount() {\n    assert_eq!(pricing::discount(200), 20);\n}\n",
        )
        .map_err(|err| format!("write tests/t.rs: {err}"))?;

        let out = root.join("target/ripr/review/comments.json");
        let root_arg = root.display().to_string();
        let out_arg = out.display().to_string();
        review_comments_with_diff_loader(
            &args(&[
                "--root", &root_arg, "--base", "HEAD~1", "--head", "HEAD", "--out", &out_arg,
            ]),
            |_diff_root, _base, _head| {
                Ok("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    if total > 100 { total / 10 } else { 0 }\n+    if total >= 100 { total / 10 } else { 0 }\n".to_string())
            },
        )?;

        let rendered_json = std::fs::read_to_string(&out)
            .map_err(|err| format!("read review comments JSON: {err}"))?;
        let rendered_md = std::fs::read_to_string(out.with_extension("md"))
            .map_err(|err| format!("read review comments Markdown: {err}"))?;
        let value: serde_json::Value = serde_json::from_str(&rendered_json)
            .map_err(|err| format!("parse review comments JSON: {err}"))?;
        let absent = value["analysis_scope"]["absent_changed_files"]
            .as_array()
            .ok_or_else(|| {
                format!(
                    "analysis_scope.absent_changed_files must be present, got {}",
                    value["analysis_scope"]
                )
            })?;
        assert!(
            absent
                .iter()
                .any(|path| path.as_str() == Some("src/lib.rs")),
            "dropped file must be listed, got {absent:?}"
        );
        assert!(
            rendered_md.contains("changed_file_absent_from_worktree"),
            "markdown must name the limitation:\n{rendered_md}"
        );
        assert!(
            rendered_md.contains("src/lib.rs"),
            "markdown must name the dropped file:\n{rendered_md}"
        );
        assert!(
            rendered_md.contains("sparse checkout") || rendered_md.contains("Check out"),
            "markdown must carry the repair hint:\n{rendered_md}"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn review_comments_refuses_a_target_ripr_review_link() -> Result<(), String> {
        let base = unique_command_test_dir("review-comments-review-link");
        let root = base.join("root");
        let external = base.join("external");
        std::fs::create_dir_all(root.join("target/ripr")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&external).map_err(|e| e.to_string())?;
        std::os::unix::fs::symlink(&external, root.join("target/ripr/review"))
            .map_err(|e| e.to_string())?;
        let result = review_comments(&args(&[
            "--root",
            &root.display().to_string(),
            "--base",
            "main",
            "--head",
            "HEAD",
        ]));
        let leaked = std::fs::read_dir(&external)
            .map_err(|e| e.to_string())?
            .count();
        let _ = std::fs::remove_dir_all(&base);
        let message = result.err().unwrap_or_default();
        assert!(
            message.contains("refusing to write ripr output"),
            "{message}"
        );
        assert_eq!(leaked, 0);
        Ok(())
    }

    #[test]
    fn review_comments_cli_gap_parses_timeout_and_input_paths() -> Result<(), String> {
        let base = ["--base", "main", "--head", "HEAD"];
        let with = |extra: &[&str]| {
            let mut all: Vec<&str> = base.to_vec();
            all.extend_from_slice(extra);
            parse_review_comments_options(&args(&all))
        };
        assert_eq!(with(&["--timeout-ms", "5000"])?.timeout_ms, 5000);
        assert_eq!(
            with(&["--timeout-ms", "0"]),
            Err("--timeout-ms requires a positive integer; pass a whole number of 1 or more, got \"0\"".to_string())
        );
        assert_eq!(
            with(&["--timeout-ms", "fast"]),
            Err("--timeout-ms requires a positive integer; pass a whole number of 1 or more, got \"fast\"".to_string())
        );
        assert_eq!(
            with(&["--check-output", "check.json"])?.check_output,
            Some(PathBuf::from("check.json"))
        );
        assert_eq!(
            with(&["--out", "elsewhere/c.json"])?.out,
            PathBuf::from("elsewhere/c.json")
        );
        // #15378: the default follows a named root; an explicit --out does not.
        assert_eq!(
            with(&["--root", "crates/itoa"])?.out,
            PathBuf::from("crates/itoa/target/ripr/review/comments.json")
        );
        assert_eq!(
            with(&[])?.out,
            PathBuf::from("target/ripr/review/comments.json")
        );
        assert_eq!(
            with(&["--root", "crates/itoa", "--out", "elsewhere/c.json"])?.out,
            PathBuf::from("elsewhere/c.json")
        );
        Ok(())
    }

    #[test]
    fn review_comments_cli_gap_every_value_flag_requires_a_value() {
        for flag in [
            "--root",
            "--head",
            "--gap-ledger",
            "--check-output",
            "--out",
            "--timeout-ms",
        ] {
            assert_eq!(
                parse_review_comments_options(&args(&["--base", "main", flag])),
                Err(format!(
                    "missing value for {flag}; pass a value right after it"
                )),
                "{flag}"
            );
        }
    }

    #[test]
    fn review_comments_cli_gap_repeated_root_conflicts_unless_identical() -> Result<(), String> {
        let tail = ["--base", "main", "--head", "HEAD"];
        let run = |roots: &[&str]| {
            let mut all: Vec<&str> = Vec::new();
            for root in roots {
                all.extend_from_slice(&["--root", root]);
            }
            all.extend_from_slice(&tail);
            parse_review_comments_options(&args(&all))
        };
        assert_eq!(
            run(&["a", "b"]),
            Err("review-comments takes --root once (got 'a' and 'b')".to_string())
        );
        assert_eq!(run(&["a", "a"])?.root, PathBuf::from("a"));
        Ok(())
    }

    #[test]
    fn review_comments_cli_gap_gap_ledger_and_check_output_are_exclusive() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-exclusive-inputs");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let _cleanup = OwnedDeadlineFixture(root.clone());
        let out = root.join("target/ripr/review/comments.json");
        let loader_calls = std::cell::Cell::new(0usize);
        let result = review_comments_with_diff_loader(
            &args(&[
                "--root",
                &root.display().to_string(),
                "--base",
                "main",
                "--head",
                "HEAD",
                "--gap-ledger",
                "ledger.json",
                "--check-output",
                "check.json",
                "--out",
                &out.display().to_string(),
            ]),
            |_root, _base, _head| {
                loader_calls.set(loader_calls.get() + 1);
                Ok(String::new())
            },
        );
        assert_eq!(
            result,
            Err(
                "review-comments accepts at most one of --gap-ledger or --check-output".to_string()
            )
        );
        assert_eq!(loader_calls.get(), 0, "refusal must precede diff loading");
        assert!(!out.exists(), "a refused run must not write comments");
        Ok(())
    }

    #[test]
    fn review_comments_cli_gap_limit_env_trims_and_refuses_non_utf8() -> Result<(), String> {
        let ok = |raw: &str| positive_u64_limit_from_env("RIPR_X", 7, Ok(raw.to_string()));
        assert_eq!(ok(" 42 \n")?, 42);
        assert_eq!(
            positive_u64_limit_from_env("RIPR_X", 7, Err(std::env::VarError::NotPresent))?,
            7
        );
        let zero = ok("0").err().unwrap_or_default();
        assert!(
            zero.starts_with("RIPR_X must be a positive integer;") && zero.contains("unset it"),
            "{zero}"
        );
        let words = ok("1e3").err().unwrap_or_default();
        assert!(
            words.starts_with("RIPR_X must be a positive integer:"),
            "{words}"
        );
        let non_utf8 = positive_u64_limit_from_env(
            "RIPR_X",
            7,
            Err(std::env::VarError::NotUnicode(std::ffi::OsString::from(
                "x",
            ))),
        )
        .err()
        .unwrap_or_default();
        assert_eq!(
            non_utf8,
            "RIPR_X must be valid UTF-8; set it to plain digits, or unset it"
        );
        assert_eq!(
            positive_usize_limit_from_env("RIPR_X", 3, Ok("9".to_string()))?,
            9
        );
        assert_eq!(
            positive_usize_limit_from_env("RIPR_X", 3, Err(std::env::VarError::NotPresent))?,
            3
        );
        Ok(())
    }

    #[test]
    fn review_comments_cli_gap_deadline_fires_exactly_at_the_budget() -> Result<(), String> {
        let root = unique_command_test_dir("review-comments-deadline-boundary");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let _cleanup = OwnedDeadlineFixture(root.clone());
        let receipt_path = root.join("run-receipt.json");
        let mut receipt = ReviewCommentsReceiptRun::new(
            &root,
            "main",
            "HEAD",
            1000,
            &[],
            Some(Duration::from_secs(1)),
        );
        let started = Instant::now();
        // Strictly under the budget: no error.
        assert_eq!(
            enforce_review_comments_deadline(
                &mut receipt,
                &receipt_path,
                started,
                started + Duration::from_millis(999),
                1000,
                "static_rendering",
            ),
            Ok(())
        );
        assert!(!receipt_path.exists(), "no receipt write below the budget");
        // Clock behind start saturates to zero elapsed: no error.
        assert_eq!(
            enforce_review_comments_deadline(
                &mut receipt,
                &receipt_path,
                started + Duration::from_secs(5),
                started,
                1000,
                "static_rendering",
            ),
            Ok(())
        );
        // Exactly at the budget: timed out, named phase, receipt persisted.
        assert_eq!(
            enforce_review_comments_deadline(
                &mut receipt,
                &receipt_path,
                started,
                started + Duration::from_secs(1),
                1000,
                "static_rendering",
            ),
            Err("review-comments timed out during static_rendering".to_string())
        );
        let written: serde_json::Value = serde_json::from_slice(
            &std::fs::read(&receipt_path).map_err(|err| format!("read receipt: {err}"))?,
        )
        .map_err(|err| format!("parse receipt: {err}"))?;
        assert_eq!(written["status"], "limited_timeout");
        assert_eq!(written["active_phase"], "static_rendering");
        Ok(())
    }

    #[test]
    fn review_comments_cli_gap_early_refusal_probe_fires_only_for_a_refusal() -> Result<(), String>
    {
        let dir = unique_command_test_dir("review-comments-early-refusal");
        std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
        let _cleanup = OwnedDeadlineFixture(dir.clone());
        let write = |name: &str, text: String| -> Result<PathBuf, String> {
            let path = dir.join(name);
            std::fs::write(&path, text).map_err(|err| format!("write {name}: {err}"))?;
            Ok(path)
        };
        let refusal_doc = |with_outcome: bool| {
            let mut doc = serde_json::json!({
                "schema_version": "0.2", "tool": "ripr", "mode": "draft",
                "root": ".", "base": "main", "summary": {}, "findings": [],
                "analysis_scope": {
                    "run_status": "diff_scope_oversized",
                    "downstream_consumable": false,
                    "repair_route": "analysis/diff-scope-budget"
                },
                "run_limitations": [{
                    "run_status": "diff_scope_oversized",
                    "downstream_consumable": false,
                    "message": "diff_scope_oversized: too many lines",
                    "repair_route": "analysis/diff-scope-budget"
                }]
            });
            if with_outcome {
                doc["analysis_outcome"] = serde_json::json!({});
            }
            doc.to_string()
        };
        // No path, missing file, malformed JSON, non-refusal JSON, and a
        // document that carries an analysis_outcome all keep the loader's
        // own validation: the probe returns None.
        assert_eq!(early_producer_refusal_error(None), None);
        assert_eq!(
            early_producer_refusal_error(Some(&dir.join("absent.json"))),
            None
        );
        let malformed = write("malformed.json", "{not json".to_string())?;
        assert_eq!(early_producer_refusal_error(Some(&malformed)), None);
        let plain = write("plain.json", "{\"findings\": []}".to_string())?;
        assert_eq!(early_producer_refusal_error(Some(&plain)), None);
        let with_outcome = write("with-outcome.json", refusal_doc(true))?;
        assert_eq!(early_producer_refusal_error(Some(&with_outcome)), None);
        // A true refusal envelope is named.
        let refusal = write("refusal.json", refusal_doc(false))?;
        let error = early_producer_refusal_error(Some(&refusal))
            .ok_or_else(|| "a refusal envelope must be named".to_string())?;
        assert!(
            error.contains("run_status: diff_scope_oversized")
                && error.contains("nothing was analyzed")
                && error.contains("analysis/diff-scope-budget"),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn review_comments_cli_gap_refusal_error_names_unknown_status() {
        let refusal = crate::output::gate::ProducerRefusal {
            status: None,
            message: "producer stopped".to_string(),
            repair_route: "rerun the producer".to_string(),
        };
        let error = review_comments_refusal_error(Path::new("check.json"), &refusal);
        assert_eq!(
            error,
            "review-comments --check-output check.json is invalid: producer refusal \
             (run_status: unknown producer refusal); nothing was analyzed. Producer message: \
             producer stopped. Next step: rerun the producer"
        );
    }

    #[test]
    fn review_comments_cli_gap_markdown_path_swaps_only_the_extension() {
        assert_eq!(
            review_comments_markdown_path(Path::new("out/comments")),
            PathBuf::from("out/comments.md")
        );
        assert_eq!(
            review_comments_markdown_path(Path::new("out/comments.v1.json")),
            PathBuf::from("out/comments.v1.md")
        );
        assert_eq!(
            review_comments_markdown_path(Path::new("out/comments.txt")),
            PathBuf::from("out/comments.md")
        );
    }
}
