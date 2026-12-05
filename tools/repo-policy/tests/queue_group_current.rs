//! Execute the queue phase guard's real Bash and production boundary controls.
//! The fixture GitHub API is local; no credentials or hosted calls are used.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

#[test]
fn queue_group_current_phase_controls() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("/usr/bin/timeout")
        .args(["--kill-after=2s", "90s", "python3"])
        .arg(root.join("tools/ci/test_queue_group_current.py"))
        .arg("-v")
        .env("REPO_POLICY_TEST_BIN", env!("CARGO_BIN_EXE_repo-policy"))
        .current_dir(root)
        .output()?;
    assert!(
        output.status.success(),
        "native queue phase controls failed: {:?}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
