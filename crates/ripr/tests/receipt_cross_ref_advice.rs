//! `ripr receipt check --ledger` failure advice must name a step that resolves
//! the failure it reports (#16511). The old advice ("regenerate the receipt
//! ... or pass the matching `--gap`") reproduced the identical failure, so a
//! user or agent following it looped.
//!
//! Each case runs the real binary, follows the printed advice, and checks the
//! state the advice promises.

use std::path::Path;
use std::process::Command;
use std::process::Output;

fn ripr_in(dir: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|error| format!("run ripr {args:?}: {error}"))
}

fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|error| format!("run git {args:?}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A committed scratch repository (`receipt write` binds the receipt to HEAD).
fn scratch_repo(name: &str) -> Result<std::path::PathBuf, String> {
    let dir =
        std::env::temp_dir().join(format!("ripr-receipt-advice-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
    git(&dir, &["init", "-q"])?;
    git(
        &dir,
        &[
            "-c",
            "user.name=ripr",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    )?;
    Ok(dir)
}

fn write_receipt(dir: &Path, gap: &str, out: &str) -> Result<(), String> {
    let output = ripr_in(
        dir,
        &[
            "receipt",
            "write",
            "--gap",
            gap,
            "--verify-command",
            "cargo test",
            "--status",
            "passed",
            "--out",
            out,
        ],
    )?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "receipt write --gap {gap} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// One ledger record with the given ids and anchor fingerprint.
fn write_ledger(
    dir: &Path,
    gap_id: &str,
    canonical: &str,
    fingerprint: &str,
) -> Result<(), String> {
    let ledger = serde_json::json!([{
        "gap_id": gap_id,
        "canonical_gap_id": canonical,
        "kind": "MissingValueAssertion",
        "language": "rust",
        "language_status": "stable",
        "scope": "repo_scoped",
        "evidence_class": "return_value",
        "gap_state": "actionable",
        "policy_state": "new",
        "repairability": "repairable",
        "authority_boundary": "gate_decision_artifact_only",
        "anchor": {"dedupe_fingerprint": fingerprint}
    }]);
    std::fs::write(dir.join("ledger.json"), ledger.to_string())
        .map_err(|error| format!("write ledger: {error}"))
}

/// `(exit code, stdout, stderr)` of `receipt check --path <receipt> --ledger ledger.json`.
fn check(dir: &Path, receipt: &str) -> Result<(Option<i32>, String, String), String> {
    let output = ripr_in(
        dir,
        &[
            "receipt",
            "check",
            "--path",
            receipt,
            "--ledger",
            "ledger.json",
        ],
    )?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

fn assert_no_looping_advice(stderr: &str) {
    assert!(
        !stderr.contains("regenerate the receipt"),
        "advice must not prescribe regenerating the same receipt: {stderr}"
    );
    assert!(
        !stderr.contains("pass the matching `--gap`"),
        "advice must not prescribe --gap, which cannot change the verdict: {stderr}"
    );
}

#[test]
fn mismatch_advice_names_the_ledger_id_and_the_rewrite_passes() -> Result<(), String> {
    let dir = scratch_repo("mismatch")?;
    // As `ripr reports gap-ledger` writes it: fingerprint == canonical id.
    // The receipt was written under the record's older gap_id.
    write_ledger(&dir, "gap:old", "gap:new", "gap:new")?;
    write_receipt(&dir, "gap:old", "stale.json")?;

    let (code, stdout, stderr) = check(&dir, "stale.json")?;
    assert_ne!(
        code,
        Some(0),
        "mismatch must exit non-zero; stdout: {stdout}"
    );
    assert!(stdout.contains("receipt_gap_mismatch"), "stdout: {stdout}");
    assert_no_looping_advice(&stderr);
    assert!(
        stderr.contains("`gap:old`") && stderr.contains("`gap:new`"),
        "advice names both ids: {stderr}"
    );
    assert!(
        stderr.contains("`stale.json`"),
        "advice names the stale receipt: {stderr}"
    );
    assert!(
        stderr.contains("`ripr receipt write --gap gap:new "),
        "advice names the rewrite under the ledger id: {stderr}"
    );

    // Old advice, followed: rewriting under the receipt's own id fails the same way.
    write_receipt(&dir, "gap:old", "again.json")?;
    let (code, stdout, _) = check(&dir, "again.json")?;
    assert_ne!(code, Some(0), "same-id rewrite still mismatches: {stdout}");

    // New advice, followed: a receipt under the ledger id passes.
    write_receipt(&dir, "gap:new", "fresh.json")?;
    let (code, stdout, stderr) = check(&dir, "fresh.json")?;
    assert_eq!(
        code,
        Some(0),
        "rewrite under ledger id passes; stderr: {stderr}"
    );
    assert!(stdout.contains("receipt_ok"), "stdout: {stdout}");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn mismatch_advice_does_not_offer_a_rewrite_that_cannot_pass() -> Result<(), String> {
    let dir = scratch_repo("mismatch-foreign")?;
    // A fingerprint that is none of the record's ids: no receipt id passes.
    write_ledger(&dir, "gap:a", "gap:a", "gap:elsewhere")?;
    write_receipt(&dir, "gap:a", "stale.json")?;

    let (code, stdout, stderr) = check(&dir, "stale.json")?;
    assert_ne!(code, Some(0), "stdout: {stdout}");
    assert_no_looping_advice(&stderr);
    assert!(
        !stderr.contains("ripr receipt write"),
        "no rewrite is offered when it cannot pass: {stderr}"
    );
    assert!(
        stderr.contains("`gap:elsewhere`"),
        "names the fingerprint: {stderr}"
    );
    assert!(
        stderr.contains("delete the stale receipt `stale.json`"),
        "{stderr}"
    );

    // The rewrite the advice withholds really would fail.
    write_receipt(&dir, "gap:elsewhere", "would_fail.json")?;
    let (code, stdout, _) = check(&dir, "would_fail.json")?;
    assert_ne!(
        code,
        Some(0),
        "a receipt under the fingerprint does not pass: {stdout}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn orphan_advice_names_the_id_and_the_delete_exit() -> Result<(), String> {
    let dir = scratch_repo("orphan")?;
    write_ledger(&dir, "gap:other", "gap:other", "gap:other")?;
    write_receipt(&dir, "gap:gone", "stale.json")?;

    let (code, stdout, stderr) = check(&dir, "stale.json")?;
    assert_ne!(code, Some(0), "orphan must exit non-zero; stdout: {stdout}");
    assert!(stdout.contains("orphan_receipt"), "stdout: {stdout}");
    assert_no_looping_advice(&stderr);
    assert!(
        stderr.contains("`gap:gone`"),
        "advice names the orphan id: {stderr}"
    );
    assert!(
        stderr.contains("delete the stale receipt `stale.json`"),
        "{stderr}"
    );
    assert!(
        stderr.contains("receipt_missing"),
        "names the exit state: {stderr}"
    );

    // Following the delete advice leaves no receipt: the missing-receipt route.
    std::fs::remove_file(dir.join("stale.json")).map_err(|error| format!("delete: {error}"))?;
    let (code, _, stderr) = check(&dir, "stale.json")?;
    assert_ne!(code, Some(0));
    assert!(
        stderr.contains("not found"),
        "missing receipt is reported: {stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
