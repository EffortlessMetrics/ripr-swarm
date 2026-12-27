#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::lsp::git_ref_watch::{
    INDEX, LOOSE_REFS, REFTABLE_STACK, RefWatchPath, ref_watch_paths, tracked_file_count,
};
use crate::lsp::tests::{lsp_scope_git_output, run_lsp_scope_git, unique_lsp_test_root};
use tower_lsp_server::{LspService, ls_types::FileChangeType};

fn commit(root: &Path) -> Result<(), String> {
    run_lsp_scope_git(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ],
    )
}

fn changed_event(path: &Path) -> Result<FileEvent, String> {
    Ok(FileEvent {
        uri: file_uri_for_path(path)?,
        typ: FileChangeType::CHANGED,
    })
}

/// A backend on `root` whose ref watch is registered as the probe resolves it,
/// isolated from client registration so the event classifier runs alone.
async fn registered_backend(
    root: &Path,
    config: LspAnalysisConfig,
) -> Result<LspService<Backend>, String> {
    let (service, socket) = LspService::new(|client| Backend::new(client, root.to_owned()));
    drop(socket);
    let backend = service.inner();
    backend.initialize_test_workspace_root();
    backend.set_analysis_config(config.clone());
    let mut watch = backend.diagnostics_input_watch.lock().await;
    watch.synced_root = Some(root.to_owned());
    watch.ref_paths = ref_watch_paths(root, &config).await;
    if watch.ref_paths.as_ref().is_none_or(Vec::is_empty) {
        return Err(format!("no ref stores resolved for {}", root.display()));
    }
    watch.ref_registered = true;
    backend.set_registered_git_ref_paths(watch.ref_paths.clone().unwrap_or_default());
    watch.tracked_files = watch.ref_paths.as_deref().and_then(tracked_file_count);
    watch.checkout = crate::lsp::git_ref_watch::checkout(root.to_owned(), config).await;
    if watch.checkout.is_none() {
        return Err("fixture: the checkout identity must resolve".to_string());
    }
    drop(watch);
    Ok(service)
}

#[tokio::test]
async fn checkout_tracks_active_branch_commit_and_requested_base() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-identity")?;
    let root = temp.path();
    let git = |args: &[&str]| run_lsp_scope_git(root, args);
    git(&["init", "-b", "main"])?;
    commit(root)?;
    let config = LspAnalysisConfig {
        base_ref: Some("main".into()),
        ..Default::default()
    };
    let service = registered_backend(root, config).await?;
    let backend = service.inner();
    // Any ref-store path will do: the classifier re-reads the checkout.
    let events = [changed_event(&root.join(".git/refs/heads/main"))?];
    let changed = || backend.git_ref_input_changed(&events);
    git(&["branch", "topic"])?;
    assert!(!changed().await);
    git(&["switch", "topic"])?;
    assert!(changed().await);
    assert!(!changed().await, "duplicate ref notice");
    commit(root)?;
    assert!(changed().await, "active branch advanced");
    git(&["branch", "-f", "main", "topic"])?;
    assert!(changed().await, "requested analysis base advanced");
    assert!(!changed().await);
    Ok(())
}

/// #18077: a commit on the current branch writes `refs/heads/<branch>`, not
/// `.git/HEAD`. With base `HEAD` the analyzed diff moves, so the loose-ref
/// event must refresh; an index event of a commit that tracks no new file
/// must not.
#[tokio::test]
async fn a_commit_with_base_head_refreshes_through_the_loose_ref() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-commit")?;
    let root = temp.path();
    run_lsp_scope_git(root, &["init", "-b", "main"])?;
    commit(root)?;
    let config = LspAnalysisConfig {
        base_ref: Some("HEAD".into()),
        ..Default::default()
    };
    let service = registered_backend(root, config).await?;
    let backend = service.inner();
    let index = [changed_event(&root.join(".git/index"))?];
    let loose = [changed_event(&root.join(".git/refs/heads/main"))?];
    let packed = [changed_event(&root.join(".git/packed-refs"))?];
    commit(root)?;
    assert!(
        !backend.git_ref_input_changed(&index).await,
        "the commit tracked no new file"
    );
    assert!(
        backend.git_ref_input_changed(&loose).await,
        "commit on main"
    );
    commit(root)?;
    assert!(backend.git_ref_input_changed(&packed).await, "packed refs");
    // `git gc` packs refs without moving any of them.
    run_lsp_scope_git(root, &["pack-refs", "--all"])?;
    assert!(!backend.git_ref_input_changed(&packed).await);
    Ok(())
}

/// #20490: staging a new file, or untracking one, changes what the diff covers
/// and writes only the index. `git status` and staging an edit write it too,
/// and change nothing: neither may refresh.
#[tokio::test]
async fn staging_a_new_file_refreshes_through_the_index() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-index")?;
    let root = temp.path();
    let git = |args: &[&str]| run_lsp_scope_git(root, args);
    let write = |name: &str, text: &str| {
        std::fs::write(root.join(name), text).map_err(|error| error.to_string())
    };
    git(&["init", "-b", "main"])?;
    write("tracked.rs", "fn a() {}\n")?;
    git(&["add", "tracked.rs"])?;
    commit(root)?;
    let config = LspAnalysisConfig {
        base_ref: Some("HEAD".into()),
        ..Default::default()
    };
    let service = registered_backend(root, config).await?;
    let backend = service.inner();
    let index = [changed_event(&root.join(".git/index"))?];
    let changed = || backend.git_ref_input_changed(&index);

    write("new.rs", "fn b() {}\n")?;
    write("tracked.rs", "fn a() { b() }\n")?;
    git(&["status"])?;
    assert!(!changed().await, "a status refresh tracks nothing");
    git(&["add", "tracked.rs"])?;
    assert!(!changed().await, "staging an edit tracks nothing new");
    for args in [
        &["add", "--intent-to-add", "new.rs"][..],
        &["rm", "-q", "--cached", "new.rs"],
        &["add", "new.rs"],
    ] {
        git(args)?;
        assert!(changed().await, "git {args:?}");
        assert!(!changed().await, "duplicate notice after git {args:?}");
    }
    Ok(())
}

/// The count comes from a whole, recognized header or not at all.
#[test]
fn an_unreadable_index_tracks_no_file_count() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-index-header")?;
    let root = temp.path();
    let paths = [RefWatchPath {
        base: root.to_owned(),
        pattern: INDEX,
    }];
    let count = |bytes: &[u8]| {
        std::fs::write(root.join(INDEX), bytes)
            .map(|()| tracked_file_count(&paths))
            .map_err(|error| error.to_string())
    };
    assert_eq!(tracked_file_count(&paths), None, "no index");
    assert_eq!(count(b"DIRC\0\0\0\x02\0\0\x01\x02rest")?, Some(258));
    assert_eq!(count(b"DIRC\0\0\0\x02\0\0")?, None, "truncated header");
    assert_eq!(
        count(b"JUNK\0\0\0\x02\0\0\x01\x02")?,
        None,
        "no index magic"
    );
    Ok(())
}

/// #18077: in a linked worktree `.git` is a file, HEAD lives under the common
/// directory's `worktrees/<name>/`, and branch refs live in the common
/// directory, outside the root. Both must be watched and classified.
#[tokio::test]
async fn a_linked_worktree_watches_its_own_head_and_the_common_refs() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-linked")?;
    let primary = temp.path().join("primary");
    std::fs::create_dir_all(&primary).map_err(|e| e.to_string())?;
    run_lsp_scope_git(&primary, &["init", "-b", "main"])?;
    commit(&primary)?;
    let linked = temp.path().join("linked");
    let linked_arg = linked.to_str().ok_or("temp path is not UTF-8")?;
    run_lsp_scope_git(
        &primary,
        &["worktree", "add", "-q", "-b", "topic", linked_arg],
    )?;

    let config = LspAnalysisConfig {
        base_ref: Some("HEAD".into()),
        ..Default::default()
    };
    let paths = ref_watch_paths(&linked, &config)
        .await
        .ok_or("the probe must be conclusive")?;
    let common = primary
        .join(".git")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let canonical = |watched: &RefWatchPath| {
        watched
            .base
            .canonicalize()
            .map(|base| (base, watched.pattern))
            .map_err(|e| e.to_string())
    };
    let resolved = paths.iter().map(canonical).collect::<Result<Vec<_>, _>>()?;
    let reftable = common.join(REFTABLE_STACK).is_file();
    if !reftable {
        assert_eq!(
            resolved,
            vec![
                (common.join("worktrees").join("linked"), "HEAD"),
                (common.join("worktrees").join("linked"), INDEX),
                (common.clone(), "packed-refs"),
                (common.clone(), LOOSE_REFS),
            ]
        );
    }
    // Nothing the linked root's own `.git` file names is skipped as the
    // ordinary root HEAD watcher, and every watcher lies outside the root.
    let watchers = git_ref_watchers(&linked, true, &paths);
    assert_eq!(watchers.len(), paths.len(), "{watchers:?}");

    let service = registered_backend(&linked, config).await?;
    let backend = service.inner();
    let head = [changed_event(&paths[0].base.join(paths[0].pattern))?];
    let topic = [changed_event(
        &paths[paths.len() - 1].base.join("refs/heads/topic"),
    )?];
    let stray = [changed_event(&linked.join(".git"))?];
    commit(&linked)?;
    assert!(!backend.git_ref_input_changed(&stray).await);
    let event = if reftable { &head } else { &topic };
    assert!(
        backend.git_ref_input_changed(event).await,
        "commit in the linked worktree"
    );
    run_lsp_scope_git(&linked, &["switch", "-q", "--detach", "main"])?;
    assert!(
        backend.git_ref_input_changed(&head).await,
        "checkout in the linked worktree"
    );
    Ok(())
}

/// The root may be a subdirectory of the checkout: no root `.git` exists, so
/// the ref stores are found through Git, and the repository's own `HEAD` is
/// registered here rather than left to the ordinary root watcher.
#[tokio::test]
async fn a_subdirectory_root_watches_the_repository_ref_stores() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-subdir")?;
    let top = temp.path();
    run_lsp_scope_git(top, &["init", "-b", "main"])?;
    commit(top)?;
    let root = top.join("crates").join("member");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let paths = ref_watch_paths(&root, &LspAnalysisConfig::default())
        .await
        .ok_or("the probe must be conclusive")?;
    let git_dir = top.join(".git").canonicalize().map_err(|e| e.to_string())?;
    for watched in &paths {
        assert_eq!(
            watched.base.canonicalize().map_err(|e| e.to_string())?,
            git_dir,
            "{watched:?}"
        );
    }
    let watchers = git_ref_watchers(&root, true, &paths);
    assert_eq!(watchers.len(), paths.len(), "{watchers:?}");

    // At the repository top, the ordinary root watcher owns `.git/HEAD`.
    let paths = ref_watch_paths(top, &LspAnalysisConfig::default())
        .await
        .ok_or("the probe must be conclusive")?;
    let watchers = git_ref_watchers(top, true, &paths);
    if paths.iter().any(|watched| watched.pattern == "HEAD") {
        assert_eq!(watchers.len(), paths.len() - 1, "{watchers:?}");
    }
    Ok(())
}

/// Git refuses the root (here a broken `.git` file, which stops discovery
/// whether or not the temp directory sits inside another checkout): there is
/// conclusively nothing to watch, so the next analysis does not probe again.
#[tokio::test]
async fn a_root_git_refuses_has_nothing_to_watch() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-none")?;
    let root = temp.path();
    std::fs::write(root.join(".git"), "gitdir: ripr-missing-git-dir\n")
        .map_err(|e| e.to_string())?;
    let output = lsp_scope_git_output(root, &["rev-parse", "--absolute-git-dir"])?;
    if output.status.success() {
        return Err("fixture: Git must refuse the broken .git file".to_string());
    }
    assert_eq!(
        ref_watch_paths(root, &LspAnalysisConfig::default()).await,
        Some(Vec::new())
    );
    Ok(())
}

/// A root reached through a symlink: Git reports its resolved Git directory,
/// and the common directory must not read as a second, linked location.
#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_root_is_not_mistaken_for_a_linked_worktree() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-symlink")?;
    let real = temp.path().join("real");
    std::fs::create_dir_all(&real).map_err(|e| e.to_string())?;
    run_lsp_scope_git(&real, &["init", "-b", "main"])?;
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(&real, &alias).map_err(|e| e.to_string())?;
    let paths = ref_watch_paths(&alias, &LspAnalysisConfig::default())
        .await
        .ok_or("the probe must be conclusive")?;
    let first = paths.first().ok_or("no ref stores")?;
    assert!(
        paths.iter().all(|watched| watched.base == first.base),
        "one Git directory, one spelling: {paths:?}"
    );
    Ok(())
}

#[tokio::test]
async fn an_unknown_ref_probe_is_retried_on_the_next_analysis() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-recovery")?;
    let root = temp.path();
    run_lsp_scope_git(root, &["init"])?;
    let (service, socket) = LspService::new(|client| Backend::new(client, root.to_owned()));
    drop(socket);
    let backend = service.inner();
    backend.initialize_test_workspace_root();
    *backend
        .dynamic_file_watch_registration
        .lock()
        .map_err(|e| e.to_string())? = true;
    backend.diagnostics_input_watch.lock().await.armed = true;
    // A zero deadline makes the probe inconclusive.
    backend.set_analysis_config(LspAnalysisConfig {
        git_timeout: Duration::ZERO,
        ..Default::default()
    });
    backend.sync_diagnostics_input_watch().await;
    let mut watch = backend.diagnostics_input_watch.lock().await;
    assert_eq!(watch.synced_root.as_deref(), Some(root));
    assert_eq!(watch.ref_paths, None);
    watch.ordinary_registered = true;
    drop(watch);

    backend.set_analysis_config(LspAnalysisConfig::default());
    backend
        .refresh_diagnostics(RefreshScope::Full, RefreshReason::ExplicitRefresh)
        .await;
    let watch = backend.diagnostics_input_watch.lock().await;
    assert!(
        watch
            .ref_paths
            .as_ref()
            .is_some_and(|paths| !paths.is_empty()),
        "the next analysis must settle the probe: {:?}",
        watch.ref_paths
    );
    assert!(watch.ordinary_registered);
    Ok(())
}

/// #18031: in a reftable linked worktree, Git keeps the worktree's HEAD in its
/// own stack below `<common>/worktrees/<name>` and branch refs in the common
/// stack. Both are watched; a switch in the linked worktree refreshes, a
/// switch in the primary checkout (announced on the common stack) does not.
/// Git before 2.45 cannot create a reftable repository: the case skips
/// locally but fails on a hosted Linux runner, so it cannot pass vacuously
/// there.
#[tokio::test]
async fn a_real_reftable_linked_worktree_watches_both_stacks() -> Result<(), String> {
    let temp = unique_lsp_test_root("git-ref-watch-reftable")?;
    let primary = temp.path().join("primary");
    std::fs::create_dir_all(&primary).map_err(|e| e.to_string())?;
    let init = lsp_scope_git_output(&primary, &["init", "-b", "main", "--ref-format=reftable"])?;
    if !init.status.success() {
        let error = String::from_utf8_lossy(&init.stderr).into_owned();
        if cfg!(target_os = "linux") && std::env::var_os("GITHUB_ACTIONS").is_some() {
            return Err(format!("hosted Linux Git must support reftable: {error}"));
        }
        eprintln!("SKIPPED: installed Git cannot create a reftable repository: {error}");
        return Ok(());
    }
    commit(&primary)?;
    let linked = temp.path().join("linked");
    let linked_arg = linked.to_str().ok_or("temp path is not UTF-8")?;
    run_lsp_scope_git(
        &primary,
        &["worktree", "add", "-q", "-b", "topic", linked_arg],
    )?;
    let config = LspAnalysisConfig {
        base_ref: Some("HEAD".into()),
        ..Default::default()
    };
    let paths = ref_watch_paths(&linked, &config)
        .await
        .ok_or("the probe must be conclusive")?;
    let common = primary
        .join(".git")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let own = common.join("worktrees").join("linked");
    if !own.join(REFTABLE_STACK).is_file() {
        return Err("fixture: Git created no per-worktree stack".to_string());
    }
    let resolved = paths
        .iter()
        .map(|watched| {
            watched
                .base
                .canonicalize()
                .map(|base| (base, watched.pattern))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        resolved,
        vec![
            (common.clone(), REFTABLE_STACK),
            (own.clone(), REFTABLE_STACK),
            (own.clone(), INDEX)
        ]
    );

    let service = registered_backend(&linked, config).await?;
    let backend = service.inner();
    run_lsp_scope_git(&primary, &["switch", "-q", "-c", "other"])?;
    let common_event = [changed_event(&paths[0].base.join(REFTABLE_STACK))?];
    assert!(
        !backend.git_ref_input_changed(&common_event).await,
        "a primary switch moved neither the linked HEAD nor its base"
    );
    run_lsp_scope_git(&linked, &["switch", "-q", "-c", "feature"])?;
    let own_event = [changed_event(&paths[1].base.join(REFTABLE_STACK))?];
    assert!(
        backend.git_ref_input_changed(&own_event).await,
        "a linked switch moved the linked HEAD"
    );
    Ok(())
}
