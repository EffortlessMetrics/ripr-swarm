//! Input-file refusals name the flag and file, say what is wrong in plain
//! words and never leak raw OS errno or serde-only text (#15255).

use super::{run_ripr, unique_temp_workspace};
use std::path::Path;

fn fixture(label: &str) -> Result<std::path::PathBuf, String> {
    let dir = unique_temp_workspace(label);
    std::fs::create_dir_all(&dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
    Ok(dir)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|err| format!("write {}: {err}", path.display()))
}

fn stderr_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_plain(stderr: &str) {
    assert!(!stderr.contains("os error"), "errno leaked:\n{stderr}");
}

#[test]
fn outcome_non_json_snapshot_names_role_file_and_serde_position() -> Result<(), String> {
    let dir = fixture("input-err-outcome")?;
    let before = dir.join("x.txt");
    write(&before, b"hello")?;
    let before_arg = before.display().to_string();
    let output = run_ripr(&["outcome", "--before", &before_arg, "--after", &before_arg]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("before snapshot ")
            && stderr.contains("x.txt is not valid JSON: expected value at line 1 column 1"),
        "{stderr}"
    );
    assert!(
        stderr.contains("ripr check --format repo-exposure-json"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("failed to parse repo exposure JSON"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn outcome_binary_snapshot_says_not_utf8_text() -> Result<(), String> {
    let dir = fixture("input-err-binary")?;
    let before = dir.join("blob.bin");
    write(&before, &[b'a', 0xff, 0xfe, 0x00])?;
    let before_arg = before.display().to_string();
    let output = run_ripr(&["outcome", "--before", &before_arg, "--after", &before_arg]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("not UTF-8 text"), "{stderr}");
    assert!(stderr.contains("pass a UTF-8 text file"), "{stderr}");
    assert!(!stderr.contains("stream did not contain"), "{stderr}");
    Ok(())
}

#[test]
fn calibrate_non_json_inputs_name_flag_and_file() -> Result<(), String> {
    let dir = fixture("input-err-calibrate")?;
    let bad = dir.join("x.txt");
    write(&bad, b"nope")?;
    let ok = dir.join("ok.json");
    write(&ok, b"[]")?;
    let bad_arg = bad.display().to_string();
    let ok_arg = ok.display().to_string();
    let output = run_ripr(&[
        "calibrate",
        "cargo-mutants",
        "--repo-exposure-json",
        &bad_arg,
        "--mutants-json",
        &ok_arg,
    ]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("--repo-exposure-json ")
            && stderr.contains("x.txt is not valid JSON (expected ident at line 1 column 2)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("ripr check --format repo-exposure-json"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn agent_receipt_missing_verify_json_is_plain_words() -> Result<(), String> {
    let dir = fixture("input-err-receipt")?;
    let root = dir.display().to_string();
    let output = run_ripr(&[
        "agent",
        "receipt",
        "--root",
        &root,
        "--verify-json",
        "nope.json",
        "--seam-id",
        "seam-a",
        "--json",
    ]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains(
            "agent receipt --verify-json nope.json does not exist; pass the verify JSON that `ripr agent verify` wrote"
        ),
        "{stderr}"
    );
    assert_plain(&stderr);
    assert!(!stderr.contains("canonicalize"), "{stderr}");
    Ok(())
}

#[test]
fn gate_evaluate_missing_acknowledgements_names_that_flag() -> Result<(), String> {
    let dir = fixture("input-err-ack")?;
    let guidance = dir.join("comments.json");
    write(&guidance, super::SMOKE_PR_GUIDANCE_JSON.as_bytes())?;
    let out = dir.join("gate-decision.json");
    let output = run_ripr(&[
        "gate",
        "evaluate",
        "--pr-guidance",
        &guidance.display().to_string(),
        "--acknowledgements",
        &dir.join("nope.toml").display().to_string(),
        "--out",
        &out.display().to_string(),
    ]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr_of(&output));
    let decision = std::fs::read_to_string(&out).map_err(|err| format!("read decision: {err}"))?;
    assert!(
        decision.contains("failed to read --acknowledgements ")
            && decision.contains("does not exist; check that the path exists"),
        "{decision}"
    );
    assert!(!decision.contains("exception policy"), "{decision}");
    assert!(!decision.contains("os error"), "{decision}");
    Ok(())
}

#[test]
fn swarm_ingest_non_json_result_names_file() -> Result<(), String> {
    let dir = fixture("input-err-swarm")?;
    write(&dir.join("bad.json"), b"{ nope")?;
    let root = dir.display().to_string();
    let output = run_ripr(&["swarm", "ingest", "--root", &root, "--result", "bad.json"]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("swarm ingest result ")
            && stderr
                .contains("bad.json is not valid JSON (key must be a string at line 1 column 3)"),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn policy_operations_still_reports_a_missing_input_as_missing() -> Result<(), String> {
    // `policy operations` classifies a supplied-but-absent input as
    // `*_missing` from the read error; the plain-words reader must not turn
    // that into `*_unreadable`.
    let dir = fixture("input-err-policy-ops")?;
    let readiness = dir.join("readiness.json");
    write(
        &readiness,
        br#"{"schema_version":"0.1","kind":"policy_readiness","status":"ready"}"#,
    )?;
    let absent = dir.join("absent-gate.json");
    let out = dir.join("ops.json");
    let out_md = dir.join("ops.md");
    let root_arg = dir.display().to_string();
    let readiness_arg = readiness.display().to_string();
    let absent_arg = absent.display().to_string();
    let out_arg = out.display().to_string();
    let out_md_arg = out_md.display().to_string();
    let output = run_ripr(&[
        "policy",
        "operations",
        "--root",
        &root_arg,
        "--policy-readiness",
        &readiness_arg,
        "--gate-decision",
        &absent_arg,
        "--out",
        &out_arg,
        "--out-md",
        &out_md_arg,
    ]);
    let stderr = stderr_of(&output);
    // The report is written with the input marked unavailable, then the
    // command refuses with exit 2 and names the flag.
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("could not read 1 supplied input: --gate-decision: read gate decision ")
            && stderr.contains("absent-gate.json failed: "),
        "{stderr}"
    );
    // A plain `not found` or `does not exist` would read as unreadable.
    assert!(
        !stderr.contains("not found") && !stderr.contains("does not exist"),
        "{stderr}"
    );
    let json =
        std::fs::read_to_string(&out).map_err(|err| format!("read {}: {err}", out.display()))?;
    assert!(json.contains("\"gate_decision_missing\""), "{json}");
    assert!(!json.contains("\"gate_decision_unreadable\""), "{json}");
    Ok(())
}

/// #15255 follow-up: the sites the first pass left raw. Each names the input
/// and says what is wrong in plain words, without `(os error N)`.
#[test]
fn rerun_missing_gap_ledger_is_plain_words() -> Result<(), String> {
    let dir = fixture("input-err-rerun-ledger")?;
    let root = dir.display().to_string();
    let ledger = dir.join("nope.json").display().to_string();
    let output = run_ripr(&[
        "rerun",
        "--root",
        &root,
        "--gap",
        "gap:x",
        "--gap-ledger",
        &ledger,
    ]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("nope.json failed: not found; check the path passed to `--gap-ledger`"),
        "{stderr}"
    );
    assert_plain(&stderr);
    Ok(())
}

#[test]
fn agent_verify_missing_snapshot_is_plain_words() -> Result<(), String> {
    let dir = fixture("input-err-verify-snapshot")?;
    let root = dir.display().to_string();
    let output = run_ripr(&[
        "agent",
        "verify",
        "--root",
        &root,
        "--before",
        "x.txt",
        "--after",
        "after.json",
        "--json",
    ]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("failed to read agent verify --before snapshot x.txt: not found"),
        "{stderr}"
    );
    assert_plain(&stderr);
    Ok(())
}

#[test]
fn agent_verify_missing_root_is_plain_words() -> Result<(), String> {
    let dir = fixture("input-err-verify-root")?;
    let root = dir.join("absent").display().to_string();
    let output = run_ripr(&[
        "agent", "verify", "--root", &root, "--before", "a.json", "--after", "b.json", "--json",
    ]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("agent verify root ")
            && stderr
                .contains("cannot be resolved (not found); pass an existing directory as --root"),
        "{stderr}"
    );
    assert!(!stderr.contains("canonicalize"), "{stderr}");
    assert_plain(&stderr);
    Ok(())
}

#[test]
fn agent_brief_diff_under_a_file_is_plain_words() -> Result<(), String> {
    let dir = fixture("input-err-brief-diff")?;
    write(&dir.join("notes.txt"), b"not a directory")?;
    let root = dir.display().to_string();
    let diff = dir
        .join("notes.txt")
        .join("change.patch")
        .display()
        .to_string();
    let output = run_ripr(&["agent", "brief", "--root", &root, "--diff", &diff, "--json"]);
    let stderr = stderr_of(&output);
    // A path through a regular file is `ENOTDIR` on Unix and `ERROR_PATH_NOT_FOUND`
    // on Windows, which reads as `NotFound`. The reader words each failure the way
    // the host reports it (#9851), never as a raw errno (#19665).
    let reason = if cfg!(windows) {
        "not found"
    } else {
        "Not a directory"
    };
    assert!(
        stderr.contains("failed to read agent brief --diff file ")
            && stderr.contains(&format!(
                "change.patch: {reason}; pass the path of an existing unified diff file"
            )),
        "{stderr}"
    );
    assert_plain(&stderr);
    Ok(())
}

#[test]
fn feedback_export_into_a_file_is_plain_words() -> Result<(), String> {
    let dir = fixture("input-err-feedback-out")?;
    let blocker = dir.join("x.txt");
    write(&blocker, b"not a directory")?;
    let root = dir.display().to_string();
    let out = blocker.join("x").display().to_string();
    let output = run_ripr(&["feedback", "export", "--root", &root, "--out", &out]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("failed to create usefulness-feedback join directory"),
        "{stderr}"
    );
    assert_plain(&stderr);
    Ok(())
}

#[test]
fn suppression_health_missing_root_is_plain_words() -> Result<(), String> {
    let dir = fixture("input-err-suppression-root")?;
    let root = dir.join("nope").display().to_string();
    let output = run_ripr(&["policy", "suppression-health", "--root", &root]);
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains(
            "nope does not exist; pass the repository root that holds .ripr/suppressions.toml"
        ),
        "{stderr}"
    );
    assert_plain(&stderr);
    Ok(())
}
