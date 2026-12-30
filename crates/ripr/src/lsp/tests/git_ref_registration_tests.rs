use super::*;
use crate::testing::stage_trace::StageTrace;

/// The workspace-folder exchange runner with a stage log, so a timeout names
/// the exchange step that stopped making progress (#18523).
fn run_traced_exchange<Fut>(failure: &str, trace: &StageTrace, exchange: Fut) -> Result<(), String>
where
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(trace.within(Duration::from_secs(15), failure, exchange))
}

#[test]
fn a_rejected_ref_watch_retries_only_the_ref_registration() -> Result<(), String> {
    let trace = StageTrace::default();
    let step = trace.clone();
    run_traced_exchange("reftable watch retry timed out", &trace, async move {
        step.enter("git init --ref-format=reftable");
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
        step.enter("initialize");
        let mut client = WorkspaceFolderTransitionsClient::spawn();
        client
            .initialize_with_capabilities(
                serde_json::json!([workspace_folder_json(&uri)]),
                serde_json::json!({"workspace":{"didChangeWatchedFiles":{
                    "dynamicRegistration":true,"relativePatternSupport":true
                }}}),
            )
            .await?;
        step.enter("answer the two ordinary watch registrations");
        let ordinary =
            read_and_answer_registrations(&mut client.reader, &mut client.writer, 2).await?;
        assert!(
            ordinary
                .iter()
                .any(|r| r["id"] == "ripr-diagnostics-input-watch")
        );
        step.enter("read the reftable stack watch registration");
        let first = read_lsp_request(&mut client.reader, "client/registerCapability").await?;
        let addition = &first["params"]["registrations"];
        let git_dir = file_uri_for_path(&root.path().join(".git"))?;
        assert_eq!(addition[0]["id"], "ripr-git-ref-watch");
        assert_eq!(
            addition[0]["registerOptions"]["watchers"],
            serde_json::json!([
                {"globPattern":{"baseUri":git_dir.as_str(),"pattern":"reftable/tables.list"}},
                {"globPattern":{"baseUri":git_dir.as_str(),"pattern":"index"}}
            ])
        );
        write_lsp_message(
            &mut client.writer,
            serde_json::json!({
                "jsonrpc":"2.0", "id":first["id"], "error":{"code":-32603,"message":"rejected once"}
            }),
        )
        .await?;
        step.enter("reject the stack watch and send ripr.refresh");
        let id = client.request_id();
        write_lsp_message(
            &mut client.writer,
            serde_json::json!({
                "jsonrpc":"2.0","id":id,"method":"workspace/executeCommand",
                "params":{"command":"ripr.refresh","arguments":[]}
            }),
        )
        .await?;
        step.enter("answer the stack watch retry");
        let retry =
            read_and_answer_registrations(&mut client.reader, &mut client.writer, 1).await?;
        assert_eq!(serde_json::json!(retry), *addition);
        step.enter("read the ripr.refresh response");
        let response = read_lsp_response(&mut client.reader, id).await?;
        assert!(response.get("error").is_none(), "{response}");
        step.enter("shutdown");
        client.finish().await
    })
}

#[test]
fn a_rejected_ordinary_watch_is_not_requested_again_by_each_refresh() -> Result<(), String> {
    let trace = StageTrace::default();
    let step = trace.clone();
    run_traced_exchange("ordinary watch retry timed out", &trace, async move {
        step.enter("git init");
        let root = unique_lsp_test_root("ordinary-watch-once")?;
        let init = lsp_scope_git_output(root.path(), &["init"])?;
        if !init.status.success() {
            return Err(format!(
                "git init: {}",
                String::from_utf8_lossy(&init.stderr)
            ));
        }
        let uri = file_uri_for_path(root.path())?;
        step.enter("initialize");
        let mut client = WorkspaceFolderTransitionsClient::spawn();
        client
            .initialize_with_capabilities(
                serde_json::json!([workspace_folder_json(&uri)]),
                serde_json::json!({"workspace":{"didChangeWatchedFiles":{
                    "dynamicRegistration":true,"relativePatternSupport":true
                }}}),
            )
            .await?;
        let mut rejected = false;
        let mut registration = 0;
        while !rejected {
            registration += 1;
            step.enter(format!(
                "registration request {registration} (rejecting the ordinary watch)"
            ));
            let request = read_lsp_request(&mut client.reader, "client/registerCapability").await?;
            rejected = request["params"]["registrations"]
                .as_array()
                .is_some_and(|r| r.iter().any(|r| r["id"] == "ripr-diagnostics-input-watch"));
            let reply = if rejected {
                serde_json::json!({"jsonrpc":"2.0","id":request["id"],
                    "error":{"code":-32603,"message":"rejected"}})
            } else {
                serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":null})
            };
            write_lsp_message(&mut client.writer, reply).await?;
        }
        for refresh in 1..=2 {
            step.enter(format!("ripr.refresh {refresh}: send"));
            let id = client.request_id();
            write_lsp_message(
                &mut client.writer,
                serde_json::json!({
                    "jsonrpc":"2.0","id":id,"method":"workspace/executeCommand",
                    "params":{"command":"ripr.refresh","arguments":[]}
                }),
            )
            .await?;
            step.enter(format!("ripr.refresh {refresh}: await response"));
            let response = loop {
                let message = read_lsp_message(&mut client.reader).await?;
                // Server requests share no id space with client requests.
                if message.get("method").is_none()
                    && message.get("id").and_then(serde_json::Value::as_u64) == Some(id)
                {
                    break message;
                }
                if message["method"] == "client/registerCapability" {
                    let repeated = message["params"]["registrations"]
                        .as_array()
                        .is_some_and(|r| {
                            r.iter().any(|r| r["id"] == "ripr-diagnostics-input-watch")
                        });
                    assert!(
                        !repeated,
                        "a refresh repeated the rejected registration: {message}"
                    );
                    write_lsp_message(
                        &mut client.writer,
                        serde_json::json!({"jsonrpc":"2.0","id":message["id"],"result":null}),
                    )
                    .await?;
                }
            };
            assert!(response.get("error").is_none(), "{response}");
        }
        step.enter("shutdown");
        client.finish().await
    })
}

/// #18077: a files-format checkout registers its index, loose refs and
/// `packed-refs` beside the ordinary watchers, anchored at the Git directory. The root
/// `.git/HEAD` stays with the ordinary registration, so it is not repeated.
#[test]
fn a_files_checkout_registers_its_loose_and_packed_refs() -> Result<(), String> {
    run_workspace_folder_transitions_exchange("git ref watch registration timed out", async {
        let root = unique_lsp_test_root("files-ref-watch")?;
        let init = lsp_scope_git_output(root.path(), &["init"])?;
        if !init.status.success() {
            return Err(format!(
                "git init: {}",
                String::from_utf8_lossy(&init.stderr)
            ));
        }
        if root.path().join(".git/reftable/tables.list").is_file() {
            eprintln!("installed Git defaults to reftable; covered by the reftable case");
            return Ok(());
        }
        let uri = file_uri_for_path(root.path())?;
        let git_dir = file_uri_for_path(&root.path().join(".git"))?;
        let mut client = WorkspaceFolderTransitionsClient::spawn();
        client
            .initialize_with_capabilities(
                serde_json::json!([workspace_folder_json(&uri)]),
                serde_json::json!({"workspace":{"didChangeWatchedFiles":{
                    "dynamicRegistration":true,"relativePatternSupport":true
                }}}),
            )
            .await?;
        let mut ref_watch = None;
        while ref_watch.is_none() {
            let request = read_lsp_request(&mut client.reader, "client/registerCapability").await?;
            ref_watch = request["params"]["registrations"]
                .as_array()
                .and_then(|r| r.iter().find(|r| r["id"] == "ripr-git-ref-watch"))
                .cloned();
            write_lsp_message(
                &mut client.writer,
                serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":null}),
            )
            .await?;
        }
        let ref_watch = ref_watch.ok_or("no git ref registration")?;
        assert_eq!(
            ref_watch["registerOptions"]["watchers"],
            serde_json::json!([
                {"globPattern":{"baseUri":git_dir.as_str(),"pattern":"index"}},
                {"globPattern":{"baseUri":git_dir.as_str(),"pattern":"packed-refs"}},
                {"globPattern":{"baseUri":git_dir.as_str(),"pattern":"refs/**"}}
            ])
        );
        client.finish().await
    })
}
