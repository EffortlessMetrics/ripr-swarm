//! `cargo xtask warm-ab --baseline <bin> --candidate <bin> --tree <dir> --diff <file>`
//! (#10639).
//!
//! Times a warm `ripr check` of one pinned diff of this repository with two
//! binaries in the same job. It fails when the candidate costs more than the
//! allowed multiple of the baseline. #10489 doubled the warm check of this repository's own
//! diff and nothing failed: the size-scaling cells are far smaller than
//! `xtask/src/tests.rs`, and a stored number is not comparable across runner
//! classes.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::run as shared_run;

mod judge;
mod nightly;

#[cfg(test)]
mod tests;

use judge::{Limits, Verdict, evidence_failure, judge};

const DEFAULT_OUT: &str = "target/ripr/reports";
const DEFAULT_WORK: &str = "target/ripr/warm-ab";
const SCHEMA: &str = "ripr-warm-ab-v1";
const OUTPUT_BYTES: usize = 64 * 1024 * 1024;
/// A single check that reaches this is stopped and recorded as a failure.
const DEADLINE: Duration = Duration::from_mins(10);

pub(crate) struct Options {
    baseline: PathBuf,
    candidate: PathBuf,
    tree: PathBuf,
    diff: PathBuf,
    pin: String,
    runs: usize,
    out: PathBuf,
    work: PathBuf,
    limits: Limits,
    /// Negative-control mode (#12244): after each candidate warm check the
    /// harness waits `(ratio - 1) x` that run's paired baseline time, so the
    /// candidate's recorded time is `ratio x` the baseline's on every pin, large
    /// or small, with no product code touched. Never set in a real measurement.
    control_slowdown: Option<f64>,
    /// Present for the nightly orchestration: builds and pins are made here.
    nightly: Option<nightly::Plan>,
}

#[derive(Serialize)]
struct Side {
    binary_sha256: String,
    cold_ms: u128,
    warm_ms: Vec<u128>,
    findings: usize,
    findings_sha256: String,
    warm_reports: Vec<ReportOutput>,
}

#[derive(Serialize)]
struct Packet {
    schema: &'static str,
    pin: String,
    host: String,
    runs: usize,
    max_ratio: f64,
    noise_floor_ms: u128,
    ceiling_secs: u64,
    baseline: Side,
    candidate: Side,
    baseline_median_ms: Option<u128>,
    candidate_median_ms: Option<u128>,
    ratio: Option<f64>,
    /// Set only for a negative control: the candidate times were injected at
    /// this ratio and say nothing about the candidate's real speed. Only a
    /// failing verdict shows the gate can fail on this pin; a ratio inside the
    /// judge's limits can still pass.
    control_slowdown: Option<f64>,
    // v1 compatibility: parity of the final warm pair only.
    findings_identical: bool,
    all_warm_reports_identical: bool,
    verdict: String,
    detail: String,
    passed: bool,
    non_claims: Vec<&'static str>,
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let options = parse_args(args)?;
    match &options.nightly {
        Some(plan) => nightly::run(&options, plan),
        None => report(&options),
    }
}

fn report(options: &Options) -> Result<(), String> {
    let packet = build_packet(options)?;
    fs::create_dir_all(&options.out)
        .map_err(|error| format!("failed to create {}: {error}", options.out.display()))?;
    let json_path = options.out.join(format!("warm-ab-{}.json", options.pin));
    let md_path = options.out.join(format!("warm-ab-{}.md", options.pin));
    let json = serde_json::to_string_pretty(&packet)
        .map_err(|error| format!("failed to render the warm-ab report: {error}"))?;
    fs::write(&json_path, json + "\n")
        .map_err(|error| format!("failed to write {}: {error}", json_path.display()))?;
    fs::write(&md_path, render_markdown(&packet))
        .map_err(|error| format!("failed to write {}: {error}", md_path.display()))?;
    println!(
        "warm-ab {}: {} ({}); wrote {} and {}",
        packet.pin,
        packet.verdict,
        packet.detail,
        json_path.display(),
        md_path.display()
    );
    if packet.passed {
        Ok(())
    } else {
        Err(format!("warm-ab {} failed: {}", packet.pin, packet.detail))
    }
}

pub(crate) fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut baseline = None;
    let mut candidate = None;
    let mut tree = None;
    let mut diff = None;
    let mut options = Options {
        baseline: PathBuf::new(),
        candidate: PathBuf::new(),
        tree: PathBuf::new(),
        diff: PathBuf::new(),
        pin: "pin".to_string(),
        runs: 3,
        out: PathBuf::from(DEFAULT_OUT),
        work: PathBuf::from(DEFAULT_WORK),
        limits: Limits::default(),
        control_slowdown: None,
        nightly: None,
    };
    let mut baseline_ref = None;
    let mut candidate_ref = None;
    let mut pins = None;
    let mut external_pins = None;
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let mut value = |name: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{name} requires a value"))
        };
        match flag.as_str() {
            "--baseline" => baseline = Some(PathBuf::from(value("--baseline")?)),
            "--candidate" => candidate = Some(PathBuf::from(value("--candidate")?)),
            "--tree" => tree = Some(PathBuf::from(value("--tree")?)),
            "--diff" => diff = Some(PathBuf::from(value("--diff")?)),
            "--pin" => options.pin = value("--pin")?,
            "--baseline-ref" => baseline_ref = Some(value("--baseline-ref")?),
            "--candidate-ref" => candidate_ref = Some(value("--candidate-ref")?),
            "--pins" => pins = Some(value("--pins")?),
            "--external-pins" => external_pins = Some(value("--external-pins")?),
            "--out" => options.out = PathBuf::from(value("--out")?),
            "--work" => options.work = PathBuf::from(value("--work")?),
            "--runs" => {
                options.runs = value("--runs")?
                    .parse()
                    .map_err(|_error| "--runs must be a whole number".to_string())?;
            }
            "--max-ratio" => {
                options.limits.max_ratio = value("--max-ratio")?
                    .parse()
                    .map_err(|_error| "--max-ratio must be a number".to_string())?;
            }
            "--control-slowdown" => {
                let ratio: f64 = value("--control-slowdown")?
                    .parse()
                    .map_err(|_error| "--control-slowdown must be a number".to_string())?;
                // Above 1 so the control actually slows; bounded so a typo
                // cannot sleep past the per-run deadline.
                if !ratio.is_finite() || ratio <= 1.0 || ratio > 10.0 {
                    return Err(
                        "--control-slowdown must be a finite ratio above 1.0 and at most 10.0"
                            .to_string(),
                    );
                }
                options.control_slowdown = Some(ratio);
            }
            "--ceiling-secs" => {
                let secs: u64 = value("--ceiling-secs")?
                    .parse()
                    .map_err(|_error| "--ceiling-secs must be a whole number".to_string())?;
                options.limits.ceiling_ms = u128::from(secs) * 1000;
            }
            other => return Err(format!("unknown warm-ab argument `{other}`")),
        }
    }
    if pins.is_some() || external_pins.is_some() {
        if baseline.is_some() || candidate.is_some() || tree.is_some() || diff.is_some() {
            return Err(
                "--pins builds its own binaries and trees; do not combine it with --baseline, --candidate, --tree or --diff"
                    .to_string(),
            );
        }
        options.nightly = Some(nightly::Plan::new(
            pins.as_deref(),
            external_pins.as_deref(),
            baseline_ref,
            candidate_ref,
        )?);
    } else {
        if baseline_ref.is_some() || candidate_ref.is_some() {
            return Err(
                "--baseline-ref and --candidate-ref need --pins or --external-pins".to_string(),
            );
        }
        options.baseline = baseline.ok_or("warm-ab requires --baseline <binary>")?;
        options.candidate = candidate.ok_or("warm-ab requires --candidate <binary>")?;
        options.tree = tree.ok_or("warm-ab requires --tree <checkout>")?;
        options.diff = diff.ok_or("warm-ab requires --diff <file>")?;
    }
    if options.runs == 0 {
        return Err("--runs must be at least 1".to_string());
    }
    if !options.limits.max_ratio.is_finite() || options.limits.max_ratio < 1.0 {
        return Err("--max-ratio must be a finite number of at least 1.0".to_string());
    }
    let id_ok = !options.pin.is_empty()
        && options
            .pin
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !id_ok {
        return Err("--pin may hold only letters, digits, `-` and `_`".to_string());
    }
    Ok(options)
}

fn build_packet(options: &Options) -> Result<Packet, String> {
    let resolve = |path: &Path| {
        fs::canonicalize(path)
            .map_err(|error| format!("failed to resolve {}: {error}", path.display()))
    };
    let tree = resolve(&options.tree)?;
    let diff = resolve(&options.diff)?;
    fs::create_dir_all(&options.work)
        .map_err(|error| format!("failed to create {}: {error}", options.work.display()))?;
    let run_root = resolve(&options.work)?.join(format!("{}-{}", options.pin, std::process::id()));
    if run_root.exists() {
        return Err(format!(
            "owned work root {} already exists; refusing to reuse it",
            run_root.display()
        ));
    }
    fs::create_dir_all(&run_root)
        .map_err(|error| format!("failed to create {}: {error}", run_root.display()))?;
    let result = measure_pair(options, &tree, &diff, &run_root);
    let _ = fs::remove_dir_all(&run_root);
    result
}

struct Prepared {
    binary: PathBuf,
    sha256: String,
    cache: PathBuf,
}

/// The file extension the measured copy keeps, so the copy can still start on
/// a host that resolves a program by its extension. A binary without an
/// extension keeps none.
fn extension_of(binary: &Path) -> String {
    binary
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default()
}

/// Measure private copies so a rebuild during the run cannot change the bytes
/// under test, and give each side its own cache so neither warms the other.
fn prepare(source: &Path, name: &str, run_root: &Path) -> Result<Prepared, String> {
    let source = fs::canonicalize(source)
        .map_err(|error| format!("failed to resolve {}: {error}", source.display()))?;
    // The measured copy keeps the executable's own file extension, because a
    // host that resolves a program by its extension cannot start an
    // extensionless copy.
    let binary = run_root.join(format!("ripr-{name}{}", extension_of(&source)));
    fs::copy(&source, &binary)
        .map_err(|error| format!("failed to copy {}: {error}", source.display()))?;
    let bytes = fs::read(&binary)
        .map_err(|error| format!("failed to read {}: {error}", binary.display()))?;
    let cache = run_root.join(format!("cache-{name}"));
    fs::create_dir_all(&cache)
        .map_err(|error| format!("failed to create {}: {error}", cache.display()))?;
    Ok(Prepared {
        binary,
        sha256: crate::blind_journey::sha256_hex(&bytes),
        cache,
    })
}

/// A report without a `findings` array is malformed evidence, not a
/// zero-finding result: reject it rather than counting it as zero.
fn findings_count(report: &serde_json::Value, label: &str) -> Result<usize, String> {
    report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .map(Vec::len)
        .ok_or_else(|| format!("{label} report has no findings array"))
}

struct Timed {
    millis: u128,
    output: ReportOutput,
}

#[derive(Serialize)]
struct ReportOutput {
    findings: usize,
    stdout_sha256: String,
}

fn check_once(
    side: &Prepared,
    tree: &Path,
    diff: &Path,
    home: &Path,
    label: &str,
) -> Result<Timed, String> {
    let home_text = home.to_string_lossy().to_string();
    let cache = side.cache.to_string_lossy().to_string();
    let envs: Vec<(&str, &str)> = vec![
        ("HOME", &home_text),
        ("TMPDIR", &home_text),
        ("RIPR_CACHE_DIR", &cache),
        ("NO_COLOR", "1"),
        ("RUST_BACKTRACE", "0"),
    ];
    // Ambient `RIPR_*` configuration must not change a measurement.
    let removed: Vec<String> = std::env::vars()
        .map(|(name, _)| name)
        .filter(|name| name.starts_with("RIPR_") && name != "RIPR_CACHE_DIR")
        .collect();
    let removed_refs: Vec<&str> = removed.iter().map(String::as_str).collect();
    let args: Vec<String> = [
        "check",
        "--root",
        ".",
        "--diff",
        &diff.to_string_lossy(),
        "--format",
        "json",
    ]
    .iter()
    .map(|arg| (*arg).to_string())
    .collect();
    let timed = shared_run::capture_bytes_in_dir_with_env_budget(
        &side.binary,
        &args,
        tree,
        (&envs, &removed_refs),
        shared_run::ByteCaptureBudget {
            timeout: DEADLINE,
            stdout_bytes: OUTPUT_BYTES,
            stderr_bytes: OUTPUT_BYTES,
        },
        label,
    )?;
    if timed.timed_out {
        return Err(format!(
            "{label} reached the {} s deadline",
            DEADLINE.as_secs()
        ));
    }
    match timed.status.and_then(|status| status.code()) {
        Some(0 | 1) => {}
        Some(code) => return Err(format!("{label} exited {code}")),
        None => return Err(format!("{label} ended on a signal")),
    }
    let report: serde_json::Value = serde_json::from_slice(&timed.stdout)
        .map_err(|error| format!("{label} stdout is not a JSON report: {error}"))?;
    let findings = findings_count(&report, label)?;
    Ok(Timed {
        millis: timed.duration.as_millis(),
        output: ReportOutput {
            findings,
            stdout_sha256: crate::blind_journey::sha256_hex(&timed.stdout),
        },
    })
}

/// The wait that makes a candidate's recorded time `ratio` times its paired
/// baseline run, given what the candidate already took. A faster candidate needs
/// a longer wait than a same-speed one; a slower one may need none.
fn control_delay_ms(baseline_ms: u128, candidate_ms: u128, ratio: f64) -> u128 {
    // Round-trip through text: a float-to-integer cast trips the sign-loss lint,
    // and millisecond resolution is all the measurement has anyway.
    let target = (ratio * baseline_ms as f64).max(0.0);
    let target: u128 = format!("{target:.0}").parse().unwrap_or(0);
    target.saturating_sub(candidate_ms)
}

/// Why a control cannot be applied to this run, if it cannot: the control must
/// stay inside the ceiling and per-check deadline and must exceed the judge's noise floor, otherwise a
/// pass would say nothing about the gate (#12244).
fn control_refusal(
    baseline_ms: u128,
    candidate_ms: u128,
    ratio: f64,
    limits: &Limits,
) -> Option<String> {
    let target = control_delay_ms(baseline_ms, 0, ratio);
    if candidate_ms >= target {
        return Some(format!(
            "the candidate already took {candidate_ms} ms, at or past the {target} ms target for a {baseline_ms} ms baseline, so nothing would be injected and the packet must not claim a control"
        ));
    }
    // The injected wait sits outside `check_once`'s own deadline, so the control
    // honours the tighter of that deadline and the configured ceiling.
    let bound = limits.ceiling_ms.min(DEADLINE.as_millis());
    if target > bound {
        return Some(format!(
            "the control needs {target} ms for a {baseline_ms} ms baseline, past the {bound} ms bound (ceiling or per-check deadline)"
        ));
    }
    if target.saturating_sub(baseline_ms) <= limits.noise_floor_ms {
        return Some(format!(
            "inconclusive: a {ratio}x control on a {baseline_ms} ms baseline adds {} ms, within the {} ms noise floor, so a pass would not test the gate",
            target.saturating_sub(baseline_ms),
            limits.noise_floor_ms
        ));
    }
    None
}

fn measure_pair(
    options: &Options,
    tree: &Path,
    diff: &Path,
    run_root: &Path,
) -> Result<Packet, String> {
    let home = run_root.join("home");
    fs::create_dir_all(&home)
        .map_err(|error| format!("failed to create {}: {error}", home.display()))?;
    let baseline = prepare(&options.baseline, "baseline", run_root)?;
    let candidate = prepare(&options.candidate, "candidate", run_root)?;
    // A cold run fills each side's cache; it is recorded, not judged.
    let base_cold = check_once(&baseline, tree, diff, &home, "baseline cold check")?;
    let cand_cold = check_once(&candidate, tree, diff, &home, "candidate cold check")?;
    let mut base_warm = Vec::new();
    let mut cand_warm = Vec::new();
    let mut base_counts = vec![base_cold.output.findings];
    let mut cand_counts = vec![cand_cold.output.findings];
    let mut base_reports = Vec::new();
    let mut cand_reports = Vec::new();
    // Each candidate runs immediately after its paired baseline.
    for run in 0..options.runs {
        let base = check_once(&baseline, tree, diff, &home, "baseline warm check")?;
        let mut cand = check_once(&candidate, tree, diff, &home, "candidate warm check")?;
        if let Some(ratio) = options.control_slowdown {
            if let Some(reason) = control_refusal(base.millis, cand.millis, ratio, &options.limits)
            {
                return Err(format!(
                    "warm-ab {}: control refused: {reason}",
                    options.pin
                ));
            }
            let extra = control_delay_ms(base.millis, cand.millis, ratio);
            std::thread::sleep(Duration::from_millis(
                u64::try_from(extra).unwrap_or(u64::MAX),
            ));
            cand.millis += extra;
        }
        eprintln!(
            "warm-ab {}: run {}: baseline {} ms, candidate {} ms",
            options.pin,
            run + 1,
            base.millis,
            cand.millis
        );
        base_warm.push(base.millis);
        cand_warm.push(cand.millis);
        base_counts.push(base.output.findings);
        cand_counts.push(cand.output.findings);
        base_reports.push(base.output);
        cand_reports.push(cand.output);
    }
    let (Some(base_last), Some(cand_last)) = (base_reports.last(), cand_reports.last()) else {
        return Err("no warm run was taken".to_string());
    };
    let judged = judge(&base_warm, &cand_warm, &options.limits);
    // Positive evidence is required independently on each side in every
    // measured check; a one-sided empty report measured nothing.
    let (verdict, detail) = match evidence_failure(&base_counts, &cand_counts) {
        Some(failure) => (Verdict::Fail, failure),
        None => (judged.verdict, judged.detail),
    };
    let identical = base_last.stdout_sha256 == cand_last.stdout_sha256;
    let all_warm_reports_identical = base_reports
        .iter()
        .zip(&cand_reports)
        .all(|(a, b)| a.stdout_sha256 == b.stdout_sha256);
    Ok(Packet {
        schema: SCHEMA,
        pin: options.pin.clone(),
        host: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        runs: options.runs,
        max_ratio: options.limits.max_ratio,
        noise_floor_ms: options.limits.noise_floor_ms,
        ceiling_secs: u64::try_from(options.limits.ceiling_ms / 1000).unwrap_or(u64::MAX),
        baseline: Side {
            binary_sha256: baseline.sha256,
            cold_ms: base_cold.millis,
            warm_ms: base_warm,
            findings: base_last.findings,
            findings_sha256: base_last.stdout_sha256.clone(),
            warm_reports: base_reports,
        },
        candidate: Side {
            binary_sha256: candidate.sha256,
            cold_ms: cand_cold.millis,
            warm_ms: cand_warm,
            findings: cand_last.findings,
            findings_sha256: cand_last.stdout_sha256.clone(),
            warm_reports: cand_reports,
        },
        baseline_median_ms: judged.baseline_ms,
        candidate_median_ms: judged.candidate_ms,
        ratio: judged.ratio,
        control_slowdown: options.control_slowdown,
        findings_identical: identical,
        all_warm_reports_identical,
        verdict: verdict.as_str().to_string(),
        detail,
        passed: verdict == Verdict::Pass,
        non_claims: vec![
            "Wall time only; peak memory is not measured.",
            "Medians of a few interleaved runs on one runner; a regression under the ratio limit or the noise floor passes.",
            "One pinned diff per report. A cost that only shows on other shapes of change is not seen.",
            "findings_identical compares the final warm pair. all_warm_reports_identical compares whole stdout bytes within every timed pair. Output differences can reflect changed analysis. The ratio measures elapsed time on the pinned input; it does not attribute that time to an implementation change.",
            "Does not change product behavior or qualify a release.",
        ],
    })
}

fn render_markdown(packet: &Packet) -> String {
    let times = |side: &Side| {
        side.warm_ms
            .iter()
            .map(u128::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut text = format!(
        "# Warm-check A/B\n\nSchema `{}`; pin `{}`; {}; {} warm runs per side; at most {:.2}x (noise floor {} ms, ceiling {} s).\n\nResult: **{}**: {}\n\n| Side | Binary sha256 | Cold ms | Warm ms | Findings |\n|---|---|---|---|---|\n",
        packet.schema,
        packet.pin,
        packet.host,
        packet.runs,
        packet.max_ratio,
        packet.noise_floor_ms,
        packet.ceiling_secs,
        packet.verdict,
        packet.detail,
    );
    for (name, side) in [
        ("baseline", &packet.baseline),
        ("candidate", &packet.candidate),
    ] {
        text.push_str(&format!(
            "| {name} | `{}` | {} | {} | {} |\n",
            side.binary_sha256,
            side.cold_ms,
            times(side),
            side.findings
        ));
    }
    if let Some(ratio) = packet.control_slowdown {
        text.push_str(&format!(
            "\n**Negative control: candidate times were injected at {ratio}x the baseline. This is not a measurement of the candidate.**\n"
        ));
    }
    text.push_str(&format!(
        "\nWhole report bytes identical within every warm pair: **{}**. Final pair: **{}**.\n\n## Non-claims\n\n",
        packet.all_warm_reports_identical, packet.findings_identical
    ));
    for claim in &packet.non_claims {
        text.push_str(&format!("- {claim}\n"));
    }
    text
}
