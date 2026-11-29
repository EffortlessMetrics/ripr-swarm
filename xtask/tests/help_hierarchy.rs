//! Rendered contract for the progressively disclosed xtask help surface (#3502).
//!
//! These tests exercise the built binary rather than matching help source text,
//! so parser and dispatch routing are part of the contract.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/xtask_bin.rs"]
mod xtask_bin;

fn run_xtask(args: &[&str]) -> Result<Output, String> {
    xtask_bin::output(|command| {
        command.args(args);
    })
    .map_err(|error| format!("failed to run xtask {args:?}: {error}"))
}

fn rendered_help(args: &[&str]) -> Result<String, String> {
    let output = run_xtask(args)?;
    if !output.status.success() {
        return Err(format!(
            "xtask {args:?} failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|error| format!("xtask {args:?} emitted non-UTF-8 stdout: {error}"))
}

fn rendered_error(args: &[&str]) -> Result<String, String> {
    let output = run_xtask(args)?;
    if output.status.success() {
        return Err(format!("xtask {args:?} unexpectedly succeeded"));
    }
    Ok(format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "xtask-help-{label}-{}-{}",
            std::process::id(),
            NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path)
            .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_xtask_in(cwd: &Path, args: &[&str]) -> Result<Output, String> {
    xtask_bin::output(|command| {
        command.args(args).current_dir(cwd);
    })
}

fn rendered_help_in(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let output = run_xtask_in(cwd, args)?;
    if !output.status.success() {
        return Err(format!(
            "xtask {args:?} failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|error| format!("xtask {args:?} emitted non-UTF-8 stdout: {error}"))
}

fn workspace_version() -> Result<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| "xtask manifest must have a repository parent".to_string())?;
    let manifest = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|error| format!("cannot read workspace Cargo.toml: {error}"))?;
    let mut in_workspace_package = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed == "[workspace.package]" {
            in_workspace_package = true;
            continue;
        }
        if trimmed.starts_with('[') {
            in_workspace_package = false;
        }
        if in_workspace_package && trimmed.starts_with("version") {
            let (_, value) = trimmed
                .split_once('=')
                .ok_or_else(|| "workspace version line must contain `=`".to_string())?;
            return Ok(value.trim().trim_matches('"').to_string());
        }
    }
    Err("workspace Cargo.toml missing workspace.package.version".to_string())
}

#[test]
fn default_help_routes_through_the_bounded_contributor_path() -> Result<(), String> {
    let mut rendered = Vec::new();
    let variants: &[&[&str]] = &[&[], &["help"], &["--help"], &["-h"]];
    for args in variants {
        let stdout = normalized(&rendered_help(args)?);
        for needle in [
            "cargo xtask doctor",
            "cargo xtask first-pr",
            "cargo xtask pr-ready",
            "cargo xtask check-pr",
            "cargo xtask cockpit",
            "cargo xtask help --all",
        ] {
            if !stdout.contains(needle) {
                return Err(format!(
                    "default help for {args:?} lost the route `{needle}`\nstdout:\n{stdout}"
                ));
            }
        }
        if stdout.contains("xtask commands:") || stdout.contains("check-static-language [CI]") {
            return Err(format!(
                "default help for {args:?} expanded into the exhaustive command reference\nstdout:\n{stdout}"
            ));
        }
        rendered.push(stdout);
    }

    if rendered.windows(2).any(|pair| pair[0] != pair[1]) {
        return Err("bare, help, --help, and -h rendered different start screens".to_string());
    }
    Ok(())
}

#[test]
fn exhaustive_help_preserves_the_ci_marked_command_catalog() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["help", "--all"])?);
    for needle in [
        "xtask commands:",
        "check-static-language [CI]",
        "goldens check [CI]",
        "Unmarked commands are advisory or local-only.",
        "`cargo xtask help` for common starting points",
    ] {
        if !stdout.contains(needle) {
            return Err(format!(
                "exhaustive help lost `{needle}`\nstdout:\n{stdout}"
            ));
        }
    }
    if stdout.contains("check-supply-chain [CI]") {
        return Err(
            "exhaustive help marked advisory check-supply-chain as CI-enforced".to_string(),
        );
    }
    Ok(())
}

#[test]
fn command_help_keeps_mutability_and_enforcement_details() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["help", "check-pr"])?);
    for needle in [
        "Usage: cargo xtask check-pr",
        "Mutability:",
        "Writes:",
        "Judgment required:",
        "CI enforced:",
        "Notes:",
        "cargo xtask help --all",
    ] {
        if !stdout.contains(needle) {
            return Err(format!(
                "per-command help lost `{needle}`\nstdout:\n{stdout}"
            ));
        }
    }
    Ok(())
}

#[test]
fn known_command_help_exits_zero_without_executing_command_bodies() -> Result<(), String> {
    let temp = TempDir::new("receipt-guard")?;
    let receipt_dir = temp.path().join("target/package");
    fs::create_dir_all(&receipt_dir)
        .map_err(|error| format!("cannot create {}: {error}", receipt_dir.display()))?;
    let receipt = receipt_dir.join("publish-receipt.json");
    fs::write(&receipt, b"seeded publish receipt")
        .map_err(|error| format!("cannot write {}: {error}", receipt.display()))?;

    let cases: &[(&[&str], &str)] = &[
        (
            &["release-github-transaction-plan", "--help"],
            "Usage: cargo xtask release-github-transaction-plan",
        ),
        (
            &["release-control", "-h"],
            "Usage: cargo xtask release-control",
        ),
        (
            &["publish-dry-run", "--help"],
            "Usage: cargo xtask publish-dry-run",
        ),
    ];
    for (args, usage) in cases {
        let stdout = normalized(&rendered_help_in(temp.path(), args)?);
        if !stdout.contains(usage) {
            return Err(format!("xtask {args:?} lost `{usage}`\nstdout:\n{stdout}"));
        }
    }

    for args in [
        &["publish-dry-run", "--bogus"][..],
        &["publish-precheck", "--bogus"][..],
    ] {
        let output = run_xtask_in(temp.path(), args)?;
        if output.status.success() {
            return Err(format!(
                "xtask {args:?} unexpectedly succeeded\nstdout:\n{}",
                String::from_utf8_lossy(&output.stdout)
            ));
        }
        let rendered = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let command = args.join(" ");
        if !rendered.contains(&format!("unknown xtask command `{command}`")) {
            return Err(format!(
                "xtask {args:?} did not reject its trailing input as unknown\noutput:\n{rendered}"
            ));
        }
    }

    let receipt_after = fs::read(&receipt)
        .map_err(|error| format!("publish receipt was removed or unreadable: {error}"))?;
    if receipt_after.as_slice() != b"seeded publish receipt" {
        return Err(
            "publish help or invalid trailing input changed the seeded publish receipt".to_string(),
        );
    }
    let target_entries = fs::read_dir(temp.path().join("target"))
        .map_err(|error| format!("cannot read fixture target directory: {error}"))?;
    for entry in target_entries {
        let entry =
            entry.map_err(|error| format!("cannot inspect fixture target entry: {error}"))?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("ripr-publish-rehearsal-")
        {
            return Err(format!(
                "publish help or invalid trailing input created rehearsal stage {}",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

#[test]
fn version_introspection_is_global_and_command_suffixes_render_help() -> Result<(), String> {
    let expected = workspace_version()?;
    for args in [&["--version"][..], &["-V"][..], &["version"][..]] {
        let stdout = rendered_help(args)?;
        if stdout != format!("xtask {expected}\n") {
            return Err(format!(
                "xtask {args:?} rendered `{stdout}`, expected workspace version `{expected}`"
            ));
        }
    }

    for command in ["doctor", "check-pr", "commands"] {
        let stdout = normalized(&rendered_help(&[command, "--version"])?);
        let usage = format!("Usage: cargo xtask {command}");
        if !stdout.contains(&usage) {
            return Err(format!(
                "xtask {command} --version lost `{usage}`\nstdout:\n{stdout}"
            ));
        }
    }
    Ok(())
}

#[test]
fn check_fast_is_discoverable_with_its_local_proof_boundary() -> Result<(), String> {
    let exhaustive = normalized(&rendered_help(&["help", "--all"])?);
    let occurrences = exhaustive
        .split_whitespace()
        .filter(|word| *word == "check-fast")
        .count();
    if occurrences != 1 {
        return Err(format!(
            "exhaustive help lists check-fast {occurrences} times instead of once\nstdout:\n{exhaustive}"
        ));
    }
    if exhaustive.contains("check-fast [CI]") {
        return Err("local check-fast was marked as CI-enforced".to_string());
    }

    let detail = normalized(&rendered_help(&["help", "check-fast"])?);
    for needle in [
        "Usage: cargo xtask check-fast",
        "Mutability: non_mutating_check",
        "target/ripr/reports/check-fast.md",
        "target/ripr/reports/check-fast-selector.md",
        "Judgment required: false",
        "CI enforced: false",
        "committed origin/main...HEAD",
        "live worktree",
        "unstaged, staged, or untracked",
        "git fetch origin main",
        "builds xtask",
        "workspace/all-target Clippy",
        "does not replace precommit or required hosted CI",
    ] {
        if !detail.contains(needle) {
            return Err(format!(
                "check-fast help lost `{needle}`\nstdout:\n{detail}"
            ));
        }
    }
    Ok(())
}

#[test]
fn unknown_and_retired_commands_route_to_exhaustive_help() -> Result<(), String> {
    for command in ["chek-pr", "goals"] {
        let stderr = normalized(&rendered_error(&[command])?);
        if !stderr.contains("cargo xtask help --all") {
            return Err(format!(
                "unknown route for `{command}` lost exhaustive help guidance\noutput:\n{stderr}"
            ));
        }
        if stderr.contains("`cargo xtask help` for the full list") {
            return Err(format!(
                "unknown route for `{command}` still points at bounded help as the full list\noutput:\n{stderr}"
            ));
        }
    }

    let stderr = normalized(&rendered_error(&["help", "chek-pr"])?);
    if !stderr.contains("cargo xtask help --all")
        || stderr.contains("`cargo xtask help` for the full list")
    {
        return Err(format!(
            "unknown help target lost exhaustive help guidance\noutput:\n{stderr}"
        ));
    }
    Ok(())
}
