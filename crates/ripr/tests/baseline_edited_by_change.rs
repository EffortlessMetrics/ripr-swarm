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
    check_as(root, base, ".", BASELINE)
}

fn check_as(
    root: &Path,
    base: &str,
    named_root: &str,
    baseline: &str,
) -> Result<(Option<i32>, Value, String), String> {
    let output = ripr(
        root,
        &[
            "gate",
            "check",
            "--root",
            named_root,
            "--base",
            base,
            "--mode",
            "baseline-check",
            "--baseline",
            baseline,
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

/// Recreating the baseline after a line moved changes the line, seam and source
/// ids of an entry but not its gap id, so it is still the same old debt.
#[test]
fn a_recreated_baseline_keeps_old_debt_and_adds_nothing() -> Result<(), String> {
    let (fixture, _debt, baseline) = repo_with_debt("recreate")?;
    let root = &fixture.0;
    let base = commit(root, "baseline")?;
    write(
        root,
        "src/lib.rs",
        &format!(
            "pub mod build;\n// one\n// two\n{}",
            MAJOR.replace("major >= 10 {", "major > 10 { // touched")
        ),
    )?;
    commit(root, "move baselined line")?;
    let recreate = || -> Result<Value, String> {
        let created = ripr(root, &["baseline", "create", "--from", DECISION, "--force"])?;
        assert_eq!(created.status.code(), Some(0), "{created:?}");
        json(root, BASELINE)
    };

    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(0), "{decision}");
    let old: Value = serde_json::from_str(&baseline).map_err(|e| e.to_string())?;
    let new = recreate()?;
    let (old, new) = (
        &old["entries"][0]["identity"],
        &new["entries"][0]["identity"],
    );
    assert!(old["canonical_gap_id"].is_string(), "{old}");
    assert_eq!(old["canonical_gap_id"], new["canonical_gap_id"]);
    assert_ne!(old["fallback"], new["fallback"]);
    commit(root, "recreate the baseline")?;
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(0), "{decision}");
    assert_eq!(decision["status"], "advisory", "{decision}");
    assert_eq!(decision.get("baseline_change"), None, "{decision}");

    // Control: a new gap recreated into the same file still blocks, and it is
    // the only one named.
    add_new_gap(root)?;
    commit(root, "new gap")?;
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(3), "{decision}");
    let gap = blocking_gap(&decision)?;
    let new = recreate()?;
    assert!(new["entries"].to_string().contains(&gap), "{new}");
    commit(root, "recreate the baseline with the new gap")?;
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(3), "{decision}");
    assert_eq!(blocking_gap(&decision)?, gap, "{decision}");
    assert_eq!(decision["summary"]["blocking"], 1, "{decision}");
    assert_eq!(
        decision["baseline_change"]["entries_not_honored"],
        serde_json::json!([gap]),
        "{decision}"
    );
    Ok(())
}

/// A new gap id written into an old entry waives nothing, whichever field
/// holds it.
#[test]
fn a_gap_hidden_in_an_old_entry_still_blocks() -> Result<(), String> {
    let (fixture, _debt, baseline) = repo_with_debt("hidden")?;
    let root = &fixture.0;
    let base = commit(root, "baseline")?;
    add_new_gap(root)?;
    write(
        root,
        "src/lib.rs",
        &format!(
            "pub mod build;\n{}",
            MAJOR.replace("major >= 10 {", "major > 10 { // touched")
        ),
    )?;
    commit(root, "new gap and touched debt")?;
    let (code, decision, _) = check(root, &base)?;
    assert_eq!(code, Some(3), "{decision}");
    let gap = blocking_gap(&decision)?;

    // An entry names one gap, by its first canonical id. The id in any other
    // field waives nothing and costs the entry nothing; in place of the old
    // id, it leaves the old debt without an entry too.
    for (parent, field, renamed) in [
        ("evidence_record", "canonical_gap_id", false),
        ("identity", "source_id", false),
        ("identity", "canonical_gap_id", true),
    ] {
        let mut edited: Value = serde_json::from_str(&baseline).map_err(|e| e.to_string())?;
        edited["entries"][0][parent][field] = Value::from(gap.as_str());
        write(root, BASELINE, &edited.to_string())?;
        let (code, decision, _) = check(root, &base)?;
        assert_eq!(code, Some(3), "{parent}.{field}: {decision}");
        let blocking: Vec<&Value> = decision["decisions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|found| found["decision"] == "blocking")
            .collect();
        assert_eq!(
            blocking.len(),
            if renamed { 2 } else { 1 },
            "{parent}.{field}: {decision}"
        );
        let of_the_gap = blocking
            .iter()
            .find(|found| found["canonical_gap_id"] == gap.as_str())
            .ok_or_else(|| format!("{parent}.{field}: {decision}"))?;
        assert_eq!(
            of_the_gap
                .to_string()
                .contains("its baseline entry is not in the base revision's copy"),
            renamed,
            "{parent}.{field}: {decision}"
        );
        let expected = renamed.then(|| serde_json::json!([gap]));
        assert_eq!(
            decision.pointer("/baseline_change/entries_not_honored"),
            expected.as_ref(),
            "{parent}.{field}: {decision}"
        );
    }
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

/// A base copy the gate can read as the current file is not "unreadable".
#[test]
fn an_encoded_base_copy_is_still_compared() -> Result<(), String> {
    for label in ["bom", "utf16"] {
        let (fixture, _debt, baseline) = repo_with_debt(label)?;
        let root = &fixture.0;
        let bytes: Vec<u8> = if label == "bom" {
            format!("\u{feff}{baseline}").into_bytes()
        } else {
            std::iter::once(0xfeff)
                .chain(baseline.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        std::fs::write(root.join(BASELINE), bytes).map_err(|error| error.to_string())?;
        let base = commit(root, "encoded baseline")?;
        add_new_gap(root)?;
        commit(root, "new gap")?;
        let (code, decision, _) = check(root, &base)?;
        assert_eq!(code, Some(3), "{label}: {decision}");
        let gap = blocking_gap(&decision)?;

        write(root, BASELINE, &with_entry(&baseline, &gap)?)?;
        commit(root, "add own gap to the baseline")?;
        let (code, decision, _) = check(root, &base)?;
        assert_eq!(code, Some(3), "{label}: {decision}");
        assert_eq!(
            decision["baseline_change"]["entries_not_honored"],
            serde_json::json!([gap]),
            "{label}: {decision}"
        );
    }
    Ok(())
}

/// The base branch moved after the change branched: its tip and the merge base
/// are both "before the change".
#[test]
fn a_moved_base_branch_is_compared_at_its_tip_and_merge_base() -> Result<(), String> {
    // Only the merge base still carries the entry: it stays honored.
    let (fixture, _debt, baseline) = repo_with_debt("merge-base")?;
    let root = &fixture.0;
    let fork = commit(root, "baseline")?;
    let mut shrunk: Value = serde_json::from_str(&baseline).map_err(|e| e.to_string())?;
    shrunk["entries"] = Value::Array(Vec::new());
    write(root, BASELINE, &shrunk.to_string())?;
    let tip = commit(root, "base branch drops the entry")?;
    fixture_git_ok(root, &["checkout", "-q", &fork])?;
    write(
        root,
        "src/lib.rs",
        &format!(
            "pub mod build;\n{}",
            MAJOR.replace("major >= 10 {", "major > 10 { // touched")
        ),
    )?;
    commit(root, "touch baselined line")?;
    let (code, decision, stderr) = check(root, &tip)?;
    assert_eq!(code, Some(0), "{decision}");
    assert_eq!(
        decision["baseline_change"]["status"], "entries_removed_on_base",
        "{decision}"
    );
    assert_eq!(
        decision["baseline_change"]["entries_removed_on_base"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "{decision}"
    );
    assert_eq!(decision["warnings"], serde_json::json!([]), "{decision}");
    assert!(stderr.contains("removed or rewrote"), "{stderr}");
    let markdown = read(root, "target/ripr/reports/gate-decision.md")?;
    assert!(markdown.contains("removed or rewrote"), "{markdown}");

    // The merge base's copy is broken and the tip repaired it: the readable
    // copy is compared instead of giving up.
    let (fixture, _debt, baseline) = repo_with_debt("broken-merge-base")?;
    let root = &fixture.0;
    write(root, BASELINE, "not json")?;
    let fork = commit(root, "broken baseline")?;
    write(root, BASELINE, &baseline)?;
    let tip = commit(root, "base branch repairs it")?;
    fixture_git_ok(root, &["checkout", "-q", &fork])?;
    add_new_gap(root)?;
    write(root, BASELINE, &baseline)?;
    commit(root, "new gap")?;
    let (code, decision, _) = check(root, &tip)?;
    assert_eq!(code, Some(3), "{decision}");
    let gap = blocking_gap(&decision)?;
    write(root, BASELINE, &with_entry(&baseline, &gap)?)?;
    commit(root, "add own gap to the baseline")?;
    let (code, decision, _) = check(root, &tip)?;
    assert_eq!(code, Some(3), "{decision}");
    Ok(())
}

/// The change turns the baseline's directory into a symlink to a submodule
/// that holds a baseline with its own gap.
#[cfg(unix)]
#[test]
fn a_redirected_baseline_directory_is_compared_under_its_configured_name() -> Result<(), String> {
    let (fixture, debt, baseline) = repo_with_debt("redirect")?;
    let root = &fixture.0;
    let base = commit(root, "baseline")?;
    add_new_gap(root)?;
    commit(root, "new gap")?;
    let (_, decision, _) = check(root, &base)?;
    let gap = blocking_gap(&decision)?;

    let store = root.join("store");
    write(
        root,
        "store/gate-baseline.json",
        &with_entry(&baseline, &gap)?,
    )?;
    fixture_git_ok(&store, &["init", "-q"])?;
    for (key, value) in [
        ("user.name", "fixture"),
        ("user.email", "fixture@example.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        fixture_git_ok(&store, &["config", key, value])?;
    }
    commit(&store, "store")?;
    std::fs::remove_dir_all(root.join(".ripr")).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink("store", root.join(".ripr")).map_err(|error| error.to_string())?;
    commit(root, "redirect the baseline directory")?;

    // Naming the repository through a link must not lose the configured name.
    let link = Fixture(root.with_extension("link"));
    std::os::unix::fs::symlink(root, &link.0).map_err(|error| error.to_string())?;
    let linked = link.0.display().to_string();
    let through_link = format!("{linked}/{BASELINE}");
    for (base, named_root, named_baseline) in [
        (&base, ".", BASELINE),
        (&base, linked.as_str(), BASELINE),
        (&base, ".", through_link.as_str()),
        // With no baseline at the base, the submodule is the change's own.
        (&debt, ".", BASELINE),
    ] {
        let (code, decision, _) = check_as(root, base, named_root, named_baseline)?;
        assert_eq!(code, Some(3), "{named_root} {named_baseline}: {decision}");
        assert_eq!(
            decision["baseline_change"]["status"], "entries_not_honored",
            "{named_root} {named_baseline}: {decision}"
        );
    }
    Ok(())
}

/// The base already reaches its baseline through a link; the change points the
/// link somewhere the base tree knows nothing about.
#[cfg(unix)]
#[test]
fn a_retargeted_base_link_is_compared_with_the_base_baseline() -> Result<(), String> {
    for link in [".ripr", BASELINE] {
        let (fixture, _debt, baseline) = repo_with_debt("retarget")?;
        let root = &fixture.0;
        std::fs::remove_dir_all(root.join(".ripr")).map_err(|error| error.to_string())?;
        write(root, "cfg/gate-baseline.json", &baseline)?;
        let target = if link == ".ripr" {
            "cfg"
        } else {
            std::fs::create_dir(root.join(".ripr")).map_err(|error| error.to_string())?;
            "../cfg/gate-baseline.json"
        };
        std::os::unix::fs::symlink(target, root.join(link)).map_err(|error| error.to_string())?;
        let base = commit(root, "linked baseline")?;
        add_new_gap(root)?;
        commit(root, "new gap")?;
        let (code, decision, _) = check(root, &base)?;
        assert_eq!(code, Some(3), "{link}: {decision}");
        assert_eq!(decision.get("baseline_change"), None, "{link}: {decision}");
        let gap = blocking_gap(&decision)?;

        // An ignored directory: nothing about it is committed.
        write(
            root,
            "target/own/gate-baseline.json",
            &with_entry(&baseline, &gap)?,
        )?;
        std::fs::remove_file(root.join(link)).map_err(|error| error.to_string())?;
        let target = if link == ".ripr" {
            "target/own"
        } else {
            "../target/own/gate-baseline.json"
        };
        std::os::unix::fs::symlink(target, root.join(link)).map_err(|error| error.to_string())?;
        commit(root, "retarget the baseline link")?;
        let (code, decision, _) = check(root, &base)?;
        assert_eq!(code, Some(3), "{link}: {decision}");
        assert_eq!(
            decision["baseline_change"]["entries_not_honored"],
            serde_json::json!([gap]),
            "{link}: {decision}"
        );
    }
    Ok(())
}

/// A base link that leaves the repository has no content to compare, and the
/// decision says so.
#[cfg(unix)]
#[test]
fn a_base_link_out_of_the_repository_is_reported_as_not_checked() -> Result<(), String> {
    let (fixture, _debt, baseline) = repo_with_debt("outward")?;
    let root = &fixture.0;
    let outside = Fixture(root.with_extension("outside"));
    write(&outside.0, "gate-baseline.json", &baseline)?;
    std::fs::remove_file(root.join(BASELINE)).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(outside.0.join("gate-baseline.json"), root.join(BASELINE))
        .map_err(|error| error.to_string())?;
    let base = commit(root, "outward baseline")?;
    // The gate itself refuses such a link, so the change brings the file back.
    std::fs::remove_file(root.join(BASELINE)).map_err(|error| error.to_string())?;
    write(root, BASELINE, &baseline)?;
    write(
        root,
        "src/lib.rs",
        &format!(
            "pub mod build;\n{}",
            MAJOR.replace("major >= 10 {", "major > 10 { // touched")
        ),
    )?;
    commit(root, "touch baselined line")?;
    let (_, decision, _) = check(root, &base)?;
    assert!(
        decision["baseline_change"]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("not a file inside the repository")),
        "{decision}"
    );
    Ok(())
}
