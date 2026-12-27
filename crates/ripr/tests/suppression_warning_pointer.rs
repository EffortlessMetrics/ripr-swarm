//! The stderr count of suppression policy warnings points somewhere useful in
//! every format (#20604). A human report already lists each warning, so it
//! must not send the reader to "`ripr check` (human format)", the command
//! they just ran.

use std::path::{Path, PathBuf};
use std::process::Command;

struct ScratchFile(PathBuf);

impl Drop for ScratchFile {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_file(&self.0) {}
    }
}

/// Stdout and stderr of `check` on a fixture with one expired policy entry.
fn check(format: &str) -> Result<(String, String), String> {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/rust_trait_impl_shadow");
    let policy = std::env::temp_dir().join(format!(
        "ripr-suppression-warning-pointer-{}-{format}.toml",
        std::process::id()
    ));
    let _guard = ScratchFile(policy.clone());
    std::fs::write(
        &policy,
        "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\npath = \"src/nothing.rs\"\nfunction = \"nope\"\nreason = \"accepted\"\nowner = \"team\"\nexpires = \"2020-01-01\"\n",
    )
    .map_err(|error| format!("write policy: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(fixture.join("input"))
        .arg("--diff")
        .arg(fixture.join("diff.patch"))
        .args(["--mode", "fast", "--format", format, "--suppression-policy"])
        .arg(&policy)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok((
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

const COUNT: &str = "ripr: 1 suppression policy warning(s).";
const RUN_HUMAN: &str = "Run `ripr check` (human format) for details";
const SEE_REPORT: &str = "See the `policy warning:` lines in this report";

#[test]
fn a_human_report_points_at_its_own_policy_warning_lines() -> Result<(), String> {
    for format in ["human", "human-full"] {
        let (stdout, stderr) = check(format)?;
        assert!(
            stdout.contains("  policy warning: expired exposure_gap suppression"),
            "{format} report lists the warning; stdout {stdout}"
        );
        assert!(
            stderr.contains(COUNT) && stderr.contains(SEE_REPORT),
            "{format} stderr points at the report; stderr {stderr}"
        );
        assert!(
            !stderr.contains(RUN_HUMAN),
            "{format} must not send the reader to the format they are in; stderr {stderr}"
        );
    }
    Ok(())
}

#[test]
fn a_machine_format_still_names_the_human_report() -> Result<(), String> {
    let (stdout, stderr) = check("json")?;
    assert!(!stdout.contains("policy warning:"), "stdout {stdout}");
    assert!(
        stderr.contains(COUNT) && stderr.contains(RUN_HUMAN),
        "stderr {stderr}"
    );
    assert!(!stderr.contains(SEE_REPORT), "stderr {stderr}");
    Ok(())
}
