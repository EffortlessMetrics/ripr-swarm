//! Rendered contract for the progressively disclosed xtask help surface (#3502).
//!
//! These tests exercise the built binary rather than matching help source text,
//! so parser and dispatch routing are part of the contract.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[path = "common/xtask_bin.rs"]
mod xtask_bin;

fn run_xtask(args: &[&str]) -> Result<Output, String> {
    xtask_bin::output(|command| {
        command.args(args);
    })
    .map_err(|error| format!("failed to run xtask {args:?}: {error}"))
}

fn run_xtask_at(args: &[&str], cwd: &Path) -> Result<Output, String> {
    xtask_bin::output(|command| {
        command.args(args).current_dir(cwd);
    })
    .map_err(|error| format!("failed to run xtask {args:?}: {error}"))
}

fn run_xtask_at_bounded(args: &[&str], cwd: &Path, deadline: Duration) -> Result<Output, String> {
    xtask_bin::output_with_launch(
        |command| {
            command.args(args).current_dir(cwd);
        },
        |command| {
            let mut child = command
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()?;
            let started = Instant::now();
            loop {
                if child.try_wait()?.is_some() {
                    return child.wait_with_output();
                }
                if started.elapsed() >= deadline {
                    let _ = child.kill();
                    let output = child.wait_with_output()?;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        format!(
                            "xtask did not finish within {deadline:?}\nstdout:\n{}\nstderr:\n{}",
                            String::from_utf8_lossy(&output.stdout),
                            String::from_utf8_lossy(&output.stderr)
                        ),
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        },
    )
    .map_err(|error| format!("failed to run xtask {args:?}: {error}"))
}

fn temp_fixture(name: &str) -> Result<PathBuf, String> {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-xtask-help-{name}-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    Ok(dir)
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

fn workspace_version() -> Result<String, String> {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| "xtask manifest must have a repository parent".to_string())?
        .join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("cannot read {}: {error}", manifest_path.display()))?;
    let mut in_workspace_package = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_workspace_package = trimmed == "[workspace.package]";
            continue;
        }
        if in_workspace_package && trimmed.starts_with("version") {
            let quoted = trimmed
                .split_once('=')
                .ok_or_else(|| "workspace version line has no value".to_string())?
                .1
                .trim();
            return quoted
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .map(str::to_owned)
                .ok_or_else(|| format!("workspace version is not a quoted string: {quoted}"));
        }
    }
    Err("workspace.package.version not found".to_string())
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
fn version_tokens_print_the_workspace_release_version() -> Result<(), String> {
    let expected = format!("xtask {}\n", workspace_version()?);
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
        if stdout != expected {
            return Err(format!(
                "xtask {args:?} printed {stdout:?}, expected {expected:?}"
            ));
        }
        if !output.stderr.is_empty() {
            return Err(format!(
                "xtask {args:?} wrote unexpected stderr: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    Ok(())
}

#[test]
fn lone_help_and_version_tokens_never_execute_a_command_body() -> Result<(), String> {
    for args in [
        &["check-pr", "--help"][..],
        &["check-pr", "--version"][..],
        &["doctor", "-h"][..],
        &["doctor", "-V"][..],
    ] {
        let stdout = normalized(&rendered_help(args)?);
        let Some(command) = args.first() else {
            return Err("meta-help test row must name a command".to_string());
        };
        if !stdout.contains("Usage: cargo xtask") || !stdout.contains(command) {
            return Err(format!(
                "xtask {args:?} did not render command help\nstdout:\n{stdout}"
            ));
        }
    }

    let output = run_xtask(&["back-sync", "--version"])?;
    if output.status.success() {
        return Err(
            "back-sync's declared --version argument must remain with its parser, not become xtask meta-version output"
                .to_string(),
        );
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.contains("usage: cargo xtask back-sync verify") {
        return Err(format!(
            "back-sync --version lost its declared-argument usage error\nstderr:\n{stderr}"
        ));
    }
    Ok(())
}

#[test]
fn release_transaction_commands_render_help_as_success() -> Result<(), String> {
    for command in [
        "release-github-transaction-plan",
        "release-github-transaction-observe",
        "release-github-transaction-rehearse",
        "release-crates-io-transaction-plan",
        "release-crates-io-transaction-observe",
        "release-crates-io-transaction-rehearse",
    ] {
        for flag in ["--help", "-h"] {
            let stdout = normalized(&rendered_help(&[command, flag])?);
            let needle = format!("Usage: cargo xtask {command}");
            if !stdout.contains(&needle) {
                return Err(format!(
                    "{command} {flag} lost `{needle}`\nstdout:\n{stdout}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn publish_rehearsal_meta_and_invalid_suffixes_never_start_the_rehearsal() -> Result<(), String> {
    let fixture = temp_fixture("publish-meta")?;
    let package_dir = fixture.join("target").join("package");
    fs::create_dir_all(&package_dir)
        .map_err(|error| format!("cannot create {}: {error}", package_dir.display()))?;
    let receipt = package_dir.join("publish-receipt.json");
    let sentinel = b"sentinel receipt bytes\n";
    fs::write(&receipt, sentinel)
        .map_err(|error| format!("cannot write {}: {error}", receipt.display()))?;

    let result = (|| {
        for command in ["publish-dry-run", "publish-precheck"] {
            for flag in ["--help", "-h", "--version", "-V"] {
                let output =
                    run_xtask_at_bounded(&[command, flag], &fixture, Duration::from_secs(10))?;
                if !output.status.success() {
                    return Err(format!(
                        "{command} {flag} failed\nstdout:\n{}\nstderr:\n{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    ));
                }
                let stdout = normalized(&String::from_utf8_lossy(&output.stdout));
                let needle = format!("Usage: cargo xtask {command}");
                if !stdout.contains(&needle) {
                    return Err(format!(
                        "{command} {flag} did not render command help\nstdout:\n{stdout}"
                    ));
                }
                let preserved = fs::read(&receipt).map_err(|error| {
                    format!(
                        "cannot read preserved receipt {}: {error}",
                        receipt.display()
                    )
                })?;
                if preserved != sentinel {
                    return Err(format!("{command} {flag} changed the publish receipt"));
                }
            }

            let output =
                run_xtask_at_bounded(&[command, "unexpected"], &fixture, Duration::from_secs(10))?;
            if output.status.success() {
                return Err(format!(
                    "{command} unexpectedly accepted a trailing argument"
                ));
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            let needle = format!("usage: cargo xtask {command}");
            if !stderr.contains(&needle) {
                return Err(format!(
                    "{command} invalid suffix lost `{needle}`\nstderr:\n{stderr}"
                ));
            }
            let preserved = fs::read(&receipt).map_err(|error| {
                format!(
                    "cannot read preserved receipt {}: {error}",
                    receipt.display()
                )
            })?;
            if preserved != sentinel {
                return Err(format!(
                    "{command} invalid suffix changed the publish receipt"
                ));
            }
        }

        let target_entries = fs::read_dir(fixture.join("target"))
            .map_err(|error| format!("cannot read fixture target: {error}"))?;
        for entry in target_entries {
            let entry = entry.map_err(|error| error.to_string())?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("ripr-publish-rehearsal-")
            {
                return Err(format!(
                    "a meta or invalid route created rehearsal scratch {}",
                    entry.path().display()
                ));
            }
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&fixture);
    result
}

#[test]
fn commands_rejects_trailing_input_before_writing_reports() -> Result<(), String> {
    let valid_fixture = temp_fixture("commands-valid")?;
    let valid = run_xtask_at(&["commands"], &valid_fixture)?;
    if !valid.status.success() {
        let _ = fs::remove_dir_all(&valid_fixture);
        return Err(format!(
            "cargo xtask commands failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&valid.stdout),
            String::from_utf8_lossy(&valid.stderr)
        ));
    }
    let report = valid_fixture
        .join("target")
        .join("ripr")
        .join("reports")
        .join("commands.json");
    if !report.exists() {
        let _ = fs::remove_dir_all(&valid_fixture);
        return Err(format!("commands did not write {}", report.display()));
    }
    let _ = fs::remove_dir_all(&valid_fixture);

    let fixture = temp_fixture("commands-invalid")?;
    let result = (|| {
        let output = run_xtask_at(&["commands", "unexpected"], &fixture)?;
        if output.status.success() {
            return Err("commands unexpectedly accepted a trailing argument".to_string());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains("usage: cargo xtask commands") {
            return Err(format!(
                "commands invalid suffix lost its usage error\nstderr:\n{stderr}"
            ));
        }
        if fixture.join("target").exists() {
            return Err("commands invalid suffix wrote report output before refusal".to_string());
        }
        let stdout = normalized(&rendered_help(&["commands", "--help"])?);
        if !stdout.contains("Usage: cargo xtask commands") {
            return Err(format!(
                "commands --help did not render command help\nstdout:\n{stdout}"
            ));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&fixture);
    result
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
