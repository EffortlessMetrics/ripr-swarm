//! Real-binary workspace/configuration cases for #1994, #2031, and #16548.

use super::*;
use serde_json::{Value, json};

fn next_pull(session: &mut LspSession, root: &str) -> Result<Value, String> {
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
        return Ok(request["id"].clone());
    }
}

fn answer_pull(session: &mut LspSession, root: &str, result: Value) -> Result<(), String> {
    let id = next_pull(session, root)?;
    session.send_frame(
        json!({"jsonrpc":"2.0","id":id,"result":result})
            .to_string()
            .as_bytes(),
    )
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

/// The diagnostics a `publishDiagnostics` notification carries for `source`,
/// or `None` for any other message.
fn source_publication(message: &Value, source: &Path) -> Option<Value> {
    (message["method"] == "textDocument/publishDiagnostics"
        && message["params"]["uri"]
            .as_str()
            .and_then(editor_uri_path)
            .and_then(|path| fs::canonicalize(path).ok())
            .as_deref()
            == Some(source))
    .then(|| message["params"]["diagnostics"].clone())
}

/// Track replacement publications for this source file until the command has
/// answered AND its full inventory has finished. A queued refresh can answer
/// before its snapshot is published.
///
/// `since_change` is the latest publication for `source` observed after this
/// epoch's settings change and before the refresh. The server publishes only
/// changed per-file rows, so a refresh whose rows equal that publication sends
/// nothing (#17338: a finding keeps one severity across the interactive
/// settings-change run and the explicit refresh); the client then still shows
/// `since_change`, which must carry the same projection.
fn expect_refresh_projection(
    session: &mut LspSession,
    refresh: u64,
    source: &Path,
    epoch: u64,
    profile: &str,
    since_change: Option<Value>,
) -> Result<(), String> {
    let mut published = since_change;
    let mut finished = false;
    let mut answered = false;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    while !(finished && answered) {
        let message = session.await_message(deadline, "explicit refresh and its publication")?;
        if let Some(diagnostics) = source_publication(&message, source) {
            published = Some(diagnostics);
        }
        if message["method"] == "ripr/analysisStatus" {
            let status = &message["params"];
            let pull = &status["input_authority"]["configuration_pull"];
            finished = status["state"] == "succeeded"
                && status["reason"] == "explicit_refresh"
                && status["run_status"] == "full"
                && status["pending"] == false
                && pull["epoch"] == epoch
                && pull["state"] == "applied"
                && status["diagnostic_profile"] == profile;
        }
        if message["id"] == refresh && message.get("method").is_none() {
            expect_result(&message, "ripr.refresh")?;
            answered = true;
        }
    }
    let diagnostics = published
        .as_ref()
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!(
                "no fresh publication for {} under {profile}",
                source.display()
            )
        })?;
    let has = |code: &str| {
        diagnostics
            .iter()
            .any(|d| d["source"] == "ripr" && d["code"] == code)
    };
    assert!(
        has("weakly_exposed"),
        "{profile} lost the boundary finding: {diagnostics:?}"
    );
    assert_eq!(
        has("ripr-seam-weakly-gripped"),
        profile == "full",
        "{profile}: {diagnostics:?}"
    );
    Ok(())
}

#[test]
fn refresh_publishes_the_pulled_diagnostic_profile_over_stdio() -> Result<(), String> {
    let (_fixture, repo) = boundary_change_fixture("pulled-diagnostic-profile", true)?;
    let root = compat_file_uri(&repo)?;
    let source = fs::canonicalize(repo.join("src/lib.rs")).map_err(|err| err.to_string())?;
    let settings = |profile| {
        json!({"baseRef":"HEAD^", "checkMode":"draft",
        "seamDiagnostics":true, "diagnosticProfile":profile})
    };
    let refresh = |session: &mut LspSession| {
        fire(
            session,
            "workspace/executeCommand",
            json!({"command":"ripr.refresh","arguments":[]}),
        )
    };
    let mut session = LspSession::spawn()?;
    let init = session.request(
        "initialize",
        json!({
            "processId":null, "rootUri":root, "trace":"messages",
            "capabilities":{"workspace":{"configuration":true, "didChangeConfiguration":{}},
                "textDocument":{"publishDiagnostics":{}}},
            "initializationOptions":settings("actionable")
        }),
    )?;
    expect_result(&init, "initialize")?;
    session.notify("initialized", Some(json!({})))?;
    answer_pull(&mut session, &root, json!([settings("actionable")]))?;
    let first = refresh(&mut session)?;
    expect_refresh_projection(&mut session, first, &source, 0, "actionable", None)?;

    // The settled full and reduced projections are passing controls even on
    // the pre-fix server. Repeat both transitions with the wire order reversed.
    for (epoch, profile, hold_pull) in [
        (1, "full", false),
        (2, "actionable", false),
        (3, "full", true),
        (4, "actionable", true),
    ] {
        session.notify(
            "workspace/didChangeConfiguration",
            Some(json!({"settings":{}})),
        )?;
        let pull_id = next_pull(&mut session, &root)?;
        let reply = json!({"jsonrpc":"2.0","id":pull_id,"result":[settings(profile)]});
        let deadline = Instant::now() + ANALYSIS_TIMEOUT;
        let mut since_change = None;
        let command = if hold_pull {
            let before = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
            let previous = &before["analysis_status"];
            assert_eq!(previous["state"], "succeeded");
            assert!(previous["attempt_id"].is_string());
            assert_ne!(previous["diagnostic_profile"], profile);
            let command = refresh(&mut session)?;
            // Only this command is outstanding. Its inbound trace establishes
            // that the server is handling it while the pull is still unanswered.
            loop {
                let message =
                    session.await_message(deadline, "server received explicit refresh")?;
                if message["method"] == "$/logTrace"
                    && message["params"]["message"]
                        == "ripr trace <- request workspace/executeCommand"
                {
                    break;
                }
            }
            // A status round trip observes the unresolved epoch before release.
            // An early refresh response in this interval is a protocol regression.
            let probe = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
            let status = &probe["analysis_status"];
            let pull = &status["input_authority"]["configuration_pull"];
            assert_eq!(pull["epoch"], epoch);
            assert_eq!(pull["state"], "pending");
            assert_eq!(
                status["attempt_id"], previous["attempt_id"],
                "explicit refresh started before the settings reply for {profile}"
            );
            session.send_frame(reply.to_string().as_bytes())?;
            command
        } else {
            session.send_frame(reply.to_string().as_bytes())?;
            loop {
                let message =
                    session.await_message(deadline, "settled settings-change analysis")?;
                if let Some(diagnostics) = source_publication(&message, &source) {
                    since_change = Some(diagnostics);
                }
                let status = &message["params"];
                if message["method"] == "ripr/analysisStatus"
                    && status["input_authority"]["configuration_pull"]["epoch"] == epoch
                    && status["reason"] == "config_reload"
                    && status["state"] == "succeeded"
                    && status["diagnostic_profile"] == profile
                {
                    break;
                }
            }
            refresh(&mut session)?
        };
        expect_refresh_projection(&mut session, command, &source, epoch, profile, since_change)?;
    }
    shutdown_exit_and_wait(&mut session)
}
