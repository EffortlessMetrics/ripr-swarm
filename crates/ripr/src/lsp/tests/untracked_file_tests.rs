#![cfg(not(ripr_lib_test_skip = "lsp"))]
//! #20388: the editor names untracked source files through the producer
//! `ripr check` uses, on the open file and in empty-scope advice.

use super::*;
use crate::lsp::diagnostic_catalog::DIAGNOSTIC_UNTRACKED_FILE_CODE;

const UNTRACKED: &str = "src/fresh.rs";
const UNTRACKED_SOURCE: &str = "pub fn fresh(left: i32) -> bool { left >= 1 }\n";

fn analyze(root: &Path) -> Result<WorkspaceDiagnostics, String> {
    let config = LspAnalysisConfig {
        mode: Mode::Instant,
        ..LspAnalysisConfig::default()
    };
    workspace_diagnostics_with_config(root, &config, true)
}

fn served(result: &WorkspaceDiagnostics, relative: &str) -> Result<Vec<Diagnostic>, String> {
    let uri = file_uri_for_path(&result.snapshot.root.join(relative))?;
    Ok(super::super::diagnostics::delivered_diagnostics_for_uri(
        &result.snapshot,
        &uri,
        &BTreeMap::new(),
    ))
}

fn has_code(diagnostic: &Diagnostic, code: &str) -> bool {
    diagnostic.code == Some(NumberOrString::String(code.to_string()))
}

fn expect_untracked_marker(items: &[Diagnostic]) -> Result<(), String> {
    let [marker] = items else {
        return Err(format!("exactly one untracked marker expected: {items:?}"));
    };
    if !has_code(marker, DIAGNOSTIC_UNTRACKED_FILE_CODE)
        || marker.severity != Some(DiagnosticSeverity::INFORMATION)
        || !marker.message.contains("untracked")
        || !marker.message.contains("git add -N -- src/fresh.rs")
        || marker.message.contains("baseRef")
    {
        return Err(format!("unexpected untracked marker: {marker:?}"));
    }
    Ok(())
}

#[test]
fn only_an_untracked_file_names_it_and_never_the_base() -> Result<(), String> {
    let fixture = boundary_gap_git_fixture_root("untracked-only-advice")?;
    let root = fixture.path();
    std::fs::write(root.join(UNTRACKED), UNTRACKED_SOURCE)
        .map_err(|err| format!("write untracked fixture: {err}"))?;
    let result = analyze(root)?;

    expect_untracked_marker(&served(&result, UNTRACKED)?)?;
    let items = served(&result, "src/lib.rs")?;
    let [scope] = items.as_slice() else {
        return Err(format!("one empty-scope marker expected: {items:?}"));
    };
    if !scope.message.contains("Untracked files (src/fresh.rs)")
        || !scope.message.contains("git add -N <path>")
        || !scope.message.contains("not an all-clear")
        || scope.message.contains("baseRef")
        || scope.message.contains("different base")
        || scope.data.as_ref().map(|data| &data["recovery"])
            != Some(&serde_json::json!(
                super::super::backend::EMPTY_SCOPE_LSP_UNTRACKED_ROUTE
            ))
    {
        return Err(format!(
            "empty scope must name the untracked file: {scope:?}"
        ));
    }

    // Intent-to-add moves the file into the diff; the next analysis drops it.
    run_lsp_scope_git(root, &["add", "-N", UNTRACKED])?;
    let added = analyze(root)?;
    if !added.snapshot.untracked_source_paths.is_empty()
        || served(&added, UNTRACKED)?
            .iter()
            .any(|item| has_code(item, DIAGNOSTIC_UNTRACKED_FILE_CODE))
    {
        return Err("an intent-to-add file must lose the untracked marker".to_string());
    }
    Ok(())
}

#[test]
fn an_untracked_file_beside_a_tracked_edit_is_marked_without_touching_rows() -> Result<(), String> {
    let fixture = boundary_gap_git_fixture_root("untracked-mixed-advice")?;
    let root = fixture.path();
    let lib = root.join("src/lib.rs");
    let text = std::fs::read_to_string(&lib).map_err(|err| format!("read lib.rs: {err}"))?;
    std::fs::write(&lib, text.replace(">=", ">")).map_err(|err| format!("edit lib.rs: {err}"))?;
    std::fs::write(root.join(UNTRACKED), UNTRACKED_SOURCE)
        .map_err(|err| format!("write untracked fixture: {err}"))?;
    let result = analyze(root)?;

    if result.snapshot.diagnostic_count() == 0 {
        return Err("SETUP: the tracked edit must produce rows".to_string());
    }
    expect_untracked_marker(&served(&result, UNTRACKED)?)?;
    if served(&result, "src/lib.rs")?
        .iter()
        .any(|item| has_code(item, DIAGNOSTIC_UNTRACKED_FILE_CODE))
    {
        return Err("a tracked file must not carry the untracked marker".to_string());
    }
    Ok(())
}

#[test]
fn a_clean_tree_without_untracked_files_keeps_the_base_advice() -> Result<(), String> {
    let fixture = boundary_gap_git_fixture_root("no-untracked-advice")?;
    let result = analyze(fixture.path())?;
    if !result.snapshot.untracked_source_paths.is_empty() {
        return Err("a clean tree has no untracked source".to_string());
    }
    let items = served(&result, "src/lib.rs")?;
    let [scope] = items.as_slice() else {
        return Err(format!("one empty-scope marker expected: {items:?}"));
    };
    if !scope.message.contains("ripr.baseRef") || scope.message.contains("ntracked") {
        return Err(format!("the base route must stay: {scope:?}"));
    }
    Ok(())
}

#[test]
#[serial]
fn framed_push_client_open_untracked_file_is_marked_and_hovered_until_added() -> Result<(), String>
{
    work_done_progress_runtime()?.block_on(async {
        let temp = boundary_gap_git_fixture_root("push-untracked-open")?;
        let root = temp.path().to_path_buf();
        let fresh = root.join(UNTRACKED);
        std::fs::write(&fresh, UNTRACKED_SOURCE)
            .map_err(|err| format!("write untracked fixture: {err}"))?;
        let fresh_uri = file_uri_for_path(&fresh)?.as_str().to_string();
        let (mut client_read, mut client_write, mut server_task) =
            framed_clean_push_session(&root).await?;
        write_lsp_message(
            &mut client_write,
            serde_json::json!({
                "jsonrpc": "2.0", "method": "textDocument/didOpen",
                "params": {"textDocument": {
                    "uri": fresh_uri, "languageId": "rust", "version": 1,
                    "text": UNTRACKED_SOURCE
                }}
            }),
        )
        .await?;
        let opened = drain_until_publish(&mut client_read, &mut client_write, &fresh_uri).await?;
        let opened = opened
            .first()
            .ok_or("an opened untracked file must be served its marker")?;
        if scope_marker_count(opened, "untracked_file") != Some(1)
            || opened["diagnostics"].as_array().map(Vec::len) != Some(1)
        {
            return Err(format!("open must carry exactly the marker: {opened}"));
        }
        write_lsp_message(
            &mut client_write,
            serde_json::json!({
                "jsonrpc": "2.0", "id": 7, "method": "textDocument/hover",
                "params": {
                    "textDocument": {"uri": fresh_uri},
                    "position": {"line": 0, "character": 8}
                }
            }),
        )
        .await?;
        let hover = read_lsp_response(&mut client_read, 7).await?;
        if !hover["result"]["contents"]["value"]
            .as_str()
            .is_some_and(|value| value.contains("untracked") && value.contains("git add -N"))
        {
            return Err(format!("hover must say the file is untracked: {hover}"));
        }

        run_lsp_scope_git(&root, &["add", "-N", UNTRACKED])?;
        write_lsp_message(
            &mut client_write,
            serde_json::json!({
                "jsonrpc": "2.0", "method": "textDocument/didSave",
                "params": {"textDocument": {"uri": fresh_uri}, "text": UNTRACKED_SOURCE}
            }),
        )
        .await?;
        let notifications = read_lsp_notifications_until_refresh_settled(
            &mut client_read,
            &mut client_write,
            "ripr analysis refresh completed in",
            // The added file is declared by no module, so the run that reads
            // it says its input is incomplete.
            "limited_incomplete_input",
        )
        .await?;
        let published = published_params_for_uri(&notifications, &fresh_uri);
        let last = published
            .last()
            .ok_or("the added file must be re-published")?;
        if scope_marker_count(last, "untracked_file") != Some(0) {
            return Err(format!("the marker must be withdrawn: {last}"));
        }
        shutdown_framed_session(&mut client_read, &mut client_write, &mut server_task, 2).await?;
        drop(temp);
        Ok(())
    })
}
