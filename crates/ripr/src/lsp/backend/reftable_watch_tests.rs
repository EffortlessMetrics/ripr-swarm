#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use crate::lsp::tests::{run_lsp_scope_git, unique_lsp_test_root};
use tower_lsp_server::{LspService, ls_types::FileChangeType};

#[tokio::test]
async fn checkout_tracks_active_branch_commit_and_requested_base() -> Result<(), String> {
    let temp = unique_lsp_test_root("reftable-watch-identity")?;
    let root = temp.path();
    let git = |args: &[&str]| run_lsp_scope_git(root, args);
    git(&["init", "-b", "main"])?;
    let commit = || {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ])
    };
    commit()?;
    let config = LspAnalysisConfig {
        base_ref: Some("main".into()),
        ..Default::default()
    };
    let (service, socket) = LspService::new(|client| Backend::new(client, root.to_owned()));
    drop(socket);
    let backend = service.inner();
    backend.initialize_test_workspace_root();
    backend.set_analysis_config(config.clone());
    // Isolate the stack event classifier from client registration so this control
    // exercises Git identity even on Git versions with only the files backend.
    let mut watch = backend.diagnostics_input_watch.lock().await;
    watch.synced_root = Some(root.to_owned());
    watch.stack_registered = true;
    watch.checkout = crate::lsp::reftable_watch::checkout(root.to_owned(), config).await;
    assert!(watch.checkout.is_some());
    drop(watch);
    let events = [FileEvent {
        uri: file_uri_for_path(&root.join(crate::lsp::reftable_watch::STACK))?,
        typ: FileChangeType::CHANGED,
    }];
    let changed = || backend.reftable_input_changed(&events);
    git(&["branch", "topic"])?;
    assert!(!changed().await);
    git(&["switch", "topic"])?;
    assert!(changed().await);
    assert!(!changed().await, "duplicate stack notice");
    commit()?;
    assert!(changed().await, "active branch advanced");
    git(&["branch", "-f", "main", "topic"])?;
    assert!(changed().await, "requested analysis base advanced");
    assert!(!changed().await);
    Ok(())
}

#[tokio::test]
async fn an_unknown_stack_probe_is_retried_on_the_next_analysis() -> Result<(), String> {
    let temp = unique_lsp_test_root("reftable-watch-recovery")?;
    let root = temp.path();
    run_lsp_scope_git(root, &["init"])?;
    // A candidate path makes the zero-deadline probe consult Git. Removing it
    // later proves an ordinary refresh can settle the same root without
    // replacing the client's already-correct files-backend registration.
    let stack = root.join(crate::lsp::reftable_watch::STACK);
    std::fs::create_dir_all(root.join(".git/reftable")).map_err(|e| e.to_string())?;
    std::fs::write(&stack, "").map_err(|e| e.to_string())?;
    let (service, socket) = LspService::new(|client| Backend::new(client, root.to_owned()));
    drop(socket);
    let backend = service.inner();
    backend.initialize_test_workspace_root();
    *backend
        .dynamic_file_watch_registration
        .lock()
        .map_err(|e| e.to_string())? = true;
    backend.diagnostics_input_watch.lock().await.armed = true;
    backend.set_analysis_config(LspAnalysisConfig {
        git_timeout: Duration::ZERO,
        ..Default::default()
    });
    backend.sync_diagnostics_input_watch().await;
    let mut watch = backend.diagnostics_input_watch.lock().await;
    assert_eq!(watch.synced_root.as_deref(), Some(root));
    assert_eq!(watch.primary_reftable, None);
    watch.ordinary_registered = true;
    drop(watch);

    std::fs::remove_file(stack).map_err(|e| e.to_string())?;
    backend.set_analysis_config(LspAnalysisConfig::default());
    backend
        .refresh_diagnostics(RefreshScope::Full, RefreshReason::ExplicitRefresh)
        .await;
    let watch = backend.diagnostics_input_watch.lock().await;
    assert_eq!(watch.primary_reftable, Some(false));
    assert!(watch.ordinary_registered);
    Ok(())
}
