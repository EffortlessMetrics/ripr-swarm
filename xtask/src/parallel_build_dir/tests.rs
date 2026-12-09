use super::*;
use crate::tests::temp_dir;

fn never_contains(_parent: &Path, _child: &Path) -> bool {
    false
}

fn facts(root: &Path, target: &Path, others: &[&Path]) -> BuildDirFacts {
    let mut registered = vec![root.to_path_buf()];
    registered.extend(others.iter().map(|path| path.to_path_buf()));
    BuildDirFacts {
        workspace_root: root.to_path_buf(),
        target_directory: target.to_path_buf(),
        build_directory: None,
        registered_worktrees: registered,
        target_marker: None,
        build_marker: None,
    }
}

fn mkdirs(paths: &[&Path]) -> Result<(), String> {
    for path in paths {
        fs::create_dir_all(path).map_err(|err| format!("{}: {err}", path.display()))?;
    }
    Ok(())
}

#[test]
fn parallel_build_dir_private_default_target_passes() -> Result<(), String> {
    let base = temp_dir("pbd-private");
    let (a, b) = (base.join("a"), base.join("b"));
    mkdirs(&[&a, &b])?;
    judge(&facts(&a, &a.join("target"), &[&b]), path_contains)
}

#[test]
fn parallel_build_dir_private_external_target_passes() -> Result<(), String> {
    let base = temp_dir("pbd-external");
    let (a, b, tgt) = (base.join("a"), base.join("b"), base.join("tgt-a"));
    mkdirs(&[&a, &b, &tgt])?;
    judge(&facts(&a, &tgt, &[&b]), path_contains)
}

#[test]
fn parallel_build_dir_shared_dir_inside_sibling_worktree_is_refused() -> Result<(), String> {
    let base = temp_dir("pbd-shared");
    let (a, b) = (base.join("a"), base.join("b"));
    mkdirs(&[&a, &b.join("target")])?;
    let shared = facts(&a, &b.join("target"), &[&b]);
    let message = judge(&shared, path_contains).expect_err("shared dir must be refused");
    assert!(message.contains("lies inside worktree"), "{message}");
    Ok(())
}

#[test]
fn parallel_build_dir_build_directory_alone_shared_is_refused() -> Result<(), String> {
    let base = temp_dir("pbd-build");
    let (a, b, tgt) = (base.join("a"), base.join("b"), base.join("tgt"));
    mkdirs(&[&a, &b.join("target"), &tgt])?;
    let mut shared = facts(&a, &tgt, &[&b]);
    shared.build_directory = Some(b.join("target"));
    let message = judge(&shared, path_contains).expect_err("shared build dir must be refused");
    assert!(message.starts_with("build_directory"), "{message}");
    Ok(())
}

#[test]
fn parallel_build_dir_parent_of_worktrees_is_refused() -> Result<(), String> {
    let base = temp_dir("pbd-parent");
    let (a, b) = (base.join("a"), base.join("b"));
    mkdirs(&[&a, &b])?;
    let message = judge(&facts(&a, &base, &[&b]), path_contains)
        .expect_err("a directory containing worktrees must be refused");
    assert!(message.contains("contains worktree"), "{message}");
    Ok(())
}

#[test]
fn parallel_build_dir_marker_naming_other_worktree_is_refused() -> Result<(), String> {
    let base = temp_dir("pbd-marker");
    let (a, b, tgt) = (base.join("a"), base.join("b"), base.join("tgt"));
    mkdirs(&[&a, &b, &tgt])?;
    let mut claimed = facts(&a, &tgt, &[&b]);
    claimed.target_marker = Some(b.clone());
    judge(&claimed, path_contains).expect_err("foreign marker must be refused");
    claimed.target_marker = Some(a.clone());
    judge(&claimed, path_contains)
}

#[test]
fn parallel_build_dir_nested_worktree_is_not_blamed_on_its_parent() -> Result<(), String> {
    let base = temp_dir("pbd-nested");
    let nested = base.join("main").join("wt").join("x");
    mkdirs(&[&nested])?;
    let main = base.join("main");
    judge(
        &facts(&nested, &nested.join("target"), &[&main]),
        path_contains,
    )
}

#[cfg(unix)]
#[test]
fn parallel_build_dir_symlink_alias_of_sibling_target_is_refused() -> Result<(), String> {
    let base = temp_dir("pbd-symlink");
    let (a, b) = (base.join("a"), base.join("b"));
    mkdirs(&[&a, &b.join("target")])?;
    let alias = base.join("alias");
    std::os::unix::fs::symlink(b.join("target"), &alias)
        .map_err(|err| format!("symlink: {err}"))?;
    let shared = facts(&a, &alias, &[&b]);
    let message = judge(&shared, path_contains).expect_err("symlink alias must be refused");
    assert!(message.contains("lies inside worktree"), "{message}");
    Ok(())
}

/// Negative control: with the identity check removed, the shared-dir fixture
/// is accepted, so the refusal tests above do discriminate on that check.
#[test]
fn parallel_build_dir_negative_control_without_identity_check_accepts_shared_dir()
-> Result<(), String> {
    let base = temp_dir("pbd-control");
    let (a, b) = (base.join("a"), base.join("b"));
    mkdirs(&[&a, &b.join("target")])?;
    let shared = facts(&a, &b.join("target"), &[&b]);
    assert!(judge(&shared, path_contains).is_err());
    assert!(
        judge(&shared, never_contains).is_ok(),
        "the control must show the refusal comes from the identity check"
    );
    Ok(())
}

#[test]
fn parallel_build_dir_parses_metadata_and_worktrees() -> Result<(), String> {
    let (root, target, build) = parse_metadata(
        r#"{"workspace_root":"/w/a","target_directory":"/t/a","build_directory":"/b/a"}"#,
    )?;
    assert_eq!(
        (root, target, build),
        (
            PathBuf::from("/w/a"),
            PathBuf::from("/t/a"),
            Some(PathBuf::from("/b/a"))
        )
    );
    let (_, _, build) = parse_metadata(r#"{"workspace_root":"/w","target_directory":"/t"}"#)?;
    assert_eq!(build, None);
    let listed =
        parse_worktrees("worktree /w/a\nHEAD abc\nbranch refs/heads/x\n\nworktree /w/b\nbare\n");
    assert_eq!(listed, vec![PathBuf::from("/w/a"), PathBuf::from("/w/b")]);
    Ok(())
}
