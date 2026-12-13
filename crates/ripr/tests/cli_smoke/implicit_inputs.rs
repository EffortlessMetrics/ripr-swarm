//! #19236, #19238: inputs found through the environment or repository root
//! must not stall a command or allow it to publish partial output.

use super::{assert_success, init_git_fixture_repo, spawn_command, write_moving_pair_and_verify};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Output;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn run(root: &Path, args: &[&str], env: &[(&str, &str)]) -> std::io::Result<Output> {
    // The harness takes ownership of a child with piped stdin. A FIFO
    // regression then times out and reaps the CLI, even with no writer.
    spawn_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(root),
        args,
        env,
        None,
        Some(&[]),
    )
}

#[cfg(unix)]
fn plant_fifo(root: &Path, file: &str) -> TestResult {
    use std::os::unix::fs::FileTypeExt;
    assert_success(&super::run_command("mkfifo", Some(root), &[file])?);
    assert!(fs::symlink_metadata(root.join(file))?.file_type().is_fifo());
    Ok(())
}

fn assert_refusal(output: &Output, path: &str, cause: &str) {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(path) && stderr.contains(cause), "{stderr}");
}

fn receipt(root: &Path) -> std::io::Result<Output> {
    run(
        root,
        &[
            "agent",
            "receipt",
            "--root",
            ".",
            "--verify-json",
            "agent-verify.json",
            "--seam-id",
            "seam-a",
            "--json",
            "--out",
            "receipt.json",
        ],
        &[],
    )
}

#[test]
fn agent_receipt_fingerprints_only_readable_regular_config() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path();
    init_git_fixture_repo(root)?;
    // A hand-written verify document would be refused before the config read.
    write_moving_pair_and_verify(
        root,
        r#"{"seam_id":"seam-a","kind":"predicate_boundary","file":"src/pricing.rs","line":42,"grip_class":"weakly_gripped"}"#,
        r#"{"seam_id":"seam-a","kind":"predicate_boundary","file":"src/pricing.rs","line":42,"grip_class":"strongly_gripped"}"#,
    )?;
    let config = root.join("ripr.toml");
    let out = root.join("receipt.json");
    assert_success(&receipt(root)?);
    let absent: Value = serde_json::from_slice(&fs::read(&out)?)?;
    assert_eq!(
        absent.pointer("/provenance/config_fingerprint"),
        Some(&Value::Null)
    );
    fs::write(&config, "[analysis]\nmode = \"fast\"\n")?;
    assert_success(&receipt(root)?);
    let bytes = fs::read(&out)?;
    let regular: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(regular["provenance"]["seam_id"], "seam-a");
    assert_eq!(regular["provenance"]["movement"], "improved");
    assert_eq!(
        regular["provenance"]["config_fingerprint"],
        "fnv1a64:f9817c47fb69078f"
    );

    let refuse = |cause: &str| -> TestResult {
        assert_refusal(&receipt(root)?, "ripr.toml", cause);
        assert_eq!(fs::read(&out)?, bytes, "the last receipt must stay intact");
        Ok(())
    };
    fs::write(&config, [0xff])?;
    refuse("not UTF-8 text")?;
    fs::File::create(&config)?.set_len(2 * 1024 * 1024 + 1)?;
    refuse("2097152 byte metadata limit")?;
    #[cfg(unix)]
    {
        fs::remove_file(&config)?;
        plant_fifo(root, "ripr.toml")?;
        refuse("is not a regular file")?;
    }
    Ok(())
}

fn packet(root: &Path, event: &str) -> std::io::Result<Output> {
    run(
        root,
        &[
            "reports",
            "ci-packet",
            "--root",
            ".",
            "--step",
            "Capture RIPR gate labels",
        ],
        &[
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("GITHUB_EVENT_PATH", event),
            ("RIPR_PILOT_TIMEOUT_MS", ""),
        ],
    )
}

#[test]
fn ci_packet_refuses_unsafe_events_before_starting_a_step() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path();
    let event = root.join("event.json");
    let refuse = |cause: &str| -> TestResult {
        let output = packet(root, "event.json")?;
        assert_refusal(&output, "cannot read GITHUB_EVENT_PATH event.json", cause);
        assert!(!root.join("target").try_exists()?);
        Ok(())
    };
    fs::File::create(&event)?.set_len(256 * 1024 * 1024 + 1)?;
    refuse("268435456 byte input limit")?;
    #[cfg(unix)]
    {
        fs::remove_file(&event)?;
        plant_fifo(root, "event.json")?;
        refuse("is not a regular file")?;
    }
    Ok(())
}

#[test]
fn ci_packet_keeps_regular_event_labels_and_advisory_diagnostics() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path();
    let labels = root.join("target/ci/labels.json");
    let advisory = |message: &str| -> TestResult {
        let output = packet(root, "event.json")?;
        assert_success(&output);
        let log = String::from_utf8(output.stdout)?;
        assert!(
            log.contains("failed and is advisory") && log.contains(message),
            "{log}"
        );
        assert!(!labels.try_exists()?);
        Ok(())
    };
    advisory("cannot read GITHUB_EVENT_PATH event.json")?;
    fs::write(root.join("event.json"), b"{")?;
    advisory("GITHUB_EVENT_PATH event.json is not JSON")?;
    // Invalid UTF-8 must also reach the existing JSON diagnostic.
    fs::write(root.join("event.json"), b"\"\xff\"")?;
    advisory("GITHUB_EVENT_PATH event.json is not JSON")?;
    fs::write(
        root.join("event.json"),
        r#"{"pull_request":{"labels":[{"name":"test-label"}]}}"#,
    )?;
    assert_success(&packet(root, "event.json")?);
    let captured: Value = serde_json::from_slice(&fs::read(&labels)?)?;
    assert_eq!(captured, serde_json::json!({"labels": ["test-label"]}));
    assert_success(&packet(root, "")?);
    let empty: Value = serde_json::from_slice(&fs::read(labels)?)?;
    assert_eq!(empty, serde_json::json!({"labels": []}));
    Ok(())
}
