//! #20288 (RIPR-SPEC-0348 Rule 4): a private item renamed in one file keeps
//! its probe when another file of the crate still spells the old name. A
//! glob import there can turn a constant pattern into a catch-all, or send a
//! call to the prelude, with the build still green. Each case is a real Git
//! commit pair read through `check_workspace`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .map_err(|error| format!("git {args:?} did not start: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// The (head-side line, expression) of every finding for the commit that
/// turns `before` into `after`, beside an unchanged `src/c.rs`.
fn git_probes(before: &str, after: &str, child: &str) -> Result<Vec<(usize, String)>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-rename-other-file-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let root = &repo.root;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    // `create_dir` refuses a path that already exists, so a directory or
    // link someone else placed under the shared temp dir is never written.
    std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
    std::fs::create_dir(root).map_err(|error| format!("create {}: {error}", root.display()))?;
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    write(
        "Cargo.toml",
        "[package]\nname = \"rename-other-file\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", before)?;
    write("src/c.rs", child)?;
    git(root, &["init", "-q"])?;
    git(root, &["config", "core.autocrlf", "false"])?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-q", "-m", "before"])?;
    write("src/lib.rs", after)?;
    git(root, &["commit", "-q", "-a", "-m", "after"])?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: Some("HEAD~1".to_string()),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let mut lines = output
        .findings
        .iter()
        .map(|finding| {
            (
                finding.probe.location.line,
                finding.probe.expression.clone(),
            )
        })
        .collect::<Vec<_>>();
    lines.sort();
    Ok(lines)
}

fn probed(probes: &[(usize, String)], line: usize) -> bool {
    probes.iter().any(|(probed, _)| *probed == line)
}

/// Repro 1: `OLD` in the unchanged child's `match` now binds any value.
#[test]
fn a_constant_the_child_still_matches_on_keeps_its_probe() -> Result<(), String> {
    let before = "mod c;\nconst OLD: u8 = 1;\npub fn run() -> u8 {\n    c::f(7)\n}\n";
    let child = "use super::*;\npub fn f(x: u8) -> u8 {\n    match x {\n        OLD => 1,\n        _ => 0,\n    }\n}\n";
    let probes = git_probes(before, &before.replace("OLD", "NEW"), child)?;
    if !probed(&probes, 2) {
        return Err(format!(
            "the renamed constant is still matched by name in c.rs: {probes:?}"
        ));
    }
    Ok(())
}

/// Repro 2: the unchanged child's `drop(3)` now reaches the prelude's `drop`.
#[test]
fn a_function_the_child_still_calls_keeps_its_probe() -> Result<(), String> {
    let before =
        "mod c;\nfn drop<T>(_x: T) -> u8 {\n    1\n}\npub fn run() -> usize {\n    c::g()\n}\n";
    let child = "use super::*;\npub fn g() -> usize {\n    std::mem::size_of_val(&drop(3))\n}\n";
    let probes = git_probes(
        before,
        &before.replace("fn drop<T>", "fn discard<T>"),
        child,
    )?;
    if !probed(&probes, 2) {
        return Err(format!("c.rs still calls drop by name: {probes:?}"));
    }
    Ok(())
}

/// Control: the same renames beside a child that spells neither name seed
/// no probe, as #14760 reads them.
#[test]
fn a_rename_no_other_file_spells_still_seeds_no_probe() -> Result<(), String> {
    let child = "pub fn f(x: u8) -> u8 {\n    x\n}\n";
    let before = "mod c;\nconst OLD: u8 = 1;\npub fn run() -> u8 {\n    c::f(OLD)\n}\n";
    let probes = git_probes(before, &before.replace("OLD", "NEW"), child)?;
    if !probes.is_empty() {
        return Err(format!("an established rename seeds no probe: {probes:?}"));
    }
    Ok(())
}
