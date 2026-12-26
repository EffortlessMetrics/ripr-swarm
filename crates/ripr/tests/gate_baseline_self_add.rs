//! #21193: a change must not waive its own gap by adding it to the baseline.
//! `gate check` honors a baseline entry only when the base revision's copy of
//! the baseline carries it, and says so when it cannot compare.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::{fixture_git_ok, fixture_git_output};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const BASELINE: &str = ".ripr/gate-baseline.json";
const DECISION: &str = "target/ripr/reports/gate-decision.json";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn read(root: &Path, path: &str) -> Result<String, String> {
    std::fs::read_to_string(root.join(path)).map_err(|error| format!("read {path}: {error}"))
}

fn json(root: &Path, path: &str) -> Result<Value, String> {
    serde_json::from_str(&read(root, path)?).map_err(|error| format!("parse {path}: {error}"))
}

fn commit(root: &Path, message: &str) -> Result<String, String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(root, &["commit", "-qm", message])?;
    Ok(fixture_git_output(root, &["rev-parse", "HEAD"])?
        .trim()
        .to_string())
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .env("RIPR_CACHE_DIR", root.join("target/cache"))
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

/// `gate check` in `baseline-check` mode, with its exit code and decision.
fn check(root: &Path, base: &str) -> Result<(Option<i32>, Value, String), String> {
    let output = ripr(
        root,
        &[
            "gate",
            "check",
            "--base",
            base,
            "--mode",
            "baseline-check",
            "--baseline",
            BASELINE,
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((output.status.code(), json(root, DECISION)?, stderr))
}

const MAJOR: &str = "pub fn major_tier(major: u64) -> u8 {\n    if major >= 10 {\n        2\n    } else {\n        1\n    }\n}\n";
const BUILD: &str = "pub fn build_tier(build: u64) -> u8 {\n    if build >= 40 {\n        2\n    } else {\n        1\n    }\n}\n";

/// A repository with one gap already introduced and a baseline for it.
/// Returns the revision before the baseline was committed and the baseline.
fn repo_with_debt(label: &str) -> Result<(Fixture, String, String), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-gate-self-add-{label}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let fixture = Fixture(root.clone());
    write(
        &root,
        "Cargo.toml",
        "[package]\nname=\"t\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )?;
    write(&root, ".gitignore", "target/\n")?;
    write(&root, "src/lib.rs", &format!("pub mod build;\n{MAJOR}"))?;
    write(&root, "src/build.rs", BUILD)?;
    write(
        &root,
        "tests/t.rs",
        "#[test]\nfn major_tiers() {\n    assert_eq!(t::major_tier(1), 1);\n    assert_eq!(t::major_tier(500), 2);\n}\n#[test]\nfn build_tiers() {\n    assert_eq!(t::build::build_tier(1), 1);\n    assert_eq!(t::build::build_tier(500), 2);\n}\n",
    )?;
    fixture_git_ok(&root, &["init", "-q"])?;
    for (key, value) in [
        ("user.name", "fixture"),
        ("user.email", "fixture@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        fixture_git_ok(&root, &["config", key, value])?;
    }
    let start = commit(&root, "base")?;
    write(
        &root,
        "src/lib.rs",
        &format!("pub mod build;\n{}", MAJOR.replace(">= 10", "> 10")),
    )?;
    let debt = commit(&root, "debt")?;
    ripr(
        &root,
        &["gate", "check", "--base", &start, "--mode", "visible-only"],
    )?;
    let created = ripr(&root, &["baseline", "create", "--from", DECISION])?;
    assert_eq!(
        created.status.code(),
        Some(0),
        "baseline create: {created:?}"
    );
    let baseline = read(&root, BASELINE)?;
    Ok((fixture, debt, baseline))
}

/// Introduce a second, new gap.
fn add_new_gap(root: &Path) -> Result<(), String> {
    write(root, "src/build.rs", &BUILD.replace(">= 40", "> 40"))
}

/// The baseline with one more entry, for `id`.
fn with_entry(baseline: &str, id: &str) -> Result<String, String> {
    let mut value: Value = serde_json::from_str(baseline).map_err(|error| error.to_string())?;
    value["entries"]
        .as_array_mut()
        .ok_or("baseline has no entries")?
        .push(serde_json::json!({"identity": {"canonical_gap_id": id}}));
    serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
}

fn blocking_gap(decision: &Value) -> Result<String, String> {
    decision["decisions"]
        .as_array()
        .and_then(|all| all.iter().find(|d| d["decision"] == "blocking"))
        .and_then(|d| d["canonical_gap_id"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no blocking gap in {decision}"))
}

#[test]
fn a_change_cannot_baseline_its_own_gap() -> Result<(), String> {
    let (fixture, _debt, baseline) = repo_with_debt("own")?;
    let root = &fixture.0;
    let base = commit(root, "baseline")?;
    add_new_gap(root)?;
    commit(root, "new gap")?;

    // Control: the new gap blocks and there is nothing to say about the file.
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(3), "{decision}");
    assert_eq!(decision.get("baseline_change"), None, "{decision}");
    let gap = blocking_gap(&decision)?;

    // An uncommitted edit of the baseline is no more trusted than a committed
    // one.
    write(root, BASELINE, &with_entry(&baseline, &gap)?)?;
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(3), "uncommitted: {decision}");

    commit(root, "add own gap to the baseline")?;
    let (code, decision, stderr) = check(root, &base)?;
    assert_eq!(code, Some(3), "{decision}");
    assert_eq!(decision["status"], "blocked", "{decision}");
    assert_eq!(
        decision["baseline_change"]["status"], "entries_not_honored",
        "{decision}"
    );
    assert_eq!(
        decision["baseline_change"]["entries_not_honored"],
        serde_json::json!([gap]),
        "{decision}"
    );
    assert!(
        decision["decisions"]
            .to_string()
            .contains("its baseline entry is not in the base revision's copy"),
        "{decision}"
    );
    assert!(stderr.contains("they were not honored"), "{stderr}");
    let markdown = read(root, "target/ripr/reports/gate-decision.md")?;
    assert!(markdown.contains("## Baseline change"), "{markdown}");
    Ok(())
}

#[test]
fn entries_the_base_carries_stay_honored() -> Result<(), String> {
    let (fixture, debt, baseline) = repo_with_debt("kept")?;
    let root = &fixture.0;
    let base = commit(root, "baseline")?;

    // Control: the baselined gap is touched again; review metadata is edited in
    // the same change. Both stay existing debt and nothing is disclosed.
    write(
        root,
        "src/lib.rs",
        &format!(
            "pub mod build;\n{}",
            MAJOR.replace("major >= 10 {", "major > 10 { // touched")
        ),
    )?;
    let mut edited: Value = serde_json::from_str(&baseline).map_err(|e| e.to_string())?;
    edited["entries"][0]["review"]["owner"] = Value::from("team-testing");
    write(root, BASELINE, &edited.to_string())?;
    commit(root, "touch baselined line")?;
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(0), "{decision}");
    assert!(
        decision["decisions"]
            .to_string()
            .contains("already present in the explicit baseline"),
        "{decision}"
    );
    assert_eq!(decision.get("baseline_change"), None, "{decision}");

    // The base had no baseline at all: nothing in the new file is honored.
    let (code, decision, _) = check(root, &debt)?;
    assert_eq!(code, Some(3), "{decision}");
    assert!(
        decision["baseline_change"]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("has no baseline at")),
        "{decision}"
    );
    Ok(())
}

#[test]
fn a_baseline_only_change_is_disclosed_without_blocking() -> Result<(), String> {
    let (fixture, _debt, baseline) = repo_with_debt("refresh")?;
    let root = &fixture.0;
    let base = commit(root, "baseline")?;

    write(root, BASELINE, &with_entry(&baseline, "gap:refresh")?)?;
    let grown = commit(root, "baseline update on its own")?;
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(0), "{decision}");
    assert_eq!(decision["status"], "advisory", "{decision}");
    assert_eq!(
        decision["baseline_change"]["entries_not_honored"],
        serde_json::json!(["gap:refresh"]),
        "{decision}"
    );

    // Control: removing an entry again has nothing to disclose.
    write(root, BASELINE, &baseline)?;
    commit(root, "shrink")?;
    let (code, decision, _) = check(root, &grown)?;
    assert_eq!(code, Some(0), "{decision}");
    assert_eq!(decision["status"], "pass", "{decision}");
    assert_eq!(decision.get("baseline_change"), None, "{decision}");
    Ok(())
}

#[test]
fn an_uncheckable_baseline_is_used_and_said_so() -> Result<(), String> {
    let (fixture, debt, baseline) = repo_with_debt("unchecked")?;
    let root = &fixture.0;

    // Never committed, so it is not part of any change.
    write(
        root,
        "src/lib.rs",
        &format!(
            "pub mod build;\n{}",
            MAJOR.replace("major >= 10 {", "major > 10 { // touched")
        ),
    )?;
    fixture_git_ok(root, &["add", "src/lib.rs"])?;
    fixture_git_ok(root, &["commit", "-qm", "touch"])?;
    let (code, decision, stderr) = check(root, &debt)?;
    assert_eq!(code, Some(0), "{decision}");
    assert_eq!(
        decision["baseline_change"]["status"], "not_checked",
        "{decision}"
    );
    assert!(stderr.contains("was not checked"), "{stderr}");

    // A guidance document that records no evaluated range: the same file, and
    // the same honest answer.
    let mut guidance = json(root, "target/ripr/review/comments.json")?;
    guidance
        .as_object_mut()
        .ok_or("guidance is not an object")?
        .remove("run_receipt");
    write(root, "target/no-range.json", &guidance.to_string())?;
    write(root, BASELINE, &baseline)?;
    let output = ripr(
        root,
        &[
            "gate",
            "evaluate",
            "--pr-guidance",
            "target/no-range.json",
            "--mode",
            "baseline-check",
            "--baseline",
            BASELINE,
        ],
    )?;
    let decision = json(root, DECISION)?;
    assert_eq!(output.status.code(), Some(0), "{decision}");
    assert!(
        decision["baseline_change"]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("records no evaluated base revision")),
        "{decision}"
    );
    Ok(())
}
