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
    watch.primary_reftable = true;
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
