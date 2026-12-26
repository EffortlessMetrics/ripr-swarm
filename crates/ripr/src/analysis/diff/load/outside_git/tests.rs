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
