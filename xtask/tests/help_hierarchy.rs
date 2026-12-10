//! Rendered contract for the progressively disclosed xtask help surface (#3502).
//!
//! These tests exercise the built binary rather than matching help source text,
//! so parser and dispatch routing are part of the contract.

use std::path::Path;
use std::process::Output;

#[path = "common/xtask_bin.rs"]
mod xtask_bin;

fn run_xtask(args: &[&str]) -> Result<Output, String> {
    xtask_bin::output(|command| {
        command.args(args);
    })
    .map_err(|error| format!("failed to run xtask {args:?}: {error}"))
}

fn run_xtask_in(root: &Path, args: &[&str]) -> Result<Output, String> {
    xtask_bin::output(|command| {
        command.args(args).current_dir(root);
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
fn global_version_flag_prints_the_workspace_version() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["--version"])?);
    let Some(version) = stdout.strip_prefix("xtask ") else {
        return Err(format!("version output missing xtask prefix: {stdout}"));
    };
    if !version.contains('.') || version == "0.1.0" {
        return Err(format!(
            "version output did not use the workspace version: {stdout}"
        ));
    }
    Ok(())
}

#[test]
fn trailing_informational_flags_render_command_help() -> Result<(), String> {
    for (args, usage) in [
        (
            &["publish-dry-run", "--help"][..],
            "Usage: cargo xtask publish-dry-run",
        ),
        (
            &["release-github-transaction-plan", "--help"][..],
            "Usage: cargo xtask release-github-transaction-plan",
        ),
        (
            &["release-crates-io-transaction-prepare", "-h"][..],
            "Usage: cargo xtask release-crates-io-transaction-prepare",
        ),
        (
            &["publish-stage-verify", "--help"][..],
            "Usage: cargo xtask publish-stage-verify",
        ),
        (
            &["back-sync", "--version"][..],
            "Usage: cargo xtask back-sync",
        ),
        (&["back-sync", "-V"][..], "Usage: cargo xtask back-sync"),
        (&["doctor", "--version"][..], "Usage: cargo xtask doctor"),
        (
            &["check-pr-shape", "--help"][..],
            "Usage: cargo xtask check-pr-shape",
        ),
        (
            &["badge-basis", "--help"][..],
            "Usage: cargo xtask badge-basis",
        ),
        (
            &["proof", "route", "--help"][..],
            "Usage: cargo xtask proof route",
        ),
    ] {
        let stdout = normalized(&rendered_help(args)?);
        if !stdout.contains(usage) {
            return Err(format!(
                "informational route for {args:?} lost `{usage}`\nstdout:\n{stdout}"
            ));
        }
    }
    Ok(())
}

#[test]
fn command_owned_help_is_not_replaced_by_catalog_help() -> Result<(), String> {
    let stdout = normalized(&rendered_help(&["cache", "--help"])?);
    for needle in [
        "cargo xtask cache gc [--dry-run]",
        "Relative paths, parent-directory traversal",
        "--max-size-gb 20",
    ] {
        if !stdout.contains(needle) {
            return Err(format!(
                "cache-owned help lost `{needle}`\nstdout:\n{stdout}"
            ));
        }
    }
    Ok(())
}

#[test]
fn publish_help_and_invalid_input_do_not_touch_the_publish_receipt() -> Result<(), String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time before epoch: {error}"))?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("xtask-meta-receipt-{}-{nanos}", std::process::id()));
    let receipt = root.join("target/package/publish-receipt.json");
    let receipt_bytes = b"{\"version\":\"0.11.0\",\"retained\":true}\n";
    std::fs::create_dir_all(
        receipt
            .parent()
            .ok_or_else(|| "receipt path missing parent".to_string())?,
    )
    .map_err(|error| format!("create receipt parent: {error}"))?;
    std::fs::write(&receipt, receipt_bytes).map_err(|error| format!("write receipt: {error}"))?;

    let result = (|| {
        for args in [
            &["publish-dry-run", "--help"][..],
            &["publish-dry-run", "-h"][..],
            &["publish-precheck", "--help"][..],
            &["commands", "--help"][..],
        ] {
            let output = run_xtask_in(&root, args)?;
            if !output.status.success() {
                return Err(format!(
                    "xtask {args:?} failed
stdout:
{}
stderr:
{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            if !stdout.contains("Usage: cargo xtask") {
                return Err(format!(
                    "xtask {args:?} did not render help
stdout:
{stdout}"
                ));
            }
            let retained = std::fs::read(&receipt).map_err(|error| error.to_string())?;
            if retained.as_slice() != receipt_bytes {
                return Err(format!("xtask {args:?} changed the publish receipt"));
            }
        }

        for args in [
            &["publish-dry-run", "unexpected"][..],
            &["publish-precheck", "unexpected"][..],
            &["commands", "unexpected"][..],
        ] {
            let output = run_xtask_in(&root, args)?;
            if output.status.success() {
                return Err(format!("xtask {args:?} unexpectedly succeeded"));
            }
            let retained = std::fs::read(&receipt).map_err(|error| error.to_string())?;
            if retained.as_slice() != receipt_bytes {
                return Err(format!("xtask {args:?} changed the publish receipt"));
            }
        }

        let mut target_entries = Vec::new();
        for entry in std::fs::read_dir(root.join("target")).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            target_entries.push(entry.file_name().to_string_lossy().into_owned());
        }
        target_entries.sort();
        if target_entries != vec!["package".to_string()] {
            return Err(format!(
                "informational or invalid input created unexpected target entries: {target_entries:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn no_argument_commands_reject_unexpected_trailing_input() -> Result<(), String> {
    for args in [
        &["commands", "unexpected"][..],
        &["publish-dry-run", "unexpected"][..],
        &["publish-precheck", "unexpected"][..],
        &["publish-stage-verify", "unexpected"][..],
    ] {
        let stderr = normalized(&rendered_error(args)?);
        let expected = format!("usage: cargo xtask {}", args[0]);
        if !stderr.contains(&expected) {
            return Err(format!(
                "trailing-input refusal for {args:?} lost its cause\noutput:\n{stderr}"
            ));
        }
    }

    let stderr = normalized(&rendered_error(&["version"])?);
    if !stderr.contains("cargo xtask --version") {
        return Err(format!(
            "bare-version refusal lost the supported flag\noutput:\n{stderr}"
        ));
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
