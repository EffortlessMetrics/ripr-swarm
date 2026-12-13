//! `ripr plus --repo-exposure-summary` on a refused summary.
//!
//! A refused `repo-exposure-summary-json` (#14499) keeps the normal shape
//! with zeroed metrics, `run_status: "refused"` and a typed limitation. RIPR+
//! must not compose that as an observed zero: it refuses the input, names the
//! original cause and repair route, and writes an error receipt. A completed
//! summary over the same repository is the control and still composes.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-plus-refused-summary-{label}-{}-{stamp}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
}

/// A one-commit package with one compared function and a test that only
/// reaches it.
fn fixture_repo(label: &str) -> Result<PathBuf, String> {
    let root = unique(label);
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(&root, &["config", "user.email", "plus-refused@t.st"])?;
    fixture_git_ok(&root, &["config", "user.name", "plus-refused"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"plus_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, ".gitignore", "/target/\n")?;
    write(
        &root,
        "src/lib.rs",
        "pub fn over(amount: i32) -> bool {\n    amount > 10\n}\n",
    )?;
    write(
        &root,
        "tests/over.rs",
        "#[test]\nfn reaches() {\n    let _ = plus_fixture::over(12);\n}\n",
    )?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    Ok(root)
}

/// Writes the stdout of `ripr check --format repo-exposure-summary-json`
/// with `extra` to `summary.json` and returns it parsed.
fn write_summary(root: &Path, extra: &[&str]) -> Result<Value, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--format",
            "repo-exposure-summary-json",
        ])
        .args(extra)
        .output()
        .map_err(|error| format!("spawn ripr check {extra:?}: {error}"))?;
    std::fs::write(root.join("summary.json"), &output.stdout)
        .map_err(|error| format!("write summary.json: {error}"))?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check {extra:?} exited {:?} and its stdout is not JSON ({error})\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// Runs `ripr plus --repo-exposure-summary summary.json` and returns its
/// exit code, stderr and the receipt it wrote.
fn plus(root: &Path) -> Result<(Option<i32>, String, Value), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["plus", "--repo-exposure-summary", "summary.json"])
        .output()
        .map_err(|error| format!("spawn ripr plus: {error}"))?;
    let receipt_path = root.join("target/ripr/reports/ripr-plus.json");
    let receipt = std::fs::read_to_string(&receipt_path)
        .map_err(|error| format!("read {}: {error}", receipt_path.display()))?;
    let receipt = serde_json::from_str(&receipt)
        .map_err(|error| format!("parse {}: {error}", receipt_path.display()))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        receipt,
    ))
}

fn check_refused_and_completed(root: &Path) -> Result<(), String> {
    // Control: the completed summary composes, and its count is the
    // receipt's known count.
    let completed = write_summary(root, &[])?;
    if completed.get("run_status").is_some() {
        return Err(format!(
            "control summary is not a completed run: {completed}"
        ));
    }
    let (code, stderr, receipt) = plus(root)?;
    if code != Some(0) {
        return Err(format!(
            "completed summary must compose, exit {code:?}: {stderr}"
        ));
    }
    let known = &completed["metrics"]["unsuppressed_exposure_gaps"];
    if !known.is_u64() || receipt["known_actionable_unresolved"] != *known {
        return Err(format!(
            "completed summary count {known} must reach the receipt: {receipt}"
        ));
    }

    // The real refusal for an unresolvable base.
    let refused = write_summary(root, &["--base", "no-such-rev"])?;
    if refused["run_status"] != "refused"
        || refused["limitations"][0]["category"] != "base_unresolvable"
        || refused["metrics"]["unsuppressed_exposure_gaps"] != 0
    {
        return Err(format!("expected the zeroed base refusal: {refused}"));
    }
    let (code, stderr, receipt) = plus(root)?;
    if code != Some(2) {
        return Err(format!(
            "refused summary must be refused, exit {code:?}: {stderr}"
        ));
    }
    for term in [
        "records a refused run, not an observed zero",
        "base_unresolvable",
        "no-such-rev",
        "repair route analysis/base-resolution",
    ] {
        if !stderr.contains(term) {
            return Err(format!("stderr must name `{term}`: {stderr}"));
        }
    }
    if receipt["machine_readable_cause"] != "evaluation_error" {
        return Err(format!("refusal must write an error receipt: {receipt}"));
    }
    if receipt
        .get("known_actionable_unresolved")
        .is_some_and(|value| value == 0)
    {
        return Err(format!(
            "refusal must not report an observed zero: {receipt}"
        ));
    }
    Ok(())
}

#[test]
fn plus_refuses_a_refused_summary_and_names_its_cause() -> Result<(), String> {
    let root = fixture_repo("refused")?;
    let result = check_refused_and_completed(&root);
    let _ = std::fs::remove_dir_all(&root);
    result
}
