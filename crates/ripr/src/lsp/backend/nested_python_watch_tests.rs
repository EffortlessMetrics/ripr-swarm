#![cfg(not(ripr_lib_test_skip = "lsp"))]
//! #22083: a Python package that appears below the root while the editor is
//! open turns Python on without a restart.
use super::*;
#[cfg(all(feature = "lang-python", feature = "lang-rust"))]
use crate::domain::LanguageId;
use tower_lsp_server::ls_types::FileChangeType;

#[test]
fn nested_python_package_markers_are_detection_inputs() {
    let root = std::env::temp_dir().join("ripr-nested-python-watch-root");
    for marker in crate::config::NESTED_PYTHON_PACKAGE_MARKERS {
        for package in ["bindings", "libs/a", "services/x/py"] {
            assert_eq!(
                workspace_input_kind(&root, &root.join(package).join(marker)),
                Some(WorkspaceInputKind::PythonPackagePresence),
                "{package}/{marker}"
            );
        }
        // The recursive marker watcher is the transport for these events.
        let glob = serde_json::json!({"globPattern": format!("**/{marker}")});
        assert!(workspace_input_watchers().contains(&glob), "{marker}");
    }
    // The files of a service that has no package marker (#23620).
    for service in ["backend", "services/x/py"] {
        for file in [
            "requirements.txt",
            "manage.py",
            "tests/unit/test_m.py",
            "src/m.py",
        ] {
            assert_eq!(
                workspace_input_kind(&root, &root.join(service).join(file)),
                Some(WorkspaceInputKind::PythonPackagePresence),
                "{service}/{file}"
            );
        }
    }
    for outside in [
        "a/b/c/d/pyproject.toml",
        "examples/demo/pyproject.toml",
        "libs/tests/pyproject.toml",
        "libs/.venv/pyproject.toml",
        "node_modules/a/setup.py",
        "libs/a/module.py",
        "docs/requirements.txt",
        "a/b/c/d/tests/test_m.py",
        "examples/demo/tests/test_m.py",
        "libs/a/tests/.venv/m.py",
        "libs/a/tests/data.json",
    ] {
        assert_eq!(
            workspace_input_kind(&root, &root.join(outside)),
            None,
            "{outside}"
        );
    }
}

#[test]
fn a_deleted_python_package_folder_may_change_detection() {
    let root = std::env::temp_dir().join("ripr-nested-python-watch-root");
    for (path, typ, expected) in [
        ("libs/a", FileChangeType::DELETED, true),
        ("libs/a", FileChangeType::CHANGED, false),
        ("backend/tests", FileChangeType::DELETED, true),
        ("examples/demo/a", FileChangeType::DELETED, false),
    ] {
        assert_eq!(
            event_may_change_detection_unclassified(&root, &root.join(path), typ),
            expected,
            "{path} {typ:?}"
        );
    }
}

#[cfg(all(feature = "lang-python", feature = "lang-rust"))]
#[tokio::test(flavor = "current_thread")]
async fn a_new_nested_python_package_turns_python_on_without_a_restart() -> Result<(), String> {
    for explicit in [false, true] {
        let scratch = crate::lsp::tests::unique_lsp_test_root("nested-python-watch")?;
        let root = scratch.path();
        let write = |name: &str, text: &str| -> Result<(), String> {
            let path = root.join(name);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
            }
            std::fs::write(path, text).map_err(|err| err.to_string())
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"nested_watch\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write("src/lib.rs", "pub fn f() {}\n")?;
        crate::testing::fixture_git::fixture_git_ok(root, &["init", "-q"])?;
        if explicit {
            write("ripr.toml", "[languages]\nenabled = [\"rust\"]\n")?;
        }
        let backend_root = root.to_path_buf();
        let (service, socket) = tower_lsp_server::LspService::new(move |client| {
            Backend::new(client, backend_root.clone())
        });
        // These direct Backend calls inspect config state without an RPC client.
        drop(socket);
        let backend = service.inner();
        let params: InitializeParams = serde_json::from_value(serde_json::json!({
            "processId": null, "rootUri": file_uri_for_path(root)?.as_str(), "capabilities": {},
            "initializationOptions": {"baseRef": "ripr-nested-watch-missing-base"}
        }))
        .map_err(|err| err.to_string())?;
        backend
            .initialize(params)
            .await
            .map_err(|err| err.to_string())?;
        let enabled = || -> Result<Vec<LanguageId>, String> {
            let config = backend.analysis_config().ok_or("missing analysis config")?;
            Ok(config.repo_config().languages().enabled().to_vec())
        };
        let event = |typ: FileChangeType| -> Result<Vec<FileEvent>, String> {
            Ok(vec![FileEvent {
                uri: file_uri_for_path(&root.join("libs/a/pyproject.toml"))?,
                typ,
            }])
        };
        let with_python = if explicit {
            vec![LanguageId::Rust]
        } else {
            vec![LanguageId::Rust, LanguageId::Python]
        };
        assert_eq!(enabled()?, [LanguageId::Rust]);

        write("libs/a/pyproject.toml", "[project]\nname = \"a\"\n")?;
        write("libs/a/a.py", "def f():\n    return 1\n")?;
        let changes = event(FileChangeType::CREATED)?;
        assert!(backend.watched_file_change_kinds(&changes).config_changed);
        backend
            .did_change_watched_files(DidChangeWatchedFilesParams { changes })
            .await;
        assert_eq!(enabled()?, with_python, "explicit={explicit}");

        // Its content is never read, so an edit reloads nothing.
        let edited = event(FileChangeType::CHANGED)?;
        assert!(!backend.watched_file_change_kinds(&edited).config_changed);

        std::fs::remove_dir_all(root.join("libs")).map_err(|err| err.to_string())?;
        let changes = event(FileChangeType::DELETED)?;
        backend
            .did_change_watched_files(DidChangeWatchedFilesParams { changes })
            .await;
        assert_eq!(enabled()?, [LanguageId::Rust], "explicit={explicit}");
        backend.invalidate_workspace_root_for_test().await;
        drop(service);
    }
    Ok(())
}
