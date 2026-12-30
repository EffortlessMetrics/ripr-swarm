#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::{editor_next_step_for_unresolved_base, editor_next_step_outside_git};
use crate::testing::fixture_git::fixture_git_ok as git;
use std::path::{Path, PathBuf};

struct Repository(PathBuf);

impl Repository {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repository(label: &str, branch: &str) -> Result<Repository, String> {
    let root = Repository(std::env::temp_dir().join(format!(
        "ripr-21109-{label}-{}",
        crate::testing::unique_temp_suffix()
    )));
    std::fs::create_dir_all(root.path()).map_err(|error| format!("create root: {error}"))?;
    git(root.path(), &["init", "-q"])?;
    git(
        root.path(),
        &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
    )?;
    Ok(root)
}

fn commit(root: &Path) -> Result<(), String> {
    git(
        root,
        &[
            "-c",
            "user.name=RIPR Test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ],
    )
}

/// #21109: a repository whose only branch is `trunk` has no `main` to set.
/// `HEAD` is a base it does have.
#[test]
fn a_single_odd_branch_is_told_to_use_head_not_main() -> Result<(), String> {
    let root = repository("next-step-trunk", "trunk")?;
    commit(root.path())?;
    for requested in [None, Some("no-such-ref")] {
        let step = editor_next_step_for_unresolved_base(root.path(), requested, None)
            .ok_or("a resolvable HEAD must give a step")?;
        assert!(step.contains("`HEAD`"), "{requested:?}: {step}");
        assert!(!step.contains("main"), "{requested:?}: {step}");
    }
    Ok(())
}

/// Whether the saved files can be compared with `base`, as a refresh does.
fn refresh_works(root: &Path, base: Option<&str>) -> bool {
    super::super::load_worktree_diff_with_effective_base_core(root, base, None).is_ok()
}

/// Before the first commit, a commit is enough only where it creates the
/// default base. `HEAD` works at once everywhere.
#[test]
fn a_repository_without_commits_is_told_what_makes_the_refresh_work() -> Result<(), String> {
    for (label, branch, requested, config, commit_is_enough) in [
        ("main", "main", None, "", true),
        ("master", "master", None, "", true),
        ("trunk", "trunk", None, "", false),
        ("wrong-base", "main", Some("origin/main"), "", false),
        (
            "config",
            "main",
            None,
            "[analysis]\nbase_ref = \"no-such-ref\"\n",
            false,
        ),
    ] {
        let root = repository(&format!("next-step-unborn-{label}"), branch)?;
        std::fs::write(root.path().join("ripr.toml"), config)
            .map_err(|error| format!("write ripr.toml: {error}"))?;
        let step = editor_next_step_for_unresolved_base(root.path(), requested, None)
            .ok_or("an unborn HEAD must give a step")?;
        assert_eq!(
            step.starts_with("Commit once"),
            commit_is_enough,
            "{label}: {step}"
        );
        assert_eq!(
            step.contains("`HEAD`"),
            !commit_is_enough,
            "{label}: {step}"
        );
        git(root.path(), &["add", "-A"])?;
        assert!(refresh_works(root.path(), Some("HEAD")), "{label}");
        commit(root.path())?;
        assert_eq!(
            refresh_works(root.path(), requested),
            commit_is_enough,
            "{label}"
        );
    }
    Ok(())
}

/// The default base resolves but shares no history with `HEAD`, as in a
/// shallow clone. Clearing the setting would fail again, so `HEAD` is named.
#[test]
fn a_default_base_without_common_history_is_not_offered() -> Result<(), String> {
    let root = repository("next-step-no-history", "main")?;
    commit(root.path())?;
    git(root.path(), &["checkout", "-q", "--orphan", "feature"])?;
    // Another tree: the same one could give the very same commit again.
    std::fs::write(root.path().join("feature.txt"), "feature\n")
        .map_err(|error| format!("write feature.txt: {error}"))?;
    git(root.path(), &["add", "-A"])?;
    commit(root.path())?;
    let step = editor_next_step_for_unresolved_base(root.path(), Some("no-such-ref"), None)
        .ok_or("a resolvable HEAD must give a step")?;
    assert!(step.starts_with("Set `ripr.baseRef` to `HEAD`"), "{step}");
    assert!(!refresh_works(root.path(), None));
    assert!(refresh_works(root.path(), Some("HEAD")));
    Ok(())
}

/// A wrong `ripr.baseRef` where the default base resolves: clearing it works,
/// and the step names the base that is then used.
#[test]
fn a_wrong_editor_base_names_the_default_base_that_resolves() -> Result<(), String> {
    let root = repository("next-step-wrong-base", "master")?;
    commit(root.path())?;
    let step = editor_next_step_for_unresolved_base(root.path(), Some("no-such-ref"), None)
        .ok_or("a resolvable default base must give a step")?;
    assert!(
        step.starts_with("Clear `ripr.baseRef` to compare with `master`"),
        "{step}"
    );
    Ok(())
}

/// A wrong `analysis.base_ref` is repaired in ripr.toml, not in the editor.
#[test]
fn a_wrong_repository_base_names_ripr_toml() -> Result<(), String> {
    let root = repository("next-step-config-base", "main")?;
    commit(root.path())?;
    std::fs::write(
        root.path().join("ripr.toml"),
        "[analysis]\nbase_ref = \"no-such-ref\"\n",
    )
    .map_err(|error| format!("write ripr.toml: {error}"))?;
    let step = editor_next_step_for_unresolved_base(root.path(), None, None)
        .ok_or("a configured base must give a step")?;
    assert!(step.contains("`analysis.base_ref` in ripr.toml"), "{step}");
    Ok(())
}

/// Inside a repository there is no "outside Git" step.
#[test]
fn a_repository_gets_no_outside_git_step() -> Result<(), String> {
    let root = repository("next-step-inside", "main")?;
    assert_eq!(editor_next_step_outside_git(root.path(), None), None);
    Ok(())
}

/// `git checkout --orphan` in a repository with commits: the step must not say
/// that the repository has none, and `HEAD` must work.
#[test]
fn an_orphan_branch_is_told_about_the_branch_not_the_repository() -> Result<(), String> {
    let root = repository("next-step-orphan", "main")?;
    commit(root.path())?;
    git(root.path(), &["checkout", "-q", "--orphan", "fresh"])?;
    let step = editor_next_step_for_unresolved_base(root.path(), Some("no-such-ref"), None)
        .ok_or("an orphan branch must give a step")?;
    assert!(
        step.starts_with("The checked-out branch has no commits yet") && step.contains("`HEAD`"),
        "{step}"
    );
    assert!(refresh_works(root.path(), Some("HEAD")));
    Ok(())
}

/// Git calls a repository with an empty `HEAD` file "not a git repository".
/// `git init` would leave it broken, so no such step is given.
#[test]
fn a_damaged_repository_is_not_told_to_run_git_init() -> Result<(), String> {
    let root = repository("next-step-damaged", "main")?;
    commit(root.path())?;
    std::fs::write(root.path().join(".git/HEAD"), "")
        .map_err(|error| format!("empty HEAD: {error}"))?;
    assert_eq!(editor_next_step_outside_git(root.path(), None), None);
    Ok(())
}
