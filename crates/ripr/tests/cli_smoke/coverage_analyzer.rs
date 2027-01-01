//! Verify the analyzer selected for spawned xtask tests in the Coverage job.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[test]
fn selected_analyzer_matches_cargo_and_profiles_a_python_check()
-> Result<(), Box<dyn std::error::Error>> {
    let Some(selected) = std::env::var_os("RIPR_TEST_BINARY") else {
        return Ok(());
    };
    if std::env::var_os("CARGO_LLVM_COV").is_none() {
        return Ok(());
    }

    // Cargo runs the four consumers from the xtask package directory.
    let selected = fs::canonicalize(super::workspace_root().join("xtask").join(selected))?;
    let built = fs::canonicalize(env!("CARGO_BIN_EXE_ripr"))?;
    if selected != built {
        let digest = |path: &Path| -> std::io::Result<_> {
            let mut hash = Sha256::new();
            std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
            Ok(hash.finalize())
        };
        assert_eq!(
            digest(&selected)?,
            digest(&built)?,
            "selected analyzer differs from Cargo's binary"
        );
    }

    let fixture = super::workspace_root().join("fixtures/python_len_local_boundary_repair_gap");
    let scratch = tempfile::tempdir()?;
    let profile = scratch.path().join("check.profraw");
    let output = super::probe_command(selected.to_str().ok_or("non-UTF-8 analyzer path")?)
        .args(["check", "--root"])
        .arg(fixture.join("input"))
        .arg("--diff")
        .arg(fixture.join("diff.patch"))
        .args(["--mode", "fast", "--json"])
        .env("RIPR_CACHE_DIR", scratch.path().join("cache"))
        .env("LLVM_PROFILE_FILE", &profile)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        report
            .pointer("/analysis_outcome/analysis_complete")
            .and_then(|value| value.as_bool()),
        Some(true)
    );
    assert_eq!(
        report
            .pointer("/findings/0/canonical_gap/id")
            .and_then(|id| id.as_str()),
        Some("gap:python:src/clip.py:truncate_visible:predicate_boundary:predicate:visible>limit")
    );
    assert!(
        profile.is_file() && fs::metadata(&profile)?.len() > 0,
        "the selected analyzer completed the check without emitting a coverage profile"
    );
    Ok(())
}
