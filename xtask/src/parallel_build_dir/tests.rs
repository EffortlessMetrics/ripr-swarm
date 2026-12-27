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
    let message = judge(&shared, path_contains)
        .err()
        .ok_or("shared dir must be refused")?;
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
    let message = judge(&shared, path_contains)
        .err()
        .ok_or("shared build dir must be refused")?;
    assert!(message.starts_with("build_directory"), "{message}");
    Ok(())
}

#[test]
fn parallel_build_dir_parent_of_worktrees_is_refused() -> Result<(), String> {
    let base = temp_dir("pbd-parent");
    let (a, b) = (base.join("a"), base.join("b"));
    mkdirs(&[&a, &b])?;
    let message = judge(&facts(&a, &base, &[&b]), path_contains)
        .err()
        .ok_or("a directory containing worktrees must be refused")?;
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
    judge(&claimed, path_contains)
        .err()
        .ok_or("foreign marker must be refused")?;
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
    let message = judge(&shared, path_contains)
        .err()
        .ok_or("symlink alias must be refused")?;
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
    let listed = parse_worktrees(
        "worktree /w/a\nHEAD abc\nbranch refs/heads/x\n\nworktree /w/b\nHEAD def\ndetached\n\n\
         worktree /w/bare\nbare\n\nworktree /w/gone\nHEAD 123\nbranch refs/heads/y\nprunable gitdir file points to non-existent location\n",
    );
    assert_eq!(listed, vec![PathBuf::from("/w/a"), PathBuf::from("/w/b")]);
    Ok(())
}

fn marker_text(dir: &Path) -> String {
    fs::read_to_string(dir.join(OWNER_MARKER)).unwrap_or_default()
}

#[test]
fn parallel_build_dir_stale_marker_is_reclaimed_and_live_foreign_names_marker() -> Result<(), String>
{
    let base = temp_dir("pbd-stale");
    let (a, b, tgt) = (base.join("a"), base.join("b"), base.join("tgt"));
    mkdirs(&[&a, &b, &tgt])?;
    let gone = base.join("gone");
    let root = canonical(&a);
    let worktrees = canonical_worktrees(&facts(&a, &tgt, &[&b]), &root);

    // An unregistered directory that is not a checkout is stale, and a
    // registered owner that is gone is stale (below). The test temp dir lies
    // inside this repository's checkout, so the checkout search stops at the
    // fixture base.
    let ceiling = canonical(&base);
    let state = |owner: &Path| {
        marker_state_within(
            &Some(owner.to_path_buf()),
            &root,
            &worktrees,
            Some(&ceiling),
        )
    };
    mkdirs(&[&base.join("x")])?;
    assert!(matches!(state(&base.join("x")), MarkerState::Stale(_)));
    // A live separate clone (unregistered here, but a Git checkout) keeps its
    // claim.
    let clone = base.join("clone");
    mkdirs(&[&clone.join(".git")])?;
    assert_eq!(state(&clone), MarkerState::Foreign(canonical(&clone)));
    // A recorded workspace root below a checkout's top level (a Cargo
    // workspace in a subdirectory) is live too, for a clone and for a
    // registered worktree; a plain subdirectory of a non-checkout is not.
    mkdirs(&[
        &clone.join("sub"),
        &b.join("sub"),
        &base.join("x").join("sub"),
    ])?;
    assert_eq!(
        state(&clone.join("sub")),
        MarkerState::Foreign(canonical(&clone.join("sub")))
    );
    assert_eq!(
        state(&b.join("sub")),
        MarkerState::Foreign(canonical(&b.join("sub")))
    );
    assert!(matches!(
        state(&base.join("x").join("sub")),
        MarkerState::Stale(_)
    ));
    let mut with_gone = facts(&a, &tgt, &[&b, &gone]);
    with_gone.target_marker = Some(gone.clone());
    judge(&with_gone, path_contains).map_err(|err| format!("stale marker refused: {err}"))?;

    fs::write(tgt.join(OWNER_MARKER), format!("{}\n", gone.display()))
        .map_err(|err| err.to_string())?;
    let claim = claim_dir(&canonical(&tgt), &root, &worktrees)?;
    assert!(matches!(claim, Claim::Reclaimed(_)), "{claim:?}");
    assert_eq!(marker_text(&tgt), format!("{}\n", root.display()));

    // A live registered foreign owner is refused and the message names the file.
    let mut live = facts(&a, &tgt, &[&b]);
    live.target_marker = Some(b.clone());
    let message = judge(&live, path_contains)
        .err()
        .ok_or("live foreign owner")?;
    assert!(message.contains(OWNER_MARKER), "{message}");
    fs::write(
        tgt.join(OWNER_MARKER),
        format!("{}\n", canonical(&b).display()),
    )
    .map_err(|err| err.to_string())?;
    let message = claim_dir(&canonical(&tgt), &root, &worktrees)
        .err()
        .ok_or("live claim")?;
    assert!(message.contains(OWNER_MARKER), "{message}");
    assert!(
        marker_text(&tgt).contains("b"),
        "foreign marker must survive"
    );
    Ok(())
}

#[test]
fn parallel_build_dir_claim_writes_marker_once_and_is_idempotent() -> Result<(), String> {
    let base = temp_dir("pbd-claim");
    let (a, b) = (base.join("a"), base.join("b"));
    let tgt = base.join("new").join("tgt");
    mkdirs(&[&a, &b])?;
    let root = canonical(&a);
    let worktrees = canonical_worktrees(&facts(&a, &tgt, &[&b]), &root);
    assert_eq!(claim_dir(&tgt, &root, &worktrees)?, Claim::Claimed);
    assert_eq!(marker_text(&tgt), format!("{}\n", root.display()));
    assert_eq!(claim_dir(&tgt, &root, &worktrees)?, Claim::AlreadyOwn);
    assert_eq!(marker_text(&tgt), format!("{}\n", root.display()));
    // A second worktree racing to the same directory loses to the live claim.
    let other = canonical(&b);
    let message = claim_dir(&tgt, &other, &worktrees)
        .err()
        .ok_or("second claimant")?;
    assert!(message.contains("already claimed"), "{message}");
    Ok(())
}

#[test]
fn parallel_build_dir_canonical_handles_missing_tail_and_parent_dir() -> Result<(), String> {
    let base = temp_dir("pbd-canon");
    let real = canonical(&base);
    assert_eq!(
        canonical(&base.join("x").join("y")),
        real.join("x").join("y")
    );
    assert_eq!(
        canonical(&base.join("x").join("..").join("z")),
        real.join("z")
    );
    mkdirs(&[&base.join("d")])?;
    assert_eq!(
        canonical(&base.join("d").join("..").join("e")),
        real.join("e")
    );
    Ok(())
}

#[test]
fn parallel_build_dir_main_worktree_with_nested_worktrees_own_target_passes() -> Result<(), String>
{
    let base = temp_dir("pbd-main");
    let main = base.join("main");
    let nested = main.join(".claude").join("wt");
    mkdirs(&[&nested, &main.join("target")])?;
    judge(
        &facts(&main, &main.join("target"), &[&nested]),
        path_contains,
    )
}

/// Negative control for the marker branch: with a registered live foreign
/// owner the refusal comes from the marker, not from some other check.
#[test]
fn parallel_build_dir_negative_control_marker_branch() -> Result<(), String> {
    let base = temp_dir("pbd-marker-ctl");
    let (a, b, tgt) = (base.join("a"), base.join("b"), base.join("tgt"));
    mkdirs(&[&a, &b, &tgt])?;
    let mut f = facts(&a, &tgt, &[&b]);
    judge(&f, path_contains)?;
    f.target_marker = Some(b.clone());
    assert!(judge(&f, path_contains).is_err());
    f.target_marker = Some(base.join("gone"));
    judge(&f, path_contains)
}

/// A claimant that judged a marker stale must not delete a live claim that
/// replaced it before the reclaim: the moved marker is re-read and put back.
#[test]
fn parallel_build_dir_reclaim_restores_a_live_claim_written_after_the_stale_read()
-> Result<(), String> {
    let base = temp_dir("pbd-race");
    let (a, b, tgt) = (base.join("a"), base.join("b"), base.join("tgt"));
    mkdirs(&[&a, &b, &tgt])?;
    let root = canonical(&a);
    let worktrees = canonical_worktrees(&facts(&a, &tgt, &[&b]), &root);
    let marker = tgt.join(OWNER_MARKER);
    // The live claim that landed after this claimant read a stale marker.
    fs::write(&marker, format!("{}\n", canonical(&b).display())).map_err(|err| err.to_string())?;
    let message = retire_marker(&canonical(&tgt), &marker, &root, &worktrees)
        .err()
        .ok_or("a live claim must not be retired")?;
    assert!(message.contains("already claimed"), "{message}");
    assert_eq!(marker_text(&tgt), format!("{}\n", canonical(&b).display()));
    assert_eq!(
        fs::read_dir(&tgt).map_err(|err| err.to_string())?.count(),
        1,
        "only the restored marker may remain"
    );
    // A genuinely stale marker is retired and reported.
    let gone = base.join("gone");
    fs::write(&marker, format!("{}\n", gone.display())).map_err(|err| err.to_string())?;
    assert_eq!(
        retire_marker(&canonical(&tgt), &marker, &root, &worktrees)?,
        Some(canonical(&gone))
    );
    assert!(!marker.exists(), "stale marker must be moved away");
    let leftovers: Vec<_> = fs::read_dir(&tgt)
        .map_err(|err| err.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    Ok(())
}

/// The wiring from `cargo metadata` and `git worktree list` output to the
/// marker claim: the reported build directory is read and claimed, a foreign
/// marker in it is refused, and an in-worktree target gets no marker.
#[test]
fn parallel_build_dir_facts_and_claim_wiring() -> Result<(), String> {
    let base = temp_dir("pbd-wiring");
    let (a, b) = (base.join("a"), base.join("b"));
    let (tgt, bld) = (base.join("tgt"), base.join("bld"));
    mkdirs(&[&a, &b, &tgt, &bld])?;
    fs::write(bld.join(OWNER_MARKER), format!("{}\n", b.display()))
        .map_err(|err| err.to_string())?;
    let metadata = serde_json::json!({
        "workspace_root": a,
        "target_directory": tgt,
        "build_directory": bld,
    })
    .to_string();
    let porcelain = format!(
        "worktree {}\nHEAD abc\n\nworktree {}\nHEAD def\n",
        a.display(),
        b.display()
    );
    let read = facts_from(&metadata, &porcelain)?;
    assert_eq!(read.build_directory.as_deref(), Some(bld.as_path()));
    assert_eq!(read.build_marker.as_deref(), Some(b.as_path()));
    assert_eq!(read.target_marker, None);
    let message = judge(&read, path_contains)
        .err()
        .ok_or("foreign build-dir marker")?;
    assert!(message.starts_with("build_directory"), "{message}");

    // Without the foreign marker both external directories are claimed.
    fs::remove_file(bld.join(OWNER_MARKER)).map_err(|err| err.to_string())?;
    let read = facts_from(&metadata, &porcelain)?;
    judge(&read, path_contains)?;
    claim_external_markers(&read)?;
    let root = canonical(&a);
    assert_eq!(marker_text(&tgt), format!("{}\n", root.display()));
    assert_eq!(marker_text(&bld), format!("{}\n", root.display()));

    // An in-worktree target is judged by containment and never marked.
    let inside = serde_json::json!({
        "workspace_root": a,
        "target_directory": a.join("target"),
    })
    .to_string();
    let read = facts_from(&inside, &porcelain)?;
    claim_external_markers(&read)?;
    assert!(!a.join("target").join(OWNER_MARKER).exists());
    Ok(())
}
