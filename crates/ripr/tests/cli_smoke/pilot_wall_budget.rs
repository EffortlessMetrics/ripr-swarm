//! #5322: a many-function repo must not outrun a hard pilot deadline by multiples
//! of the cancel grace after the budget is spent (hostile-input cancellation lag).
use super::{DeclaredHunkScratch, probe_command, run_owned_stdin_probe, unique_external_workspace};
use std::fs;
use std::process::Stdio;
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const FUNCTION_COUNT: usize = 6_000;

#[test]
fn many_function_pilot_hard_timeout_exits_within_cancel_grace() -> TestResult {
    let sandbox = unique_external_workspace("pilot-wall-budget-5322")?;
    fs::create_dir_all(&sandbox)?;
    let _cleanup = DeclaredHunkScratch(sandbox.clone());
    let root = sandbox.join("many-fn-root");
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"many_fn\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\"]\n",
    )?;
    let mut generated = String::from("pub fn anchor(a: u32) -> u32 { a + 1 }\n");
    for i in 0..FUNCTION_COUNT {
        generated.push_str(&format!("pub fn g{i}(a: u32) -> u32 {{ a + {i} }}\n"));
    }
    fs::write(root.join("src/lib.rs"), generated)?;
    let packet = root.join("target/ripr/pilot");
    let packet_arg = packet
        .to_str()
        .ok_or("packet path must be utf-8")?
        .to_string();

    let timeout_ms = 750_u64;
    let mut command = probe_command(env!("CARGO_BIN_EXE_ripr"));
    command
        .current_dir(&root)
        .args([
            "pilot",
            "--root",
            ".",
            "--out",
            &packet_arg,
            "--quiet",
            "--timeout-ms",
            &timeout_ms.to_string(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let started = Instant::now();
    let output = run_owned_stdin_probe(command, &[], Duration::from_secs(20))?;
    let elapsed = started.elapsed();

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let summary = fs::read_to_string(packet.join("pilot-summary.json"))?;
    assert!(
        summary.contains(r#""reason": "timeout""#),
        "expected a timeout partial summary, got:\n{summary}"
    );
    // Hard limit: budget + the pilot cancel grace (5s) + startup slack.
    let ceiling = Duration::from_millis(timeout_ms + 6_500);
    assert!(
        elapsed <= ceiling,
        "pilot ran {elapsed:?} on {FUNCTION_COUNT} functions; expected <= {ceiling:?}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn cold_file_budget_preserves_complete_cache_hits() -> TestResult {
    let root = unique_external_workspace("pilot-cold-files")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(&root)?;
    super::init_producer_fixture_repo(&root)?;
    let cache = root.join("target/isolated-cache");
    let cache = cache.to_str().ok_or("cache path must be utf-8")?;
    let run = |limit| {
        super::run_command_with_env(
            env!("CARGO_BIN_EXE_ripr"),
            &root,
            &["pilot", "--root", ".", "--timeout-ms", "30000"],
            &[
                ("RIPR_PILOT_MAX_COLD_FILES", limit),
                ("RIPR_CACHE_DIR", cache),
                ("RIPR_GENERATED_AT", "unix_ms:1796083200000"),
                ("RIPR_REPO_EXPOSURE_LATENCY_TRACE", "1"),
            ],
        )
    };
    let refused = run("1")?;
    super::assert_failure(&refused);
    let reason = String::from_utf8_lossy(&refused.stderr);
    assert!(
        reason.contains("2 selected Rust files exceed the cold inventory limit of 1"),
        "{reason}"
    );
    let snapshot = root.join("target/ripr/pilot/repo-exposure.json");
    assert!(!snapshot.exists());

    // The first refusal records a corpus fingerprint. An unchanged rerun
    // takes the fingerprint-miss path and still must not build the index.
    let repeated = run("1")?;
    super::assert_failure(&repeated);
    let trace = String::from_utf8_lossy(&repeated.stderr);
    assert!(
        trace.contains("no usable classified cache entry"),
        "{trace}"
    );
    assert!(!trace.contains("phase=index_"), "{trace}");

    let built = run("2")?;
    super::assert_success(&built);
    // Positive control: a real build reports the phases refused runs omit.
    let trace = String::from_utf8_lossy(&built.stderr);
    assert!(trace.contains("phase=index_"), "{trace}");
    let at_limit = fs::read(&snapshot)?;
    let report: serde_json::Value = serde_json::from_slice(&at_limit)?;
    assert!(
        !report["seams"]
            .as_array()
            .ok_or("missing seams")?
            .is_empty()
    );
    fs::remove_file(&snapshot)?;
    super::assert_success(&run("1")?);
    assert_eq!(fs::read(&snapshot)?, at_limit);

    // A cache for the same number of files cannot serve changed source bytes.
    let source = root.join("src/lib.rs");
    let before = fs::read_to_string(&source)?;
    let after = before.replace(">=", "<=");
    assert_ne!(before, after);
    fs::write(source, after)?;
    let changed = run("1")?;
    super::assert_failure(&changed);
    assert!(String::from_utf8_lossy(&changed.stderr).contains("no usable classified cache entry"));
    Ok(())
}
