//! #20332: SARIF results left out by `RIPR_SARIF_RESULTS_BYTES` must be
//! visible where an adopter looks: a warning invocation notification in the
//! file (code scanning does not read run properties), a stderr line from
//! `ripr check`, the `ci-packet` log and the job summary. An uncut run says
//! none of these.

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const BUDGET_ENV: &str = "RIPR_SARIF_RESULTS_BYTES";
const DIFF_SARIF: &str = "target/ripr/reports/ripr-findings.sarif";
/// Settings these commands otherwise read from the test runner's environment.
const SETTINGS: [&str; 10] = [
    BUDGET_ENV,
    "GITHUB_BASE_REF",
    "GITHUB_EVENT_NAME",
    "GITHUB_EVENT_PATH",
    "RIPR_GATE_MODE",
    "RIPR_GATE_BASELINE",
    "RIPR_COMMENT_MODE",
    "RIPR_UPLOAD_SARIF",
    "RIPR_PILOT_TIMEOUT_MS",
    "RIPR_REPO_EXPOSURE_SEAM_LIMIT",
];

static SERIAL: AtomicU64 = AtomicU64::new(0);

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A pull request that changes `>` to `>=` in three tested functions, so
/// `check` has three `weakly_exposed` findings against `origin/main`.
fn pull_request_repo() -> Result<Repo, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-20332-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = Repo(root.clone());
    let io = |error: std::io::Error| error.to_string();
    fs::create_dir_all(root.join("src")).map_err(io)?;
    fs::create_dir_all(root.join("tests")).map_err(io)?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"big\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(io)?;
    fs::write(root.join(".gitignore"), "target/\n").map_err(io)?;
    let source = |operator: &str| {
        (0..3)
            .map(|i| format!("pub fn f{i}(x: i32) -> i32 {{\n    if x {operator} {i} {{\n        return x + {i};\n    }}\n    x\n}}\n"))
            .collect::<String>()
    };
    let tests = (0..3)
        .map(|i| format!("#[test]\nfn t{i}() {{ assert!(big::f{i}(1000) > 0); }}\n"))
        .collect::<String>();
    fs::write(root.join("src/lib.rs"), source(">")).map_err(io)?;
    fs::write(root.join("tests/t.rs"), tests).map_err(io)?;
    fixture_git_ok(&root, &["init", "-q"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit(&root, "base")?;
    fixture_git_ok(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    fs::write(root.join("src/lib.rs"), source(">=")).map_err(io)?;
    commit(&root, "change")?;
    Ok(repo)
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr-test@example.invalid",
            "commit",
            "-qm",
            message,
        ],
    )
}

/// Runs the built binary and returns `(stdout, stderr)` of a successful run.
fn ripr(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<(String, String), String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command.args(args).current_dir(root);
    for name in SETTINGS {
        command.env_remove(name);
    }
    command.envs(env.iter().copied());
    let output = command.output().map_err(|error| error.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        return Err(format!("ripr {args:?} failed: {stderr}\n{stdout}"));
    }
    Ok((stdout, stderr))
}

fn run_of(sarif: &str) -> Result<Value, String> {
    let document: Value = serde_json::from_str(sarif).map_err(|error| error.to_string())?;
    Ok(document["runs"][0].clone())
}

fn notification_ids(run: &Value) -> Vec<String> {
    run["invocations"][0]["toolExecutionNotifications"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["descriptor"]["id"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn a_cut_run_says_so_in_the_file_on_stderr_in_the_packet_log_and_job_summary() -> Result<(), String>
{
    let repo = pull_request_repo()?;
    let root = repo.0.as_path();
    let budget = [(BUDGET_ENV, "1")];
    for format in ["sarif", "sarif-compact", "repo-sarif", "repo-sarif-compact"] {
        let (stdout, stderr) = ripr(
            root,
            &["check", "--base", "origin/main", "--format", format],
            &budget,
        )?;
        let run = run_of(&stdout)?;
        assert_eq!(run["results"].as_array().map(Vec::len), Some(1), "{format}");
        let omitted = &run["properties"]["results_omitted"];
        assert_eq!(
            notification_ids(&run),
            ["limited_results_bound"],
            "{format}"
        );
        let invocation = &run["invocations"][0];
        assert_eq!(invocation["executionSuccessful"], true, "{format}");
        let entry = &invocation["toolExecutionNotifications"][0];
        assert_eq!(entry["level"], "warning", "{format}");
        assert_eq!(&entry["properties"]["results_omitted"], omitted, "{format}");
        assert_eq!(
            run["tool"]["driver"]["notifications"][0]["id"], "limited_results_bound",
            "{format}"
        );
        assert!(
            stderr.contains(&format!("SARIF results were cut: {omitted} of "))
                && stderr.contains(BUDGET_ENV),
            "{format}: {stderr}"
        );
    }

    let settings = [
        (BUDGET_ENV, "1"),
        ("GITHUB_BASE_REF", "main"),
        ("GITHUB_EVENT_NAME", "pull_request"),
        ("RIPR_UPLOAD_SARIF", "true"),
    ];
    let (log, _) = ripr(root, &["reports", "ci-packet"], &settings)?;
    assert!(
        log.contains("The uploaded SARIF was cut: 2 of 3 results"),
        "{log}"
    );
    let uploaded = fs::read_to_string(root.join(DIFF_SARIF)).map_err(|error| error.to_string())?;
    assert_eq!(
        notification_ids(&run_of(&uploaded)?),
        ["limited_results_bound"]
    );
    let (summary, _) = ripr(root, &["reports", "ci-summary"], &settings)?;
    assert!(
        summary.contains("The uploaded diff SARIF was cut: 2 of 3 results"),
        "{summary}"
    );
    Ok(())
}

/// A second disclosure shares the one invocation instead of replacing it.
#[test]
fn a_seam_limit_and_a_byte_cut_are_both_notified() -> Result<(), String> {
    let repo = pull_request_repo()?;
    let (stdout, _) = ripr(
        &repo.0,
        &["check", "--format", "repo-sarif"],
        &[(BUDGET_ENV, "1"), ("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "2")],
    )?;
    assert_eq!(
        notification_ids(&run_of(&stdout)?),
        ["repo_seam_limit_applied", "limited_results_bound"]
    );
    Ok(())
}

#[test]
fn an_uncut_run_adds_no_notification_log_line_or_summary_line() -> Result<(), String> {
    let repo = pull_request_repo()?;
    let root = repo.0.as_path();
    let (stdout, stderr) = ripr(
        root,
        &["check", "--base", "origin/main", "--format", "sarif"],
        &[],
    )?;
    let run = run_of(&stdout)?;
    assert_eq!(run["results"].as_array().map(Vec::len), Some(3));
    assert!(run.get("invocations").is_none(), "{run}");
    assert!(
        run["tool"]["driver"].get("notifications").is_none(),
        "{run}"
    );
    assert!(!stderr.contains("SARIF results were cut"), "{stderr}");

    let settings = [
        ("GITHUB_BASE_REF", "main"),
        ("GITHUB_EVENT_NAME", "pull_request"),
        ("RIPR_UPLOAD_SARIF", "true"),
    ];
    let (log, _) = ripr(root, &["reports", "ci-packet"], &settings)?;
    assert!(!log.contains("was cut"), "{log}");
    let (summary, _) = ripr(root, &["reports", "ci-summary"], &settings)?;
    assert!(summary.contains("Code scanning shows"), "{summary}");
    assert!(!summary.contains("was cut"), "{summary}");
    Ok(())
}
