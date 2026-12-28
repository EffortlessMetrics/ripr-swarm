#![cfg(not(ripr_lib_test_skip = "edit_cage"))]
use super::super::tests::{GitFixture, git_fixture, write_fixture_file};
use super::{PATH_BYTES_PER_COMMAND, git_text, groups, path_copies, together};
use crate::testing::fixture_git::fixture_git_ok as git_ok;
use std::path::Path;

fn head(root: &Path) -> Result<String, String> {
    git_text(root, &["rev-parse", "HEAD"])
}

/// One file in each state a path commit tells apart, and its paths.
fn every_state() -> Result<(GitFixture, Vec<String>), String> {
    let fixture = git_fixture("all-path-copies")?;
    let root = fixture.root.clone();
    let git = |args: &[&str]| git_ok(&root, args);
    let write = |path: &str, text: &str| write_fixture_file(&fixture, path, text);
    let tracked = [
        "src/clean.rs",
        "src/edited.rs",
        "src/staged.rs",
        "src/staged then edited.rs",
        "src/removed.rs",
        "src/staged_removal.rs",
        "src/moved_from.rs",
        "src/chmod.rs",
        "src/hidden.rs",
        "src/[a].rs",
        "src/caf\u{e9}.rs",
    ];
    for path in tracked {
        write(path, &format!("pub fn {}() {{}}\n", path.len()))?;
    }
    git(&["add", "-A"])?;
    git(&["commit", "-qm", "states"])?;

    write("src/edited.rs", "edited\n")?;
    write("src/staged.rs", "staged\n")?;
    write("src/staged then edited.rs", "staged\n")?;
    write("src/[a].rs", "edited\n")?;
    write("src/caf\u{e9}.rs", "edited\n")?;
    write("src/added.rs", "added\n")?;
    write("src/untracked.rs", "untracked\n")?;
    write("src/intended.rs", "intended\n")?;
    git(&["add", "src/staged.rs", "src/staged then edited.rs"])?;
    git(&["add", "src/added.rs"])?;
    git(&["add", "-N", "src/intended.rs"])?;
    write("src/staged then edited.rs", "edited\n")?;
    std::fs::remove_file(root.join("src/removed.rs")).map_err(|err| err.to_string())?;
    git(&["rm", "-q", "src/staged_removal.rs"])?;
    git(&["mv", "src/moved_from.rs", "src/moved_to.rs"])?;
    git(&["update-index", "--chmod=+x", "src/chmod.rs"])?;
    git(&["update-index", "--skip-worktree", "src/hidden.rs"])?;
    write("src/hidden.rs", "edited\n")?;

    let untracked = [
        "src/added.rs",
        "src/untracked.rs",
        "src/intended.rs",
        "src/moved_to.rs",
        "src/never_existed.rs",
    ];
    let paths = tracked
        .iter()
        .chain(&untracked)
        .map(|path| path.to_string())
        .collect();
    Ok((fixture, paths))
}

#[test]
fn many_paths_read_together_match_each_path_read_alone() -> Result<(), String> {
    let (fixture, mut paths) = every_state()?;
    paths.push("src/clean.rs".to_string());
    let head = head(&fixture.root)?;
    let alone: Vec<_> = paths
        .iter()
        .map(|path| path_copies(&fixture.root, &head, path, true))
        .collect();
    let batched = together(&fixture.root, &head, &paths).ok_or("the paths were not read")?;
    for ((path, alone), batched) in paths.iter().zip(&alone).zip(&batched) {
        assert_eq!(alone, batched, "{path}");
    }
    assert_eq!(super::read(&fixture.root, &head, &paths), alone);
    Ok(())
}

/// Both sides of a conflict, and entries that are not regular files.
#[cfg(unix)]
#[test]
fn unmerged_and_special_entries_read_as_they_do_alone() -> Result<(), String> {
    let fixture = git_fixture("all-path-copies-special")?;
    let root = &fixture.root;
    std::os::unix::fs::symlink("pricing.rs", root.join("src/link.rs"))
        .map_err(|err| err.to_string())?;
    git_ok(root, &["add", "-A"])?;
    git_ok(root, &["commit", "-qm", "link"])?;
    git_ok(root, &["checkout", "-qb", "other"])?;
    write_fixture_file(&fixture, "src/pricing.rs", "other\n")?;
    git_ok(root, &["commit", "-qam", "other"])?;
    git_ok(root, &["checkout", "-q", "-"])?;
    write_fixture_file(&fixture, "src/pricing.rs", "ours\n")?;
    git_ok(root, &["commit", "-qam", "ours"])?;
    assert!(git_ok(root, &["merge", "-q", "other"]).is_err());
    let head = head(root)?;

    let files = ["src/pricing.rs", "src/link.rs", "tests/pricing.rs"].map(str::to_string);
    let alone: Vec<_> = files
        .iter()
        .map(|path| path_copies(root, &head, path, true))
        .collect();
    assert_eq!(together(root, &head, &files), Some(alone));

    // A directory answers for its children, so the group is not read together.
    let with_directory = ["src/pricing.rs", "src"].map(str::to_string);
    assert_eq!(together(root, &head, &with_directory), None);
    let read = super::read(root, &head, &with_directory);
    assert!(read[0].is_some());
    assert_eq!(read[1], None);
    Ok(())
}

/// A file replaced by a directory: one listed path is inside another.
#[test]
fn a_path_inside_another_listed_path_reads_as_it_does_alone() -> Result<(), String> {
    let fixture = git_fixture("all-path-copies-nested")?;
    let root = &fixture.root;
    write_fixture_file(&fixture, "src/shape", "file\n")?;
    git_ok(root, &["add", "-A"])?;
    git_ok(root, &["commit", "-qm", "file"])?;
    std::fs::remove_file(root.join("src/shape")).map_err(|err| err.to_string())?;
    write_fixture_file(&fixture, "src/shape/child", "child\n")?;
    git_ok(root, &["add", "-A"])?;
    std::fs::remove_dir_all(root.join("src/shape")).map_err(|err| err.to_string())?;
    let head = head(root)?;

    let paths = ["src/pricing.rs", "src/shape", "src/shape/child"].map(str::to_string);
    let alone: Vec<_> = paths
        .iter()
        .map(|path| path_copies(root, &head, path, true))
        .collect();
    assert_eq!(super::read(root, &head, &paths), alone);
    Ok(())
}

/// A directory replaced by a file: read together without the ancestor check,
/// `ls-tree` would leave the directory out and the file would look new.
#[test]
fn a_file_over_a_committed_directory_is_not_read_as_a_new_file() -> Result<(), String> {
    let fixture = git_fixture("all-path-copies-over-directory")?;
    let root = &fixture.root;
    write_fixture_file(&fixture, "src/shape/child", "child\n")?;
    git_ok(root, &["add", "-A"])?;
    git_ok(root, &["commit", "-qm", "directory"])?;
    std::fs::remove_dir_all(root.join("src/shape")).map_err(|err| err.to_string())?;
    write_fixture_file(&fixture, "src/shape", "file\n")?;
    git_ok(root, &["add", "-A"])?;
    let head = head(root)?;

    let paths = ["src/pricing.rs", "src/shape", "src/shape/child"].map(str::to_string);
    let read = super::read(root, &head, &paths);
    assert!(read[0].is_some());
    assert_eq!(read[1], None);
    assert_eq!(read[2], path_copies(root, &head, &paths[2], true));
    Ok(())
}

/// `status.showStash` prints a header before the first path's record.
#[test]
fn a_shown_stash_does_not_hide_a_path_record() -> Result<(), String> {
    let fixture = git_fixture("all-path-copies-stash")?;
    let root = &fixture.root;
    write_fixture_file(&fixture, "src/pricing.rs", "stashed\n")?;
    git_ok(root, &["stash", "-q"])?;
    git_ok(root, &["config", "status.showStash", "true"])?;
    write_fixture_file(&fixture, "src/pricing.rs", "edited\n")?;
    let head = head(root)?;

    let paths = ["src/pricing.rs", "tests/pricing.rs"].map(str::to_string);
    let alone: Vec<_> = paths
        .iter()
        .map(|path| path_copies(root, &head, path, true))
        .collect();
    for copies in &alone {
        assert_eq!(
            copies.as_ref().and_then(|copies| copies.commit_hazard()),
            None
        );
    }
    assert!(alone.iter().all(Option::is_some));
    assert_eq!(together(root, &head, &paths), Some(alone));
    Ok(())
}

#[test]
fn a_long_path_list_is_cut_to_fit_a_command_line_and_keeps_its_order() {
    let paths: Vec<String> = (0..1_000)
        .map(|at| format!("src/a/rather/long/directory/name/module_{at}.rs"))
        .collect();
    let groups = groups(&paths);
    assert!(groups.len() > 1);
    assert_eq!(groups.concat(), paths);
    for group in groups {
        assert!(
            group.iter().map(|path| path.len() + 1).sum::<usize>() <= PATH_BYTES_PER_COMMAND + 1
        );
    }
    assert!(super::groups(&[]).is_empty());
}
