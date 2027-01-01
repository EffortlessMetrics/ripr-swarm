//! End-to-end `ripr gate check` behavior across the repository shapes a CI
//! run meets: a new gap, a gap closed in the same change, an empty diff, a
//! branch behind or rebased onto a moved base, a shallow clone, waiver
//! labels and unreadable baselines.
//!
//! Each case pins the exit code and the status in the decision report, and
//! where the run stops, the cause and next step on stderr. A gate that reads
//! `pass` (exit 0) for a case that must stop, or stops a case that must pass,
//! fails here.

mod common;

use common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const GATE_JSON: &str = "target/ripr/reports/gate-decision.json";

/// One predicate whose only test stays far from the boundary.
const SOURCE: &str = "pub fn discount(amount: u32, threshold: u32) -> u32 {\n    if amount >= threshold {\n        10\n    } else {\n        0\n    }\n}\n";
const FAR_TEST: &str = "#[test]\nfn far_from_the_boundary() {\n    assert_eq!(pricing::discount(500, 100), 10);\n    assert_eq!(pricing::discount(5, 100), 0);\n}\n";
/// A second predicate (line 10 once appended to `SOURCE`) and its far test,
/// for the case where main changes a boundary of its own.
const SURCHARGE: &str = "\npub fn surcharge(amount: u32, limit: u32) -> u32 {\n    if amount >= limit {\n        5\n    } else {\n        0\n    }\n}\n";
const SURCHARGE_FAR_TEST: &str = "\n#[test]\nfn surcharge_far_from_the_boundary() {\n    assert_eq!(pricing::surcharge(500, 100), 5);\n    assert_eq!(pricing::surcharge(5, 100), 0);\n}\n";
const BOUNDARY_TEST: &str = "\n#[test]\nfn at_the_boundary() {\n    assert_eq!(pricing::discount(100, 100), 0);\n    assert_eq!(pricing::discount(101, 100), 10);\n}\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_root(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-gate-shapes-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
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

/// A package on `main` with the weakly tested predicate, and a `pr` branch
/// checked out at the same commit.
fn base_repo(label: &str) -> Result<Fixture, String> {
    let fixture = Fixture(unique_root(label));
    let root = fixture.0.as_path();
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(root, "src/lib.rs", SOURCE)?;
    write(root, "tests/pricing.rs", FAR_TEST)?;
    write(root, ".gitignore", "target/\n")?;
    fixture_git_ok(root, &["init", "-q"])?;
    fixture_git_ok(root, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
    commit_all(root, "base")?;
    fixture_git_ok(root, &["checkout", "-q", "-b", "pr"])?;
    Ok(fixture)
}

/// Commits the boundary change (`>=` to `>`) that the far test does not see.
fn commit_gap(root: &Path) -> Result<(), String> {
    let path = root.join("src/lib.rs");
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    let changed = source.replace("amount >= threshold", "amount > threshold");
    if changed == source {
        return Err("fixture: src/lib.rs has no `amount >= threshold`".to_string());
    }
    write(root, "src/lib.rs", &changed)?;
    commit_all(root, "change the boundary")
}

fn ripr(root: &Path, command: &[&str], args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(command)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {command:?} {args:?}: {error}"))
}

fn gate_check(root: &Path, args: &[&str]) -> Result<Output, String> {
    let _ = std::fs::remove_file(root.join(GATE_JSON));
    ripr(root, &["gate", "check"], args)
}

fn diagnose(label: &str, output: &Output) -> String {
    format!(
        "{label} exited {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn decision(root: &Path) -> Result<Value, String> {
    let path = root.join(GATE_JSON);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

/// Runs `gate check` and asserts its exit code and the report's status.
fn gate_outcome(
    root: &Path,
    label: &str,
    args: &[&str],
    exit: i32,
    status: &str,
) -> Result<Value, String> {
    let output = gate_check(root, args)?;
    if output.status.code() != Some(exit) {
        return Err(diagnose(label, &output));
    }
    let report =
        decision(root).map_err(|error| format!("{error}\n{}", diagnose(label, &output)))?;
    if report["status"] != status {
        return Err(format!("{label}: expected status {status}: {report:#}"));
    }
    Ok(report)
}

/// The places of the blocking decisions in a report.
fn blocking_places(report: &Value) -> Vec<(String, u64)> {
    report["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|decision| decision["decision"] == "blocking")
        .map(|decision| {
            (
                decision["placement"]["path"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                decision["placement"]["line"].as_u64().unwrap_or(0),
            )
        })
        .collect()
}

fn stderr_has(output: &Output, needles: &[&str]) -> bool {
    let stderr = String::from_utf8_lossy(&output.stderr);
    needles.iter().all(|needle| stderr.contains(needle))
}

#[test]
fn a_new_gap_blocks_with_its_place_and_next_step() -> Result<(), String> {
    let fixture = base_repo("new-gap")?;
    let root = fixture.0.as_path();
    commit_gap(root)?;
    let output = gate_check(root, &["--base", "main"])?;
    if output.status.code() != Some(3)
        || !stderr_has(
            &output,
            &[
                "gate decision is blocked",
                "[src/lib.rs:2]",
                "`ripr-waive`",
                "add a test",
            ],
        )
    {
        return Err(diagnose("new gap", &output));
    }
    let report = decision(root)?;
    if report["status"] != "blocked" || blocking_places(&report) != [("src/lib.rs".to_string(), 2)]
    {
        return Err(format!(
            "new gap: one blocking decision at src/lib.rs:2: {report:#}"
        ));
    }
    Ok(())
}

#[test]
fn a_gap_closed_in_the_same_change_and_an_empty_diff_pass() -> Result<(), String> {
    let fixture = base_repo("closed-gap")?;
    let root = fixture.0.as_path();
    commit_gap(root)?;
    gate_outcome(
        root,
        "control: the gap alone",
        &["--base", "main"],
        3,
        "blocked",
    )?;
    // The exact `pass` status matters: a change that only touches a reaching
    // test also exits 0, but reads `advisory`, not `pass`.
    gate_outcome(root, "empty diff", &["--base", "HEAD"], 0, "pass")?;
    write(
        root,
        "tests/pricing.rs",
        &format!("{FAR_TEST}{BOUNDARY_TEST}"),
    )?;
    commit_all(root, "pin the boundary")?;
    gate_outcome(
        root,
        "gap with its boundary test",
        &["--base", "main"],
        0,
        "pass",
    )?;
    Ok(())
}

/// #21186: Git reads a name that is both a tag and a branch as the tag. When the
/// tag already holds the change the diff is empty, so the run must say which
/// commit it used instead of reading `pass`.
#[test]
fn a_base_name_that_is_a_tag_and_a_branch_is_named_and_does_not_pass() -> Result<(), String> {
    let fixture = base_repo("ambiguous-base")?;
    let root = fixture.0.as_path();
    commit_gap(root)?;
    fixture_git_ok(root, &["branch", "release", "main"])?;
    gate_outcome(root, "branch only", &["--base", "release"], 3, "blocked")?;
    // One commit under both names is not ambiguous.
    fixture_git_ok(root, &["tag", "release", "main"])?;
    let same = gate_outcome(root, "same commit", &["--base", "release"], 3, "blocked")?;
    let named = |report: &Value| report["warnings"].to_string().contains("both a tag and a");
    assert!(!named(&same), "{same:#}");

    fixture_git_ok(root, &["tag", "-f", "release", "HEAD"])?;
    let report = gate_outcome(root, "tag at HEAD", &["--base", "release"], 0, "advisory")?;
    let warnings = report["warnings"].to_string();
    assert!(
        named(&report)
            && warnings.contains("refs/heads/release")
            && warnings.contains("refs/tags/release"),
        "{report:#}"
    );
    let output = gate_check(root, &["--base", "release"])?;
    assert!(
        stderr_has(&output, &["both a tag and a branch", "refs/heads/release"]),
        "{}",
        diagnose("tag at HEAD", &output)
    );
    let full = gate_outcome(
        root,
        "the branch by its full name",
        &["--base", "refs/heads/release"],
        3,
        "blocked",
    )?;
    assert!(!named(&full), "{full:#}");
    Ok(())
}

#[test]
fn a_base_that_moved_does_not_hide_or_add_gaps() -> Result<(), String> {
    let fixture = base_repo("moved-base")?;
    let root = fixture.0.as_path();
    // The fork point holds a second predicate with its own far test.
    let two = format!("{SOURCE}{SURCHARGE}");
    write(root, "src/lib.rs", &two)?;
    write(
        root,
        "tests/pricing.rs",
        &format!("{FAR_TEST}{SURCHARGE_FAR_TEST}"),
    )?;
    commit_all(root, "fork point")?;
    fixture_git_ok(root, &["branch", "-f", "main", "pr"])?;
    commit_gap(root)?;
    // main changes the other boundary, a gap of its own; the branch stays
    // behind. Only the branch's gap is the branch's to answer for. A diff
    // against main's tip instead of the fork point would show main's edit
    // reversed, as a second changed boundary on the branch.
    fixture_git_ok(root, &["checkout", "-q", "main"])?;
    write(
        root,
        "src/lib.rs",
        &two.replace("amount >= limit", "amount > limit"),
    )?;
    commit_all(root, "a gap on main")?;
    let main_alone = gate_outcome(
        root,
        "control: main's own gap",
        &["--base", "HEAD~1"],
        3,
        "blocked",
    )?;
    if blocking_places(&main_alone) != [("src/lib.rs".to_string(), 10)] {
        return Err(format!(
            "fixture: main's change is a blocking gap at src/lib.rs:10: {main_alone:#}"
        ));
    }
    fixture_git_ok(root, &["checkout", "-q", "pr"])?;
    let behind = gate_outcome(
        root,
        "branch behind main",
        &["--base", "main"],
        3,
        "blocked",
    )?;
    if blocking_places(&behind) != [("src/lib.rs".to_string(), 2)] {
        return Err(format!(
            "behind main: only the branch's gap blocks: {behind:#}"
        ));
    }
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "rebase",
            "-q",
            "main",
        ],
    )?;
    let rebased = gate_outcome(
        root,
        "branch rebased onto main",
        &["--base", "main"],
        3,
        "blocked",
    )?;
    if blocking_places(&rebased) != [("src/lib.rs".to_string(), 2)] {
        return Err(format!(
            "rebased: only the branch's gap blocks: {rebased:#}"
        ));
    }
    Ok(())
}

#[test]
fn a_shallow_clone_or_unknown_base_stops_with_the_fetch_to_run() -> Result<(), String> {
    let fixture = base_repo("shallow")?;
    let root = fixture.0.as_path();
    commit_gap(root)?;
    let clone = Fixture(unique_root("shallow-clone"));
    // `--no-local` makes Git honor `--depth` for a plain path, so the origin
    // needs no `file://` URL, whose spelling differs on Windows.
    let origin = root.to_str().ok_or("origin path is not UTF-8")?;
    let parent = clone.0.parent().ok_or("clone path has no parent")?;
    let target = clone.0.to_str().ok_or("clone path is not UTF-8")?;
    fixture_git_ok(
        parent,
        &[
            "clone",
            "-q",
            "--no-local",
            "--depth",
            "1",
            "--branch",
            "pr",
            origin,
            target,
        ],
    )?;
    if !clone.0.join(".git/shallow").is_file() {
        return Err("fixture: the clone is not shallow".to_string());
    }
    for (base, needles) in [
        (
            "HEAD~1",
            ["This is a shallow clone", "git fetch --unshallow"],
        ),
        (
            "main",
            [
                "No ref named `main` exists here",
                "git fetch --unshallow origin",
            ],
        ),
    ] {
        let output = gate_check(&clone.0, &["--base", base])?;
        if output.status.code() != Some(2)
            || !stderr_has(&output, &needles)
            || !stderr_has(&output, &["the analysis did not run"])
            || decision(&clone.0)?["status"] != "config_error"
        {
            return Err(diagnose(&format!("shallow clone, base {base}"), &output));
        }
    }
    let output = gate_check(root, &["--base", "nosuchref"])?;
    if output.status.code() != Some(2)
        || !stderr_has(
            &output,
            &[
                "`nosuchref` does not resolve to a commit",
                "Check the spelling",
            ],
        )
        || decision(root)?["status"] != "config_error"
    {
        return Err(diagnose("unknown base", &output));
    }
    Ok(())
}

const BASELINE: &str = ".ripr/gate-baseline.json";

/// A `debt` branch whose reviewed baseline holds the gap of `commit_gap`,
/// and a `pr` branch checked out on top of it.
fn repo_with_reviewed_gap(label: &str) -> Result<Fixture, String> {
    let fixture = base_repo(label)?;
    let root = fixture.0.as_path();
    commit_gap(root)?;
    gate_check(root, &["--base", "main", "--mode", "visible-only"])?;
    let created = ripr(root, &["baseline", "create"], &["--from", GATE_JSON])?;
    if !created.status.success() {
        return Err(diagnose("baseline create", &created));
    }
    commit_all(root, "accept the gap")?;
    fixture_git_ok(root, &["branch", "debt"])?;
    Ok(fixture)
}

/// Commits `files` as modules, with `src/lib.rs` reduced to `kept` and a
/// re-export of the first one.
fn move_the_function(root: &Path, files: &[(&str, &str)], kept: &str) -> Result<(), String> {
    let mut lib = String::new();
    for (module, text) in files {
        write(root, &format!("src/{module}.rs"), text)?;
        lib.push_str(&format!("pub mod {module};\n"));
    }
    if let Some((module, _)) = files.first() {
        lib.push_str(&format!("pub use {module}::*;\n"));
    }
    lib.push_str(kept);
    write(root, "src/lib.rs", &lib)?;
    commit_all(root, "move the function")
}

const AGAINST_BASELINE: [&str; 6] = [
    "--base",
    "debt",
    "--mode",
    "baseline-check",
    "--baseline",
    BASELINE,
];

#[test]
fn a_function_moved_to_another_file_keeps_its_reviewed_gap() -> Result<(), String> {
    // #20369: the canonical gap id holds the file, so a move gave the same
    // reviewed gap a new id and blocked the pull request.
    let moved = SOURCE.replace("amount >= threshold", "amount > threshold");
    let fixture = repo_with_reviewed_gap("moved-file")?;
    let root = fixture.0.as_path();
    move_the_function(root, &[("rules", &moved)], "")?;
    let report = gate_outcome(root, "moved function", &AGAINST_BASELINE, 0, "advisory")?;
    let old = std::fs::read_to_string(root.join(BASELINE))
        .map_err(|error| format!("read baseline: {error}"))?;
    let old: Value = serde_json::from_str(&old).map_err(|error| error.to_string())?;
    let decisions = report["decisions"].as_array().cloned().unwrap_or_default();
    let followed = decisions
        .iter()
        .find(|decision| decision["placement"]["path"] == "src/rules.rs")
        .ok_or_else(|| format!("no decision in src/rules.rs: {report:#}"))?;
    assert_eq!(
        followed["moved_from_gap_id"],
        old["entries"][0]["identity"]["canonical_gap_id"]
    );
    assert_ne!(followed["moved_from_gap_id"], followed["canonical_gap_id"]);

    // The two baseline commands read the same join out of the decision.
    let out = ["--out", "target/after.json"];
    let compared = ripr(
        root,
        &["baseline", "diff"],
        &[
            "--baseline",
            BASELINE,
            "--current",
            GATE_JSON,
            out[0],
            out[1],
        ],
    )?;
    let delta = std::fs::read_to_string(root.join(out[1]))
        .map_err(|error| format!("{error}\n{}", diagnose("baseline diff", &compared)))?;
    let delta: Value = serde_json::from_str(&delta).map_err(|error| error.to_string())?;
    assert_eq!(delta["delta"]["still_present"], 1, "{delta:#}");
    assert_eq!(delta["delta"]["resolved"], 0, "{delta:#}");
    let updated = ripr(
        root,
        &["baseline", "update"],
        &[
            "--baseline",
            BASELINE,
            "--current",
            GATE_JSON,
            "--remove-resolved",
            out[0],
            out[1],
        ],
    )?;
    let kept = std::fs::read_to_string(root.join(out[1]))
        .map_err(|error| format!("{error}\n{}", diagnose("baseline update", &updated)))?;
    let kept: Value = serde_json::from_str(&kept).map_err(|error| error.to_string())?;
    assert_eq!(kept["entries"], old["entries"]);
    Ok(())
}

#[test]
fn a_moved_function_covers_nothing_but_its_own_reviewed_gap() -> Result<(), String> {
    let moved = SOURCE.replace("amount >= threshold", "amount > threshold");
    let edited = SOURCE.replace("amount >= threshold", "amount > 50");
    let old = format!("pub mod old {{\n{moved}}}\n");
    for (label, files, kept) in [
        // The old file still has the function and its reviewed gap.
        ("copied", vec![("rules", moved.as_str())], old.as_str()),
        ("moved-and-edited", vec![("rules", edited.as_str())], ""),
        // One entry covers one gap, and nothing says which one was reviewed.
        (
            "moved-to-two-files",
            vec![("rules", moved.as_str()), ("terms", moved.as_str())],
            "",
        ),
    ] {
        let fixture = repo_with_reviewed_gap(label)?;
        let root = fixture.0.as_path();
        move_the_function(root, &files, kept)?;
        let report = gate_outcome(root, label, &AGAINST_BASELINE, 3, "blocked")?;
        if report.to_string().contains("moved_from_gap_id") {
            return Err(format!("{label}: no entry follows this gap: {report:#}"));
        }
    }
    Ok(())
}

#[test]
fn only_the_exact_waiver_label_acknowledges_a_gap() -> Result<(), String> {
    let fixture = base_repo("labels")?;
    let root = fixture.0.as_path();
    commit_gap(root)?;
    gate_outcome(
        root,
        "waiver label",
        &["--base", "main", "--label", "ripr-waive"],
        0,
        "acknowledged",
    )?;
    for label in ["RIPR-WAIVE", "ripr-waive-later", "waive"] {
        gate_outcome(
            root,
            &format!("label {label}"),
            &["--base", "main", "--label", label],
            3,
            "blocked",
        )?;
    }
    Ok(())
}

#[test]
fn an_unreadable_baseline_is_a_config_error_not_a_pass() -> Result<(), String> {
    let fixture = base_repo("baseline")?;
    let root = fixture.0.as_path();
    commit_gap(root)?;
    // Control: a readable baseline that does not list the gap is read, and
    // the gap blocks. Only the unreadable ones below are a config_error.
    gate_outcome(root, "no changes", &["--base", "HEAD"], 0, "pass")?;
    let created = ripr(
        root,
        &["baseline", "create"],
        &["--from", GATE_JSON, "--out", "empty.json"],
    )?;
    if !created.status.success() {
        return Err(diagnose("baseline create", &created));
    }
    gate_outcome(
        root,
        "readable baseline without the gap",
        &[
            "--base",
            "main",
            "--mode",
            "baseline-check",
            "--baseline",
            "empty.json",
        ],
        3,
        "blocked",
    )?;
    write(root, "broken.json", "{not json")?;
    for (baseline, needle) in [
        ("broken.json", "required baseline broken.json is invalid"),
        ("missing.json", "required baseline missing.json is invalid"),
    ] {
        let output = gate_check(
            root,
            &[
                "--base",
                "main",
                "--mode",
                "baseline-check",
                "--baseline",
                baseline,
            ],
        )?;
        if output.status.code() != Some(2)
            || !stderr_has(&output, &[needle])
            || decision(root)?["status"] != "config_error"
        {
            return Err(diagnose(&format!("baseline {baseline}"), &output));
        }
    }
    Ok(())
}

/// #21179: deleting or weakening the only assertions at a boundary changes no
/// production code, so the gate has nothing to judge. It names the tests
/// instead of reading `pass`; a test-only change that loses nothing still
/// passes.
#[test]
fn a_change_that_only_weakens_tests_is_named_and_does_not_pass() -> Result<(), String> {
    let fixture = base_repo("weakened-tests")?;
    let root = fixture.0.as_path();
    let pinned = format!("{FAR_TEST}{BOUNDARY_TEST}");
    write(root, "tests/pricing.rs", &pinned)?;
    commit_all(root, "pin the boundary")?;
    fixture_git_ok(root, &["branch", "-f", "main"])?;
    let one_deleted = pinned.replace("    assert_eq!(pricing::discount(100, 100), 0);\n", "");
    let weakened = pinned
        .replace(
            "assert_eq!(pricing::discount(100, 100), 0)",
            "assert!(pricing::discount(100, 100) < 99)",
        )
        .replace(
            "assert_eq!(pricing::discount(101, 100), 10)",
            "assert!(pricing::discount(101, 100) < 99)",
        );
    let boundary = "`at_the_boundary` in tests/pricing.rs";
    for (label, tests, status, named) in [
        (
            "one assertion deleted",
            one_deleted,
            "advisory",
            Some("(1 assertion)"),
        ),
        (
            "the boundary test deleted",
            FAR_TEST.to_string(),
            "advisory",
            Some("(2 assertions)"),
        ),
        (
            "both assertions weakened",
            weakened,
            "advisory",
            Some("(2 assertions)"),
        ),
        (
            "control: the test renamed",
            pinned.replace("at_the_boundary", "boundary_holds"),
            "pass",
            None,
        ),
    ] {
        write(root, "tests/pricing.rs", &tests)?;
        commit_all(root, label)?;
        gate_outcome(root, label, &["--base", "main"], 0, status)?;
        let warnings = decision(root)?["warnings"].to_string();
        let expected = named.is_none_or(|count| warnings.contains(&format!("{boundary} {count}")));
        if !expected || named.is_some() != warnings.contains("weakened_tests:") {
            return Err(format!("{label}: {warnings}"));
        }
    }
    Ok(())
}

/// Files to write, whether `tests/pricing.rs` goes, and the tests named.
type Deletion<'a> = (&'a str, &'a [(&'a str, &'a str)], bool, &'a [&'a str]);

/// The largest losses of the same kind (#21179): a test file or an inline test
/// module that is gone as a whole, alone or beside another weakened test.
#[test]
fn deleting_all_tests_of_a_file_is_named_and_does_not_pass() -> Result<(), String> {
    let inline = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn inside() {\n        assert_eq!(discount(500, 100), 10);\n    }\n}\n";
    let fixture = base_repo("deleted-tests")?;
    let root = fixture.0.as_path();
    let source = std::fs::read_to_string(root.join("src/lib.rs")).map_err(|e| e.to_string())?;
    write(root, "src/lib.rs", &format!("{source}{inline}"))?;
    write(root, "tests/pricing.rs", FAR_TEST)?;
    write(root, "tests/edge.rs", BOUNDARY_TEST)?;
    commit_all(root, "three places with tests")?;
    fixture_git_ok(root, &["branch", "-f", "main"])?;
    let far = "`far_from_the_boundary` in tests/pricing.rs (2 assertions)";
    let edge = "`at_the_boundary` in tests/edge.rs (1 assertion)";
    let inside = "`inside` in src/lib.rs (1 assertion)";
    let one_less = BOUNDARY_TEST.replace("    assert_eq!(pricing::discount(100, 100), 0);\n", "");
    let both = format!("{BOUNDARY_TEST}{FAR_TEST}");
    let cases: [Deletion<'_>; 5] = [
        ("the file deleted", &[], true, &[far]),
        (
            "the file deleted beside a weakened test",
            &[("tests/edge.rs", &one_less)],
            true,
            &[far, edge],
        ),
        (
            "the inline module deleted",
            &[("src/lib.rs", &source)],
            false,
            &[inside],
        ),
        (
            "control: the test moved to another file",
            &[("tests/edge.rs", &both)],
            true,
            &[],
        ),
        (
            "control: production code deleted with its tests",
            &[("src/lib.rs", "")],
            true,
            &[],
        ),
    ];
    for (label, files, deleted, named) in cases {
        fixture_git_ok(root, &["checkout", "-q", "-B", "topic", "main"])?;
        for (path, text) in files {
            write(root, path, text)?;
        }
        if deleted {
            std::fs::remove_file(root.join("tests/pricing.rs")).map_err(|e| e.to_string())?;
        }
        commit_all(root, label)?;
        if named.is_empty() {
            gate_check(root, &["--base", "main"])?;
        } else {
            gate_outcome(root, label, &["--base", "main"], 0, "advisory")?;
        }
        let warnings = decision(root)?["warnings"].to_string();
        if named.is_empty() == warnings.contains("weakened_tests:")
            || !named.iter().all(|test| warnings.contains(test))
        {
            return Err(format!("{label}: {warnings}"));
        }
    }
    Ok(())
}
