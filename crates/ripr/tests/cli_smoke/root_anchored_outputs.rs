//! #17768: commands that accept `--root` anchor their default artifacts and
//! relative `--out` paths to the resolved root, the one `ripr check` resolves,
//! and never write under the invocation directory. Each command runs from a
//! foreign directory with `--root <repo>` and from a subdirectory without it.

use super::{ignore_remove_dir_all, run_command_with_env, run_git, unique_temp_workspace};
use std::path::{Path, PathBuf};
use std::process::Output;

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
        write(&subdir.join("README.md"), "notes\n")?;
        std::fs::create_dir_all(&foreign)
            .map_err(|error| format!("create {}: {error}", foreign.display()))?;
        run_git(&root, &["init", "-q", "-b", "main"])?;
        run_git(&root, &["config", "core.autocrlf", "false"])?;
        run_git(&root, &["config", "commit.gpgsign", "false"])?;
        run_git(&root, &["config", "user.name", "fixture"])?;
        run_git(&root, &["config", "user.email", "fixture@example.invalid"])?;
        run_git(&root, &["add", "-A"])?;
        run_git(&root, &["commit", "-q", "-m", "base"])?;
        Ok(Self {
            base,
            root,
            subdir,
            foreign,
        })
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
}

impl Drop for Fixture {
    fn drop(&mut self) {
        ignore_remove_dir_all(&self.base);
    }
}

#[test]
fn evidence_health_anchors_reports_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-evidence-health")?;
    let root = fixture.root_text()?;

    let stdout = fixture.run_ok(&fixture.foreign, &["evidence-health", "--root", root])?;
    fixture.assert_file("target/ripr/reports/evidence-health.json")?;
    fixture.assert_file("target/ripr/reports/evidence-health.md")?;
    fixture.assert_untouched(
        &fixture.foreign,
        "evidence-health --root from a foreign cwd",
    )?;
    // Printed paths use stable `/` separators on Windows (#19665).
    let printed_root = if cfg!(windows) {
        root.replace('\\', "/")
    } else {
        root.to_string()
    };
    assert!(
        stdout.contains(&printed_root),
        "printed paths name the root, got: {stdout}"
    );

    // A relative `--out` is root-relative, as for `check` and `rerun`.
    fixture.run_ok(
        &fixture.foreign,
        &[
            "evidence-health",
            "--root",
            root,
            "--out",
            "out/h.json",
            "--out-md",
            "out/h.md",
        ],
    )?;
    fixture.assert_file("out/h.json")?;
    fixture.assert_file("out/h.md")?;
    fixture.assert_untouched(&fixture.foreign, "evidence-health relative --out")?;

    // From a subdirectory without Cargo.toml and no `--root`: the workspace
    // root is resolved, so the report is not an empty 0-seam one under cwd.
    std::fs::remove_dir_all(fixture.root.join("target"))
        .map_err(|error| format!("clear target: {error}"))?;
    let stdout = fixture.run_ok(&fixture.subdir, &["evidence-health"])?;
    fixture.assert_file("target/ripr/reports/evidence-health.json")?;
    fixture.assert_untouched(&fixture.subdir, "evidence-health from a subdirectory")?;
    let seams = stdout
        .split(" seams")
        .next()
        .and_then(|head| head.rsplit(' ').next())
        .and_then(|count| count.parse::<usize>().ok());
    assert!(
        seams.is_some_and(|count| count > 0),
        "the resolved workspace has seams, headline: {stdout}"
    );
    Ok(())
}

#[test]
fn receipt_write_and_check_share_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-receipt")?;
    let root = fixture.root_text()?;
    let gap = "gap:rust:core:aabbccdd";
    let receipt = "target/ripr/receipts/gap%3Arust%3Acore%3Aaabbccdd.json";
    let write_args = [
        "receipt",
        "write",
        "--gap",
        gap,
        "--verify-command",
        "true",
        "--status",
        "passed",
    ];

    let mut args = write_args.to_vec();
    args.extend(["--root", root]);
    fixture.run_ok(&fixture.foreign, &args)?;
    fixture.assert_file(receipt)?;
    fixture.assert_untouched(&fixture.foreign, "receipt write --root")?;
    fixture.run_ok(
        &fixture.foreign,
        &["receipt", "check", "--root", root, "--gap", gap],
    )?;

    std::fs::remove_dir_all(fixture.root.join("target"))
        .map_err(|error| format!("clear target: {error}"))?;
    fixture.run_ok(&fixture.subdir, &write_args)?;
    fixture.assert_file(receipt)?;
    fixture.assert_untouched(&fixture.subdir, "receipt write from a subdirectory")?;
    fixture.run_ok(&fixture.subdir, &["receipt", "check", "--gap", gap])?;
    fixture.assert_untouched(&fixture.subdir, "receipt check from a subdirectory")?;

    // A relative `--out` is root-relative.
    let mut args = write_args.to_vec();
    args.extend(["--root", root, "--out", "out/receipt.json"]);
    fixture.run_ok(&fixture.foreign, &args)?;
    fixture.assert_file("out/receipt.json")?;
    fixture.assert_untouched(&fixture.foreign, "receipt write relative --out")?;

    // A missing receipt names the root the check read under.
    let output = fixture.run(
        &fixture.foreign,
        &["receipt", "check", "--root", root, "--gap", "gap:none"],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "a missing receipt is refused");
    assert!(
        stderr.contains("ripr receipt write --root"),
        "the next step is root-bound: {stderr}"
    );
    Ok(())
}

#[test]
fn feedback_record_anchors_receipts_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-feedback")?;
    let root = fixture.root_text()?;
    let record = [
        "feedback",
        "record",
        "--snapshot",
        "snap-1",
        "--reason",
        "useful_actionable",
    ];

    let mut args = record.to_vec();
    args.extend(["--root", root]);
    fixture.run_ok(&fixture.foreign, &args)?;
    fixture.assert_untouched(&fixture.foreign, "feedback record --root")?;
    let recorded = |fixture: &Fixture| -> usize {
        std::fs::read_dir(fixture.root.join("target/ripr/feedback"))
            .map(|entries| entries.filter_map(Result::ok).count())
            .unwrap_or(0)
    };
    assert_eq!(recorded(&fixture), 1, "one receipt under the root");

    fixture.run_ok(&fixture.subdir, &record)?;
    fixture.assert_untouched(&fixture.subdir, "feedback record from a subdirectory")?;
    assert_eq!(
        recorded(&fixture),
        1,
        "the same record is reused under the root"
    );

    let stdout = fixture.run_ok(&fixture.subdir, &["feedback", "export"])?;
    assert!(
        stdout.contains("snap-1"),
        "export from a subdirectory reads the root's receipts: {stdout}"
    );
    Ok(())
}

#[test]
fn policy_readiness_anchors_reports_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-policy-readiness")?;
    let root = fixture.root_text()?;

    fixture.run_ok(&fixture.foreign, &["policy", "readiness", "--root", root])?;
    fixture.assert_file("target/ripr/reports/policy-readiness.json")?;
    fixture.assert_file("target/ripr/reports/policy-readiness.md")?;
    fixture.assert_untouched(&fixture.foreign, "policy readiness --root")?;

    std::fs::remove_dir_all(fixture.root.join("target"))
        .map_err(|error| format!("clear target: {error}"))?;
    fixture.run_ok(&fixture.subdir, &["policy", "readiness"])?;
    fixture.assert_file("target/ripr/reports/policy-readiness.json")?;
    fixture.assert_untouched(&fixture.subdir, "policy readiness from a subdirectory")?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "policy",
            "readiness",
            "--root",
            root,
            "--out",
            "out/p.json",
            "--out-md",
            "out/p.md",
        ],
    )?;
    fixture.assert_file("out/p.json")?;
    fixture.assert_untouched(&fixture.foreign, "policy readiness relative --out")?;
    Ok(())
}

#[test]
fn absolute_out_is_unchanged_by_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-absolute-out")?;
    let root = fixture.root_text()?;
    let elsewhere = fixture.foreign.join("abs");
    std::fs::create_dir_all(&elsewhere).map_err(|error| format!("create abs: {error}"))?;
    let json = elsewhere.join("p.json");
    let md = elsewhere.join("p.md");
    let (json_text, md_text) = (
        json.to_str().ok_or("non-UTF-8 path")?,
        md.to_str().ok_or("non-UTF-8 path")?,
    );
    fixture.run_ok(
        &fixture.subdir,
        &[
            "policy",
            "readiness",
            "--out",
            json_text,
            "--out-md",
            md_text,
        ],
    )?;
    assert!(
        json.is_file() && md.is_file(),
        "absolute outputs are written as typed"
    );
    fixture.assert_untouched(&fixture.subdir, "policy readiness absolute --out")?;
    if fixture
        .root
        .join("target/ripr/reports/policy-readiness.json")
        .exists()
    {
        return Err("an absolute --out must not also write the default under the root".into());
    }
    let _ = root;
    Ok(())
}

fn assert_refused_naming(output: &Output, in_flag: &str) -> Result<(), String> {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() || !stderr.contains(&format!("names the same file as {in_flag}")) {
        return Err(format!(
            "expected a refusal naming {in_flag}, got {:?}: {stderr}",
            output.status.code()
        ));
    }
    Ok(())
}

#[test]
fn output_naming_an_input_is_refused_after_anchoring_from_a_subdirectory() -> Result<(), String> {
    let fixture = Fixture::new("root-output-names-input")?;
    // The input is read as typed from the subdirectory; the root-relative
    // `docs/notes/a.json` is the same file.
    let input = fixture.subdir.join("a.json");
    write(&input, "{}\n")?;

    let output = fixture.run(
        &fixture.subdir,
        &[
            "policy",
            "readiness",
            "--gate-decision",
            "a.json",
            "--out",
            "docs/notes/a.json",
        ],
    )?;
    assert_refused_naming(&output, "--gate-decision")?;
    assert_eq!(
        std::fs::read_to_string(&input).map_err(|e| e.to_string())?,
        "{}\n"
    );

    let output = fixture.run(
        &fixture.subdir,
        &[
            "policy",
            "readiness",
            "--previous-readiness",
            "docs/notes/a.json",
            "--out-md",
            "docs/notes/a.json",
        ],
    )?;
    assert_refused_naming(&output, "--previous-readiness")?;

    let output = fixture.run(
        &fixture.subdir,
        &[
            "evidence-health",
            "--mutation-calibration",
            "a.json",
            "--out",
            "docs/notes/a.json",
        ],
    )?;
    assert_refused_naming(&output, "--mutation-calibration")?;
    assert_eq!(
        std::fs::read_to_string(&input).map_err(|e| e.to_string())?,
        "{}\n"
    );

    // A different file with the same typed name is not refused: from the
    // subdirectory `--out a.json` is `<root>/a.json`, not the input.
    // (The empty gate decision is a config_error report, not the refusal.)
    let distinct = fixture.run(
        &fixture.subdir,
        &[
            "policy",
            "readiness",
            "--gate-decision",
            "a.json",
            "--out",
            "a.json",
        ],
    )?;
    let stderr = String::from_utf8_lossy(&distinct.stderr);
    assert!(
        !stderr.contains("names the same file as"),
        "not refused: {stderr}"
    );
    fixture.assert_file("a.json")?;
    Ok(())
}

#[test]
fn rolling_previous_readiness_is_root_anchored_from_a_subdirectory() -> Result<(), String> {
    let fixture = Fixture::new("root-rolling-readiness")?;
    fixture.run_ok(
        &fixture.subdir,
        &["policy", "readiness", "--out", "roll.json"],
    )?;
    fixture.assert_file("roll.json")?;
    let before = std::fs::read_to_string(fixture.root.join("roll.json"))
        .map_err(|error| format!("read roll.json: {error}"))?;
    fixture.run_ok(
        &fixture.subdir,
        &[
            "policy",
            "readiness",
            "--previous-readiness",
            "roll.json",
            "--out",
            "roll.json",
        ],
    )?;
    fixture.assert_untouched(&fixture.subdir, "rolling policy readiness")?;
    let after = std::fs::read_to_string(fixture.root.join("roll.json"))
        .map_err(|error| format!("read roll.json: {error}"))?;
    assert!(
        !before.contains("roll.json") && after.contains("roll.json"),
        "the roll-forward names the previous report: {after}"
    );
    // A cwd-relative read would find no `sub/roll.json` and record the input
    // as missing; the root-anchored read parses the root's report.
    assert!(
        !after.contains("missing_supplied_input") && !after.contains("invalid_input"),
        "the roll-forward read the root's previous report: {after}"
    );
    Ok(())
}

#[test]
fn receipt_check_by_path_does_not_need_the_root() -> Result<(), String> {
    let fixture = Fixture::new("root-receipt-path")?;
    let missing = fixture.base.join("no-such-root");
    let missing_text = missing.to_str().ok_or("non-UTF-8 path")?;
    // `--path` is read as typed; a root that is not used is not validated.
    let output = fixture.run(
        &fixture.foreign,
        &[
            "receipt",
            "check",
            "--path",
            "nope.json",
            "--root",
            missing_text,
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("--root"),
        "the unused root is not consulted: {stderr}"
    );
    // The default location does use it: under `--json` the refusal is the
    // shared envelope on stdout.
    let output = fixture.run(
        &fixture.foreign,
        &[
            "receipt",
            "check",
            "--gap",
            "gap:x",
            "--root",
            missing_text,
            "--json",
        ],
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success() && stdout.contains("\"code\""),
        "a root that cannot be used is the --json refusal envelope: {stdout}"
    );
    Ok(())
}

#[test]
fn report_root_label_matches_what_check_reports() -> Result<(), String> {
    let fixture = Fixture::new("root-label")?;
    // A typed root keeps its spelling; only a walk-up resolution reports the
    // resolved directory, the same value `ripr check --json` reports.
    fixture.run_ok(
        &fixture.subdir,
        &["policy", "readiness", "--root", ".", "--out", "typed.json"],
    )?;
    let typed = std::fs::read_to_string(fixture.subdir.join("typed.json"))
        .map_err(|error| format!("read typed.json: {error}"))?;
    assert!(
        typed.contains("\"root\": \".\""),
        "a typed root keeps its label: {typed}"
    );
    fixture.run_ok(
        &fixture.subdir,
        &["policy", "readiness", "--out", "walked.json"],
    )?;
    let walked = std::fs::read_to_string(fixture.root.join("walked.json"))
        .map_err(|error| format!("read walked.json: {error}"))?;
    let check = fixture.run_ok(&fixture.subdir, &["check", "--mode", "instant", "--json"])?;
    let label = |text: &str| {
        text.lines()
            .find(|line| line.trim_start().starts_with("\"root\":"))
            .map(|line| line.trim().to_string())
    };
    assert!(
        label(&walked).is_some() && label(&walked) == label(&check),
        "readiness root {:?} vs check root {:?}",
        label(&walked),
        label(&check)
    );
    Ok(())
}

/// Assert the report at `relative` under the root names the root.
fn assert_root_field(fixture: &Fixture, relative: &str, root: &str) -> Result<(), String> {
    let path = fixture.root.join(relative);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    let expected = format!("\"root\": {}", serde_json_string(root));
    if text.contains(&expected) {
        Ok(())
    } else {
        Err(format!(
            "{relative} does not carry {expected}: {}",
            text.lines().take(12).collect::<Vec<_>>().join("\n")
        ))
    }
}

fn serde_json_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn policy_report_commands_anchor_outputs_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-policy-family")?;
    let root = fixture.root_text()?;
    let reports = |name: &str| format!("target/ripr/reports/{name}");
    let reports_abs = |name: &str| format!("{root}/target/ripr/reports/{name}");

    fixture.run_ok(&fixture.foreign, &["policy", "readiness", "--root", root])?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "policy",
            "operations",
            "--root",
            root,
            "--policy-readiness",
            &reports_abs("policy-readiness.json"),
        ],
    )?;
    fixture.assert_file(&reports("policy-operations.json"))?;
    fixture.assert_file(&reports("policy-operations.md"))?;
    assert_root_field(&fixture, &reports("policy-operations.json"), root)?;
    fixture.assert_untouched(&fixture.foreign, "policy operations --root")?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "policy",
            "history",
            "--root",
            root,
            "--current",
            &reports_abs("policy-operations.json"),
            "--out-jsonl",
            "history/policy.jsonl",
        ],
    )?;
    fixture.assert_file(&reports("policy-history.json"))?;
    fixture.assert_file(&reports("policy-history.md"))?;
    fixture.assert_file("history/policy.jsonl")?;
    assert_root_field(&fixture, &reports("policy-history.json"), root)?;
    fixture.assert_untouched(&fixture.foreign, "policy history --root")?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "policy",
            "promote",
            "--root",
            root,
            "--to",
            "visible-only",
            "--operations",
            &reports_abs("policy-operations.json"),
        ],
    )?;
    fixture.assert_file(&reports("policy-promotion-visible-only.json"))?;
    assert_root_field(
        &fixture,
        &reports("policy-promotion-visible-only.json"),
        root,
    )?;
    fixture.assert_untouched(&fixture.foreign, "policy promote --root")?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "policy",
            "preview-promote",
            "--root",
            root,
            "--language",
            "typescript",
            "--class",
            "boundary_gap",
        ],
    )?;
    fixture.assert_file(&reports("preview-promotion-typescript-boundary-gap.json"))?;
    assert_root_field(
        &fixture,
        &reports("preview-promotion-typescript-boundary-gap.json"),
        root,
    )?;
    fixture.assert_untouched(&fixture.foreign, "policy preview-promote --root")?;

    fixture.run_ok(
        &fixture.foreign,
        &["policy", "waiver-aging", "--root", root],
    )?;
    fixture.assert_file(&reports("waiver-aging.json"))?;
    assert_root_field(&fixture, &reports("waiver-aging.json"), root)?;
    fixture.assert_untouched(&fixture.foreign, "policy waiver-aging --root")?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "policy",
            "suppression-health",
            "--root",
            root,
            "--out-md",
            "md/health.md",
        ],
    )?;
    fixture.assert_file(&reports("suppression-health.json"))?;
    fixture.assert_file("md/health.md")?;
    fixture.assert_untouched(&fixture.foreign, "policy suppression-health --root")?;

    // Without `--root`, the walk-up root from a subdirectory is used.
    std::fs::remove_dir_all(fixture.root.join("target"))
        .map_err(|error| format!("clear target: {error}"))?;
    fixture.run_ok(&fixture.subdir, &["policy", "waiver-aging"])?;
    fixture.assert_file(&reports("waiver-aging.json"))?;
    fixture.assert_untouched(&fixture.subdir, "policy waiver-aging from a subdirectory")?;
    Ok(())
}

#[test]
fn reports_commands_anchor_outputs_and_default_artifacts_to_the_resolved_root() -> Result<(), String>
{
    let fixture = Fixture::new("root-reports-family")?;
    let root = fixture.root_text()?;

    // An artifact only the root holds: the index must read the root's
    // default artifact directory, not the invocation directory's.
    write(
        &fixture.root.join("target/ripr/reports/start-here.md"),
        "# Start here\n",
    )?;
    fixture.run_ok(&fixture.foreign, &["reports", "index", "--root", root])?;
    fixture.assert_file("target/ripr/reports/index.json")?;
    fixture.assert_file("target/ripr/reports/index.md")?;
    assert_root_field(&fixture, "target/ripr/reports/index.json", root)?;
    fixture.assert_untouched(&fixture.foreign, "reports index --root")?;
    let index = std::fs::read_to_string(fixture.root.join("target/ripr/reports/index.json"))
        .map_err(|error| format!("read index: {error}"))?;
    assert!(
        index.contains("\"entries\": 1,") && index.contains("start-here.md"),
        "the index reads the root's artifacts, not the cwd's: {index}"
    );

    // A typed directory flag stays as typed (read from the cwd).
    let elsewhere = fixture.base.join("typed-reports");
    fixture.run_ok(
        &fixture.foreign,
        &[
            "reports",
            "index",
            "--root",
            root,
            "--reports-dir",
            elsewhere
                .to_str()
                .ok_or_else(|| "typed dir is not UTF-8".to_string())?,
            "--out",
            "idx/typed.json",
            "--out-md",
            "idx/typed.md",
        ],
    )?;
    fixture.assert_file("idx/typed.json")?;
    fixture.assert_untouched(&fixture.foreign, "reports index typed dir and --out")?;

    // gap-ledger: the check JSON is an input read as typed; the ledger lands
    // under the root.
    let check_json = fixture.base.join("check.json");
    let check = fixture.run_ok(&fixture.root, &["check", "--mode", "instant", "--json"])?;
    write(&check_json, &check)?;
    let check_path = check_json
        .to_str()
        .ok_or_else(|| "check path is not UTF-8".to_string())?;
    fixture.run_ok(
        &fixture.foreign,
        &[
            "reports",
            "gap-ledger",
            "--root",
            root,
            "--check-output",
            check_path,
        ],
    )?;
    fixture.assert_file("target/ripr/reports/gap-decision-ledger.json")?;
    fixture.assert_file("target/ripr/reports/gap-decision-ledger.md")?;
    fixture.assert_untouched(&fixture.foreign, "reports gap-ledger --root")?;
    fixture.run_ok(
        &fixture.foreign,
        &[
            "reports",
            "gap-ledger",
            "--root",
            root,
            "--check-output",
            check_path,
            "--out",
            "ledger/g.json",
            "--out-md",
            "ledger/g.md",
        ],
    )?;
    fixture.assert_file("ledger/g.json")?;
    fixture.assert_untouched(&fixture.foreign, "reports gap-ledger relative --out")?;
    Ok(())
}

#[test]
fn pr_comments_plan_and_assistant_loop_proof_anchor_outputs_to_the_resolved_root()
-> Result<(), String> {
    let fixture = Fixture::new("root-pr-assistant")?;
    let root = fixture.root_text()?;
    let guidance = fixture.base.join("guidance.json");
    write(&guidance, "{}\n")?;
    let guidance = guidance
        .to_str()
        .ok_or_else(|| "guidance path is not UTF-8".to_string())?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "pr-comments",
            "plan",
            "--root",
            root,
            "--pr-guidance",
            guidance,
        ],
    )?;
    fixture.assert_file("target/ripr/review/comment-publish-plan.json")?;
    fixture.assert_file("target/ripr/review/comment-publish-plan.md")?;
    assert_root_field(
        &fixture,
        "target/ripr/review/comment-publish-plan.json",
        root,
    )?;
    fixture.assert_untouched(&fixture.foreign, "pr-comments plan --root")?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "assistant-loop",
            "proof",
            "--root",
            root,
            "--pr-guidance",
            guidance,
        ],
    )?;
    fixture.assert_file("target/ripr/reports/test-oracle-assistant-proof.json")?;
    fixture.assert_file("target/ripr/reports/test-oracle-assistant-proof.md")?;
    assert_root_field(
        &fixture,
        "target/ripr/reports/test-oracle-assistant-proof.json",
        root,
    )?;
    fixture.assert_untouched(&fixture.foreign, "assistant-loop proof --root")?;

    fixture.run_ok(
        &fixture.foreign,
        &[
            "pr-comments",
            "plan",
            "--root",
            root,
            "--pr-guidance",
            guidance,
            "--out",
            "plans/p.json",
            "--out-md",
            "plans/p.md",
        ],
    )?;
    fixture.assert_file("plans/p.json")?;
    fixture.assert_untouched(&fixture.foreign, "pr-comments plan relative --out")?;
    Ok(())
}

#[test]
fn rolling_policy_history_reads_and_appends_the_same_root_file() -> Result<(), String> {
    // #18181: `--history X --out-jsonl X` names the run's own rolling history.
    // From a subdirectory both sides resolve under the root, so the second run
    // reads the line the first appended instead of a missing cwd file.
    let fixture = Fixture::new("root-rolling-history")?;
    let root = fixture.root_text()?;
    let current = format!("{root}/target/ripr/reports/policy-operations.json");
    fixture.run_ok(&fixture.subdir, &["policy", "readiness"])?;
    fixture.run_ok(
        &fixture.subdir,
        &[
            "policy",
            "operations",
            "--policy-readiness",
            &format!("{root}/target/ripr/reports/policy-readiness.json"),
        ],
    )?;
    let first = [
        "policy",
        "history",
        "--current",
        current.as_str(),
        "--out-jsonl",
        "roll.jsonl",
    ];
    fixture.run_ok(&fixture.subdir, &first)?;
    fixture.assert_file("roll.jsonl")?;
    let rolling = [
        "policy",
        "history",
        "--current",
        current.as_str(),
        "--history",
        // A `./` spelling still names the same rolling file.
        "./roll.jsonl",
        "--out-jsonl",
        "roll.jsonl",
    ];
    fixture.run_ok(&fixture.subdir, &rolling)?;
    fixture.assert_untouched(&fixture.subdir, "rolling policy history")?;
    let lines = std::fs::read_to_string(fixture.root.join("roll.jsonl"))
        .map_err(|error| format!("read roll.jsonl: {error}"))?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    assert_eq!(lines, 2, "the rolling run appends to the file it read");
    let report =
        std::fs::read_to_string(fixture.root.join("target/ripr/reports/policy-history.json"))
            .map_err(|error| format!("read policy-history.json: {error}"))?;
    // A cwd-relative read would find no `docs/notes/roll.jsonl` and record the
    // history input as missing.
    let report: serde_json::Value = serde_json::from_str(&report)
        .map_err(|error| format!("parse policy-history.json: {error}"))?;
    let history_status = report["input_artifacts"]
        .as_array()
        .and_then(|inputs| {
            inputs
                .iter()
                .find(|input| input["kind"] == "policy_history_jsonl")
        })
        .and_then(|input| input["status"].as_str())
        .ok_or_else(|| format!("no policy_history_jsonl input: {report}"))?;
    assert_eq!(
        history_status, "read",
        "the rolling run read the root's history, not a missing cwd file: {report}"
    );
    Ok(())
}

/// The label-only commands (#18181) anchor `--out`/`--out-md` first and only
/// then compare them with the inputs, so from a subdirectory the root-relative
/// `docs/notes/a.json` is refused as the typed input `a.json`, and the input
/// is left intact.
#[test]
fn label_only_commands_refuse_an_output_naming_an_input_after_anchoring() -> Result<(), String> {
    let fixture = Fixture::new("root-label-output-names-input")?;
    let input = fixture.subdir.join("a.json");
    write(&input, "{}\n")?;
    let cases: [(&[&str], &str); 6] = [
        (
            &["policy", "operations", "--policy-readiness", "a.json"],
            "--policy-readiness",
        ),
        (
            &[
                "policy",
                "promote",
                "--to",
                "visible-only",
                "--operations",
                "a.json",
            ],
            "--operations",
        ),
        (
            &["policy", "waiver-aging", "--ledger", "a.json"],
            "--ledger",
        ),
        (
            &["reports", "gap-ledger", "--records", "a.json"],
            "--records",
        ),
        (
            &["pr-comments", "plan", "--pr-guidance", "a.json"],
            "--pr-guidance",
        ),
        (
            &["assistant-loop", "proof", "--before", "a.json"],
            "--before",
        ),
    ];
    for (command, in_flag) in cases {
        let mut args = command.to_vec();
        args.extend(["--out", "docs/notes/a.json"]);
        let output = fixture.run(&fixture.subdir, &args)?;
        assert_refused_naming(&output, in_flag).map_err(|error| format!("{args:?}: {error}"))?;
        assert_eq!(
            std::fs::read_to_string(&input).map_err(|e| e.to_string())?,
            "{}\n",
            "{args:?} must leave the input intact"
        );
    }
    Ok(())
}

/// A minimal policy-operations input, enough for `--out-jsonl` to append.
const HISTORY_CURRENT: &str = r#"{"schema_version":"0.1","kind":"policy_operations","current_policy_ceiling":"advisory_only"}"#;

/// The `commit` values a `policy history` run stored: the report's current
/// snapshot, its example append record and the appended JSONL line.
fn stored_history_commits(dir: &Path) -> Result<[String; 3], String> {
    let read = |name: &str| {
        let text = std::fs::read_to_string(dir.join(name))
            .map_err(|error| format!("read {name}: {error}"))?;
        serde_json::from_str::<serde_json::Value>(&text)
            .map_err(|error| format!("parse {name}: {error}: {text}"))
    };
    let report = read("history.json")?;
    let line = read("history.jsonl")?;
    Ok([
        &report["current"]["commit"],
        &report["example_append_record"]["commit"],
        &line["commit"],
    ]
    .map(|value| value.as_str().unwrap_or("<not a string>").to_string()))
}

fn history_args<'a>(root: &'a str, commit: &'a str) -> [&'a str; 14] {
    [
        "policy",
        "history",
        "--root",
        root,
        "--current",
        "current.json",
        "--commit",
        commit,
        "--out",
        "history.json",
        "--out-md",
        "history.md",
        "--out-jsonl",
        "history.jsonl",
    ]
}

#[test]
fn policy_history_records_the_commit_id_a_revision_names() -> Result<(), String> {
    // #20553: a stored `HEAD` names a different revision when read later.
    let fixture = Fixture::new("history-commit-resolved")?;
    let root = fixture.root_text()?;
    let head = std::fs::read_to_string(fixture.root.join(".git/refs/heads/main"))
        .map_err(|error| format!("read main ref: {error}"))?
        .trim()
        .to_string();
    run_git(&fixture.root, &["tag", "-a", "v1", "-m", "v1"])?;
    write(&fixture.foreign.join("current.json"), HISTORY_CURRENT)?;
    let short = head.get(..10).ok_or_else(|| format!("short id: {head}"))?;

    for revision in ["HEAD", "main", "v1", short, head.as_str()] {
        remove_if_present(&fixture.root.join("history.jsonl"))?;
        // From a foreign directory, so the value resolves at `--root`.
        fixture.run_ok(&fixture.foreign, &history_args(root, revision))?;
        let stored = stored_history_commits(&fixture.root)?;
        assert_eq!(
            stored,
            [head.clone(), head.clone(), head.clone()],
            "--commit {revision}"
        );
    }
    Ok(())
}

#[test]
fn policy_history_refuses_a_revision_that_names_no_commit() -> Result<(), String> {
    let fixture = Fixture::new("history-commit-refused")?;
    let root = fixture.root_text()?;
    write(&fixture.foreign.join("current.json"), HISTORY_CURRENT)?;

    for revision in ["no-such-ref", "1111111", "HEAD^{tree}", "-x"] {
        let output = fixture.run(&fixture.foreign, &history_args(root, revision))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{revision}: {stderr}");
        assert!(
            stderr.contains(&format!("--commit `{revision}` does not name a commit"))
                && stderr.contains("pass a commit id or a ref that exists"),
            "{revision}: {stderr}"
        );
        for written in ["history.json", "history.md", "history.jsonl"] {
            assert!(
                !fixture.root.join(written).exists(),
                "{revision}: a refused run wrote {written}"
            );
        }
    }
    Ok(())
}

#[test]
fn policy_history_keeps_a_full_commit_id_the_checkout_does_not_hold() -> Result<(), String> {
    // A shallow CI checkout may not hold the commit it is asked to record.
    let fixture = Fixture::new("history-commit-absent")?;
    let root = fixture.root_text()?;
    write(&fixture.foreign.join("current.json"), HISTORY_CURRENT)?;

    for id in ["1".repeat(40), "ABCDEF0123".repeat(4), "a".repeat(64)] {
        remove_if_present(&fixture.root.join("history.jsonl"))?;
        fixture.run_ok(&fixture.foreign, &history_args(root, &id))?;
        assert_eq!(
            stored_history_commits(&fixture.root)?,
            [id.clone(), id.clone(), id.clone()]
        );
    }
    Ok(())
}

#[test]
fn policy_history_refuses_a_full_id_of_an_object_that_is_not_a_commit() -> Result<(), String> {
    let fixture = Fixture::new("history-commit-object")?;
    let root = fixture.root_text()?;
    write(&fixture.foreign.join("current.json"), HISTORY_CURRENT)?;
    // Lightweight tags give the tree and blob ids a file to be read from.
    run_git(&fixture.root, &["tag", "tree-id", "HEAD^{tree}"])?;
    run_git(&fixture.root, &["tag", "blob-id", "HEAD:Cargo.toml"])?;

    for name in ["tree-id", "blob-id"] {
        let id = std::fs::read_to_string(fixture.root.join(".git/refs/tags").join(name))
            .map_err(|error| format!("read {name}: {error}"))?
            .trim()
            .to_string();
        let output = fixture.run(&fixture.foreign, &history_args(root, &id))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{name}: {stderr}");
        assert!(
            stderr.contains(&format!("--commit `{id}` names an object"))
                && stderr.contains("is not a commit; pass a commit id"),
            "{name}: {stderr}"
        );
        assert!(!fixture.root.join("history.json").exists(), "{name}");
    }
    Ok(())
}

#[test]
fn policy_history_without_a_work_tree_keeps_only_a_full_commit_id() -> Result<(), String> {
    let fixture = Fixture::new("history-commit-no-git")?;
    // Test temp directories may sit inside this checkout; the ceiling stops
    // Git from discovering it above the plain directory.
    let base = std::fs::canonicalize(&fixture.base)
        .map_err(|error| format!("canonicalize fixture: {error}"))?;
    let ceiling = base
        .to_str()
        .ok_or_else(|| "fixture base is not UTF-8".to_string())?;
    let env = [("GIT_CEILING_DIRECTORIES", ceiling)];
    let plain = base.join("elsewhere");
    write(&plain.join("current.json"), HISTORY_CURRENT)?;
    let run = |commit: &str| {
        run_command_with_env(
            env!("CARGO_BIN_EXE_ripr"),
            &plain,
            &history_args(".", commit),
            &env,
        )
        .map_err(|error| format!("run ripr: {error}"))
    };

    for revision in ["HEAD", "abc123"] {
        let output = run(revision)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{revision}: {stderr}");
        assert!(
            stderr.contains("Git could not read a repository")
                && stderr.contains("not a git repository")
                && stderr.contains("pass the full 40- or 64-character commit id"),
            "{revision}: {stderr}"
        );
        assert!(!plain.join("history.json").exists(), "{revision}");
    }
    for id in ["1".repeat(40), "a".repeat(64)] {
        remove_if_present(&plain.join("history.jsonl"))?;
        let output = run(&id)?;
        assert!(
            output.status.success(),
            "{id}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            stored_history_commits(&plain)?,
            [id.clone(), id.clone(), id.clone()]
        );
    }
    Ok(())
}

#[test]
fn policy_history_names_a_missing_git_and_keeps_a_full_id() -> Result<(), String> {
    let fixture = Fixture::new("history-commit-no-program")?;
    let root = fixture.root_text()?;
    write(&fixture.foreign.join("current.json"), HISTORY_CURRENT)?;
    let run = |commit: &str| {
        run_command_with_env(
            env!("CARGO_BIN_EXE_ripr"),
            &fixture.foreign,
            &history_args(root, commit),
            &[("PATH", "/nonexistent")],
        )
        .map_err(|error| format!("run ripr: {error}"))
    };

    let output = run("HEAD")?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("git was not found on PATH; install git")
            && stderr.contains("pass the full 40- or 64-character commit id")
            && !stderr.contains("--diff"),
        "{stderr}"
    );
    assert!(!fixture.root.join("history.json").exists());

    let id = "1".repeat(40);
    let output = run(&id)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        stored_history_commits(&fixture.root)?,
        [id.clone(), id.clone(), id.clone()]
    );
    Ok(())
}

#[test]
fn policy_history_resolves_a_spelling_before_asking_for_its_commit() -> Result<(), String> {
    let fixture = Fixture::new("history-commit-spelling")?;
    let root = fixture.root_text()?;
    write(&fixture.foreign.join("current.json"), HISTORY_CURRENT)?;
    // Appending `^{commit}` to `HEAD:a` would name the second file's blob.
    write(&fixture.root.join("a"), "one\n")?;
    write(&fixture.root.join("a^{commit}"), "two\n")?;
    run_git(&fixture.root, &["add", "-A"])?;
    run_git(&fixture.root, &["commit", "-q", "-m", "spelled files"])?;
    let head = std::fs::read_to_string(fixture.root.join(".git/refs/heads/main"))
        .map_err(|error| format!("read main ref: {error}"))?
        .trim()
        .to_string();

    let output = fixture.run(&fixture.foreign, &history_args(root, "HEAD:a"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("--commit `HEAD:a` does not name a commit"),
        "{stderr}"
    );
    assert!(!fixture.root.join("history.json").exists());

    fixture.run_ok(&fixture.foreign, &history_args(root, ":/spelled"))?;
    assert_eq!(
        stored_history_commits(&fixture.root)?,
        [head.clone(), head.clone(), head.clone()]
    );
    Ok(())
}

#[test]
fn policy_history_says_a_shallow_checkout_may_miss_the_revision() -> Result<(), String> {
    let fixture = Fixture::new("history-commit-shallow")?;
    write(&fixture.foreign.join("current.json"), HISTORY_CURRENT)?;
    run_git(
        &fixture.root,
        &["commit", "-q", "--allow-empty", "-m", "two"],
    )?;
    let source = fixture.root_text()?.replace('\\', "/");
    let source = format!("file:///{}", source.trim_start_matches('/'));
    run_git(
        &fixture.base,
        &["clone", "-q", "--depth", "1", &source, "shallow"],
    )?;
    let shallow = fixture.base.join("shallow");
    let shallow = shallow
        .to_str()
        .ok_or_else(|| "shallow path is not UTF-8".to_string())?;

    for (root, expected) in [(shallow, true), (fixture.root_text()?, false)] {
        let output = fixture.run(&fixture.foreign, &history_args(root, "HEAD~5"))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert_eq!(
            stderr.contains("this checkout is shallow"),
            expected,
            "{root}: {stderr}"
        );
    }
    Ok(())
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("remove {}: {error}", path.display()))
        }
        _ => Ok(()),
    }
}
