//! Real-binary reads after a refresh that failed (#20781): the retained
//! findings are still served, and every route says they are older.

use super::*;
use serde_json::{Value, json};

/// One request, answering server requests meanwhile. Returns the result and
/// how many `workspace/codeLens/refresh` requests arrived with it.
fn read(session: &mut LspSession, method: &str, params: Value) -> Result<(Value, usize), String> {
    let id = fire(session, method, params)?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut lens_refreshes = 0;
    loop {
        let message = session.await_message(deadline, method)?;
        if let Some(requested) = message.get("method").and_then(Value::as_str) {
            if let Some(request_id) = message.get("id") {
                lens_refreshes += usize::from(requested == "workspace/codeLens/refresh");
                let reply = json!({"jsonrpc": "2.0", "id": request_id, "result": null});
                session.send_frame(reply.to_string().as_bytes())?;
            }
        } else if message["id"] == id {
            return Ok((expect_result(&message, method)?.clone(), lens_refreshes));
        }
    }
}

fn command(
    session: &mut LspSession,
    name: &str,
    argument: Value,
) -> Result<(Value, usize), String> {
    read(
        session,
        "workspace/executeCommand",
        json!({"command": name, "arguments": [argument]}),
    )
}

/// `ripr.refresh`, then the wait for `state`: the command answers once a
/// refresh is queued when another one is running. Returns how often the server
/// asked the client to fetch the lenses again.
fn refresh(session: &mut LspSession, state: &str) -> Result<usize, String> {
    let (_, mut lens_refreshes) = read(
        session,
        "workspace/executeCommand",
        json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    loop {
        let (status, seen) = read(
            session,
            "workspace/executeCommand",
            json!({"command": "ripr.collectWorkspaceStatus", "arguments": []}),
        )?;
        lens_refreshes += seen;
        let analysis = &status["analysis_status"];
        if analysis["state"] == state && analysis["pending"] == false {
            return Ok(lens_refreshes);
        }
        if Instant::now() >= deadline {
            return Err(format!("analysis never reached {state}: {status}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The three read-only answers an editor or agent builds on.
struct Reads {
    list: Value,
    context: Value,
    lens_titles: Vec<String>,
}

fn reads(session: &mut LspSession, uri: &str) -> Result<Reads, String> {
    let (list, _) = read(session, "ripr/listActionableItems", json!({}))?;
    let finding = list["selected"][0]["canonical_id"].clone();
    if !finding.is_string() {
        return Err(format!("the fixture must list a finding: {list}"));
    }
    let (context, _) = command(
        session,
        "ripr.collectContext",
        json!({"finding_id": finding}),
    )?;
    let (lenses, _) = read(
        session,
        "textDocument/codeLens",
        json!({"textDocument": {"uri": uri}}),
    )?;
    let lens_titles = lenses
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|lens| lens["command"]["title"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    if lens_titles.is_empty() {
        return Err(format!("the fixture must show a lens: {lenses}"));
    }
    Ok(Reads {
        list,
        context,
        lens_titles,
    })
}

/// What makes the next refresh fail.
enum Break {
    /// `ripr.toml` no longer parses, so analysis pauses.
    Config,
    /// The requested base no longer resolves, so the analysis itself fails.
    Base,
}

impl Break {
    fn apply(&self, session: &mut LspSession, root: &Path, broken: bool) -> Result<(), String> {
        match (self, broken) {
            (Self::Base, true) => return run_compat_git(root, &["tag", "-d", "compared-base"]),
            (Self::Base, false) => {
                return run_compat_git(root, &["tag", "compared-base", "HEAD~1"]);
            }
            (Self::Config, true) => fs::write(root.join("ripr.toml"), "nonsense = ["),
            (Self::Config, false) => fs::remove_file(root.join("ripr.toml")),
        }
        .map_err(|error| error.to_string())?;
        // The editor watches the file; `type` 1 is created, 3 is deleted.
        let uri = compat_file_uri(&root.join("ripr.toml"))?;
        let kind = if broken { 1 } else { 3 };
        session.notify(
            "workspace/didChangeWatchedFiles",
            Some(json!({"changes": [{"uri": uri, "type": kind}]})),
        )
    }
}

fn assert_reads_marked_until_recovery(name: &str, cause: Break) -> Result<(), String> {
    let root = unique_compat_fixture_root(name)?;
    write_compat_fixture(&root.path)?;
    run_compat_git(&root.path, &["init"])?;
    run_compat_git(
        &root.path,
        &["config", "user.email", "ripr@example.invalid"],
    )?;
    run_compat_git(&root.path, &["config", "user.name", "RIPR Test"])?;
    run_compat_git(&root.path, &["add", "."])?;
    run_compat_git(&root.path, &["commit", "-m", "base"])?;
    let source = root.path.join("src/lib.rs");
    fs::write(
        &source,
        "pub fn gate_state(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    run_compat_git(&root.path, &["commit", "-am", "change production"])?;
    run_compat_git(&root.path, &["tag", "compared-base", "HEAD~1"])?;

    let mut session = LspSession::spawn()?;
    session.request(
        "initialize",
        json!({
            "processId": null,
            "rootUri": compat_file_uri(&root.path)?,
            "initializationOptions": {
                "baseRef": "compared-base", "checkMode": "instant", "diagnosticProfile": "full"
            },
            "capabilities": {"workspace": {"codeLens": {"refreshSupport": true}}}
        }),
    )?;
    session.notify("initialized", Some(json!({})))?;
    let uri = compat_file_uri(&source)?;

    refresh(&mut session, "succeeded")?;
    let current = reads(&mut session, &uri)?;
    assert_eq!(current.list.get("stale"), Some(&Value::Null));
    // The current packet is the CLI's packet, with no added key.
    assert!(current.context.get("stale").is_none());
    assert!(
        current
            .lens_titles
            .iter()
            .all(|title| !title.contains("stale")),
        "{:?}",
        current.lens_titles
    );

    cause.apply(&mut session, &root.path, true)?;
    assert_eq!(
        refresh(&mut session, "failed")?,
        1,
        "an editor keeps the old lens until it is asked to fetch it again"
    );
    let stale = reads(&mut session, &uri)?;
    // The findings are still served, each answer marked.
    assert_eq!(stale.list["status"], "ok");
    assert_eq!(stale.list["selected"], current.list["selected"]);
    for marker in [&stale.list["stale"], &stale.context["stale"]] {
        assert_eq!(marker["refresh_state"], "terminal", "{marker}");
        assert_eq!(marker["attempt_state"], "failed", "{marker}");
        assert!(
            marker["recovery"]
                .as_str()
                .is_some_and(|text| text.contains("ripr.refresh")),
            "{marker}"
        );
    }
    assert!(
        stale
            .lens_titles
            .iter()
            .all(|title| title.starts_with("stale · ")),
        "{:?}",
        stale.lens_titles
    );
    // The same words the repair packet refuses with.
    let packet = execute_compat_command(&mut session, "ripr.collectRepairPacket")?;
    assert_eq!(
        packet["refresh_state"],
        stale.list["stale"]["refresh_state"]
    );
    assert_eq!(
        packet["attempt_state"],
        stale.list["stale"]["attempt_state"]
    );
    // A second failure changes nothing on screen.
    assert_eq!(refresh(&mut session, "failed")?, 0);

    cause.apply(&mut session, &root.path, false)?;
    assert_eq!(refresh(&mut session, "succeeded")?, 1);
    let recovered = reads(&mut session, &uri)?;
    assert_eq!(recovered.list.get("stale"), Some(&Value::Null));
    assert!(recovered.context.get("stale").is_none());
    assert!(
        recovered
            .lens_titles
            .iter()
            .all(|title| !title.contains("stale")),
        "{:?}",
        recovered.lens_titles
    );
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn reads_are_marked_stale_while_the_repository_config_is_broken() -> Result<(), String> {
    assert_reads_marked_until_recovery("stale-reads-config", Break::Config)
}

#[test]
fn reads_are_marked_stale_after_a_refresh_that_failed() -> Result<(), String> {
    assert_reads_marked_until_recovery("stale-reads-base", Break::Base)
}
