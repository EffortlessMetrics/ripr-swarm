//! #20388: an open file Git does not track says so, over the real wire, also
//! when tracked files changed beside it.

use super::{
    ANALYSIS_TIMEOUT, CompatFixtureRoot, LspSession, editor_file_uri, expect_result,
    run_compat_git, shutdown_exit_and_wait, unique_compat_fixture_root,
};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const CODE: &str = "ripr-diagnostic-untracked-file";
const BASE: &str = "pub fn over(amount: u64) -> bool {\n    amount > 100\n}\n";
const EDITED: &str = "pub fn over(amount: u64) -> bool {\n    amount >= 100\n}\n";
const FRESH: &str = "pub fn fresh(left: i32) -> bool {\n    left >= 1\n}\n";

fn write(fixture: &CompatFixtureRoot, relative: &str, text: &str) -> Result<PathBuf, String> {
    let path = fixture.path.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("create {relative}: {err}"))?;
    }
    std::fs::write(&path, text).map_err(|err| format!("write {relative}: {err}"))?;
    Ok(path)
}

fn workspace(label: &str) -> Result<CompatFixtureRoot, String> {
    let fixture = unique_compat_fixture_root(label)?;
    write(
        &fixture,
        "Cargo.toml",
        "[package]\nname = \"open-untracked\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write(&fixture, ".gitignore", "/target/\n*.gen.rs\n")?;
    write(&fixture, "src/lib.rs", BASE)?;
    let root = &fixture.path;
    run_compat_git(root, &["init", "-q", "-b", "main"])?;
    run_compat_git(root, &["config", "user.email", "ripr@example.invalid"])?;
    run_compat_git(root, &["config", "user.name", "RIPR Test"])?;
    run_compat_git(root, &["config", "core.autocrlf", "false"])?;
    run_compat_git(root, &["add", "-A"])?;
    run_compat_git(root, &["commit", "-q", "-m", "base"])?;
    Ok(fixture)
}

fn start(fixture: &CompatFixtureRoot) -> Result<LspSession, String> {
    start_with(fixture, json!({"textDocument": {"diagnostic": {}}}))
}

fn start_with(fixture: &CompatFixtureRoot, capabilities: Value) -> Result<LspSession, String> {
    let mut session = LspSession::spawn()?;
    let root = editor_file_uri(&fixture.path)?;
    let response = session.request(
        "initialize",
        json!({
            "processId": null,
            "rootUri": root,
            "workspaceFolders": [{"uri": root, "name": "open-untracked"}],
            "capabilities": capabilities,
        }),
    )?;
    expect_result(&response, "initialize")?;
    session.notify("initialized", Some(json!({})))?;
    Ok(session)
}

fn open(session: &mut LspSession, uri: &str, text: &str) -> Result<(), String> {
    session.notify(
        "textDocument/didOpen",
        Some(json!({"textDocument": {
            "uri": uri, "languageId": "rust", "version": 1, "text": text
        }})),
    )
}

fn refresh(session: &mut LspSession) -> Result<(), String> {
    let response = session.request_with_timeout(
        "workspace/executeCommand",
        json!({"command": "ripr.refresh", "arguments": []}),
        ANALYSIS_TIMEOUT,
    )?;
    expect_result(&response, "ripr.refresh").map(|_| ())
}

fn pull(session: &mut LspSession, uri: &str) -> Result<Vec<Value>, String> {
    let response = session.request_with_timeout(
        "textDocument/diagnostic",
        json!({"textDocument": {"uri": uri}}),
        ANALYSIS_TIMEOUT,
    )?;
    expect_result(&response, "textDocument/diagnostic")?
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| format!("no items: {response}"))
}

/// Keep the last list a push client was sent for `uri`.
fn record(message: &Value, uri: &str, shown: &mut Vec<Value>) {
    if message["method"] == "textDocument/publishDiagnostics"
        && message["params"]["uri"] == uri
        && let Some(items) = message["params"]["diagnostics"].as_array()
    {
        shown.clone_from(items);
    }
}

fn is_marked(items: &[Value]) -> bool {
    items.iter().any(|item| item["code"] == CODE)
}

fn expect_only_marker(items: &[Value], command: &str) -> Result<(), String> {
    let [marker] = items else {
        return Err(format!("exactly one marker expected: {items:?}"));
    };
    let message = marker["message"].as_str().unwrap_or("");
    if marker["code"] != CODE
        || marker["severity"] != 3
        || !message.contains("untracked by Git")
        || !message.contains(command)
        || message.contains("baseRef")
        || message.contains("Save the file")
    {
        return Err(format!("unexpected marker: {marker}"));
    }
    Ok(())
}

/// The mixed case from the issue: a tracked edit, an ordinary untracked file,
/// one whose name is a Git pattern, an ignored file and the tracked file.
#[test]
fn open_untracked_file_beside_a_tracked_edit_is_marked_until_added() -> Result<(), String> {
    let fixture = workspace("untracked-mixed")?;
    let lib = editor_file_uri(&write(&fixture, "src/lib.rs", EDITED)?)?;
    let fresh = editor_file_uri(&write(&fixture, "src/fresh.rs", FRESH)?)?;
    let pattern = editor_file_uri(&write(&fixture, "src/[l]ib.rs", FRESH)?)?;
    let ignored = editor_file_uri(&write(&fixture, "src/made.gen.rs", FRESH)?)?;
    let mut session = start(&fixture)?;
    open(&mut session, &lib, EDITED)?;
    for uri in [&fresh, &pattern, &ignored] {
        open(&mut session, uri, FRESH)?;
    }
    refresh(&mut session)?;

    expect_only_marker(&pull(&mut session, &fresh)?, "`git add -N -- src/fresh.rs`")?;
    expect_only_marker(
        &pull(&mut session, &pattern)?,
        "`git add -N -- 'src/[l]ib.rs'`",
    )?;
    let rows = pull(&mut session, &lib)?;
    if rows.is_empty() || is_marked(&rows) {
        return Err(format!("the tracked edit must keep its own rows: {rows:?}"));
    }
    let rows = pull(&mut session, &ignored)?;
    if is_marked(&rows) {
        return Err(format!("an ignored file is not called untracked: {rows:?}"));
    }
    let hover = session.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": fresh}, "position": {"line": 0, "character": 8}}),
    )?;
    if !hover
        .pointer("/result/contents/value")
        .and_then(Value::as_str)
        .is_some_and(|text| text.contains("untracked by Git") && text.contains("git add -N"))
    {
        return Err(format!("the hover must say the file is untracked: {hover}"));
    }

    run_compat_git(&fixture.path, &["add", "-N", "src/fresh.rs"])?;
    refresh(&mut session)?;
    let rows = pull(&mut session, &fresh)?;
    if is_marked(&rows) {
        return Err(format!("an added file must lose the marker: {rows:?}"));
    }
    shutdown_exit_and_wait(&mut session)
}

/// Nothing re-analyzes for a file opened later on unchanged input, so the
/// open itself has to ask Git. Opening a tracked file adds no marker.
#[test]
fn untracked_file_opened_after_the_analysis_is_marked() -> Result<(), String> {
    let fixture = workspace("untracked-late-open")?;
    write(&fixture, "tests/clean.rs", "")?;
    run_compat_git(&fixture.path, &["add", "-A"])?;
    run_compat_git(&fixture.path, &["commit", "-q", "-m", "clean"])?;
    let lib = editor_file_uri(&write(&fixture, "src/lib.rs", EDITED)?)?;
    let fresh = editor_file_uri(&write(&fixture, "src/fresh.rs", FRESH)?)?;
    let clean = editor_file_uri(&fixture.path.join("tests/clean.rs"))?;
    let mut session = start(&fixture)?;
    open(&mut session, &lib, EDITED)?;
    refresh(&mut session)?;

    open(&mut session, &fresh, FRESH)?;
    open(&mut session, &clean, "")?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut items = pull(&mut session, &fresh)?;
    while !is_marked(&items) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        items = pull(&mut session, &fresh)?;
    }
    expect_only_marker(&items, "`git add -N -- src/fresh.rs`")?;
    let rows = pull(&mut session, &clean)?;
    if is_marked(&rows) {
        return Err(format!("a tracked file must not be marked: {rows:?}"));
    }
    shutdown_exit_and_wait(&mut session)
}

/// A push client keeps the marker over a refresh that changes nothing. The
/// file is opened after the analysis, so the refresh clears it first.
#[test]
fn untracked_marker_stays_for_a_push_client_after_an_unchanged_refresh() -> Result<(), String> {
    let fixture = workspace("untracked-push-refresh")?;
    let lib = editor_file_uri(&write(&fixture, "src/lib.rs", EDITED)?)?;
    let fresh = editor_file_uri(&write(&fixture, "src/fresh.rs", FRESH)?)?;
    let mut session = start_with(&fixture, json!({}))?;
    open(&mut session, &lib, EDITED)?;
    refresh(&mut session)?;
    open(&mut session, &fresh, FRESH)?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut shown = Vec::new();
    while !is_marked(&shown) {
        record(
            &session.await_message(deadline, "the marker")?,
            &fresh,
            &mut shown,
        );
    }
    let id = session.next_id;
    session.next_id += 1;
    session.send_frame(
        json!({
            "jsonrpc": "2.0", "id": id, "method": "workspace/executeCommand",
            "params": {"command": "ripr.refresh", "arguments": []}
        })
        .to_string()
        .as_bytes(),
    )?;
    let mut answered = false;
    while !answered {
        let message = session.await_message(deadline, "the refresh")?;
        record(&message, &fresh, &mut shown);
        answered = message["id"] == id && message.get("result").is_some();
    }
    // The answer can overtake the publishes of the same refresh.
    let settled = Instant::now() + Duration::from_secs(3);
    while let Ok(message) = session.await_message(settled, "publishes") {
        record(&message, &fresh, &mut shown);
    }
    expect_only_marker(&shown, "`git add -N -- src/fresh.rs`")?;
    shutdown_exit_and_wait(&mut session)
}
