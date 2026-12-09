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
    assert!(
        !stdout.contains("0 seams"),
        "the resolved workspace has seams: {stdout}"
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
