//! #18180: `zero status`, `baseline`, `pr-ledger record` and `plus` accept
//! `--root`, resolve it the way `ripr check` does, and anchor their default and
//! relative output paths to it instead of the invocation directory. Each command
//! runs from a foreign directory with `--root <repo>` and from a subdirectory
//! without it; `--root .` pins the subdirectory as the control.

use super::{ignore_remove_dir_all, run_command_with_env, run_git, unique_temp_workspace};
use std::path::{Path, PathBuf};
use std::process::Output;

const BASELINE: &str = r#"{"schema_version":"0.1","entries":[]}"#;
const GATE: &str = r#"{"schema_version":"0.1","status":"advisory","decisions":[]}"#;
const SUMMARY: &str = r#"{"format":"repo-exposure-summary-json","basis":"canonical_actionable_gap","metrics":{"unsuppressed_exposure_gaps":0},"top_files":[]}"#;

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

struct Fixture {
    base: PathBuf,
    /// Cargo workspace root and Git top level.
    root: PathBuf,
    /// Directory below the root with no manifest of its own.
    subdir: PathBuf,
    /// Directory outside the repository.
    foreign: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Result<Self, String> {
        let base = unique_temp_workspace(label);
        let root = base.join("repo");
        let subdir = root.join("docs/notes");
        let foreign = base.join("elsewhere");
        // Own the cleanup before any fallible setup step runs, so a failed
        // step drops the fixture and removes the temp tree.
        let fixture = Self {
            base,
            root,
            subdir,
            foreign,
        };
        fixture.populate()?;
        Ok(fixture)
    }

    fn populate(&self) -> Result<(), String> {
        let (root, subdir, foreign) = (&self.root, &self.subdir, &self.foreign);
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/core\"]\nresolver = \"2\"\n",
        )?;
        write(
            &root.join("crates/core/Cargo.toml"),
            "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(
            &root.join("crates/core/src/lib.rs"),
            "pub fn pick(a: i32) -> i32 {\n    if a > 1 { 1 } else { 0 }\n}\n",
        )?;
        // Absolute-path inputs shared by every command below.
        write(&root.join("inputs/baseline.json"), BASELINE)?;
        write(&root.join("inputs/gate.json"), GATE)?;
        write(&root.join("inputs/summary.json"), SUMMARY)?;
        write(&subdir.join("README.md"), "notes\n")?;
        std::fs::create_dir_all(foreign)
            .map_err(|error| format!("create {}: {error}", foreign.display()))?;
        run_git(root, &["init", "-q", "-b", "main"])?;
        run_git(root, &["config", "core.autocrlf", "false"])?;
        run_git(root, &["config", "commit.gpgsign", "false"])?;
        run_git(root, &["config", "user.name", "fixture"])?;
        run_git(root, &["config", "user.email", "fixture@example.invalid"])?;
        run_git(root, &["add", "-A"])?;
        run_git(root, &["commit", "-q", "-m", "base"])?;
        Ok(())
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> Result<Output, String> {
        run_command_with_env(env!("CARGO_BIN_EXE_ripr"), cwd, args, &[])
            .map_err(|error| format!("run ripr {args:?} in {}: {error}", cwd.display()))
    }

    fn run_ok(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let output = self.run(cwd, args)?;
        if !output.status.success() {
            return Err(format!(
                "ripr {args:?} in {} failed ({:?}):\n{}\n{}",
                cwd.display(),
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn root_text(&self) -> Result<&str, String> {
        self.root
            .to_str()
            .ok_or_else(|| "fixture root is not UTF-8".to_string())
    }

    /// An absolute path to a shared input under the root, as text.
    fn input(&self, name: &str) -> Result<String, String> {
        self.root
            .join("inputs")
            .join(name)
            .to_str()
            .map(str::to_string)
            .ok_or_else(|| "fixture input is not UTF-8".to_string())
    }

    /// Nothing ripr wrote may sit under the invocation directory.
    fn assert_untouched(&self, cwd: &Path, what: &str) -> Result<(), String> {
        let leftovers: Vec<_> = std::fs::read_dir(cwd)
            .map_err(|error| format!("read {}: {error}", cwd.display()))?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .filter(|name| name != "README.md")
            .collect();
        if leftovers.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "{what}: wrote under the invocation directory {}: {leftovers:?}",
                cwd.display()
            ))
        }
    }

    fn assert_file(&self, relative: &str) -> Result<(), String> {
        let path = self.root.join(relative);
        if path.is_file() {
            Ok(())
        } else {
            Err(format!("expected {} under the root", path.display()))
        }
    }

    /// The fixture's current commit, read from `.git` (a fresh commit on a
    /// named branch is a loose ref) so no further process is spawned.
    fn head_commit(&self) -> Result<String, String> {
        let git = self.root.join(".git");
        let head = std::fs::read_to_string(git.join("HEAD"))
            .map_err(|error| format!("read HEAD: {error}"))?;
        let reference = head
            .trim()
            .strip_prefix("ref: ")
            .ok_or_else(|| format!("HEAD is not a branch ref: {head}"))?;
        let commit = std::fs::read_to_string(git.join(reference))
            .map_err(|error| format!("read {reference}: {error}"))?;
        let commit = commit.trim().to_string();
        if commit.len() < 40 {
            return Err(format!("not a commit id: {commit}"));
        }
        Ok(commit)
    }

    fn clear_target(&self) -> Result<(), String> {
        let target = self.root.join("target");
        if target.exists() {
            std::fs::remove_dir_all(&target).map_err(|error| format!("clear target: {error}"))?;
        }
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        ignore_remove_dir_all(&self.base);
    }
}

#[test]
fn baseline_commands_anchor_outputs_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-baseline")?;
    let root = fixture.root_text()?;
    let gate = fixture.input("gate.json")?;
    let baseline = fixture.input("baseline.json")?;

    // create: the default `.ripr/gate-baseline.json` lands under the root.
    fixture.run_ok(
        &fixture.foreign,
        &["baseline", "create", "--root", root, "--from", &gate],
    )?;
    fixture.assert_file(".ripr/gate-baseline.json")?;
    fixture.assert_untouched(&fixture.foreign, "baseline create --root")?;
    std::fs::remove_dir_all(fixture.root.join(".ripr"))
        .map_err(|error| format!("clear .ripr: {error}"))?;
    fixture.run_ok(&fixture.subdir, &["baseline", "create", "--from", &gate])?;
    fixture.assert_file(".ripr/gate-baseline.json")?;
    fixture.assert_untouched(&fixture.subdir, "baseline create from a subdirectory")?;
    // A relative `--out` is root-relative.
    fixture.run_ok(
        &fixture.subdir,
        &["baseline", "create", "--from", &gate, "--out", "out/b.json"],
    )?;
    fixture.assert_file("out/b.json")?;
    fixture.assert_untouched(&fixture.subdir, "baseline create relative --out")?;

    // diff: both default reports land under the root.
    fixture.run_ok(
        &fixture.foreign,
        &[
            "baseline",
            "diff",
            "--root",
            root,
            "--baseline",
            &baseline,
            "--current",
            &gate,
        ],
    )?;
    fixture.assert_file("target/ripr/reports/baseline-debt-delta.json")?;
    fixture.assert_file("target/ripr/reports/baseline-debt-delta.md")?;
    fixture.assert_untouched(&fixture.foreign, "baseline diff --root")?;
    fixture.clear_target()?;
    // Inputs are read as typed from the invocation directory.
    fixture.run_ok(
        &fixture.subdir,
        &[
            "baseline",
            "diff",
            "--baseline",
            "../../inputs/baseline.json",
            "--current",
            "../../inputs/gate.json",
        ],
    )?;
    fixture.assert_file("target/ripr/reports/baseline-debt-delta.json")?;
    fixture.assert_untouched(&fixture.subdir, "baseline diff from a subdirectory")?;

    // Control: `--root .` pins the subdirectory, so the report lands there.
    fixture.clear_target()?;
    fixture.run_ok(
        &fixture.subdir,
        &[
            "baseline",
            "diff",
            "--root",
            ".",
            "--baseline",
            &baseline,
            "--current",
            &gate,
        ],
    )?;
    if !fixture
        .subdir
        .join("target/ripr/reports/baseline-debt-delta.json")
        .is_file()
        || fixture.root.join("target").exists()
    {
        return Err("`--root .` must pin the subdirectory".to_string());
    }
    std::fs::remove_dir_all(fixture.subdir.join("target"))
        .map_err(|error| format!("clear subdirectory target: {error}"))?;

    // update: `--baseline` is an input, read as typed like `diff --baseline`.
    // The root-relative spelling names no file in the subdirectory, so it is
    // refused; the typed path updates that file in place.
    let missed = fixture.run(
        &fixture.subdir,
        &[
            "baseline",
            "update",
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            &gate,
            "--remove-resolved",
        ],
    )?;
    if missed.status.success() {
        return Err("`update --baseline` is read as typed, not under the root".to_string());
    }
    let ledger = fixture
        .root
        .join(".ripr/gate-baseline.json")
        .to_str()
        .map(str::to_string)
        .ok_or("non-UTF-8 path")?;
    fixture.run_ok(
        &fixture.subdir,
        &[
            "baseline",
            "update",
            "--baseline",
            &ledger,
            "--current",
            &gate,
            "--remove-resolved",
        ],
    )?;
    fixture.assert_untouched(&fixture.subdir, "baseline update in place")?;
    fixture.run_ok(
        &fixture.foreign,
        &[
            "baseline",
            "update",
            "--root",
            root,
            "--baseline",
            &ledger,
            "--current",
            &gate,
            "--remove-resolved",
            "--out",
            "out/updated.json",
        ],
    )?;
    fixture.assert_file("out/updated.json")?;
    fixture.assert_untouched(&fixture.foreign, "baseline update --root --out")?;
    Ok(())
}

#[test]
fn zero_status_anchors_reports_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-zero-status")?;
    let root = fixture.root_text()?;
    let gate = fixture.input("gate.json")?;
    let baseline = fixture.input("baseline.json")?;
    fixture.run_ok(
        &fixture.foreign,
        &[
            "baseline",
            "diff",
            "--root",
            root,
            "--baseline",
            &baseline,
            "--current",
            &gate,
            "--out",
            "inputs/delta.json",
        ],
    )?;
    let delta = fixture.input("delta.json")?;

    fixture.run_ok(
        &fixture.foreign,
        &["zero", "status", "--root", root, "--delta", &delta],
    )?;
    fixture.assert_file("target/ripr/reports/ripr-zero-status.json")?;
    fixture.assert_file("target/ripr/reports/ripr-zero-status.md")?;
    fixture.assert_untouched(&fixture.foreign, "zero status --root from a foreign cwd")?;

    fixture.clear_target()?;
    fixture.run_ok(&fixture.subdir, &["zero", "status", "--delta", &delta])?;
    fixture.assert_file("target/ripr/reports/ripr-zero-status.json")?;
    fixture.assert_untouched(&fixture.subdir, "zero status from a subdirectory")?;

    // A relative `--out` is root-relative.
    fixture.run_ok(
        &fixture.foreign,
        &[
            "zero",
            "status",
            "--root",
            root,
            "--delta",
            &delta,
            "--out",
            "out/z.json",
            "--out-md",
            "out/z.md",
        ],
    )?;
    fixture.assert_file("out/z.json")?;
    fixture.assert_file("out/z.md")?;
    fixture.assert_untouched(&fixture.foreign, "zero status relative --out")?;

    // Control: `--root .` pins the subdirectory.
    fixture.clear_target()?;
    fixture.run_ok(
        &fixture.subdir,
        &["zero", "status", "--root", ".", "--delta", &delta],
    )?;
    if !fixture
        .subdir
        .join("target/ripr/reports/ripr-zero-status.json")
        .is_file()
        || fixture.root.join("target").exists()
    {
        return Err("`--root .` must pin the subdirectory".to_string());
    }
    Ok(())
}

#[test]
fn pr_ledger_record_anchors_reports_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-pr-ledger")?;
    let root = fixture.root_text()?;
    let gate = fixture.input("gate.json")?;
    let record = [
        "pr-ledger",
        "record",
        "--pr-number",
        "1",
        "--base",
        "a",
        "--head",
        "b",
        "--gate",
        &gate,
    ];

    let mut args = record.to_vec();
    args.extend(["--root", root]);
    fixture.run_ok(&fixture.foreign, &args)?;
    fixture.assert_file("target/ripr/reports/pr-evidence-ledger.json")?;
    fixture.assert_file("target/ripr/reports/pr-evidence-ledger.md")?;
    fixture.assert_untouched(&fixture.foreign, "pr-ledger record --root")?;

    fixture.clear_target()?;
    fixture.run_ok(&fixture.subdir, &record)?;
    fixture.assert_file("target/ripr/reports/pr-evidence-ledger.json")?;
    fixture.assert_untouched(&fixture.subdir, "pr-ledger record from a subdirectory")?;

    // A relative `--out-jsonl` is root-relative; `--history` is an input, so
    // the rolling update names the file it read by its typed path.
    let rolling = fixture
        .root
        .join(".ripr/ledger.jsonl")
        .to_str()
        .map(str::to_string)
        .ok_or("non-UTF-8 path")?;
    let mut args = record.to_vec();
    args.extend(["--out-jsonl", ".ripr/ledger.jsonl", "--history", &rolling]);
    fixture.run_ok(&fixture.subdir, &args)?;
    fixture.run_ok(&fixture.subdir, &args)?;
    fixture.assert_untouched(&fixture.subdir, "pr-ledger record rolling history")?;
    let history = std::fs::read_to_string(fixture.root.join(".ripr/ledger.jsonl"))
        .map_err(|error| format!("read history: {error}"))?;
    assert_eq!(
        history.lines().count(),
        2,
        "two appended records: {history}"
    );

    // Control: `--root .` pins the subdirectory.
    fixture.clear_target()?;
    let mut args = record.to_vec();
    args.extend(["--root", "."]);
    fixture.run_ok(&fixture.subdir, &args)?;
    if !fixture
        .subdir
        .join("target/ripr/reports/pr-evidence-ledger.json")
        .is_file()
        || fixture.root.join("target").exists()
    {
        return Err("`--root .` must pin the subdirectory".to_string());
    }
    Ok(())
}

#[test]
fn plus_anchors_the_receipt_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-plus")?;
    let root = fixture.root_text()?;
    let summary = fixture.input("summary.json")?;
    let receipt = "target/ripr/reports/ripr-plus.json";

    fixture.run_ok(
        &fixture.foreign,
        &["plus", "--root", root, "--repo-exposure-summary", &summary],
    )?;
    fixture.assert_file(receipt)?;
    fixture.assert_file("target/ripr/reports/ripr-plus.md")?;
    fixture.assert_untouched(&fixture.foreign, "plus --root from a foreign cwd")?;
    let text = std::fs::read_to_string(fixture.root.join(receipt))
        .map_err(|error| format!("read receipt: {error}"))?;
    let head = fixture.head_commit()?;
    assert!(
        text.contains(&format!("\"observed_repository_head\": \"{head}\"")),
        "the receipt binds the git HEAD {head} at the root, not the foreign cwd: {text}"
    );

    fixture.clear_target()?;
    fixture.run_ok(
        &fixture.subdir,
        &["plus", "--repo-exposure-summary", &summary],
    )?;
    fixture.assert_file(receipt)?;
    fixture.assert_untouched(&fixture.subdir, "plus from a subdirectory")?;

    // The regeneration hint names the resolved root, not `.`.
    write(
        &fixture.root.join("inputs/wrong.json"),
        r#"{"format":"repo-exposure-summary-json","basis":"seam_native","metrics":{},"top_files":[]}"#,
    )?;
    let wrong = fixture.input("wrong.json")?;
    let output = fixture.run(
        &fixture.subdir,
        &["plus", "--repo-exposure-summary", &wrong],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "a wrong basis is refused");
    assert!(
        stderr.contains("ripr check --root ") && stderr.contains("repo-exposure-summary-json"),
        "the hint is root-bound: {stderr}"
    );
    assert!(
        !stderr.contains("--root ."),
        "no hint pastes `--root .`: {stderr}"
    );
    let base_name = fixture
        .base
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("fixture base has no name")?;
    assert!(
        stderr.contains(base_name),
        "the hint names the resolved root: {stderr}"
    );
    assert!(
        stderr.contains("paths above are under"),
        "the failure says which repository holds the receipt files: {stderr}"
    );
    fixture.assert_untouched(&fixture.subdir, "plus failed run from a subdirectory")?;

    // Control: `--root .` pins the subdirectory.
    fixture.clear_target()?;
    fixture.run_ok(
        &fixture.subdir,
        &["plus", "--root", ".", "--repo-exposure-summary", &summary],
    )?;
    if !fixture.subdir.join(receipt).is_file() || fixture.root.join("target").exists() {
        return Err("`--root .` must pin the subdirectory".to_string());
    }
    Ok(())
}

#[test]
fn a_root_that_is_not_a_directory_is_refused_before_writing() -> Result<(), String> {
    let fixture = Fixture::new("root-missing")?;
    let missing = fixture.base.join("no-such-root");
    let missing_text = missing.to_str().ok_or("non-UTF-8 path")?;
    let gate = fixture.input("gate.json")?;
    let summary = fixture.input("summary.json")?;
    for args in [
        vec![
            "plus",
            "--root",
            missing_text,
            "--repo-exposure-summary",
            &summary,
        ],
        vec![
            "baseline",
            "create",
            "--root",
            missing_text,
            "--from",
            &gate,
        ],
        vec![
            "pr-ledger",
            "record",
            "--root",
            missing_text,
            "--pr-number",
            "1",
            "--base",
            "a",
            "--head",
            "b",
            "--gate",
            &gate,
        ],
    ] {
        let output = fixture.run(&fixture.foreign, &args)?;
        if output.status.success() || missing.exists() {
            return Err(format!(
                "{args:?}: an unusable root must be refused without creating it"
            ));
        }
        // The refusal is the root check's own, which says what to pass, not
        // the output guard's.
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains("is not a directory") {
            return Err(format!("{args:?}: expected the root refusal, got {stderr}"));
        }
    }
    fixture.assert_untouched(&fixture.foreign, "unusable root")?;
    Ok(())
}

/// A report path is compared with the inputs after it is anchored: from a
/// subdirectory, a root-relative `--out` that lands on a supplied input is
/// still refused and the input is left as it was, while the same spelling
/// under `--root .` names another file and is written.
#[test]
fn an_anchored_output_that_lands_on_an_input_is_refused() -> Result<(), String> {
    let fixture = Fixture::new("root-anchored-output-names-input")?;
    let baseline = fixture.input("baseline.json")?;
    let gate = fixture.input("gate.json")?;
    for args in [
        vec![
            "baseline",
            "diff",
            "--baseline",
            &baseline,
            "--current",
            &gate,
            "--out",
            "inputs/gate.json",
        ],
        vec![
            "baseline",
            "create",
            "--from",
            &gate,
            "--out",
            "inputs/gate.json",
        ],
        vec![
            "pr-ledger",
            "record",
            "--pr-number",
            "1",
            "--base",
            "a",
            "--head",
            "b",
            "--gate",
            &gate,
            "--out",
            "inputs/gate.json",
        ],
    ] {
        let output = fixture.run(&fixture.subdir, &args)?;
        let kept = std::fs::read_to_string(fixture.root.join("inputs/gate.json"))
            .map_err(|error| format!("read gate: {error}"))?;
        if output.status.success() || kept != GATE {
            return Err(format!(
                "{args:?}: a report path that lands on an input must be refused and leave it intact:\n{}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    fixture.assert_untouched(&fixture.subdir, "refused output")?;

    // Control: pinned to the subdirectory, the same spelling is another file.
    fixture.run_ok(
        &fixture.subdir,
        &[
            "baseline",
            "create",
            "--root",
            ".",
            "--from",
            &gate,
            "--out",
            "inputs/gate.json",
        ],
    )?;
    if !fixture.subdir.join("inputs/gate.json").is_file() {
        return Err("`--root .` writes the pinned directory's own file".to_string());
    }
    ignore_remove_dir_all(&fixture.base);
    Ok(())
}

/// #18989: a relative input that an earlier command wrote under the root is
/// not in the subdirectory. The read still uses the typed path, and the
/// command now names the path that works. No note when the path is absent in
/// both places, or when `--root .` pins the subdirectory.
#[test]
fn a_relative_input_found_only_under_the_root_is_named() -> Result<(), String> {
    let fixture = Fixture::new("root-anchored-input-note")?;
    let gate = fixture.input("gate.json")?;
    fixture.run_ok(&fixture.subdir, &["baseline", "create", "--from", &gate])?;
    fixture.assert_file(".ripr/gate-baseline.json")?;
    // The printed path uses display separators, so the assertions name the
    // repository directory and the file rather than one host spelling.
    let note = "is not in the current directory";
    let working = "repo/.ripr/gate-baseline.json";

    for args in [
        vec![
            "baseline",
            "update",
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            &gate,
            "--remove-resolved",
        ],
        vec![
            "baseline",
            "diff",
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            &gate,
        ],
        vec![
            "zero",
            "status",
            "--delta",
            &gate,
            "--baseline",
            ".ripr/gate-baseline.json",
        ],
        vec!["plus", "--gap-ledger", ".ripr/gate-baseline.json"],
    ] {
        let output = fixture.run(&fixture.subdir, &args)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains(note) || !stderr.contains(working) {
            return Err(format!(
                "{args:?}: the miss must name the file under the root:\n{stderr}"
            ));
        }
    }

    // Controls: absent in both places, and a pinned root.
    for args in [
        vec![
            "baseline",
            "diff",
            "--baseline",
            ".ripr/absent.json",
            "--current",
            &gate,
        ],
        vec![
            "baseline",
            "diff",
            "--root",
            ".",
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            &gate,
        ],
    ] {
        let output = fixture.run(&fixture.subdir, &args)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains(note) {
            return Err(format!("{args:?}: no note expected:\n{stderr}"));
        }
    }
    ignore_remove_dir_all(&fixture.base);
    Ok(())
}

/// F3: `--out-jsonl` is compared with the reports after anchoring, so an
/// absolute `--out` in another directory and a relative `--out-jsonl` that
/// shares its file name are different files under `--root`, while identical
/// destinations are still refused.
#[test]
fn pr_ledger_jsonl_collision_is_judged_on_the_anchored_destinations() -> Result<(), String> {
    let fixture = Fixture::new("root-jsonl-collision")?;
    let root = fixture.root_text()?;
    let gate = fixture.input("gate.json")?;
    let foreign_out = fixture.foreign.join("ledger.json");
    write(&foreign_out, "{}")?;
    let foreign_text = foreign_out
        .to_str()
        .ok_or_else(|| "foreign path is not UTF-8".to_string())?;
    let record = [
        "pr-ledger",
        "record",
        "--pr-number",
        "1",
        "--base",
        "a",
        "--head",
        "b",
    ];

    let mut args = record.to_vec();
    args.extend([
        "--root",
        root,
        "--gate",
        &gate,
        "--out",
        foreign_text,
        "--out-jsonl",
        "ledger.json",
    ]);
    fixture.run_ok(&fixture.foreign, &args)?;
    fixture.assert_file("ledger.json")?;

    // Identical destinations: `--root .` keeps the typed spellings.
    let mut args = record.to_vec();
    args.extend([
        "--root",
        ".",
        "--gate",
        &gate,
        "--out",
        "same.json",
        "--out-jsonl",
        "same.json",
    ]);
    let output = fixture.run(&fixture.subdir, &args)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success()
        || !stderr.contains("--out-jsonl must not be the same path as --out, --out-md")
        || fixture.subdir.join("same.json").exists()
    {
        return Err(format!("identical destinations must be refused: {stderr}"));
    }
    Ok(())
}

#[cfg(unix)]
mod linked_output_trees {
    use super::*;

    fn link(target: &Path, at: &Path) -> Result<(), String> {
        std::os::unix::fs::symlink(target, at)
            .map_err(|error| format!("link {}: {error}", at.display()))
    }

    fn outside_is_empty(outside: &Path) -> Result<(), String> {
        let entries: Vec<_> = std::fs::read_dir(outside)
            .map_err(|error| format!("read {}: {error}", outside.display()))?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        if entries.is_empty() {
            Ok(())
        } else {
            Err(format!("wrote through the link: {entries:?}"))
        }
    }

    fn refused(fixture: &Fixture, cwd: &Path, args: &[&str]) -> Result<(), String> {
        let output = fixture.run(cwd, args)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() || !stderr.contains("refusing to write") {
            return Err(format!(
                "{args:?}: a linked output tree must be refused: {stderr}"
            ));
        }
        Ok(())
    }

    #[test]
    fn baseline_create_refuses_a_linked_ripr_tree_under_the_root() -> Result<(), String> {
        let fixture = Fixture::new("root-linked-ripr")?;
        let gate = fixture.input("gate.json")?;
        let outside = fixture.base.join("outside");
        std::fs::create_dir_all(&outside).map_err(|error| format!("mkdir: {error}"))?;
        link(&outside, &fixture.root.join(".ripr"))?;

        // Discovered root, default output.
        refused(
            &fixture,
            &fixture.subdir,
            &["baseline", "create", "--from", &gate],
        )?;
        // A typed relative root and a typed relative output.
        refused(
            &fixture,
            &fixture.subdir,
            &["baseline", "create", "--root", "../..", "--from", &gate],
        )?;
        refused(
            &fixture,
            &fixture.subdir,
            &[
                "baseline",
                "create",
                "--from",
                &gate,
                "--out",
                ".ripr/b.json",
            ],
        )?;
        outside_is_empty(&outside)?;

        // An explicit absolute `--out` is the caller's choice.
        let explicit = outside.join("chosen.json");
        let explicit_text = explicit
            .to_str()
            .ok_or_else(|| "outside path is not UTF-8".to_string())?;
        fixture.run_ok(
            &fixture.subdir,
            &[
                "baseline",
                "create",
                "--from",
                &gate,
                "--out",
                explicit_text,
            ],
        )?;
        if !explicit.is_file() {
            return Err("an explicit absolute --out must be written".to_string());
        }

        // Control: a normal directory is written under the root.
        std::fs::remove_file(fixture.root.join(".ripr"))
            .map_err(|error| format!("unlink: {error}"))?;
        fixture.run_ok(&fixture.subdir, &["baseline", "create", "--from", &gate])?;
        fixture.assert_file(".ripr/gate-baseline.json")?;
        fixture.assert_untouched(&fixture.subdir, "baseline create control")
    }

    #[test]
    fn reports_refuse_a_linked_target_tree_under_the_root() -> Result<(), String> {
        let fixture = Fixture::new("root-linked-target")?;
        let gate = fixture.input("gate.json")?;
        // `zero status` requires a delta; any readable file satisfies the
        // refusal path, which runs before the input is read.
        let delta = fixture.input("baseline.json")?;
        let outside = fixture.base.join("outside");
        std::fs::create_dir_all(&outside).map_err(|error| format!("mkdir: {error}"))?;
        link(&outside, &fixture.root.join("target"))?;

        let ledger = [
            "pr-ledger",
            "record",
            "--pr-number",
            "1",
            "--base",
            "a",
            "--head",
            "b",
            "--gate",
            &gate,
        ];
        refused(
            &fixture,
            &fixture.subdir,
            &["zero", "status", "--delta", &delta, "--gate", &gate],
        )?;
        refused(&fixture, &fixture.subdir, &ledger)?;
        let mut typed_root = ledger.to_vec();
        typed_root.extend(["--root", "../.."]);
        refused(&fixture, &fixture.subdir, &typed_root)?;
        refused(
            &fixture,
            &fixture.subdir,
            &[
                "zero", "status", "--root", "../..", "--delta", &delta, "--gate", &gate,
            ],
        )?;
        outside_is_empty(&outside)?;

        // The command-root guard also covers `target` for any output path, so
        // even an absolute `--out` is refused while `target` is a link; the
        // explicit-absolute-`--out` allowance is pinned by the `.ripr` test.
        // Control: a normal `target` directory is written under the root.
        std::fs::remove_file(fixture.root.join("target"))
            .map_err(|error| format!("unlink: {error}"))?;
        fixture.run_ok(
            &fixture.subdir,
            &["zero", "status", "--delta", &delta, "--gate", &gate],
        )?;
        fixture.assert_file("target/ripr/reports/ripr-zero-status.json")?;
        fixture.assert_untouched(&fixture.subdir, "zero status control")
    }

    /// #19644: `rerun --out` joined a typed relative path onto the resolved
    /// root with no containment check, so a committed `.ripr` link redirected
    /// the report.
    #[test]
    fn rerun_refuses_a_linked_ripr_tree_under_the_root() -> Result<(), String> {
        let fixture = Fixture::new("root-linked-rerun")?;
        write(
            &fixture.root.join("crates/core/tests/pick.rs"),
            "#[test]\nfn picks_one() {\n    assert_eq!(core::pick(2), 1);\n}\n",
        )?;
        let outside = fixture.base.join("outside");
        std::fs::create_dir_all(&outside).map_err(|error| format!("mkdir: {error}"))?;
        link(&outside, &fixture.root.join(".ripr"))?;
        let rerun = [
            "rerun",
            "--changed-test",
            "crates/core/tests/pick.rs",
            "--out",
            ".ripr/rerun.txt",
        ];
        // Discovered root from a subdirectory, and a typed relative root.
        refused(&fixture, &fixture.subdir, &rerun)?;
        let mut typed_root = rerun.to_vec();
        typed_root.extend(["--root", "../.."]);
        refused(&fixture, &fixture.subdir, &typed_root)?;
        outside_is_empty(&outside)?;

        // Control: a normal directory is written under the root.
        std::fs::remove_file(fixture.root.join(".ripr"))
            .map_err(|error| format!("unlink: {error}"))?;
        fixture.run_ok(&fixture.subdir, &rerun)?;
        fixture.assert_file(".ripr/rerun.txt")?;
        fixture.assert_untouched(&fixture.subdir, "rerun control")
    }

    #[test]
    fn plus_refuses_a_linked_target_tree_under_the_root() -> Result<(), String> {
        let fixture = Fixture::new("root-linked-plus")?;
        let summary = fixture.input("summary.json")?;
        let outside = fixture.base.join("outside");
        std::fs::create_dir_all(&outside).map_err(|error| format!("mkdir: {error}"))?;
        link(&outside, &fixture.root.join("target"))?;
        refused(
            &fixture,
            &fixture.subdir,
            &["plus", "--repo-exposure-summary", &summary],
        )?;
        outside_is_empty(&outside)
    }
}
