//! The Linux shard cache uses a Python bootstrap before a Rust binary exists.
//! Keep hostile-data controls and the real Cargo freshness discriminator in
//! ordinary required workspace qualification.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn controls(classes: &[&str]) -> TestResult {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("/usr/bin/timeout")
        .args(["--kill-after=2s", "180s", "python3"])
        .arg(root.join("tools/ci/test_dependency_seed.py"))
        .args(classes)
        .arg("-v")
        .current_dir(root)
        .output()?;
    assert!(
        output.status.success(),
        "dependency seed controls failed: {:?}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn dependency_seed_source_archive_and_native_fact_controls() -> TestResult {
    controls(&[
        "SourceControls",
        "CompatibilityControls",
        "WorkflowControls",
        "GateWorkflowControls",
        "ArchiveControls",
        "NativeFactsControls",
    ])
}

#[test]
fn dependency_seed_native_cargo_freshness() -> TestResult {
    controls(&["NativeCargoFreshness"])
}
