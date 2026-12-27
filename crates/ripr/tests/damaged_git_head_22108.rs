//! #22108: damaged `.git` metadata must not read as "outside Git" or suggest `git init`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use ripr::analysis::{
    editor_next_step_for_unresolved_base, editor_next_step_outside_git, root_is_outside_git,
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_suffix() -> u64 {
    TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
}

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
    PathBuf::from(format!("/tmp/ripr-22108-it-{label}-{}", temp_suffix()))
}

fn repository(label: &str, branch: &str) -> Result<Repository, String> {
    let root = Repository(scratch_root(label));
    std::fs::create_dir_all(root.path()).map_err(|error| format!("create root: {error}"))?;
    fixture_git_ok(root.path(), &["init", "-q"])?;
    fixture_git_ok(
        root.path(),
        &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
    )?;
    Ok(root)
}

fn plain_directory(label: &str) -> Result<Repository, String> {
    let root = Repository(scratch_root(label));
    std::fs::create_dir_all(root.path()).map_err(|error| format!("create root: {error}"))?;
    Ok(root)
}

const UNBORN_COMMIT_ONCE_STEP: &str =
    "Commit once: this repository has no commits yet, so there is nothing to compare with.";
const UNBORN_HEAD_BASE_STEP: &str =
    "This repository has no commits yet: `git add` your files and set `ripr.baseRef` to `HEAD`.";

#[test]
fn truly_outside_git_still_suggests_git_init() -> Result<(), String> {
    let root = plain_directory("outside")?;
    assert!(root_is_outside_git(root.path(), None));
    let step =
        editor_next_step_outside_git(root.path(), None).ok_or("outside Git must get a step")?;
    assert!(step.contains("git init"), "{step}");
    Ok(())
}

#[test]
fn damaged_head_is_not_outside_git_and_gets_no_init_step() -> Result<(), String> {
    let root = repository("damaged-head", "main")?;
    std::fs::write(root.path().join(".git/HEAD"), "garbage\n")
        .map_err(|error| format!("write HEAD: {error}"))?;
    assert!(!root_is_outside_git(root.path(), None));
    assert_eq!(editor_next_step_outside_git(root.path(), None), None);
    Ok(())
}

#[test]
fn damaged_gitfile_is_not_outside_git() -> Result<(), String> {
    let root = plain_directory("gitfile")?;
    std::fs::write(
        root.path().join(".git"),
        "gitdir: /no/such/worktree-admin\n",
    )
    .map_err(|error| format!("write gitfile: {error}"))?;
    assert!(!root_is_outside_git(root.path(), None));
    assert_eq!(editor_next_step_outside_git(root.path(), None), None);
    Ok(())
}

#[test]
fn unborn_with_wrong_editor_base_gets_one_head_instruction() -> Result<(), String> {
    let root = repository("unborn-wrong-base", "main")?;
    let step = editor_next_step_for_unresolved_base(root.path(), Some("origin/main"), None)
        .ok_or("unborn repo must get a step")?;
    assert_eq!(step, UNBORN_HEAD_BASE_STEP, "{step}");
    assert!(!step.contains("Commit once"), "{step}");
    Ok(())
}

#[test]
fn unborn_main_without_wrong_base_can_commit_once() -> Result<(), String> {
    let root = repository("unborn-main", "main")?;
    let step = editor_next_step_for_unresolved_base(root.path(), None, None)
        .ok_or("unborn main must get a step")?;
    assert_eq!(step, UNBORN_COMMIT_ONCE_STEP, "{step}");
    Ok(())
}

#[test]
fn healthy_repository_is_unaffected() -> Result<(), String> {
    let root = repository("healthy", "main")?;
    fixture_git_ok(
        root.path(),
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
    )?;
    assert_eq!(editor_next_step_outside_git(root.path(), None), None);
    assert!(!root_is_outside_git(root.path(), None));
    Ok(())
}
