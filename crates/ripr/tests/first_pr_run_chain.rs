//! #11720: `ripr first-pr --run-chain` is the opt-in that runs the
//! missing-artifact chain in one invocation. The default (#11298) stays
//! analysis-free: one printed next command and nothing run.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

const BASE_SRC: &str = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds() {\n        assert_eq!(add(1, 2), 3);\n    }\n}\n";
const CHANGED_SRC: &str = "pub fn add(a: i32, b: i32) -> i32 {\n    if a > 10 { a } else { a + b }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds() {\n        assert_eq!(add(1, 2), 3);\n    }\n}\n";

const DEFAULT_DISCLOSURE: &str = "ripr first-pr - side effects and cost disclosure\n  cost class:      artifact composition only; runs no analysis\n  writes to:       target/ripr/reports/\n  cache location:  none\n  git reads:       yes (base and head preflight)\n  network:         none\n  runtime hint:    seconds\n\n";

fn run(dir: &Path, program: &str, args: &[&str]) -> Result<Output, String> {
    run_env(dir, program, args, &[])
}

fn run_env(
    dir: &Path,
    program: &str,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Result<Output, String> {
    Command::new(program)
        .current_dir(dir)
        .envs(envs.iter().copied())
        .args(args)
        .output()
        .map_err(|err| format!("{program} {args:?}: {err}"))
}

fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let mut full = vec![
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "-c",
        "commit.gpgSign=false",
    ];
    full.extend_from_slice(args);
    let output = run(dir, "git", &full)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn ripr(dir: &Path, args: &[&str]) -> Result<Output, String> {
    run(dir, env!("CARGO_BIN_EXE_ripr"), args)
}

/// A fresh Rust repository: `main` holds the base, `feature` holds one
/// committed change. No ripr artifact exists under `target/`.
fn fresh_repo(label: &str) -> Result<PathBuf, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-11720-{label}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(root.join(".gitignore"), "target\n").map_err(|err| err.to_string())?;
    fs::write(root.join("src/lib.rs"), BASE_SRC).map_err(|err| err.to_string())?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feature"])?;
    fs::write(root.join("src/lib.rs"), CHANGED_SRC).map_err(|err| err.to_string())?;
    git(&root, &["commit", "-q", "-am", "change"])?;
    Ok(root)
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn packet(root: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(root.join("target/ripr/reports/start-here.json"))
        .map_err(|err| format!("start-here.json: {err}"))?;
    serde_json::from_str(&text).map_err(|err| err.to_string())
}

#[test]
fn run_chain_takes_a_fresh_repo_to_a_non_missing_state_in_one_invocation() -> Result<(), String> {
    let root = fresh_repo("positive")?;
    let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stdout = stdout_of(&output);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("run-chain step 1/3: repo exposure report:"),
        "{stdout}"
    );
    assert!(
        stdout.contains("run-chain step 2/3: gap ledger:"),
        "{stdout}"
    );
    assert!(
        stdout.contains("run-chain step 3/3: review cards: ripr "),
        "{stdout}"
    );
    // The disclosure is honest about the cost under the flag.
    assert!(
        stdout.contains("runs analysis for each missing artifact"),
        "{stdout}"
    );
    assert!(!stdout.contains("runs no analysis"), "{stdout}");
    assert!(stdout.contains("network:         none"), "{stdout}");
    // Every chain artifact was produced and the packet is a real state.
    for artifact in [
        "target/ripr/reports/repo-exposure.json",
        "target/ripr/reports/gap-decision-ledger.json",
        "target/ripr/review/comments.json",
    ] {
        assert!(root.join(artifact).is_file(), "missing {artifact}");
    }
    let packet = packet(&root)?;
    let state = packet["selected"]["state"].as_str().unwrap_or_default();
    assert_ne!(state, "missing_artifact", "{packet}");
    assert_ne!(
        packet["selected"]["output_state"], "missing_artifacts",
        "{packet}"
    );
    assert!(
        stdout.contains("State: top gap"),
        "the final composition reached a verdict state: {stdout}"
    );
    assert!(packet["selected"].get("also_missing").is_none(), "{packet}");
    // Scope: the review cards were rendered for the resolved base and head.
    let cards = fs::read_to_string(root.join("target/ripr/review/comments.json"))
        .map_err(|err| err.to_string())?;
    let cards: Value = serde_json::from_str(&cards).map_err(|err| err.to_string())?;
    assert_eq!(cards["base"], "main", "{cards}");
    assert_eq!(cards["head"], "HEAD", "{cards}");
    // A second run finds nothing missing and runs nothing.
    let rerun = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    assert!(rerun.status.success());
    let rerun_stdout = stdout_of(&rerun);
    assert!(
        rerun_stdout.contains("run-chain: nothing to run"),
        "{rerun_stdout}"
    );
    assert!(!rerun_stdout.contains("run-chain step"), "{rerun_stdout}");
    Ok(())
}

/// A second name for `target`: a junction on Windows, a symlink elsewhere.
fn alias_of(target: &Path) -> Result<PathBuf, String> {
    let mut name = target
        .file_name()
        .ok_or("fixture root has no name")?
        .to_os_string();
    name.push("-alias");
    let alias = target.with_file_name(name);
    #[cfg(windows)]
    {
        let (link, to) = (alias.display().to_string(), target.display().to_string());
        let made = run(
            &std::env::temp_dir(),
            "cmd",
            &["/C", "mklink", "/J", &link, &to],
        )?;
        if !made.status.success() {
            return Err(format!("junction {link}: {}", stdout_of(&made)));
        }
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, &alias).map_err(|err| err.to_string())?;
    Ok(alias)
}

/// #19665: the ledger records the canonical directory, so a root reached by
/// another name was refused as `wrong_root`. On Windows that included every
/// short name such as `RUNNER~1`.
#[test]
fn run_chain_accepts_the_same_root_under_another_name() -> Result<(), String> {
    let root = fresh_repo("alias")?;
    let alias = alias_of(&root)?;
    let alias_text = alias.display().to_string();
    let args = [
        "first-pr",
        "--root",
        &alias_text,
        "--base",
        "main",
        "--run-chain",
    ];
    let output = ripr(&std::env::temp_dir(), &args)?;
    let stdout = stdout_of(&output);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("State: top gap"), "{stdout}");
    let selected = packet(&root)?["selected"].clone();
    assert_eq!(selected["state"], "top_gap", "{selected}");

    // Another checkout that merely holds a copy of the ledger is still refused.
    let other = fresh_repo("alias-other")?;
    let ledger = "target/ripr/reports/gap-decision-ledger.json";
    fs::create_dir_all(other.join("target/ripr/reports")).map_err(|err| err.to_string())?;
    fs::copy(root.join(ledger), other.join(ledger)).map_err(|err| err.to_string())?;
    ripr(&other, &["first-pr", "--base", "main"])?;
    let refused = packet(&other)?["selected"].clone();
    assert_eq!(refused["state"], "wrong_root", "{refused}");
    Ok(())
}

#[test]
fn run_chain_steps_are_exactly_the_commands_the_default_prints() -> Result<(), String> {
    let root = fresh_repo("same-commands")?;
    // Default run: prints one command and records the later ones.
    let default = ripr(&root, &["first-pr", "--base", "main"])?;
    assert!(default.status.success());
    let default_packet = packet(&root)?;
    let first = default_packet["selected"]["regeneration_command"]
        .as_str()
        .ok_or("default packet names no regeneration command")?
        .to_string();
    let later = default_packet["selected"]["also_missing"]
        .as_array()
        .ok_or("default packet names no later steps")?
        .iter()
        .map(|entry| {
            entry["regeneration_command"]
                .as_str()
                .map(str::to_string)
                .ok_or("later step without a command")
        })
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(later.len(), 2, "{default_packet}");
    fs::remove_dir_all(root.join("target")).map_err(|err| err.to_string())?;

    let chain = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    assert!(chain.status.success());
    let stdout = stdout_of(&chain);
    let steps = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("run-chain step "))
        .map(|line| line.splitn(3, ": ").nth(2).unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    assert_eq!(steps, vec![first, later[0].clone(), later[1].clone()]);
    Ok(())
}

#[test]
fn a_failing_step_stops_the_chain_and_writes_no_packet() -> Result<(), String> {
    let root = fresh_repo("negative")?;
    // The gap ledger's Markdown companion path is a directory: step 2 fails
    // after step 1 succeeded, and the cards step must never run.
    fs::create_dir_all(root.join("target/ripr/reports/gap-decision-ledger.md"))
        .map_err(|err| err.to_string())?;
    let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("first-pr --run-chain stopped at step 2/3 (gap ledger)"),
        "{stderr}"
    );
    // The reason is the step's own last diagnostic, never a stray "{".
    assert!(stderr.contains("failed (exit "), "{stderr}");
    assert!(!stderr.contains("failed (exit 2); {"), "{stderr}");
    assert!(
        stderr.contains("no start-here packet was written"),
        "{stderr}"
    );
    assert!(
        root.join("target/ripr/reports/repo-exposure.json")
            .is_file()
    );
    assert!(!root.join("target/ripr/review/comments.json").exists());
    assert!(!root.join("target/ripr/reports/start-here.json").exists());
    assert!(!root.join("target/ripr/reports/start-here.md").exists());
    Ok(())
}

#[test]
fn a_failing_first_step_runs_nothing_after_it() -> Result<(), String> {
    let root = fresh_repo("negative-first")?;
    // The repo-exposure report cannot be written: `reports` is a file.
    fs::create_dir_all(root.join("target/ripr")).map_err(|err| err.to_string())?;
    fs::write(root.join("target/ripr/reports"), "not a directory")
        .map_err(|err| err.to_string())?;
    let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("stopped at step 1/3 (repo exposure report)"),
        "{stderr}"
    );
    assert!(!root.join("target/ripr/review/comments.json").exists());
    assert!(!root.join("target/ripr/reports/repo-exposure.json").exists());
    Ok(())
}

#[test]
fn default_first_pr_stays_analysis_free_with_an_unchanged_disclosure() -> Result<(), String> {
    let root = fresh_repo("default")?;
    let output = ripr(&root, &["first-pr", "--base", "main"])?;
    assert!(output.status.success());
    let stdout = stdout_of(&output);
    assert!(stdout.starts_with(DEFAULT_DISCLOSURE), "{stdout}");
    assert!(!stdout.contains("run-chain step"), "{stdout}");
    // #20681: the run that stops at a missing artifact names the flag that
    // makes the artifacts.
    assert!(
        stdout.contains(
            "Or let first-pr run these steps: add `--run-chain` to the `ripr first-pr` command you just ran."
        ),
        "{stdout}"
    );
    // Nothing was analyzed: no chain artifact exists, only the packet.
    assert!(!root.join("target/ripr/reports/repo-exposure.json").exists());
    assert!(
        !root
            .join("target/ripr/reports/gap-decision-ledger.json")
            .exists()
    );
    assert!(!root.join("target/ripr/review/comments.json").exists());
    let packet = packet(&root)?;
    assert_eq!(packet["selected"]["state"], "missing_artifact");
    Ok(())
}

#[test]
fn run_chain_is_refused_with_check_and_with_check_output() -> Result<(), String> {
    let root = fresh_repo("conflicts")?;
    let with_check = ripr(&root, &["first-pr", "--run-chain", "--check"])?;
    assert_eq!(with_check.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&with_check.stderr)
            .contains("--run-chain cannot be combined with --check"),
    );
    let with_output = ripr(
        &root,
        &["first-pr", "--run-chain", "--check-output", "check.json"],
    )?;
    assert_eq!(with_output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&with_output.stderr)
            .contains("--run-chain cannot be combined with --check-output"),
    );
    assert!(!root.join("target").exists());
    Ok(())
}

#[test]
fn run_chain_works_for_a_root_that_is_not_the_cwd_and_has_a_space() -> Result<(), String> {
    let root = fresh_repo("sp ace")?;
    let elsewhere = std::env::temp_dir();
    assert_ne!(elsewhere, root);
    let root_arg = root.to_string_lossy().to_string();
    let output = ripr(
        &elsewhere,
        &[
            "first-pr",
            "--root",
            &root_arg,
            "--base",
            "main",
            "--run-chain",
        ],
    )?;
    let stdout = stdout_of(&output);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("run-chain step 1/"), "{stdout}");
    for artifact in [
        "target/ripr/reports/repo-exposure.json",
        "target/ripr/reports/gap-decision-ledger.json",
        "target/ripr/reports/start-here.json",
    ] {
        assert!(
            root.join(artifact).is_file(),
            "missing {artifact}: {stdout}"
        );
    }
    // Nothing leaked into the cwd.
    assert!(!elsewhere.join("target/ripr").exists());
    Ok(())
}

#[test]
fn a_ledger_with_a_repair_start_skips_the_cards_and_ends_in_a_top_gap() -> Result<(), String> {
    let root = fresh_repo("repair-start")?;
    let ledger = root.join("target/ripr/reports/gap-decision-ledger.json");
    fs::create_dir_all(ledger.parent().ok_or("no parent")?).map_err(|err| err.to_string())?;
    let record = r#"{"schema_version":"0.1","kind":"gap_decision_ledger","records":[{
        "gap_id":"gap:pr:demo:add","canonical_gap_id":"gap:rust:demo:add",
        "kind":"MissingBoundaryAssertion","language":"rust","language_status":"stable",
        "scope":"pr_local","gap_state":"actionable","policy_state":"new","repairability":"repairable",
        "changed_behavior":"a > 10",
        "anchor":{"file":"src/lib.rs","line":2,"owner":"demo::add","dedupe_fingerprint":"gap:rust:demo:add"},
        "repair_route":{"route_kind":"AddBoundaryAssertion","target_file":"src/lib.rs","assertion_shape":"assert_eq!(add(11, 1), 11)"},
        "verification_commands":["cargo test"]}]}"#;
    fs::write(&ledger, record).map_err(|err| err.to_string())?;
    let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stdout = stdout_of(&output);
    assert!(output.status.success(), "{stdout}");
    assert!(
        stdout.contains("run-chain step 1/1: review cards: not run;"),
        "{stdout}"
    );
    assert!(!root.join("target/ripr/review/comments.json").exists());
    assert!(stdout.contains("State: top gap"), "{stdout}");
    let packet = packet(&root)?;
    assert_eq!(packet["selected"]["gap_id"], "gap:pr:demo:add", "{packet}");
    // #17514: the cards will not be written, so a link that puts their
    // directory outside the checkout does not block the run.
    #[cfg(unix)]
    {
        let outside = root.with_extension("outside");
        fs::create_dir_all(&outside).map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&outside, root.join("target/ripr/review"))
            .map_err(|err| err.to_string())?;
        let linked = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
        assert!(linked.status.success(), "{linked:?}");
        assert!(!outside.join("comments.json").exists());
    }
    Ok(())
}

/// #17514: an artifact that exists is read, not written, so a link that puts
/// its directory outside the checkout blocks the chain only when a step would
/// write there.
#[cfg(unix)]
#[test]
fn a_linked_directory_blocks_the_chain_only_when_a_step_writes_there() -> Result<(), String> {
    let root = fresh_repo("linked-cards")?;
    let args = ["first-pr", "--base", "main", "--run-chain"];
    let first = ripr(&root, &args)?;
    assert!(first.status.success(), "{first:?}");
    let review = root.join("target/ripr/review");
    let outside = root.with_extension("outside");
    fs::rename(&review, &outside).map_err(|err| err.to_string())?;
    std::os::unix::fs::symlink(&outside, &review).map_err(|err| err.to_string())?;
    let cards = outside.join("comments.json");
    let before = fs::read(&cards).map_err(|err| err.to_string())?;

    let existing = ripr(&root, &args)?;
    assert!(existing.status.success(), "{existing:?}");
    assert!(
        stdout_of(&existing).contains("run-chain: nothing to run"),
        "{existing:?}"
    );
    assert_eq!(fs::read(&cards).map_err(|err| err.to_string())?, before);

    // Without the cards the chain would write them through the link, and it
    // refuses before its first step.
    fs::remove_file(&cards).map_err(|err| err.to_string())?;
    let ledger = root.join("target/ripr/reports/gap-decision-ledger.json");
    fs::remove_file(&ledger).map_err(|err| err.to_string())?;
    let missing = ripr(&root, &args)?;
    assert!(!missing.status.success(), "{missing:?}");
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(
        stderr.contains("resolves outside the workspace"),
        "{stderr}"
    );
    assert!(!ledger.exists() && !cards.exists(), "{missing:?}");

    fs::remove_dir_all(&outside).map_err(|err| err.to_string())?;
    fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

#[cfg(feature = "lang-python")]
fn fresh_python_repo(label: &str) -> Result<PathBuf, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-11720-py-{label}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
    fs::write(
        root.join("pyproject.toml"),
        "[project]\nname = \"demo-py\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(
        root.join("src/pricing.py"),
        "def discount(total):\n    if total >= 100:\n        return total * 0.9\n    return total\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(
        root.join("tests/test_pricing.py"),
        "from src.pricing import discount\n\n\ndef test_discount():\n    assert discount(50) == 50\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(root.join(".gitignore"), "target\n").map_err(|err| err.to_string())?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feature"])?;
    fs::write(
        root.join("src/pricing.py"),
        "def discount(total):\n    if total > 100:\n        return total * 0.9\n    return total\n",
    )
    .map_err(|err| err.to_string())?;
    git(&root, &["commit", "-q", "-am", "change"])?;
    Ok(root)
}

#[cfg(feature = "lang-typescript")]
fn fresh_typescript_repo(label: &str) -> Result<PathBuf, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-11720-ts-{label}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
    fs::write(
        root.join("package.json"),
        "{\"name\":\"demo-ts\",\"version\":\"0.1.0\",\"private\":true}\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"typescript\"]\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(
        root.join("src/counter.ts"),
        "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(
        root.join("tests/counter.test.ts"),
        "import { add } from '../src/counter';\n\n test('adds', () => { expect(add(1, 2)).toBe(3); });\n",
    )
    .map_err(|err| err.to_string())?;
    fs::write(root.join(".gitignore"), "target\nnode_modules\n").map_err(|err| err.to_string())?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feature"])?;
    fs::write(
        root.join("src/counter.ts"),
        "export function add(a: number, b: number): number {\n  if (a > 10) { return a; }\n  return a + b;\n}\n",
    )
    .map_err(|err| err.to_string())?;
    git(&root, &["commit", "-q", "-am", "change"])?;
    Ok(root)
}

#[test]
#[cfg(feature = "lang-python")]
fn run_chain_on_a_fresh_python_repo_reaches_a_non_missing_state() -> Result<(), String> {
    let root = fresh_python_repo("positive")?;
    let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stdout = stdout_of(&output);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("run-chain step 1/3: check output:"),
        "{stdout}"
    );
    assert!(
        stdout.contains("run-chain step 2/3: gap ledger:"),
        "{stdout}"
    );
    let packet = packet(&root)?;
    assert_ne!(
        packet["selected"]["state"].as_str().unwrap_or_default(),
        "missing_artifact",
        "{packet}"
    );
    assert!(root.join("target/ripr/reports/start-here.json").is_file());
    Ok(())
}

#[test]
#[cfg(feature = "lang-typescript")]
fn run_chain_on_a_fresh_typescript_repo_reaches_a_non_missing_state() -> Result<(), String> {
    let root = fresh_typescript_repo("positive")?;
    let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stdout = stdout_of(&output);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("run-chain step 1/3: check output:"),
        "{stdout}"
    );
    assert!(
        stdout.contains("run-chain step 2/3: gap ledger:"),
        "{stdout}"
    );
    let packet = packet(&root)?;
    assert_ne!(
        packet["selected"]["state"].as_str().unwrap_or_default(),
        "missing_artifact",
        "{packet}"
    );
    assert!(root.join("target/ripr/reports/start-here.json").is_file());
    Ok(())
}

const TIMEOUT_ENV: &str = "RIPR_FIRST_PR_RUN_CHAIN_STEP_TIMEOUT_SECS";

#[test]
fn an_unparseable_step_timeout_env_is_refused_before_any_step_runs() -> Result<(), String> {
    let root = fresh_repo("bad-timeout")?;
    let output = run_env(
        &root,
        env!("CARGO_BIN_EXE_ripr"),
        &["first-pr", "--base", "main", "--run-chain"],
        &[(TIMEOUT_ENV, "soon")],
    )?;
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(TIMEOUT_ENV) && stderr.contains("set it"),
        "{stderr}"
    );
    assert!(!root.join("target/ripr/reports/start-here.json").exists());
    assert!(!stdout_of(&output).contains("run-chain step"));
    Ok(())
}

#[test]
fn a_zero_step_timeout_env_disables_the_bound_and_the_chain_still_runs() -> Result<(), String> {
    let root = fresh_repo("zero-timeout")?;
    let output = run_env(
        &root,
        env!("CARGO_BIN_EXE_ripr"),
        &["first-pr", "--base", "main", "--run-chain"],
        &[(TIMEOUT_ENV, "0")],
    )?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout_of(&output).contains("run-chain step 1/3"));
    Ok(())
}

#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
/// A preview-language repository (no `Cargo.toml`): `main` holds the base,
/// `feature` holds one committed predicate change that a related test reaches.
fn preview_repo(
    label: &str,
    manifest: (&str, &str),
    source: &str,
    test: &str,
    base_src: &str,
    changed_src: &str,
) -> Result<PathBuf, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-11720-{label}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    for rel in [source, test] {
        let parent = root.join(rel);
        fs::create_dir_all(parent.parent().ok_or("no parent")?).map_err(|err| err.to_string())?;
    }
    fs::write(root.join(manifest.0), manifest.1).map_err(|err| err.to_string())?;
    fs::write(root.join(".gitignore"), "target\nnode_modules\n").map_err(|err| err.to_string())?;
    fs::write(root.join(source), base_src).map_err(|err| err.to_string())?;
    fs::write(
        root.join(test),
        if test.ends_with(".py") {
            "from pkg.mod import add\n\ndef test_add():\n    assert add(1, 2) == 3\n"
        } else {
            "import { expect, test } from \"vitest\";\nimport { add } from \"./mod\";\n\ntest(\"adds\", () => {\n  expect(add(1, 2)).toBe(3);\n});\n"
        },
    )
    .map_err(|err| err.to_string())?;
    git(&root, &["init", "-q", "-b", "main"])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    git(&root, &["checkout", "-q", "-b", "feature"])?;
    fs::write(root.join(source), changed_src).map_err(|err| err.to_string())?;
    git(&root, &["commit", "-q", "-am", "change"])?;
    Ok(root)
}

#[cfg(feature = "lang-python")]
fn python_repo(label: &str) -> Result<PathBuf, String> {
    preview_repo(
        label,
        (
            "pyproject.toml",
            "[project]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        ),
        "pkg/mod.py",
        "tests/test_mod.py",
        "def add(a, b):\n    return a + b\n",
        "def add(a, b):\n    if a > 10:\n        return a\n    return a + b\n",
    )
}

#[cfg(feature = "lang-typescript")]
fn typescript_repo(label: &str, base_guard: &str) -> Result<PathBuf, String> {
    preview_repo(
        label,
        (
            "package.json",
            "{\"name\":\"demo\",\"version\":\"0.1.0\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n",
        ),
        "src/mod.ts",
        "src/mod.test.ts",
        &format!(
            "export function add(a: number, b: number): number {{\n{base_guard}  return a + b;\n}}\n"
        ),
        "export function add(a: number, b: number): number {\n  if (a > 10) {\n    return a;\n  }\n  return a + b;\n}\n",
    )
}

#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
/// Pins the actual preview-language behavior: the chain runs the
/// check-output route (one `ripr check` run, then the gap ledger), never the
/// repo-exposure scan, says so in its disclosure, and ends in a preview-limited
/// verdict instead of a missing artifact.
fn assert_preview_chain(root: &Path, language: &str) -> Result<(), String> {
    let output = ripr(root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stdout = stdout_of(&output);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("(check run, gap ledger, review cards)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("(target/ripr/reports/check.json, "),
        "{stdout}"
    );
    assert!(!stdout.contains("repo-exposure"), "{stdout}");
    assert!(
        stdout.contains("run-chain step 1/3: check output: ripr check "),
        "{stdout}"
    );
    assert!(
        stdout.contains("run-chain step 2/3: gap ledger: ripr reports gap-ledger --check-output "),
        "{stdout}"
    );
    assert!(
        stdout.contains("run-chain step 3/3: review cards: not run;"),
        "{stdout}"
    );
    for artifact in [
        "target/ripr/reports/check.json",
        "target/ripr/reports/gap-decision-ledger.json",
        "target/ripr/reports/start-here.json",
    ] {
        assert!(root.join(artifact).is_file(), "missing {artifact}");
    }
    assert!(!root.join("target/ripr/reports/repo-exposure.json").exists());
    assert!(!root.join("target/ripr/review/comments.json").exists());
    assert!(stdout.contains("State: top gap"), "{stdout}");
    assert!(
        stdout.contains(&format!("static limit `{language}_preview`")),
        "{stdout}"
    );
    let packet = packet(root)?;
    assert_ne!(packet["selected"]["state"], "missing_artifact", "{packet}");
    // A second run re-runs neither the check nor the ledger; only the
    // skipped cards step is listed again, still not run.
    let rerun = ripr(root, &["first-pr", "--base", "main", "--run-chain"])?;
    assert!(rerun.status.success());
    let rerun_stdout = stdout_of(&rerun);
    assert!(
        rerun_stdout.contains("run-chain step 1/1: review cards: not run;"),
        "{rerun_stdout}"
    );
    assert!(
        !rerun_stdout.contains("run-chain step 1/3"),
        "{rerun_stdout}"
    );
    // A failing first step stops with the printed command as the next step.
    fs::remove_dir_all(root.join("target")).map_err(|err| err.to_string())?;
    fs::create_dir_all(root.join("target/ripr")).map_err(|err| err.to_string())?;
    fs::write(root.join("target/ripr/reports"), "not a directory")
        .map_err(|err| err.to_string())?;
    let failed = ripr(root, &["first-pr", "--base", "main", "--run-chain"])?;
    let stderr = String::from_utf8_lossy(&failed.stderr).to_string();
    assert_eq!(failed.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("stopped at step 1/3 (check output)"),
        "{stderr}"
    );
    assert!(
        stderr
            .contains("Fix the cause and rerun, or run the printed command yourself: ripr check "),
        "{stderr}"
    );
    assert!(!root.join("target/ripr/reports/start-here.json").exists());
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn run_chain_in_a_python_repo_runs_the_check_output_route() -> Result<(), String> {
    assert_preview_chain(&python_repo("py-chain")?, "python")
}

#[test]
#[cfg(feature = "lang-typescript")]
fn run_chain_in_a_typescript_repo_runs_the_check_output_route() -> Result<(), String> {
    let old = "  if (a >= 10) {\n    return a;\n  }\n";
    assert_preview_chain(&typescript_repo("ts-chain", old)?, "typescript")
}

#[test]
#[cfg(feature = "lang-typescript")]
fn run_chain_keeps_an_unsupported_inserted_guard_advisory() -> Result<(), String> {
    let root = typescript_repo("ts-inserted", "")?;
    let classes = ["infection_unknown", "reachable_unrevealed"];
    assert_advisory_chain(root, "typescript", &classes)
}

#[cfg(feature = "lang-typescript")]
fn assert_unknown_preview_chain(extension: &str, language: &str) -> Result<(), String> {
    let root = preview_repo(
        &format!("{extension}-unknown"),
        (
            "package.json",
            "{\"name\":\"demo\",\"type\":\"module\",\"devDependencies\":{\"vitest\":\"1.0.0\"}}\n",
        ),
        &format!("src/mod.{extension}"),
        &format!("src/mod.test.{extension}"),
        "export function add(a, b) {\n  return validate(a) + b;\n}\nfunction validate(a) {\n  if (a > 0) {\n    return a;\n  }\n  throw new Error('positive only');\n}\n",
        "export function add(a, b) {\n  return validate(a) + b;\n}\nfunction validate(a) {\n  if (a >= 0) {\n    return a;\n  }\n  throw new Error('positive only');\n}\n",
    )?;
    assert_advisory_chain(root, language, &["static_unknown"])
}

#[cfg(feature = "lang-typescript")]
fn assert_advisory_chain(root: PathBuf, language: &str, classes: &[&str]) -> Result<(), String> {
    let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    assert!(output.status.success(), "{}", stdout_of(&output));
    let check: Value = serde_json::from_str(
        &fs::read_to_string(root.join("target/ripr/reports/check.json"))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let findings = check["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), classes.len(), "{check}");
    for (finding, class) in findings.iter().zip(classes) {
        assert_eq!(finding["classification"], *class, "{check}");
        assert!(finding.get("typescript_repair_packet").is_none());
    }
    assert_eq!(findings[0]["language"], language);
    assert_eq!(
        findings[0]["preview_actionability"]["repair_packet_ready"],
        false
    );
    let reason = findings[0]["preview_actionability"]["why_not_actionable"]
        .as_str()
        .ok_or("missing reason")?;
    assert!(!reason.is_empty());
    let ledger: Value = serde_json::from_str(
        &fs::read_to_string(root.join("target/ripr/reports/gap-decision-ledger.json"))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let records = ledger["records"].as_array().ok_or("missing records")?;
    assert_eq!(records.len(), 1, "{ledger}");
    assert_eq!(records[0]["language"], language);
    assert_eq!(records[0]["gap_state"], "static_limitation");
    assert_eq!(records[0]["static_limit_detail"], reason);
    assert!(records[0]["repair_route"].is_null());
    let result = packet(&root)?;
    assert_eq!(
        result["selected"]["reason_code"],
        "source_currentness_unavailable"
    );
    // #20681: the finding's own limit leads and is printed once, and the
    // state does not read as a broken artifact.
    let stdout = stdout_of(&output);
    assert_eq!(stdout.matches(reason).count(), 1, "{stdout}");
    assert!(stdout.contains("State: manual review needed\n"), "{stdout}");
    assert!(
        stdout
            .contains("Recovery reason: The check has no finding that comes with a ready repair."),
        "{stdout}"
    );
    assert!(
        stdout.contains("not the same as nothing left to do"),
        "{stdout}"
    );
    assert!(!stdout.contains("add `--run-chain`"), "{stdout}");
    assert!(!stdout_of(&output).contains("projected no records"));
    // The advisory row does not manufacture a current no-action success.
    let checked = ripr(&root, &["first-pr", "--base", "main", "--check"])?;
    assert_eq!(checked.status.code(), Some(2));
    for (label, pointer, replacement) in [
        ("unsupported", "/findings/0/language", Value::from("rust")),
        (
            "missing-reason",
            "/findings/0/preview_actionability/why_not_actionable",
            Value::from(""),
        ),
        (
            "ready",
            "/findings/0/preview_actionability/repair_packet_ready",
            Value::from(true),
        ),
        (
            "exposed",
            "/findings/0/classification",
            Value::from("exposed"),
        ),
        (
            "no-path",
            "/findings/0/classification",
            Value::from("no_static_path"),
        ),
        (
            "already-observed",
            "/findings/0/preview_actionability/gap_state",
            Value::from("already_observed"),
        ),
    ] {
        let mut control = check.clone();
        *control
            .pointer_mut(pointer)
            .ok_or("missing control field")? = replacement;
        fs::write(root.join("control-check.json"), control.to_string())
            .map_err(|e| e.to_string())?;
        let output = ripr(
            &root,
            &[
                "reports",
                "gap-ledger",
                "--check-output",
                "control-check.json",
                "--out",
                "control-ledger.json",
                "--out-md",
                "control-ledger.md",
            ],
        )?;
        assert!(output.status.success(), "{label}: {}", stdout_of(&output));
        let ledger: Value = serde_json::from_str(
            &fs::read_to_string(root.join("control-ledger.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let records = ledger["records"]
            .as_array()
            .ok_or("missing control records")?;
        assert!(
            records
                .iter()
                .all(|record| record["gap_state"] != "static_limitation"),
            "{label}: {ledger}"
        );
    }
    fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-typescript")]
fn run_chain_retains_javascript_unknown_as_advisory_limitation() -> Result<(), String> {
    assert_unknown_preview_chain("js", "javascript")
}

#[test]
#[cfg(feature = "lang-typescript")]
fn run_chain_retains_typescript_unknown_as_advisory_limitation() -> Result<(), String> {
    assert_unknown_preview_chain("ts", "typescript")
}

/// A Python repository with a Cargo package at the same root (#21573).
#[cfg(feature = "lang-python")]
fn rust_and_python_repo(label: &str) -> Result<PathBuf, String> {
    let root = python_repo(label)?;
    git(&root, &["checkout", "-q", "main"])?;
    fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("src/lib.rs", BASE_SRC),
        (
            "ripr.toml",
            "[languages]\nenabled = [\"rust\", \"python\"]\n",
        ),
    ] {
        fs::write(root.join(path), text).map_err(|err| err.to_string())?;
    }
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "rust"])?;
    git(&root, &["checkout", "-q", "feature"])?;
    git(&root, &["merge", "-q", "--no-edit", "main"])?;
    Ok(root)
}

#[test]
#[cfg(feature = "lang-python")]
fn a_python_only_change_beside_a_cargo_package_runs_the_check_output_route() -> Result<(), String> {
    assert_preview_chain(&rust_and_python_repo("py-beside-rust")?, "python")
}

#[test]
#[cfg(feature = "lang-python")]
fn a_change_the_rust_report_covers_keeps_the_rust_route() -> Result<(), String> {
    // Python and Rust change together.
    let both = rust_and_python_repo("py-and-rust")?;
    let commented = format!("// A note.\n{BASE_SRC}");
    fs::write(both.join("src/lib.rs"), commented).map_err(|err| err.to_string())?;
    git(&both, &["commit", "-q", "-am", "rust note"])?;
    // Only a Python test changes.
    let test_only = rust_and_python_repo("py-test-only")?;
    git(&test_only, &["checkout", "-q", "-b", "tests", "main"])?;
    fs::write(
        test_only.join("tests/test_mod.py"),
        "from pkg.mod import add\n\ndef test_add():\n    assert add(2, 2) == 4\n",
    )
    .map_err(|err| err.to_string())?;
    git(&test_only, &["commit", "-q", "-am", "test"])?;

    for (root, names_the_unread_code) in [(both, true), (test_only, false)] {
        let output = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
        let stdout = stdout_of(&output);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("repo-exposure"), "{stdout}");
        let packet = packet(&root)?;
        assert_eq!(packet["selected"]["state"], "no_action", "{packet}");
        assert_eq!(
            packet
                .to_string()
                .contains("This report read only the Rust files"),
            names_the_unread_code,
            "{packet}"
        );
    }
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn a_rust_ledger_left_behind_says_it_did_not_read_a_python_only_change() -> Result<(), String> {
    let root = rust_and_python_repo("py-old-rust-ledger")?;
    git(&root, &["checkout", "-q", "-b", "rust", "main"])?;
    fs::write(root.join("src/lib.rs"), format!("// A note.\n{BASE_SRC}"))
        .map_err(|err| err.to_string())?;
    git(&root, &["commit", "-q", "-am", "rust note"])?;
    let rust = ripr(&root, &["first-pr", "--base", "main", "--run-chain"])?;
    assert!(rust.status.success(), "{}", stdout_of(&rust));
    assert!(
        !packet(&root)?
            .to_string()
            .contains("read only the Rust files")
    );

    git(&root, &["checkout", "-q", "-"])?;
    let output = ripr(&root, &["first-pr", "--base", "main"])?;
    let packet = packet(&root)?;
    assert_eq!(packet["selected"]["state"], "no_action", "{packet}");
    assert!(
        packet
            .to_string()
            .contains("This report read only the Rust files"),
        "{}{packet}",
        stdout_of(&output)
    );
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn a_base_spelled_like_an_option_is_read_as_a_revision() -> Result<(), String> {
    let root = rust_and_python_repo("option-base")?;
    let names = || -> Result<Vec<String>, String> {
        let mut names = fs::read_dir(&root)
            .map_err(|err| err.to_string())?
            .map(|entry| {
                entry
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .map_err(|err| err.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        names.retain(|name| name != "target");
        names.sort();
        Ok(names)
    };
    let before = names()?;
    for extra in [&[][..], &["--run-chain"][..]] {
        let mut args = vec!["first-pr", "--base=--output=named", "--head", "HEAD"];
        args.extend_from_slice(extra);
        ripr(&root, &args)?;
        assert_eq!(names()?, before, "{args:?}");
    }
    Ok(())
}
