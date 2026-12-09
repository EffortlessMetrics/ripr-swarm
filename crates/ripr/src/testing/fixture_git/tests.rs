#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "testing"))]
use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static FIXTURE_GIT_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Fixture root that removes itself on every exit path, so a failing
/// test never leaks its temp directory.
struct TempDirGuard(PathBuf);

impl std::ops::Deref for TempDirGuard {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_root(label: &str) -> Result<TempDirGuard, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("clock before UNIX_EPOCH: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-fixture-git-{label}-{}-{}-{stamp}",
        std::process::id(),
        FIXTURE_GIT_COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&root)
        .map_err(|err| format!("create {} failed: {err}", root.display()))?;
    Ok(TempDirGuard(root))
}

#[test]
fn builds_a_committed_fixture_repo() -> Result<(), String> {
    let root = unique_root("committed")?;
    fixture_git_ok(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
    fixture_git_ok(&root, &["config", "user.name", "RIPR Test"])?;
    fixture_git_ok(&root, &["config", "commit.gpgSign", "false"])?;
    std::fs::write(root.join("marker.txt"), "fixture\n")
        .map_err(|err| format!("write marker failed: {err}"))?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-qm", "baseline"])?;
    fixture_git_ok(&root, &["rev-parse", "--verify", "HEAD"])?;
    Ok(())
}

#[test]
fn fixture_git_cannot_leave_background_maintenance_running() -> Result<(), String> {
    let root = unique_root("no-background")?;
    fixture_git_ok(&root, &["-c", "init.templateDir=", "init", "-q"])?;
    // A repository that asks for background maintenance still gets none:
    // the per-invocation configuration outranks the repository's.
    fixture_git_ok(&root, &["config", "maintenance.auto", "true"])?;
    fixture_git_ok(&root, &["config", "gc.auto", "1"])?;
    for (key, want) in [("maintenance.auto", "false"), ("gc.auto", "0")] {
        let effective = fixture_git_stdout(&root, &["config", "--get", key])?;
        if effective != want {
            return Err(format!(
                "fixture git resolves {key} to {effective:?}, want {want:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn reports_a_failing_git_command() -> Result<(), String> {
    let root = unique_root("failing")?;
    match fixture_git_ok(&root, &["no-such-command-xyz"]) {
        Ok(()) => Err("unknown git command unexpectedly succeeded".to_string()),
        Err(error) if error.contains("failed") => Ok(()),
        Err(error) => Err(format!("unexpected error shape: {error}")),
    }
}

#[test]
fn resolves_the_subcommand_past_global_options() -> Result<(), String> {
    if fixture_subcommand(&["-c", "init.templateDir=", "init", "-q"]) != Some("init") {
        return Err("global -c pair must resolve to the init subcommand".to_string());
    }
    if fixture_subcommand(&["commit", "-qm", "baseline"]) != Some("commit") {
        return Err("plain commit must resolve to itself".to_string());
    }
    if fixture_subcommand(&["-c"]).is_some() {
        return Err("dangling global option must resolve to no subcommand".to_string());
    }
    Ok(())
}

#[test]
fn retries_init_past_global_options_on_timeout() -> Result<(), String> {
    let root = unique_root("timeout-globals")?;
    match fixture_git_ok_with_deadline(&root, &["-c", "init.templateDir=", "init"], Duration::ZERO)
    {
        Ok(()) => Err("zero-deadline init unexpectedly succeeded".to_string()),
        // A retry ran (and timed out too): the `-c`-prefixed init was
        // recognized as the retryable subcommand.
        Err(error) if error.contains("retry timed out") => Ok(()),
        Err(error) => Err(format!("unexpected error shape: {error}")),
    }
}

#[test]
fn retries_detached_checkout_but_not_branch_creation() -> Result<(), String> {
    let root = unique_root("timeout-checkout")?;
    match fixture_git_ok_with_deadline(&root, &["checkout", "--detach", "deadbeef"], Duration::ZERO)
    {
        Ok(()) => return Err("zero-deadline checkout unexpectedly succeeded".to_string()),
        Err(error) if error.contains("retry timed out") => {}
        Err(error) => {
            return Err(format!("unexpected detached-checkout error shape: {error}"));
        }
    }
    match fixture_git_ok_with_deadline(&root, &["checkout", "-b", "probe-branch"], Duration::ZERO) {
        Ok(()) => Err("zero-deadline branch creation unexpectedly succeeded".to_string()),
        Err(error) if !error.contains("retry timed out") => Ok(()),
        Err(error) => Err(format!("stateful checkout must not retry, got: {error}")),
    }
}

#[test]
fn zero_deadline_retries_then_reports_a_timeout() -> Result<(), String> {
    let root = unique_root("timeout-retry")?;
    match fixture_git_ok_with_deadline(&root, &["init"], Duration::ZERO) {
        Ok(()) => Err("zero-deadline init unexpectedly succeeded".to_string()),
        Err(error) if error.contains("retry timed out") => Ok(()),
        Err(error) => Err(format!("unexpected error shape: {error}")),
    }
}

#[test]
fn zero_deadline_never_retries_a_non_idempotent_command() -> Result<(), String> {
    let root = unique_root("timeout-no-retry")?;
    match fixture_git_ok_with_deadline(&root, &["reset"], Duration::ZERO) {
        Ok(()) => Err("zero-deadline reset unexpectedly succeeded".to_string()),
        Err(error)
            if error.contains(crate::git::GIT_INVOCATION_TIMEOUT_PREFIX)
                && !error.contains("retry timed out") =>
        {
            Ok(())
        }
        Err(error) => Err(format!("unexpected error shape: {error}")),
    }
}

#[test]
fn zero_deadline_commit_reports_the_probe_failure() -> Result<(), String> {
    let root = unique_root("timeout-commit")?;
    match fixture_git_ok_with_deadline(&root, &["commit", "-m", "x"], Duration::ZERO) {
        Ok(()) => Err("zero-deadline commit unexpectedly succeeded".to_string()),
        // The pre-commit HEAD probe already fails on the zero
        // deadline; that probe error (not a fabricated `None`)
        // surfaces instead of a reconcile decision.
        Err(error)
            if error.contains("probe fixture HEAD")
                && error.contains(crate::git::GIT_INVOCATION_TIMEOUT_PREFIX) =>
        {
            Ok(())
        }
        Err(error) => Err(format!("unexpected error shape: {error}")),
    }
}
