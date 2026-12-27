#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::{
    UNBORN_COMMIT_ONCE_STEP, UNBORN_HEAD_BASE_STEP, editor_next_step_for_unresolved_base,
    editor_next_step_outside_git,
};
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

fn scratch_root(label: &str) -> PathBuf {
    PathBuf::from(format!(
        "/tmp/ripr-22108-lib-{label}-{}",
        crate::testing::unique_temp_suffix()
    ))
}

fn repository(label: &str, branch: &str) -> Result<Repository, String> {
    let root = Repository(scratch_root(label));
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

fn plain_directory(label: &str) -> Result<Repository, String> {
    let root = Repository(scratch_root(label));
    std::fs::create_dir_all(root.path()).map_err(|error| format!("create root: {error}"))?;
    Ok(root)
}

/// A folder with no `.git` still gets the outside-Git step with `git init`.
#[test]
fn truly_outside_git_names_git_init() -> Result<(), String> {
    let root = plain_directory("outside")?;
    let step = editor_next_step_outside_git(root.path(), None)
        .ok_or("a non-repository must get an outside-Git step")?;
    assert!(step.contains("git init"), "{step}");
    Ok(())
}

/// A corrupt `HEAD` must not receive the outside-Git / `git init` step.
#[test]
fn damaged_head_gets_no_git_init_step() -> Result<(), String> {
    let root = repository("damaged-head", "main")?;
    std::fs::write(root.path().join(".git/HEAD"), "garbage\n")
        .map_err(|error| format!("write HEAD: {error}"))?;
    assert_eq!(
        editor_next_step_outside_git(root.path(), None),
        None,
        "damaged metadata is not outside Git"
    );
    Ok(())
}

/// With no commits and a wrong editor base, one non-contradictory instruction.
#[test]
fn unborn_with_wrong_editor_base_names_head_only() -> Result<(), String> {
    let root = repository("unborn-wrong-base", "main")?;
    let step = editor_next_step_for_unresolved_base(root.path(), Some("origin/main"), None)
        .ok_or("an unborn head must give a step")?;
    assert_eq!(step, UNBORN_HEAD_BASE_STEP, "{step}");
    assert!(!step.contains("Commit once"), "{step}");
    Ok(())
}

#[test]
fn unborn_on_main_without_config_gets_commit_once() -> Result<(), String> {
    let root = repository("unborn-main", "main")?;
    let step = editor_next_step_for_unresolved_base(root.path(), None, None)
        .ok_or("an unborn main branch must give a step")?;
    assert_eq!(step, UNBORN_COMMIT_ONCE_STEP, "{step}");
    Ok(())
}

/// A healthy repository is unaffected.
#[test]
fn healthy_repository_gets_no_outside_git_step() -> Result<(), String> {
    let root = repository("healthy", "main")?;
    commit(root.path())?;
    assert_eq!(editor_next_step_outside_git(root.path(), None), None);
    let step = editor_next_step_for_unresolved_base(root.path(), None, None)
        .ok_or("a resolved default-base failure still needs a step")?;
    assert!(step.contains("`ripr.baseRef`"), "{step}");
    Ok(())
}
