//! `gate check` never reads `pass` when the review-comments guidance it
//! evaluated says changed preview-language files were left out (#20346).

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const PREVIEW_TOKEN: &str = "preview_language_findings_not_projected:";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn new_repo(label: &str, files: &[(&str, &str)]) -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .map_err(|error| format!("clock: {error}"))?;
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-gate-coverage-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(&fixture.0).map_err(|error| format!("mkdir: {error}"))?;
    fixture_git_ok(&fixture.0, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&fixture.0, &["config", "core.autocrlf", "false"])?;
    write(&fixture.0, ".gitignore", "target/\n__pycache__/\n")?;
    for (path, text) in files {
        write(&fixture.0, path, text)?;
    }
    commit(&fixture.0, "base")?;
    fixture_git_ok(&fixture.0, &["checkout", "-q", "-b", "pr"])?;
    Ok(fixture)
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("mkdir: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {relative}: {error}"))
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-q",
            "-m",
            message,
        ],
    )
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn expect_exit(output: &Output, code: i32) -> Result<(), String> {
    if output.status.code() == Some(code) {
        return Ok(());
    }
    Err(format!(
        "expected exit {code}, got {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

/// The decision's status and warnings, after checking that the Markdown report
/// states the same status.
fn decision(root: &Path) -> Result<(String, Vec<String>, String), String> {
    let read = |relative: &str| {
        std::fs::read_to_string(root.join(relative))
            .map_err(|error| format!("read {relative}: {error}"))
    };
    let json: Value = serde_json::from_str(&read("target/ripr/reports/gate-decision.json")?)
        .map_err(|error| format!("parse decision: {error}"))?;
    let markdown = read("target/ripr/reports/gate-decision.md")?;
    let status = json["status"].as_str().ok_or("status missing")?.to_string();
    if !markdown.contains(&format!("Decision: {status}\n")) {
        return Err(format!(
            "Markdown disagrees with status {status}:\n{markdown}"
        ));
    }
    let warnings = json["warnings"]
        .as_array()
        .ok_or("warnings missing")?
        .iter()
        .filter_map(|warning| warning.as_str().map(str::to_string))
        .collect();
    Ok((status, warnings, markdown))
}

fn assert_carried(root: &Path, token: &str) -> Result<(), String> {
    let (status, warnings, markdown) = decision(root)?;
    assert_eq!(status, "advisory", "warnings: {warnings:?}");
    assert!(
        warnings.iter().any(|warning| warning.starts_with(token)),
        "{token} missing from warnings: {warnings:?}"
    );
    assert!(
        markdown.contains("## Warnings") && markdown.contains(token.trim_end_matches(':')),
        "{token} missing from Markdown:\n{markdown}"
    );
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn preview_only_change_reads_advisory_and_baseline_create_says_why() -> Result<(), String> {
    let fixture = new_repo(
        "preview",
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"pkg\"\nversion = \"0.1.0\"\n",
            ),
            ("pkg/__init__.py", ""),
            ("pkg/a.py", "def age(n):\n    return n\n"),
            (
                "tests/test_a.py",
                "from pkg.a import age\n\n\ndef test_age():\n    assert age(1) == 1\n",
            ),
        ],
    )?;
    let root = &fixture.0;
    write(
        root,
        "pkg/a.py",
        "def age(n):\n    return n\n\n\ndef clamp(n):\n    if n >= 10:\n        return 10\n    return n\n",
    )?;
    commit(root, "add clamp")?;

    write(
        root,
        "target/baseline.json",
        "{\"schema_version\":\"0.1\",\"tool\":\"ripr\",\"kind\":\"gate_baseline\",\"entries\":[]}\n",
    )?;

    for mode in ["acknowledgeable", "baseline-check"] {
        let mut args = vec!["gate", "check", "--base", "main", "--mode", mode];
        if mode == "baseline-check" {
            args.extend(["--baseline", "target/baseline.json"]);
        }
        let run = ripr(root, &args)?;
        expect_exit(&run, 0)?;
        assert_carried(root, PREVIEW_TOKEN)?;
        let console = String::from_utf8_lossy(&run.stderr);
        for line in [
            format!(
                "ripr gate decision is advisory ({mode} mode): no gap was listed for it to judge"
            ),
            "ripr gate did not judge pkg/a.py: ".to_string(),
        ] {
            assert!(console.contains(&line), "missing {line:?} in:\n{console}");
        }

        let created = ripr(
            root,
            &[
                "baseline",
                "create",
                "--from",
                "target/ripr/reports/gate-decision.json",
                "--force",
            ],
        )?;
        expect_exit(&created, 0)?;
        let stderr = String::from_utf8_lossy(&created.stderr);
        assert!(
            stderr.contains(PREVIEW_TOKEN)
                && stderr.contains("rerun `ripr gate evaluate --pr-guidance`"),
            "baseline create: {stderr}"
        );
    }
    Ok(())
}

const WEAK_LIB: &str = "pub fn is_large(n: u32) -> bool {\n    n >= 100\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn large() {\n        assert!(is_large(500));\n    }\n}\n";

const BOUNDARY_ASSERTIONS: &str = "assert!(is_large(10));\n        assert!(!is_large(9));";

#[test]
fn rust_changes_keep_blocked_and_clean_pass() -> Result<(), String> {
    let fixture = new_repo(
        "rust",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"g\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", WEAK_LIB),
        ],
    )?;
    let root = &fixture.0;
    let moved = WEAK_LIB.replace(">= 100", ">= 10");
    write(root, "src/lib.rs", &moved)?;
    commit(root, "move the boundary")?;
    let args = ["gate", "check", "--base", "main"];

    let blocked = ripr(root, &args)?;
    expect_exit(&blocked, 3)?;
    let console = String::from_utf8_lossy(&blocked.stderr);
    assert_eq!(console.matches("gate decision is ").count(), 1, "{console}");
    let (status, warnings, _) = decision(root)?;
    assert_eq!(status, "blocked", "warnings: {warnings:?}");

    // Exit 0 for a waived gap says so; the blocked run states its decision once.
    let waived = ripr(
        root,
        &["gate", "check", "--base", "main", "--label", "ripr-waive"],
    )?;
    expect_exit(&waived, 0)?;
    let console = String::from_utf8_lossy(&waived.stderr);
    assert!(
        console.contains("ripr gate decision is acknowledged (acknowledgeable mode): ")
            && console.contains("0 blocking, 1 acknowledged"),
        "{console}"
    );

    write(
        root,
        "src/lib.rs",
        &moved.replace("assert!(is_large(500));", BOUNDARY_ASSERTIONS),
    )?;
    commit(root, "test the boundary")?;
    let passed = ripr(root, &args)?;
    expect_exit(&passed, 0)?;
    let console = String::from_utf8_lossy(&passed.stderr);
    assert!(
        console.contains("ripr gate decision is pass (acknowledgeable mode): "),
        "{console}"
    );
    assert!(!console.contains("did not judge"), "{console}");
    let (status, warnings, _) = decision(root)?;
    assert_eq!(status, "pass", "warnings: {warnings:?}");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    Ok(())
}
