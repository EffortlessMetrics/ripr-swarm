//! Rendered contract for the progressively disclosed xtask help surface (#3502).
//!
//! These tests exercise the built binary rather than matching help source text,
//! so parser and dispatch routing are part of the contract.

use std::process::Output;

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

fn run_xtask_in(root: &std::path::Path, args: &[&str]) -> Result<Output, String> {
    xtask_bin::output(|command| {
        command.args(args).current_dir(root);
    })
    .map_err(|error| format!("failed to run xtask {args:?}: {error}"))
}

fn unique_test_root(name: &str) -> Result<std::path::PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("xtask-help-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(root)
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
fn lone_meta_flags_render_command_help_without_dispatching_the_body() -> Result<(), String> {
    let root = unique_test_root("meta-help")?;
    for args in [
        &["release-github-transaction-plan", "--help"][..],
        &["release-crates-io-transaction-rehearse", "-h"][..],
        &["check-fast", "--version"][..],
        &["publish-dry-run", "--help"][..],
        &["publish-precheck", "--help"][..],
        &["version", "--help"][..],
    ] {
        let output = run_xtask_in(&root, args)?;
        if !output.status.success() {
            return Err(format!(
                "xtask {args:?} failed\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let stdout = normalized(
            &String::from_utf8(output.stdout)
                .map_err(|error| format!("xtask {args:?} emitted non-UTF-8 stdout: {error}"))?,
        );
        let usage = format!("Usage: cargo xtask {}", args[0]);
        if !stdout.contains(&usage) {
            return Err(format!(
                "xtask {args:?} did not render its command help\nstdout:\n{stdout}"
            ));
        }
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

fn workspace_version() -> Result<&'static str, String> {
    let mut in_workspace_package = false;
    for line in include_str!("../../Cargo.toml").lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_workspace_package = trimmed == "[workspace.package]";
            continue;
        }
        if !in_workspace_package {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() == "version" {
            let version = value.trim().trim_matches('"');
            if version.is_empty() {
                return Err("workspace version is empty".to_string());
            }
            return Ok(version);
        }
    }
    Err("workspace package version missing from Cargo.toml".to_string())
}

#[test]
fn top_level_version_prints_the_workspace_release_version() -> Result<(), String> {
    let expected = format!("xtask {}", workspace_version()?);
    for args in [&["--version"][..], &["-V"][..], &["version"][..]] {
        let output = run_xtask(args)?;
        if !output.status.success() {
            return Err(format!(
                "xtask {args:?} failed\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let stdout = String::from_utf8(output.stdout)
            .map_err(|error| format!("xtask {args:?} emitted non-UTF-8 stdout: {error}"))?;
        if stdout.trim_end() != expected {
            return Err(format!(
                "xtask {args:?} printed {stdout:?}, expected {expected:?}"
            ));
        }
        if !output.stderr.is_empty() {
            return Err(format!(
                "xtask {args:?} wrote stderr: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    Ok(())
}

#[test]
fn publish_dry_run_meta_and_invalid_suffix_preserve_the_publish_receipt() -> Result<(), String> {
    let root = unique_test_root("publish-receipt")?;
    let receipt_dir = root.join("target").join("package");
    std::fs::create_dir_all(&receipt_dir).map_err(|error| error.to_string())?;
    let receipt = receipt_dir.join("publish-receipt.json");
    for (args, should_succeed) in [
        (&["publish-dry-run", "--help"][..], true),
        (&["publish-dry-run", "-h"][..], true),
        (&["publish-dry-run", "junk"][..], false),
    ] {
        std::fs::write(&receipt, b"sentinel-receipt\n").map_err(|error| error.to_string())?;
        let output = run_xtask_in(&root, args)?;
        if output.status.success() != should_succeed {
            return Err(format!(
                "xtask {args:?} success={}\nstdout:\n{}\nstderr:\n{}",
                output.status.success(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let retained = std::fs::read(&receipt).map_err(|error| error.to_string())?;
        if retained != b"sentinel-receipt\n" {
            return Err(format!("xtask {args:?} changed the seeded publish receipt"));
        }
    }
    let scratch_entries = std::fs::read_dir(root.join("target"))
        .map_err(|error| error.to_string())?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("ripr-publish-rehearsal-"))
        })
        .count();
    if scratch_entries != 0 {
        return Err(format!(
            "publish help/invalid suffix created {scratch_entries} rehearsal scratch directories"
        ));
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn commands_rejects_trailing_input_before_writing_the_catalog() -> Result<(), String> {
    let root = unique_test_root("commands-arity")?;
    let output = run_xtask_in(&root, &["commands", "junk"])?;
    if output.status.success() {
        return Err("xtask commands junk unexpectedly succeeded".to_string());
    }
    let rendered = normalized(&format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ));
    for needle in [
        "unexpected argument for `cargo xtask commands`: `junk`",
        "Usage: cargo xtask commands",
    ] {
        if !rendered.contains(needle) {
            return Err(format!(
                "commands arity failure lost `{needle}`\noutput:\n{rendered}"
            ));
        }
    }
    for artifact in ["commands.md", "commands.json"] {
        let path = root
            .join("target")
            .join("ripr")
            .join("reports")
            .join(artifact);
        if path.exists() {
            return Err(format!("commands junk wrote {}", path.display()));
        }
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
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
