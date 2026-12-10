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
    assert!(
        stdout.contains(root),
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

/// #18180: the policy-artifact commands (`baseline`, `zero status`,
/// `pr-ledger record`, `plus`) resolve `--root` like `check` and write their
/// default and relative outputs under it, never under the invocation
/// directory. Inputs are absolute here so the invocation directory stays empty.
#[test]
fn policy_artifact_commands_anchor_outputs_to_the_resolved_root() -> Result<(), String> {
    let fixture = Fixture::new("root-policy-artifacts")?;
    let root = fixture.root_text()?.to_string();
    let inputs = fixture.base.join("inputs");
    let gate = inputs.join("gate.json");
    write(&gate, r#"{"schema_version":"0.1","decisions":[]}"#)?;
    let ledger = inputs.join("missing-gap-ledger.json");
    let text = |path: &Path| -> Result<String, String> {
        path.to_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{} is not UTF-8", path.display()))
    };
    let gate = text(&gate)?;
    let foreign = fixture.foreign.clone();

    fixture.run_ok(
        &foreign,
        &["baseline", "create", "--root", &root, "--from", &gate],
    )?;
    fixture.assert_file(".ripr/gate-baseline.json")?;
    let baseline = text(&fixture.root.join(".ripr/gate-baseline.json"))?;

    fixture.run_ok(
        &foreign,
        &[
            "baseline",
            "diff",
            "--root",
            &root,
            "--baseline",
            &baseline,
            "--current",
            &gate,
        ],
    )?;
    fixture.assert_file("target/ripr/reports/baseline-debt-delta.json")?;
    fixture.assert_file("target/ripr/reports/baseline-debt-delta.md")?;
    let delta = text(
        &fixture
            .root
            .join("target/ripr/reports/baseline-debt-delta.json"),
    )?;

    // A relative `--out` is root-relative too.
    fixture.run_ok(
        &foreign,
        &[
            "baseline",
            "diff",
            "--root",
            &root,
            "--baseline",
            &baseline,
            "--current",
            &gate,
            "--out",
            "out/delta.json",
            "--out-md",
            "out/delta.md",
        ],
    )?;
    fixture.assert_file("out/delta.json")?;
    fixture.assert_file("out/delta.md")?;

    // `baseline update` rewrites the ledger in place: a relative `--baseline`
    // names the root's file, the one `baseline create` wrote.
    fixture.run_ok(
        &foreign,
        &[
            "baseline",
            "update",
            "--root",
            &root,
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            &gate,
            "--remove-resolved",
        ],
    )?;

    fixture.run_ok(
        &foreign,
        &["zero", "status", "--root", &root, "--delta", &delta],
    )?;
    fixture.assert_file("target/ripr/reports/ripr-zero-status.json")?;
    fixture.assert_file("target/ripr/reports/ripr-zero-status.md")?;

    fixture.run_ok(
        &foreign,
        &[
            "pr-ledger",
            "record",
            "--root",
            &root,
            "--pr-number",
            "1",
            "--base",
            "aaaa",
            "--head",
            "bbbb",
            "--gate",
            &gate,
            "--out-jsonl",
            "target/ripr/reports/pr-ledger.jsonl",
        ],
    )?;
    fixture.assert_file("target/ripr/reports/pr-evidence-ledger.json")?;
    fixture.assert_file("target/ripr/reports/pr-evidence-ledger.md")?;
    fixture.assert_file("target/ripr/reports/pr-ledger.jsonl")?;

    // A missing artifact still writes the indeterminate receipt; it must land
    // under the root.
    let plus = fixture.run(
        &foreign,
        &["plus", "--root", &root, "--gap-ledger", &text(&ledger)?],
    )?;
    assert_eq!(
        plus.status.code(),
        Some(2),
        "plus on a missing ledger exits 2"
    );
    fixture.assert_file("target/ripr/reports/ripr-plus.json")?;
    let plus_stdout = String::from_utf8_lossy(&plus.stdout);
    assert!(
        plus_stdout.contains(&root.replace('\\', "/")) || plus_stdout.contains(&root),
        "plus names the receipt under the root, got: {plus_stdout}"
    );
    fixture.assert_untouched(&foreign, "policy artifact commands with --root")?;

    // From a subdirectory without `--root`, the workspace root is resolved
    // and named on stderr.
    std::fs::remove_file(
        fixture
            .root
            .join("target/ripr/reports/ripr-zero-status.json"),
    )
    .map_err(|error| format!("clear zero status: {error}"))?;
    let from_subdir = fixture.run(&fixture.subdir, &["zero", "status", "--delta", &delta])?;
    let stderr = String::from_utf8_lossy(&from_subdir.stderr);
    assert!(
        from_subdir.status.success(),
        "zero status from a subdirectory failed: {stderr}"
    );
    assert!(
        stderr.contains("resolved workspace root to"),
        "the resolved root is disclosed on stderr, got: {stderr}"
    );
    fixture.assert_file("target/ripr/reports/ripr-zero-status.json")?;
    fixture.assert_untouched(&fixture.subdir, "zero status from a subdirectory")?;
    Ok(())
}
