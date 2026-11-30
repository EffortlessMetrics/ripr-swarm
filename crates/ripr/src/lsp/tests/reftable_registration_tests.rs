use super::*;

#[test]
fn a_rejected_stack_watch_retries_only_the_stack_registration() -> Result<(), String> {
    run_workspace_folder_transitions_exchange("reftable watch retry timed out", async {
        let root = unique_lsp_test_root("stack-watch-retry")?;
        let init = lsp_scope_git_output(root.path(), &["init", "--ref-format=reftable"])?;
        if !init.status.success() {
            let error = String::from_utf8_lossy(&init.stderr);
            if error.contains("unknown option") && error.contains("ref-format") {
                eprintln!("installed Git does not support reftable initialization");
                return Ok(());
            }
            return Err(format!("git init --ref-format=reftable: {error}"));
        }
        let uri = file_uri_for_path(root.path())?;
        let mut client = WorkspaceFolderTransitionsClient::spawn();
        client
            .initialize_with_capabilities(
                serde_json::json!([workspace_folder_json(&uri)]),
                serde_json::json!({"workspace":{"didChangeWatchedFiles":{
                    "dynamicRegistration":true,"relativePatternSupport":true
                }}}),
            )
            .await?;
        let ordinary =
            read_and_answer_registrations(&mut client.reader, &mut client.writer, 2).await?;
        assert!(
            ordinary
                .iter()
                .any(|r| r["id"] == "ripr-diagnostics-input-watch")
        );
        let first = read_lsp_request(&mut client.reader, "client/registerCapability").await?;
        let addition = &first["params"]["registrations"];
        assert_eq!(addition[0]["id"], "ripr-reftable-watch");
        assert_eq!(
            addition[0]["registerOptions"]["watchers"],
            serde_json::json!([
                {"globPattern":{"baseUri":uri.as_str(),"pattern":".git/reftable/tables.list"}}
            ])
        );
        write_lsp_message(
            &mut client.writer,
            serde_json::json!({
                "jsonrpc":"2.0", "id":first["id"], "error":{"code":-32603,"message":"rejected once"}
            }),
        )
        .await?;
        let id = client.request_id();
        write_lsp_message(
            &mut client.writer,
            serde_json::json!({
                "jsonrpc":"2.0","id":id,"method":"workspace/executeCommand",
                "params":{"command":"ripr.refresh","arguments":[]}
            }),
        )
        .await?;
        let retry =
            read_and_answer_registrations(&mut client.reader, &mut client.writer, 1).await?;
        assert_eq!(serde_json::json!(retry), *addition);
        let response = read_lsp_response(&mut client.reader, id).await?;
        assert!(response.get("error").is_none(), "{response}");
        client.finish().await
    })
}
