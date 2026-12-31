//! Production-path proof for the #5213 resource-cost trace.
//!
//! The unit tests in `analysis::resource_cost` prove the record shape and the
//! platform mapping. These prove the two claims only a real child process can
//! establish: the receipt appears on stderr when the existing opt-in switch is
//! set, and stdout plus default stderr carry identical content when it is not
//! (modulo the wall-clock artifact identity fields every run restamps).

use std::path::{Path, PathBuf};
use std::process::Command;

const TRACE_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_TRACE";
const TOKEN_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_RECEIPT_TOKEN";
const RECEIPT_PREFIX: &str = "ripr_resource_cost_receipt ";
const FAMILY_RECEIPT_PREFIX: &str = "ripr_cache_family_store_receipt ";
const FILE_FACT_RECEIPT_PREFIX: &str = "ripr_file_fact_cache_receipt ";
const WORK_COUNTS_PREFIX: &str = "ripr_work_counts ";
const PRIVATE_MEMORY_PREFIX: &str = "ripr_private_memory ";
const CACHE_MISS: &str =
    "ripr: no usable cache entry for this workspace state; running the full classified walk";

/// Each experiment owns its cache state; parallel tests and inherited cache
/// settings cannot turn one side of the trace comparison into a warm run.
struct CacheScratch(PathBuf);

impl CacheScratch {
    fn new() -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let parent = std::env::temp_dir();
        std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
        for _ in 0..100 {
            let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = parent.join(format!("ripr-trace-cache-{}-{serial}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        Err("could not exclusively allocate trace-test cache scratch".into())
    }
}

impl Drop for CacheScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn workspace_root() -> Result<PathBuf, String> {
    // CARGO_MANIFEST_DIR is <repo>/crates/ripr.
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("cannot resolve repository root from {}", manifest.display()))
}

struct Run {
    stdout: Vec<u8>,
    stderr: String,
    status_ok: bool,
}

/// One spawn site. `trace` sets or clears the opt-in switch; every other
/// variable is inherited except the private cache and the optional harness token.
fn run_ripr(
    args: &[&str],
    trace: Option<&str>,
    cache: &Path,
    token: Option<&str>,
) -> Result<Run, String> {
    let root = workspace_root()?;
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .args(args)
        .current_dir(&root)
        .env_remove(TRACE_ENV)
        .env_remove(TOKEN_ENV)
        .env("RIPR_CACHE_DIR", cache);
    if let Some(value) = trace {
        command.env(TRACE_ENV, value);
    }
    if let Some(value) = token {
        command.env(TOKEN_ENV, value);
    }
    let output = command
        .output()
        .map_err(|error| format!("run exact ripr binary {args:?}: {error}"))?;
    Ok(Run {
        stdout: output.stdout,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        status_ok: output.status.success(),
    })
}

/// Stages that can carry an elapsed-time heartbeat, and the elapsed classes the
/// producer buckets into. Mirrors `stage_token` and `elapsed_class` in
/// `crates/ripr/src/cli/progress.rs`; the heartbeat is only emitted for
/// non-terminal stages.
const HEARTBEAT_STAGES: &[&str] = &["loading_input", "analyzing", "building_output"];
const HEARTBEAT_CLASSES: &[&str] = &["2s", "5s", "10s", "30s", "1m", "2m", "5m", "10m"];

/// The progress reporter's elapsed-time heartbeat, matched against the exact
/// producer shape `ripr progress: <stage> still active after <class>` (see
/// `format_heartbeat_line`). It depends on how long a run takes, not on the
/// trace switch, so a slow run can emit it while a fast one does not and the
/// stderr comparison must not treat its presence as a difference (#12114). The
/// match is exact on purpose: a heartbeat line with appended text, an unknown
/// stage or an unknown class stays compared (#12136).
fn is_timing_heartbeat(line: &str) -> bool {
    let Some(payload) = line.strip_prefix("ripr progress: ") else {
        return false;
    };
    let Some((stage, class)) = payload.split_once(" still active after ") else {
        return false;
    };
    HEARTBEAT_STAGES.contains(&stage) && HEARTBEAT_CLASSES.contains(&class)
}

fn receipts(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter_map(|line| line.strip_prefix(RECEIPT_PREFIX))
        .collect()
}

fn parse(body: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(body).map_err(|error| format!("receipt is not JSON: {error}\n{body}"))
}

/// The exact command `cargo xtask repo-exposure-latency-report` runs, so the
/// receipt is exercised on the production route rather than a test-only
/// spelling. The bounded gap fixture keeps the run small.
const CHECK_ARGS: &[&str] = &[
    "check",
    "--root",
    "fixtures/boundary_gap/input",
    "--format",
    "repo-exposure-json",
];

/// #7401: repo-exposure-json now discloses a wall-clock `generated_at` stamp
/// (and a content commitment covering those bytes), so two runs of the same
/// selection differ by milliseconds. The claim under test is that tracing
/// changes nothing, so volatile artifact identity fields are stripped before
/// the two runs are compared; everything else stays byte-compared via the
/// canonical JSON forms.
fn mask_volatile_identity(stdout: &[u8]) -> Result<serde_json::Value, String> {
    let mut value: serde_json::Value =
        serde_json::from_slice(stdout).map_err(|error| format!("stdout is not JSON: {error}"))?;
    fn strip(part: &mut serde_json::Value) {
        if let serde_json::Value::Object(map) = part {
            map.remove("generated_at");
            map.remove("content_sha256");
        }
        match part {
            serde_json::Value::Object(map) => {
                for nested in map.values_mut() {
                    strip(nested);
                }
            }
            serde_json::Value::Array(items) => {
                for nested in items {
                    strip(nested);
                }
            }
            _ => {}
        }
    }
    strip(&mut value);
    Ok(value)
}

#[test]
fn tracing_off_leaves_stdout_and_stderr_byte_identical() -> Result<(), String> {
    let scratch = CacheScratch::new()?;
    let untraced_cache = scratch.0.join("untraced");
    let traced_cache = scratch.0.join("traced");
    for (phase, cache_status) in [("cold", "miss"), ("warm", "hit")] {
        let untraced = run_ripr(CHECK_ARGS, None, &untraced_cache, None)?;
        // The switch is presence-based, so an explicitly empty value is still on.
        // That is the pre-existing contract and this test must not blur it.
        let traced = run_ripr(CHECK_ARGS, Some("1"), &traced_cache, None)?;
        // #17484: the run's parse counts are part of the family, once per run.
        let work_count_lines = traced
            .stderr
            .lines()
            .filter(|line| line.starts_with(WORK_COUNTS_PREFIX))
            .count();
        if work_count_lines != 1 {
            return Err(format!(
                "{phase} traced run printed {work_count_lines} ripr_work_counts lines, expected 1:\n{}",
                traced.stderr
            ));
        }
        // #21259: so is the memory the process owns.
        let memory_lines = traced
            .stderr
            .lines()
            .filter(|line| line.starts_with(PRIVATE_MEMORY_PREFIX))
            .count();
        if memory_lines != 1 {
            return Err(format!(
                "{phase} traced run printed {memory_lines} ripr_private_memory lines, expected 1:\n{}",
                traced.stderr
            ));
        }
        let observed =
            format!("ripr_repo_exposure_latency phase=cache_load status={cache_status} ");
        if !traced
            .stderr
            .lines()
            .any(|line| line.starts_with(&observed))
        {
            return Err(format!(
                "{phase} trace comparison did not observe the expected cache state:\n{}",
                traced.stderr
            ));
        }
        for run in [&untraced, &traced] {
            if run.stderr.lines().any(|line| line == CACHE_MISS) != (phase == "cold") {
                return Err(format!(
                    "{phase} trace comparison has an unexpected cache-miss diagnostic:\n{}",
                    run.stderr
                ));
            }
        }
        assert_trace_parity(&untraced, &traced)
            .map_err(|error| format!("{phase} trace comparison: {error}"))?;
    }
    Ok(())
}

fn assert_trace_parity(untraced: &Run, traced: &Run) -> Result<(), String> {
    if !untraced.status_ok || !traced.status_ok {
        return Err(format!(
            "both runs must produce output\nuntraced: {}\ntraced: {}",
            untraced.status_ok, traced.status_ok
        ));
    }
    // An empty receipt set is the claim here; the positive witness that the
    // feature exists at all is the traced run in the sibling test.
    if !receipts(&untraced.stderr).is_empty() {
        return Err(format!(
            "tracing off emitted a resource receipt on stderr:\n{}",
            untraced.stderr
        ));
    }
    let untraced_canonical = mask_volatile_identity(&untraced.stdout)?;
    let traced_canonical = mask_volatile_identity(&traced.stdout)?;
    if untraced_canonical != traced_canonical {
        let untraced_norm = serde_json::to_string(&untraced_canonical)
            .map_err(|error| format!("normalize untraced stdout: {error}"))?;
        let traced_norm = serde_json::to_string(&traced_canonical)
            .map_err(|error| format!("normalize traced stdout: {error}"))?;
        return Err(format!(
            "stdout must be identical with and without the trace switch once volatile artifact identity is masked\nuntraced {} bytes canonical {} bytes\ntraced {} bytes canonical {} bytes",
            untraced.stdout.len(),
            untraced_norm.len(),
            traced.stdout.len(),
            traced_norm.len()
        ));
    }
    // Beyond the resource receipt, a traced run may add the trace family's
    // pre-existing phase and cache receipt lines. Everything else on stderr must be
    // identical, so the receipt does not smuggle in an unrelated diagnostic.
    let phase_prefix = "ripr_repo_exposure_latency ";
    let traced_other: Vec<&str> = traced
        .stderr
        .lines()
        .filter(|line| {
            !line.starts_with(RECEIPT_PREFIX)
                && !line.starts_with(FAMILY_RECEIPT_PREFIX)
                && !line.starts_with(FILE_FACT_RECEIPT_PREFIX)
                && !line.starts_with(WORK_COUNTS_PREFIX)
                && !line.starts_with(PRIVATE_MEMORY_PREFIX)
                && !line.starts_with(phase_prefix)
                && !is_timing_heartbeat(line)
        })
        .collect();
    let untraced_other: Vec<&str> = untraced
        .stderr
        .lines()
        .filter(|line| !is_timing_heartbeat(line))
        .collect();
    if traced_other != untraced_other {
        return Err(format!(
            "stderr gained a line outside the trace family\nuntraced:\n{}\ntraced:\n{}",
            untraced.stderr, traced.stderr
        ));
    }
    Ok(())
}

#[test]
fn tracing_on_emits_one_attributed_receipt_on_stderr() -> Result<(), String> {
    let scratch = CacheScratch::new()?;
    let traced = run_ripr(CHECK_ARGS, Some("1"), &scratch.0.join("cache"), None)?;
    let receipts = receipts(&traced.stderr);
    if receipts.len() != 1 {
        return Err(format!(
            "expected exactly one resource receipt, got {}:\n{}",
            receipts.len(),
            traced.stderr
        ));
    }
    let receipt = parse(receipts[0])?;
    // The classified-seam / corpus-fingerprint store receipt is part of the
    // same opt-in family and is emitted exactly once per traced run.
    let family: Vec<&str> = traced
        .stderr
        .lines()
        .filter_map(|line| line.strip_prefix(FAMILY_RECEIPT_PREFIX))
        .collect();
    if family.len() != 1 {
        return Err(format!(
            "expected exactly one cache family store receipt, got {}:\n{}",
            family.len(),
            traced.stderr
        ));
    }
    let family = parse(family[0])?;
    if family["store_errors"] != 0 || family["store_failures"] != serde_json::json!([]) {
        return Err(format!("healthy run reported store failures: {family}"));
    }

    for field in [
        "schema_version",
        "observer",
        "observer_pid",
        "host_os",
        "host_arch",
        "cpu",
        "peak_resident_bytes",
    ] {
        if receipt.get(field).is_none() {
            return Err(format!("receipt omits `{field}`: {receipt}"));
        }
    }
    // Attribution: a reviewer must be able to tell whose cost these are, and
    // that it was measured inside the analyzed process rather than by the
    // harness that launched it.
    if receipt["observer"] != serde_json::json!("ripr_process_self") {
        return Err(format!("receipt must name its observer scope: {receipt}"));
    }
    let pid = receipt["observer_pid"]
        .as_u64()
        .ok_or_else(|| format!("observer_pid must be a number: {receipt}"))?;
    if pid == 0 || pid == std::process::id() as u64 {
        return Err(format!(
            "observer_pid must be the analyzed child, not 0 or the harness: {pid}"
        ));
    }
    if receipt["host_os"] != serde_json::json!(std::env::consts::OS) {
        return Err(format!(
            "receipt must name the host it observed on: {receipt}"
        ));
    }

    // Every number is observed or explicitly unavailable - never a bare 0 and
    // never a silently absent field.
    for field in ["cpu", "peak_resident_bytes"] {
        let entry = &receipt[field];
        let state = entry
            .get("state")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("{field} must carry an explicit state: {receipt}"))?;
        match state {
            "observed" => {
                if field == "peak_resident_bytes" && entry.get("value").is_none() {
                    return Err(format!("observed {field} must carry a value: {receipt}"));
                }
            }
            "unavailable" => {
                if entry
                    .get("reason")
                    .and_then(serde_json::Value::as_str)
                    .is_none()
                {
                    return Err(format!(
                        "unavailable {field} must name its reason: {receipt}"
                    ));
                }
            }
            other => return Err(format!("{field} has unknown state `{other}`: {receipt}")),
        }
    }

    // Linux and Windows are both wired hosts, so both must observe. This is
    // the branch that would otherwise have papered over a missing Windows
    // implementation behind an "unavailable" state.
    let expected_unit = match std::env::consts::OS {
        "linux" => "linux_user_hz_clock_ticks",
        "windows" => "windows_hundred_nanoseconds",
        // An unwired target must name the reason rather than print zeros.
        other => {
            for field in ["cpu", "peak_resident_bytes"] {
                if receipt[field]["state"] != serde_json::json!("unavailable")
                    || receipt[field]["reason"] != serde_json::json!("platform_not_supported")
                {
                    return Err(format!(
                        "{other} must report {field} as platform_not_supported: {receipt}"
                    ));
                }
            }
            // The rendered analysis document is unchanged by the receipt: it
            // lives only on stderr.
            assert_stdout_is_the_document(&traced)?;
            return Ok(());
        }
    };
    let cpu = &receipt["cpu"];
    if cpu["state"] != serde_json::json!("observed") {
        return Err(format!(
            "{} must observe its own CPU time: {receipt}",
            std::env::consts::OS
        ));
    }
    // An observed CPU must carry the raw source, its unit, and the rate, so
    // the millisecond fields can be recomputed rather than trusted.
    for field in [
        "source_unit",
        "source_unit_per_second",
        "user_source",
        "system_source",
        "user_ms",
        "system_ms",
    ] {
        if cpu.get(field).is_none() {
            return Err(format!("observed CPU omits `{field}`: {receipt}"));
        }
    }
    if cpu["source_unit"] != serde_json::json!(expected_unit) {
        return Err(format!(
            "{} must name `{expected_unit}` as its CPU source unit: {receipt}",
            std::env::consts::OS
        ));
    }
    // Recompute the millisecond fields from the raw source and the named
    // rate. A producer that emitted a plausible-looking number the raw value
    // does not support fails here.
    let rate = cpu["source_unit_per_second"]
        .as_u64()
        .ok_or_else(|| format!("source_unit_per_second must be a number: {receipt}"))?;
    for (source_field, ms_field) in [("user_source", "user_ms"), ("system_source", "system_ms")] {
        let source = cpu[source_field]
            .as_u64()
            .ok_or_else(|| format!("{source_field} must be a number: {receipt}"))?;
        let reported = cpu[ms_field]
            .as_u64()
            .ok_or_else(|| format!("{ms_field} must be a number: {receipt}"))?;
        let expected_ms = source.saturating_mul(1000) / rate.max(1);
        if reported != expected_ms {
            return Err(format!(
                "{ms_field} must equal {source_field} * 1000 / {rate}, got {reported}, expected {expected_ms}: {receipt}"
            ));
        }
    }
    if receipt["peak_resident_bytes"]["state"] != serde_json::json!("observed") {
        return Err(format!(
            "{} must observe its own peak resident set: {receipt}",
            std::env::consts::OS
        ));
    }
    // A peak of zero would pass the state checks above while reporting nothing.
    let peak = receipt["peak_resident_bytes"]["value"]
        .as_u64()
        .ok_or_else(|| format!("peak_resident_bytes must carry a byte count: {receipt}"))?;
    if peak == 0 {
        return Err(format!(
            "peak resident set must be a real byte count: {receipt}"
        ));
    }

    assert_stdout_is_the_document(&traced)?;
    Ok(())
}

fn assert_stdout_is_the_document(traced: &Run) -> Result<(), String> {
    if !traced.stdout.starts_with(b"{") {
        return Err(format!(
            "stdout must remain the analysis document, got: {}",
            String::from_utf8_lossy(&traced.stdout[..traced.stdout.len().min(200)])
        ));
    }
    Ok(())
}

#[test]
fn the_heartbeat_filter_ignores_only_the_exact_timing_heartbeat() {
    for stage in HEARTBEAT_STAGES {
        for class in HEARTBEAT_CLASSES {
            let line = format!("ripr progress: {stage} still active after {class}");
            assert!(is_timing_heartbeat(&line), "exact heartbeat: {line}");
        }
    }
    // Anything else must stay compared, including near-misses a regression
    // could produce.
    for line in [
        "ripr progress: building_output [repo]",
        "ripr: unrelated diagnostic",
        "warning: still active after 2s in some other family",
        "ripr progress: building_output still active after 2s extra diagnostic",
        "ripr progress: building_output still active after 2s ",
        "ripr progress: made_up_stage still active after 2s",
        "ripr progress: building_output still active after 7s",
        "ripr progress: building_output still active after ",
        "ripr progress: completed still active after 2s",
    ] {
        assert!(!is_timing_heartbeat(line), "must stay compared: {line}");
    }
}

#[test]
fn trace_parity_keeps_cache_state_and_unrelated_diagnostics_observable() -> Result<(), String> {
    let untraced = Run {
        stdout: b"{}".to_vec(),
        stderr: format!("{CACHE_MISS}\n"),
        status_ok: true,
    };
    let mut traced = Run {
        stdout: b"{}".to_vec(),
        stderr: format!(
            "{CACHE_MISS}\nripr_repo_exposure_latency phase=cache_load status=miss duration_ms=1\n"
        ),
        status_ok: true,
    };
    assert_trace_parity(&untraced, &traced)?;
    traced.stderr.push_str("ripr: unrelated diagnostic\n");
    if assert_trace_parity(&untraced, &traced).is_ok() {
        return Err("the trace comparison ignored an unrelated diagnostic".into());
    }
    traced.stderr = "ripr_repo_exposure_latency phase=cache_load status=hit duration_ms=1\n".into();
    if assert_trace_parity(&untraced, &traced).is_ok() {
        return Err("the trace comparison ignored a cold-versus-warm cache difference".into());
    }
    Ok(())
}

#[test]
fn trace_parity_accepts_only_the_reserved_file_fact_receipt_prefix() -> Result<(), String> {
    let untraced = Run {
        stdout: b"{}".to_vec(),
        stderr: format!("{CACHE_MISS}\n"),
        status_ok: true,
    };
    let mut traced = Run {
        stdout: b"{}".to_vec(),
        // Independent literal from the observed cold-run producer output.
        stderr: format!(
            "{CACHE_MISS}\nripr_file_fact_cache_receipt {{\"corrupt_ignored\":0,\"hits\":0,\"invalidated\":0,\"misses\":2,\"schema_version\":\"0.1\",\"store_errors\":0,\"store_failures\":[],\"store_failures_dropped\":0,\"stores\":2}}\n"
        ),
        status_ok: true,
    };
    assert_trace_parity(&untraced, &traced)?;
    for diagnostic in [
        "ripr_file_fact_cache_receipt_extra {}",
        "ripr_file_fact_cache_receipt{}",
        "ripr_file_fact_cache_receipt\t{}",
        "warning: ripr_file_fact_cache_receipt {}",
        "ripr: file fact cache storage failed",
    ] {
        traced.stderr = format!("{CACHE_MISS}\n{diagnostic}\n");
        if assert_trace_parity(&untraced, &traced).is_ok() {
            return Err(format!(
                "trace comparison suppressed an unreserved diagnostic: {diagnostic}"
            ));
        }
    }
    Ok(())
}

#[test]
fn trace_cache_scratch_owns_only_fresh_private_directories() -> Result<(), String> {
    let first = CacheScratch::new()?;
    let second = CacheScratch::new()?;
    if first.0 == second.0 {
        return Err("trace experiments reused a scratch directory".into());
    }
    let first_path = first.0.clone();
    std::fs::write(first.0.join("owned"), b"first").map_err(|error| error.to_string())?;
    std::fs::write(second.0.join("owned"), b"second").map_err(|error| error.to_string())?;
    drop(first);
    if first_path.exists()
        || std::fs::read(second.0.join("owned")).map_err(|error| error.to_string())? != b"second"
    {
        return Err("trace cache cleanup did not preserve the sibling experiment".into());
    }
    Ok(())
}

#[test]
fn file_fact_receipt_names_one_failed_write_in_the_repo_exposure_child()
-> Result<(), Box<dyn std::error::Error>> {
    // A single source gives the entry discovered on the healthy run an
    // independent identity, without copying the producer's key algorithm.
    let args = [
        "check",
        "--root",
        "fixtures/all_no_path_disclosure/input",
        "--format",
        "repo-exposure-json",
    ];
    let scratch = CacheScratch::new()?;
    let healthy = scratch.0.join("healthy");
    let blocked = scratch.0.join("blocked");
    let observe = |cache: &Path| -> Result<_, String> {
        let token = "fileFact3864";
        let run = run_ripr(&args, Some("1"), cache, Some(token))?;
        let prefix = format!("{FILE_FACT_RECEIPT_PREFIX}token={token} ");
        if !run.status_ok {
            return Err(format!("repo exposure failed:\n{}", run.stderr));
        }
        let document: serde_json::Value =
            serde_json::from_slice(&run.stdout).map_err(|error| error.to_string())?;
        let mut lines = run
            .stderr
            .lines()
            .filter_map(|line| line.strip_prefix(prefix.as_str()));
        let receipt = parse(
            lines
                .next()
                .ok_or_else(|| format!("missing file-fact receipt:\n{}", run.stderr))?,
        )?;
        assert!(lines.next().is_none(), "duplicate file-fact receipt");
        assert_eq!(receipt["schema_version"], "0.1");
        assert_eq!(document["run_status"], "complete");
        Ok((receipt, document))
    };
    let (cold, expected) = observe(&healthy)?;
    assert_eq!(cold["stores"], 1, "{cold}");
    assert_eq!(cold["store_errors"], 0);
    assert_eq!(cold["store_failures"], serde_json::json!([]));
    assert_eq!(cold["store_failures_dropped"], 0);
    assert!(
        expected["seams"]
            .as_array()
            .is_some_and(|seams| !seams.is_empty()),
        "empty fixture"
    );

    // Mirror only the destination name in a fresh cache. A directory there
    // permits parent creation and encoding, then refuses atomic replacement.
    let mut entries = Vec::new();
    for version in std::fs::read_dir(healthy.join("repo-file-facts"))? {
        let version = version?;
        if version.file_type()?.is_dir() {
            for entry in std::fs::read_dir(version.path())? {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && entry.path().extension().is_some_and(|ext| ext == "json")
                {
                    entries.push(entry.path());
                }
            }
        }
    }
    let [entry] = entries.as_slice() else {
        return Err(format!("expected one healthy file-fact entry, found {entries:?}").into());
    };
    std::fs::create_dir_all(blocked.join(entry.strip_prefix(&healthy)?))?;
    let (failure, actual) = observe(&blocked)?;
    assert_eq!(actual["seams"], expected["seams"]);
    assert_eq!(failure["stores"], 0);
    assert_eq!(failure["store_errors"], 1);
    assert_eq!(failure["store_failures_dropped"], 0);
    let rows = failure["store_failures"]
        .as_array()
        .ok_or("missing failure rows")?;
    let [row] = rows.as_slice() else {
        return Err(format!("expected one retained write failure: {failure}").into());
    };
    assert_eq!(row["path"], "src/lib.rs");
    assert_eq!(row["stage"], "write");
    let error = row["error"].as_str().ok_or("missing write error")?;
    assert!(
        error.starts_with("failed to finalize file fact cache:"),
        "{error}"
    );
    assert!(error.contains("destination is a directory"), "{error}");
    assert!(
        !error.contains(['/', '\\']),
        "host path in write error: {error}"
    );
    Ok(())
}
