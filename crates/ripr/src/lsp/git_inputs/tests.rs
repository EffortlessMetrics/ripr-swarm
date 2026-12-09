#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use crate::lsp::tests::{run_lsp_scope_git, unique_lsp_test_root};

fn init_repo(root: &Path) -> Result<(), String> {
    run_lsp_scope_git(root, &["init"])?;
    run_lsp_scope_git(root, &["config", "user.email", "ripr@example.invalid"])?;
    run_lsp_scope_git(root, &["config", "user.name", "RIPR Test"])?;
    std::fs::write(
        root.join("lib.rs"),
        "pub fn gate() -> bool {\n    true\n}\n",
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    run_lsp_scope_git(root, &["add", "lib.rs"])?;
    run_lsp_scope_git(root, &["commit", "-m", "base"])
}

#[test]
fn resolution_contract_names_the_probe_and_version() {
    assert!(RESOLUTION_COMMAND.contains("rev-parse --verify"));
    assert_eq!(RESOLVER_VERSION, "lsp-git-inputs-v1");
    assert_eq!(GitInputResolution::Resolved.as_str(), "resolved");
    assert_eq!(GitInputResolution::LoaderDefault.as_str(), "loader_default");
    assert_eq!(GitInputResolution::Unresolved.as_str(), "unresolved");
}

#[test]
fn requested_base_resolves_once_to_the_same_commit_the_analysis_layer_reports() -> Result<(), String>
{
    let root = unique_lsp_test_root("git-inputs-resolved")?;
    init_repo(root.path())?;
    let record = ResolvedGitInputs::resolve(root.path(), Some("HEAD"), None);
    if record.resolution() != GitInputResolution::Resolved {
        return Err("requested base must resolve".to_string());
    }
    let expected = crate::analysis::resolve_base_commit(root.path(), Some("HEAD"), None)
        .ok_or_else(|| "analysis resolver must resolve HEAD".to_string())?;
    if record.resolved_base() != Some(expected.as_str()) {
        return Err(format!(
            "record {} != analysis resolver {expected}",
            record.resolved_base().unwrap_or("<none>")
        ));
    }
    if record.root() != root.path() || record.requested_base() != Some("HEAD") {
        return Err("record must bind its root and requested base".to_string());
    }
    Ok(())
}

#[test]
fn unrequested_base_resolves_the_loader_default_commit() -> Result<(), String> {
    // #2261 (RIPR-SPEC-0142 amendment): the loader-default state carries
    // the same commit the diff loader's default-base authority reports,
    // resolved once here rather than inside identity construction.
    let root = unique_lsp_test_root("git-inputs-loader-default")?;
    init_repo(root.path())?;
    // Pin the default branch name so the loader's default-base fallback
    // resolves deterministically regardless of host git defaults.
    run_lsp_scope_git(root.path(), &["branch", "-M", "main"])?;
    let record = ResolvedGitInputs::resolve(root.path(), None, None);
    if record.resolution() != GitInputResolution::LoaderDefault {
        return Err("unrequested base must record the loader-default state".to_string());
    }
    let (_base, expected) = crate::analysis::resolve_default_base_commit(root.path(), None)
        .map_err(|error| format!("fixture default base must resolve: {error}"))?;
    if record.resolved_base() != Some(expected.as_str()) {
        return Err(format!(
            "record {} != loader default-base commit {expected}",
            record.resolved_base().unwrap_or("<none>")
        ));
    }
    if record.requested_base().is_some() {
        return Err("loader-default record must carry no requested base".to_string());
    }
    Ok(())
}

#[test]
fn unrequested_base_fails_closed_when_no_default_base_resolves() {
    let record = ResolvedGitInputs::resolve(Path::new("/not-a-repo"), None, None);
    assert_eq!(record.resolution(), GitInputResolution::LoaderDefault);
    assert_eq!(record.resolved_base(), None);
    assert_eq!(record.requested_base(), None);
}

#[test]
fn missing_ref_fails_closed_as_unresolved() {
    let record = ResolvedGitInputs::resolve(Path::new("/not-a-repo"), Some("missing-ref"), None);
    assert_eq!(record.resolution(), GitInputResolution::Unresolved);
    assert_eq!(record.resolved_base(), None);
}

#[test]
fn timed_out_probe_fails_closed_as_unresolved() -> Result<(), String> {
    // #2303: a zero deadline fails every probe before spawning, so this
    // pins the timeout fail-closed contract deterministically — no hung
    // git required. A probe that cannot complete in time is recorded
    // exactly like an unresolvable ref, never as a fabricated commit.
    let root = unique_lsp_test_root("git-inputs-probe-timeout")?;
    init_repo(root.path())?;
    let record =
        ResolvedGitInputs::resolve(root.path(), Some("HEAD"), Some(std::time::Duration::ZERO));
    if record.resolution() != GitInputResolution::Unresolved {
        return Err(format!(
            "a timed-out probe must record Unresolved, got {}",
            record.resolution().as_str()
        ));
    }
    if record.resolved_base().is_some() {
        return Err("a timed-out probe must not fabricate a commit".to_string());
    }
    // The default-base path fails closed the same way: loader-default
    // state with no resolved commit.
    let default_record =
        ResolvedGitInputs::resolve(root.path(), None, Some(std::time::Duration::ZERO));
    if default_record.resolution() != GitInputResolution::LoaderDefault {
        return Err("unrequested base must keep the loader-default state".to_string());
    }
    if default_record.resolved_base().is_some() {
        return Err("a timed-out default-base probe must carry no commit".to_string());
    }
    // Without a deadline the same workspace resolves, proving the
    // failure above is the deadline and not the fixture.
    if ResolvedGitInputs::resolve(root.path(), Some("HEAD"), None).resolution()
        != GitInputResolution::Resolved
    {
        return Err("unbounded probe must resolve in the same repo".to_string());
    }
    Ok(())
}

#[test]
fn governs_binds_record_to_root_and_requested_base() -> Result<(), String> {
    let root = unique_lsp_test_root("git-inputs-governs")?;
    init_repo(root.path())?;
    let record = ResolvedGitInputs::resolve(root.path(), Some("HEAD"), None);
    if !record.governs(root.path(), Some("HEAD")) {
        return Err("record must govern its own inputs".to_string());
    }
    if record.governs(root.path(), Some("other")) || record.governs(root.path(), None) {
        return Err("requested base change must not be governed".to_string());
    }
    if record.governs(Path::new("/elsewhere"), Some("HEAD")) {
        return Err("root change must not be governed".to_string());
    }
    Ok(())
}

#[test]
fn dirty_tracked_worktree_does_not_change_the_resolved_inputs() -> Result<(), String> {
    let root = unique_lsp_test_root("git-inputs-dirty")?;
    init_repo(root.path())?;
    let clean = ResolvedGitInputs::resolve(root.path(), Some("HEAD"), None);
    std::fs::write(
        root.path().join("lib.rs"),
        "pub fn gate() -> bool {\n    false\n}\n",
    )
    .map_err(|error| format!("dirty the worktree: {error}"))?;
    let dirty = ResolvedGitInputs::resolve(root.path(), Some("HEAD"), None);
    if clean != dirty {
        return Err(
            "uncommitted edits must not alter resolved base identity; worktree scope \
                 changes the diff bytes, not the request's resolved base commit"
                .to_string(),
        );
    }
    Ok(())
}
