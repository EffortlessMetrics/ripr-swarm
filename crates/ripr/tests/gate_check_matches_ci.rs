//! `ripr gate check` reaches the decision the generated CI packet reaches
//! (#21568): an incomplete analysis is not a pass in either route, and a
//! complete one is not turned into a failure.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const DECISION: &str = "target/ripr/reports/gate-decision.json";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        // Best effort: a leftover temporary directory fails no assertion.
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .map_err(|err| format!("run git {args:?}: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("git {args:?}: {output:?}"))
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let target = root.join(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("mkdir for {path}: {err}"))?;
    }
    std::fs::write(target, text).map_err(|err| format!("write {path}: {err}"))
}

const LIB_BASE: &str = "pub fn over(a: i32) -> bool {\n    a > 10\n}\n";
const TESTS: &str = "use r::over;\n#[test]\nfn t() {\n    assert!(over(20));\n    assert!(over(10));\n    assert!(!over(9));\n}\n";

/// A repository with a `main` base and one commit on `pr` that applies `head`.
fn repo(label: &str, config: Option<&str>, head: &[(&str, &str)]) -> Result<Repo, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-gate-matches-ci-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    let repo = Repo(root);
    let root = &repo.0;
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"r\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(root, "src/lib.rs", LIB_BASE)?;
    write(root, "tests/t.rs", TESTS)?;
    write(root, "scripts/x.py", "def over(a):\n    return a > 10\n")?;
    write(root, ".gitignore", "target/\n")?;
    if let Some(config) = config {
        write(root, "ripr.toml", config)?;
    }
    git(root, &["init", "-q", "--initial-branch=main"])?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    git(root, &["checkout", "-q", "-b", "pr"])?;
    for (path, text) in head {
        write(root, path, text)?;
    }
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "pr"])?;
    Ok(repo)
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .env("RIPR_GATE_MODE", "acknowledgeable")
        .env("GITHUB_EVENT_NAME", "pull_request")
        .env("GITHUB_BASE_REF", "main")
        .env_remove("GITHUB_STEP_SUMMARY")
        .env_remove("GITHUB_OUTPUT")
        .output()
        .map_err(|err| format!("run ripr {args:?}: {err}"))
}

struct Decision {
    exit: Option<i32>,
    status: String,
    errors: String,
}

fn decision(root: &Path, args: &[&str]) -> Result<Decision, String> {
    drop(std::fs::remove_dir_all(root.join("target")));
    let output = ripr(root, args)?;
    let text = std::fs::read_to_string(root.join(DECISION))
        .map_err(|err| format!("read decision after {args:?}: {err}; {output:?}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("decision JSON: {err}"))?;
    Ok(Decision {
        exit: output.status.code(),
        status: value["status"].as_str().unwrap_or_default().to_string(),
        errors: value["config_errors"].to_string(),
    })
}

/// The local decision and the CI packet's, for the same committed change.
fn both(repo: &Repo) -> Result<(Decision, Decision), String> {
    let local = decision(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--mode",
            "acknowledgeable",
        ],
    )?;
    let ci = decision(
        &repo.0,
        &[
            "reports",
            "ci-packet",
            "--root",
            ".",
            "--step",
            "Run RIPR PR guidance report",
            "--step",
            "Evaluate RIPR gate decision",
        ],
    )?;
    Ok((local, ci))
}

fn assert_incomplete(label: &str, repo: &Repo, named: &str) -> Result<(), String> {
    let (local, ci) = both(repo)?;
    for (route, decision) in [("gate check", local), ("ci-packet", ci)] {
        assert_eq!(
            decision.exit,
            Some(2),
            "{label} {route}: {}",
            decision.errors
        );
        assert_eq!(decision.status, "config_error", "{label} {route}");
        for needle in [
            "incomplete analysis outcome (partial_with_limitations)",
            "not a gate configuration mistake",
            named,
            "Next step: ",
        ] {
            assert!(
                decision.errors.contains(needle),
                "{label} {route} must say {needle:?}: {}",
                decision.errors
            );
        }
    }
    Ok(())
}

#[test]
fn a_changed_file_in_a_language_that_is_not_enabled_is_not_a_local_pass() -> Result<(), String> {
    let repo = repo(
        "language-off",
        Some("[languages]\nenabled = [\"rust\"]\n"),
        &[("scripts/x.py", "def over(a):\n    return a >= 10\n")],
    )?;
    assert_incomplete(
        "language off",
        &repo,
        "python changed 1 file(s), but the preview adapter was not enabled",
    )
}

#[test]
fn a_rust_file_that_does_not_parse_is_not_a_local_pass() -> Result<(), String> {
    let repo = repo(
        "parse",
        None,
        &[("src/lib.rs", "pub fn over(a: i32) -> bool {\n    a >= \n")],
    )?;
    assert_incomplete("parse", &repo, "the Rust parser reported syntax errors")
}

/// Control: a complete analysis of a discriminated change passes in both.
#[test]
fn a_complete_analysis_still_passes_in_both_routes() -> Result<(), String> {
    let repo = repo(
        "complete",
        None,
        &[(
            "src/lib.rs",
            "pub fn over(a: i32) -> bool {\n    a >= 10\n}\n",
        )],
    )?;
    let (local, ci) = both(&repo)?;
    assert_eq!(local.exit, Some(0), "{}", local.errors);
    assert_eq!(ci.exit, Some(0), "{}", ci.errors);
    assert_eq!(local.status, ci.status);
    Ok(())
}

/// The packet renders a preview-only pull request from the gap ledger
/// (#17926); gate check takes the same route.
#[test]
fn a_preview_only_change_reads_the_same_guidance_locally() -> Result<(), String> {
    let repo = repo(
        "preview",
        Some("[languages]\nenabled = [\"rust\", \"python\"]\n"),
        &[("scripts/x.py", "def over(a):\n    return a >= 10\n")],
    )?;
    let (local, ci) = both(&repo)?;
    assert_eq!(local.exit, ci.exit, "{} / {}", local.errors, ci.errors);
    assert_eq!(local.status, "advisory", "{}", local.errors);
    assert_eq!(ci.status, "advisory", "{}", ci.errors);
    Ok(())
}

/// `ripr check` reads the checked-out HEAD, so another `--head` cannot be
/// judged and is not a pass.
#[test]
fn a_head_other_than_the_checkout_is_refused_with_the_next_step() -> Result<(), String> {
    let repo = repo(
        "other-head",
        None,
        &[(
            "src/lib.rs",
            "pub fn over(a: i32) -> bool {\n    a >= 10\n}\n",
        )],
    )?;
    let output = ripr(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--head",
            "origin/main",
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("check out origin/main and rerun without --head"),
        "{stderr}"
    );
    Ok(())
}

/// The files the producer writes beside the guidance document must not be a
/// report path the gate then overwrites.
#[test]
fn a_report_path_that_names_a_producer_file_is_refused() -> Result<(), String> {
    let repo = repo(
        "overlap",
        None,
        &[(
            "src/lib.rs",
            "pub fn over(a: i32) -> bool {\n    a >= 10\n}\n",
        )],
    )?;
    let output = ripr(
        &repo.0,
        &[
            "gate",
            "check",
            "--base",
            "origin/main",
            "--out",
            "target/ripr/review/comments.check.json",
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("name the same file"), "{stderr}");
    Ok(())
}
