#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
fn only_gits_no_repository_answer_counts() {
    let outside = b"fatal: not a git repository (or any of the parent directories): .git\n";
    assert!(answer_means_outside_git(Some(128), outside));
    // Discovery stopped at a ceiling or a filesystem boundary: still absence.
    assert!(answer_means_outside_git(
        Some(128),
        b"fatal: not a git repository (or any parent up to mount point /)\n"
    ));
    // The same words at another exit status are not Git's refusal.
    assert!(!answer_means_outside_git(Some(0), outside));
    assert!(!answer_means_outside_git(Some(1), outside));
    assert!(!answer_means_outside_git(None, outside));
    // A damaged or refused repository is a different state.
    for stderr in [
        &b"fatal: invalid gitfile format: .git\n"[..],
        // `GIT_DIR` names a missing repository: nothing about this root.
        b"fatal: not a git repository: '/elsewhere/missing'\n",
        b"fatal: detected dubious ownership in repository at 'repo'\n",
        b"fatal: bad config line 3 in file .git/config\n",
        b"",
    ] {
        assert!(
            !answer_means_outside_git(Some(128), stderr),
            "{}",
            String::from_utf8_lossy(stderr)
        );
    }
}

struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_parent_outside_any_work_tree() -> Result<PathBuf, String> {
    let inside_repository = |dir: &Path| {
        Command::new("git")
            .current_dir(dir)
            .args(["rev-parse", "--is-inside-work-tree"])
            .output()
            .is_ok_and(|output| output.status.success())
    };
    for candidate in [
        Some(std::env::temp_dir()),
        std::env::var_os("RUNNER_TEMP").map(PathBuf::from),
        std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("Temp")),
        Some(PathBuf::from("/tmp")),
    ]
    .into_iter()
    .flatten()
    {
        if candidate.is_dir() && !inside_repository(&candidate) {
            return Ok(candidate);
        }
    }
    Err("no temp directory outside a Git work tree".to_string())
}

fn temp_dir(label: &str) -> Result<Scratch, String> {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = temp_parent_outside_any_work_tree()?.join(format!(
        "ripr-22108-{label}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    Ok(Scratch(path))
}

/// A plain directory without `.git` is outside Git.
#[test]
fn a_plain_directory_is_outside_git() -> Result<(), String> {
    let dir = temp_dir("plain")?;
    assert!(root_is_outside_git(dir.0.as_path(), None));
    Ok(())
}

/// `GIT_CEILING_DIRECTORIES` bounds marker discovery the same way Git does.
#[test]
fn enclosing_marker_walk_respects_git_ceiling_directories() -> Result<(), String> {
    let parent = temp_dir("ceiling-parent")?;
    let outer = parent.0.join("outer");
    let inner = outer.join("nested");
    std::fs::create_dir_all(&inner).map_err(|e| e.to_string())?;
    std::fs::write(parent.0.join(".git"), "gitdir: vanished\n").map_err(|e| e.to_string())?;

    assert!(
        enclosing_git_marker_present(&inner),
        "without a ceiling, a nested directory must see the parent's marker"
    );

    let ceiling = outer.canonicalize().map_err(|e| e.to_string())?;
    assert!(
        !enclosing_git_marker_present_with_ceilings(&inner, &[ceiling]),
        "the ceiling must hide markers above the fixture root"
    );
    Ok(())
}

/// Corrupt `HEAD` metadata is not "outside Git".
#[test]
fn damaged_head_is_not_outside_git() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    let dir = temp_dir("damaged-head")?;
    let repo = dir.0.as_path();
    run_git(repo, &["init", "-q"])?;
    run_git(repo, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    std::fs::write(repo.join(".git/HEAD"), "garbage\n").map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(repo, None));
    assert!(enclosing_git_marker_present(repo));
    let message = super::super::not_a_work_tree(repo, None).ok_or("damaged HEAD must refuse")?;
    assert!(
        message.contains("repository marker is present"),
        "{message}"
    );
    assert!(!message.contains("not inside a Git work tree"), "{message}");
    let child = repo.join("src");
    std::fs::create_dir_all(&child).map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(&child, None));
    Ok(())
}

/// A gitfile pointing at a missing gitdir is damage, not absence.
#[test]
fn dangling_gitfile_is_not_outside_git() -> Result<(), String> {
    let dir = temp_dir("dangling-gitfile")?;
    let root = dir.0.as_path();
    std::fs::write(root.join(".git"), "gitdir: /no/such/worktree-admin\n")
        .map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(root, None));
    let message = super::super::missing_gitdir_target_message(root)
        .ok_or("a dangling gitfile must be named")?;
    assert!(message.contains("gitdir"), "{message}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn broken_git_symlink_is_a_present_marker_not_outside_git() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let dir = temp_dir("broken-symlink")?;
    let root = dir.0.as_path();
    symlink("missing-git-target", root.join(".git")).map_err(|e| e.to_string())?;
    assert!(enclosing_git_marker_present(root));
    assert!(!root_is_outside_git(root, None));
    Ok(())
}

#[test]
fn a_repository_root_is_not_outside_git() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    let repo = temp_dir("repo")?;
    run_git(repo.0.as_path(), &["init", "-q"])?;
    assert!(!root_is_outside_git(repo.0.as_path(), None));
    // An invalid gitfile is damage, not absence.
    let gitfile = temp_dir("gitfile")?;
    std::fs::write(gitfile.0.join(".git"), "not a gitfile\n").map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(gitfile.0.as_path(), None));
    Ok(())
}

/// Pointing `--root` at the metadata directory is not "damaged marker" wording.
#[test]
fn git_metadata_directory_is_not_unreadable_marker_message() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    let repo = temp_dir("metadata-root")?;
    run_git(repo.0.as_path(), &["init", "-q"])?;
    let message = super::super::not_a_work_tree(&repo.0.join(".git"), None).ok_or("must refuse")?;
    assert!(
        !message.contains("repository marker is present"),
        "{message}"
    );
    Ok(())
}

/// Relative roots must still see a damaged parent repository.
#[test]
fn damaged_parent_seen_from_relative_child_root() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    let repo = temp_dir("relative-child")?;
    let root = repo.0.as_path();
    run_git(root, &["init", "-q"])?;
    run_git(root, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    std::fs::write(root.join(".git/HEAD"), "garbage\n").map_err(|e| e.to_string())?;
    let child = root.join("pkg");
    std::fs::create_dir_all(&child).map_err(|e| e.to_string())?;
    struct RestoreCwd(PathBuf);
    impl Drop for RestoreCwd {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }
    let _cwd = RestoreCwd(std::env::current_dir().map_err(|e| e.to_string())?);
    std::env::set_current_dir(&child).map_err(|e| e.to_string())?;
    let message =
        super::super::not_a_work_tree(Path::new("."), None).ok_or("damaged parent must refuse")?;
    assert!(
        message.contains("repository marker is present"),
        "{message}"
    );
    Ok(())
}
