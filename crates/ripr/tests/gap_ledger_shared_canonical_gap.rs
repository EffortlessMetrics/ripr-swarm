//! The gap ledger written from a repo-exposure report stays valid input to
//! the gate when several seams share one canonical gap (#21665).
//!
//! Two identical changed predicates in one function are two seams the
//! analyzer groups under one canonical gap. The ledger used to carry one
//! record per seam, both with the shared gap id, and `ripr gate evaluate
//! --gap-ledger` refused that as `conflicting seam identities` (exit 2): a
//! ledger ripr had just written was invalid input to ripr.

mod common;

use common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const REPO_EXPOSURE: &str = "target/ripr/pilot/repo-exposure.json";
const LEDGER: &str = "target/ripr/reports/gap-decision-ledger.json";
const GATE_JSON: &str = "target/ripr/reports/gate-decision.json";

/// Two identical predicates in one owner; the only test stays far from both.
const SOURCE: &str = r#"pub fn pick(a: u64, b: u64) -> u64 {
    let mut total = 0;
    if a > 10 { total += 1; }
    if a > 10 { total += b; }
    total
}

#[cfg(test)]
mod pick_tests {
    #[test]
    fn pick_extremes() {
        assert_eq!(super::pick(500, 2), 3);
        assert_eq!(super::pick(1, 2), 0);
    }
}
"#;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn commit_all(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ],
    )
}

/// A package whose last commit changes both predicates from `>` to `>=`.
fn changed_repo() -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-ledger-shared-gap-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    )));
    let root = fixture.0.as_path();
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"dup\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(root, "src/lib.rs", SOURCE)?;
    write(root, ".gitignore", "target/\n")?;
    fixture_git_ok(root, &["init", "-q"])?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
    commit_all(root, "base")?;
    write(root, "src/lib.rs", &SOURCE.replace("a > 10", "a >= 10"))?;
    commit_all(root, "change both boundaries")?;
    Ok(fixture)
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .env("RIPR_CACHE_DIR", root.join("target/ripr-cache"))
        .args(args)
        .output()
        .map_err(|error| format!("run ripr {args:?}: {error}"))
}

fn ripr_ok(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = ripr(root, args)?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "ripr {args:?} exited {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

#[test]
fn a_ledger_written_for_seams_sharing_a_canonical_gap_is_valid_gate_input() -> Result<(), String> {
    let fixture = changed_repo()?;
    let root = fixture.0.as_path();
    ripr_ok(
        root,
        &["pilot", "--root", ".", "--base", "HEAD~1", "--quiet"],
    )?;

    // Fixture: the analyzer reports two seams under one canonical gap.
    let exposure = read_json(&root.join(REPO_EXPOSURE))?;
    let grouped: Vec<(&str, &str)> = exposure["seams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|seam| {
            let evidence = &seam["evidence_record"];
            Some((
                evidence["canonical_gap_id"].as_str()?,
                evidence["seam_id"].as_str()?,
            ))
        })
        .collect();
    let [(first_gap, first_seam), (second_gap, second_seam)] = grouped[..] else {
        return Err(format!(
            "fixture: expected two seams with a canonical gap, got {grouped:?}"
        ));
    };
    if first_gap != second_gap || first_seam == second_seam {
        return Err(format!(
            "fixture: the two seams must share one canonical gap: {grouped:?}"
        ));
    }
    let seam_total = exposure["seams"].as_array().map_or(0, Vec::len);

    ripr_ok(
        root,
        &[
            "reports",
            "gap-ledger",
            "--repo-exposure",
            REPO_EXPOSURE,
            "--root",
            ".",
            "--out",
            LEDGER,
        ],
    )?;
    let ledger = read_json(&root.join(LEDGER))?;
    let records = ledger["records"].as_array().cloned().unwrap_or_default();
    let for_gap: Vec<&Value> = records
        .iter()
        .filter(|record| record["canonical_gap_id"] == first_gap)
        .collect();
    let [record] = for_gap[..] else {
        return Err(format!(
            "the canonical gap must have exactly one ledger record: {ledger:#}"
        ));
    };
    // The record is the first seam in source order, and the folded seam is
    // still named as evidence.
    let evidence_ids: Vec<&str> = record["evidence_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if record["seam_id"] != first_seam
        || record["anchor"]["line"] != 3
        || !evidence_ids.contains(&first_seam)
        || !evidence_ids.contains(&second_seam)
    {
        return Err(format!(
            "the record must be the first seam and name both seams as evidence: {record:#}"
        ));
    }
    // Folding a seam into its group's record is not a dropped seam: the
    // complete-run coverage disclosure still describes this record set.
    if records.len() + 1 != seam_total
        || ledger["analysis_coverage"]["basis"] != "repo_exposure_complete_run"
        || ledger["analysis_coverage"]["records_total"] != records.len()
        || ledger["summary"]["records_total"] != records.len()
    {
        return Err(format!(
            "{seam_total} seams must give {} covered records: {ledger:#}",
            seam_total.saturating_sub(1)
        ));
    }

    // The gate reads the ledger ripr wrote.
    let output = ripr(
        root,
        &[
            "gate",
            "evaluate",
            "--root",
            ".",
            "--mode",
            "acknowledgeable",
            "--gap-ledger",
            LEDGER,
            "--out",
            GATE_JSON,
        ],
    )?;
    let gate = read_json(&root.join(GATE_JSON))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() == Some(2)
        || gate["status"] == "config_error"
        || stderr.contains("conflicting seam identities")
        || gate["decisions"].as_array().map(Vec::len) != Some(records.len())
    {
        return Err(format!(
            "the gate must read the ledger ripr wrote (exit {:?}): {gate:#}\nstderr: {stderr}",
            output.status.code()
        ));
    }
    Ok(())
}

/// The admission rule itself is unchanged: a ledger that names two seam
/// identities for one canonical gap is still refused.
#[test]
fn a_ledger_naming_two_seams_for_one_canonical_gap_is_still_refused() -> Result<(), String> {
    let fixture = changed_repo()?;
    let root = fixture.0.as_path();
    ripr_ok(
        root,
        &["pilot", "--root", ".", "--base", "HEAD~1", "--quiet"],
    )?;
    ripr_ok(
        root,
        &[
            "reports",
            "gap-ledger",
            "--repo-exposure",
            REPO_EXPOSURE,
            "--root",
            ".",
            "--out",
            LEDGER,
        ],
    )?;
    let mut ledger = read_json(&root.join(LEDGER))?;
    let Some(records) = ledger["records"].as_array_mut() else {
        return Err("ledger has no records".to_string());
    };
    let Some(mut second) = records.first().cloned() else {
        return Err("ledger has no first record".to_string());
    };
    second["seam_id"] = Value::from("ffffffffffffffff");
    records.push(second);
    const HAND_EDITED: &str = "target/ripr/reports/two-seams.json";
    write(root, HAND_EDITED, &ledger.to_string())?;
    let output = ripr(
        root,
        &[
            "gate",
            "evaluate",
            "--root",
            ".",
            "--gap-ledger",
            HAND_EDITED,
            "--out",
            GATE_JSON,
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() != Some(2) || !stderr.contains("conflicting seam identities") {
        return Err(format!(
            "two seam identities for one canonical gap must stay a config error (exit {:?}): {stderr}",
            output.status.code()
        ));
    }
    Ok(())
}

/// The folded ledger beside the change's guidance decides as the guidance
/// does alone: the fold must not turn the old exit 2 into a pass for a
/// finding the guidance blocks (#21215, #21652).
#[test]
fn a_folded_ledger_beside_the_guidance_decides_as_the_guidance_alone() -> Result<(), String> {
    const GUIDANCE: &str = "target/ripr/reports/pr-guidance.json";
    let fixture = changed_repo()?;
    let root = fixture.0.as_path();
    ripr_ok(
        root,
        &["pilot", "--root", ".", "--base", "HEAD~1", "--quiet"],
    )?;
    ripr_ok(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--out",
            GUIDANCE,
        ],
    )?;
    ripr_ok(
        root,
        &[
            "reports",
            "gap-ledger",
            "--repo-exposure",
            REPO_EXPOSURE,
            "--root",
            ".",
            "--out",
            LEDGER,
        ],
    )?;
    let mut verdicts = Vec::new();
    for inputs in [
        &["--pr-guidance", GUIDANCE][..],
        &["--pr-guidance", GUIDANCE, "--gap-ledger", LEDGER][..],
    ] {
        let mut args = vec![
            "gate",
            "evaluate",
            "--root",
            ".",
            "--mode",
            "acknowledgeable",
        ];
        args.extend_from_slice(inputs);
        args.extend_from_slice(&["--out", GATE_JSON]);
        // Each run must write its own decision: never read the other's.
        let _ = std::fs::remove_file(root.join(GATE_JSON));
        let output = ripr(root, &args)?;
        let gate = read_json(&root.join(GATE_JSON))?;
        verdicts.push((
            output.status.code(),
            gate["status"].as_str().map(str::to_string),
        ));
    }
    // Fixture: the guidance alone blocks this change.
    let blocked = (Some(3), Some("blocked".to_string()));
    if verdicts.first() != Some(&blocked) {
        return Err(format!(
            "fixture: the guidance alone must block: {verdicts:?}"
        ));
    }
    if verdicts.get(1) != Some(&blocked) {
        return Err(format!(
            "guidance plus the folded ledger must block as the guidance alone does: {verdicts:?}"
        ));
    }
    Ok(())
}
