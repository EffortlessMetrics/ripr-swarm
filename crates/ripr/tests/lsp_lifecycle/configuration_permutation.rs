//! Selected real-binary workspace/configuration cases for #1994 and #2031.

use super::*;
use serde_json::{Value, json};

fn answer_pull(session: &mut LspSession, root: &str, result: Value) -> Result<(), String> {
    let deadline = Instant::now() + RESPONSE_TIMEOUT;
    loop {
        let request = session.await_message(deadline, "scoped configuration pull")?;
        if request.get("id").is_none() {
            continue;
        }
        assert_eq!(request["method"], "workspace/configuration");
        assert_eq!(
            request["params"]["items"],
            json!([{"section": "ripr", "scopeUri": root}])
        );
        return session.send_frame(
            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
                .to_string()
                .as_bytes(),
        );
    }
}

/// Observe every intervening frame. The ordinary request helper skips server
/// requests, which would hide an unsolicited pull on the fallback path.
fn settled_authority(session: &mut LspSession, state: &str, source: &str) -> Result<Value, String> {
    let deadline = Instant::now() + RESPONSE_TIMEOUT;
    loop {
        let id = session.next_id;
        session.next_id += 1;
        session.send_frame(
            json!({"jsonrpc":"2.0","id":id,"method":"workspace/executeCommand",
            "params":{"command":"ripr.collectWorkspaceStatus","arguments":[]}})
            .to_string()
            .as_bytes(),
        )?;
        loop {
            let message = session.await_message(deadline, "configuration status")?;
            if message.get("id").is_none() {
                continue;
            }
            assert!(
                message.get("method").is_none(),
                "unexpected server request: {message}"
            );
            assert_eq!(message["id"], id);
            let status = expect_result(&message, "ripr.collectWorkspaceStatus")?;
            let authority = &status["analysis_status"]["input_authority"];
            if authority["configuration_pull"]["state"] == state
                && authority["session_value_sources"]["check_mode"] == source
            {
                return Ok(authority.clone());
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn workspace_configuration_permutation_over_stdio() -> Result<(), String> {
    let fixture = unique_compat_fixture_root("configuration-permutation")?;
    let root = compat_file_uri(&fixture.path)?;
    let mut cases = Vec::new();
    for supported in [true, false] {
        let mut session = LspSession::spawn()?;
        let init = session.request(
            "initialize",
            json!({"processId":null,"rootUri":root,
            "capabilities":{"workspace":{"configuration":supported,"didChangeConfiguration":{}}}}),
        )?;
        expect_result(&init, "initialize")?;
        session.notify("initialized", Some(json!({})))?;
        if supported {
            answer_pull(&mut session, &root, json!([{"checkMode":"fast"}]))?;
            let applied = settled_authority(&mut session, "applied", "pulled")?;
            assert_eq!(applied["configuration_mode"], "pull");
            session.notify(
                "workspace/didChangeConfiguration",
                Some(json!({"settings":{}})),
            )?;
            answer_pull(&mut session, &root, json!([{"checkMode":42}]))?;
            let failed = settled_authority(&mut session, "failed", "pulled")?;
            let pull = &failed["configuration_pull"];
            assert_eq!(pull["failure"]["kind"], "config_pull_invalid");
            assert_eq!(pull["recovery_route"], "retry_via_did_change_configuration");
            assert_eq!(pull["epoch"], 1);
            cases.push(json!({"mode":applied["configuration_mode"],"initial":applied["configuration_pull"]["state"],
                "repull":pull["failure"]["kind"],"retained_check_mode_source":failed["session_value_sources"]["check_mode"]}));
        } else {
            let before = settled_authority(&mut session, "not_applicable", "default")?;
            assert_eq!(before["configuration_mode"], "push_fallback");
            session.notify(
                "workspace/didChangeConfiguration",
                Some(json!({"settings":{"ripr":{"checkMode":"fast"}}})),
            )?;
            let after = settled_authority(&mut session, "not_applicable", "initialization")?;
            cases.push(json!({"mode":after["configuration_mode"],"state":after["configuration_pull"]["state"],
                "pushed_check_mode_source":after["session_value_sources"]["check_mode"]}));
        }
        shutdown_exit_and_wait(&mut session)?;
    }
    write_journey_receipt(
        "target/ripr/reports/lsp-configuration-permutation.json",
        &json!({"cases":cases}),
    )?;
    Ok(())
}
