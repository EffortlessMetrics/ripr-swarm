#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::*;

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

fn temp_dir(label: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::PathBuf::from(format!(
        "/tmp/ripr-22108-{label}-{}-{}",
        std::process::id(),
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// A plain directory without `.git` is outside Git.
#[test]
fn a_plain_directory_is_outside_git() -> Result<(), String> {
    let dir = temp_dir("plain")?;
    assert!(root_is_outside_git(&dir, None));
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

/// Corrupt `HEAD` metadata is not "outside Git".
#[test]
fn damaged_head_is_not_outside_git() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    let repo = temp_dir("damaged-head")?;
    run_git(&repo, &["init", "-q"])?;
    run_git(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    std::fs::write(repo.join(".git/HEAD"), "garbage\n").map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(&repo, None));
    assert!(enclosing_git_marker_present(&repo));
    let message = super::super::not_a_work_tree(&repo, None).ok_or("damaged HEAD must refuse")?;
    assert!(
        message.contains("repository marker is present"),
        "{message}"
    );
    assert!(!message.contains("not inside a Git work tree"), "{message}");
    let child = repo.join("src");
    std::fs::create_dir_all(&child).map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(&child, None));
    let _ = std::fs::remove_dir_all(repo);
    Ok(())
}

/// A gitfile pointing at a missing gitdir is damage, not absence.
#[test]
fn dangling_gitfile_is_not_outside_git() -> Result<(), String> {
    let root = temp_dir("dangling-gitfile")?;
    std::fs::write(root.join(".git"), "gitdir: /no/such/worktree-admin\n")
        .map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(&root, None));
    let message = super::super::missing_gitdir_target_message(&root)
        .ok_or("a dangling gitfile must be named")?;
    assert!(message.contains("gitdir"), "{message}");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn a_repository_root_is_not_outside_git() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    let dir = |name: &str| -> Result<std::path::PathBuf, String> {
        let path = std::env::temp_dir().join(format!(
            "ripr-17728-{name}-{}-{}",
            std::process::id(),
            crate::testing::unique_temp_suffix()
        ));
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        Ok(path)
    };
    let repo = dir("repo")?;
    run_git(&repo, &["init", "-q"])?;
    assert!(!root_is_outside_git(&repo, None));
    // An invalid gitfile is damage, not absence.
    let gitfile = dir("gitfile")?;
    std::fs::write(gitfile.join(".git"), "not a gitfile\n").map_err(|e| e.to_string())?;
    assert!(!root_is_outside_git(&gitfile, None));
    let _ = std::fs::remove_dir_all(repo);
    let _ = std::fs::remove_dir_all(gitfile);
    Ok(())
}
