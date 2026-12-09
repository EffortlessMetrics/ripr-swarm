#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "git"))]
use super::git_marker_above;
use std::path::PathBuf;

fn scratch(label: &str) -> PathBuf {
    let name = format!("ripr-missing-git-{label}-{}", std::process::id());
    let temp = std::env::temp_dir();
    let candidate = temp.join(&name);
    if candidate
        .parent()
        .is_none_or(|parent| git_marker_above(parent).is_none())
    {
        let _ = std::fs::remove_dir_all(&candidate);
        return candidate;
    }
    // The test harness can redirect the temp dir inside a work tree
    // (this repo's `target/`), where the enclosing marker would defeat
    // the no-marker cases. Move the scratch beside that work tree: the
    // first ancestor carrying no marker above it.
    for ancestor in temp.ancestors() {
        if git_marker_above(ancestor).is_none() {
            let dir = ancestor.join(&name);
            let _ = std::fs::remove_dir_all(&dir);
            return dir;
        }
    }
    candidate
}

fn setup(label: &str, base_rel: &str) -> Result<(PathBuf, PathBuf), String> {
    let root = scratch(label);
    let base = root.join(base_rel);
    std::fs::create_dir_all(&base)
        .map_err(|err| format!("create scratch base {}: {err}", base.display()))?;
    Ok((root, base))
}

#[test]
fn missing_git_dotgit_directory_above_base_is_a_marker() -> Result<(), String> {
    let (root, base) = setup("dir-marker", "target/ripr/cache")?;
    std::fs::create_dir_all(root.join(".git"))
        .map_err(|err| format!("create .git marker: {err}"))?;
    assert!(git_marker_above(&base).is_some());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn missing_git_plain_directory_without_marker_stays_admitted() -> Result<(), String> {
    // Extracted archives and exported trees have this shape.
    let (root, base) = setup("plain", "cache")?;
    assert!(git_marker_above(&base).is_none());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn missing_git_gitfile_with_gitdir_prefix_is_a_marker() -> Result<(), String> {
    // Linked worktrees and submodules: `.git` is a file.
    let (root, base) = setup("gitfile", "cache")?;
    std::fs::write(root.join(".git"), "gitdir: /elsewhere/.git/worktrees/w\n")
        .map_err(|err| format!("write gitfile: {err}"))?;
    assert!(git_marker_above(&base).is_some());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn missing_git_stray_dotgit_file_is_not_authority() -> Result<(), String> {
    let (root, base) = setup("stray", "cache")?;
    std::fs::write(root.join(".git"), "not a gitfile\n")
        .map_err(|err| format!("write stray .git: {err}"))?;
    assert!(git_marker_above(&base).is_none());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn missing_git_symlinked_base_resolves_to_marked_tree() -> Result<(), String> {
    // A cache dir linked into a work tree: the marker exists only on
    // the canonical path, so the lexical walk must not miss it.
    let (root, _base) = setup("symlink", "tree/cache")?;
    std::fs::create_dir_all(root.join(".git"))
        .map_err(|err| format!("create .git marker: {err}"))?;
    let link = root.join("link");
    std::os::unix::fs::symlink(root.join("tree"), &link)
        .map_err(|err| format!("link cache base: {err}"))?;
    assert!(git_marker_above(&link.join("cache")).is_some());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
