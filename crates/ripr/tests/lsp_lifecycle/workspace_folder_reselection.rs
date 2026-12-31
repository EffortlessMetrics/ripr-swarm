//! A `workspace/didChangeWorkspaceFolders` event that moves the analysis root
//! clears every open document. No open or save follows such an event, so the
//! server itself must start the analysis, or say why it cannot. An open file
//! left with an empty list reads as a clean result.

use super::*;

const SOURCE: &str = "src/lib.rs";
const BEFORE: &str = "pub fn price(qty: u32) -> u32 {\n    if qty > 10 {\n        90\n    } else {\n        100\n    }\n}\n";

/// One committed crate whose working tree changes the boundary comparison.
fn changed_repository(label: &str) -> Result<CompatFixtureRoot, String> {
    let repository = unique_compat_fixture_root(label)?;
    write_compat_fixture(&repository.path)?;
    let source = repository.path.join(SOURCE);
    fs::write(&source, BEFORE).map_err(|err| format!("write base source failed: {err}"))?;
    run_compat_git(&repository.path, &["init", "-q", "-b", "main"])?;
    run_compat_git(
        &repository.path,
        &["config", "user.email", "ripr@example.invalid"],
    )?;
    run_compat_git(&repository.path, &["config", "user.name", "RIPR Test"])?;
    run_compat_git(&repository.path, &["add", "-A"])?;
    run_compat_git(&repository.path, &["commit", "-q", "-m", "base"])?;
    fs::write(&source, BEFORE.replace("> 10", ">= 10"))
        .map_err(|err| format!("write changed source failed: {err}"))?;
    Ok(repository)
}

/// A push client: it shows the last list the server published, nothing else.
fn start_push_client(folders: &[&Path]) -> Result<LspSession, String> {
    let folders = folders
        .iter()
        .map(|path| Ok(serde_json::json!({"uri": compat_file_uri(path)?, "name": "folder"})))
        .collect::<Result<Vec<_>, String>>()?;
    let mut session = LspSession::spawn()?;
    session.answer_server_requests = true;
    let answer = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": null,
            "workspaceFolders": folders,
            "initializationOptions": {"diagnosticProfile": "full"},
            "capabilities": {"textDocument": {"publishDiagnostics": {}}},
        }),
    )?;
    if answer.get("error").is_some() {
        return Err(format!("initialize failed: {answer}"));
    }
    session.notify("initialized", Some(serde_json::json!({})))?;
    Ok(session)
}

fn open_source(session: &mut LspSession, repository: &Path) -> Result<String, String> {
    let path = repository.join(SOURCE);
    let uri = compat_file_uri(&path)?;
    let text = fs::read_to_string(&path).map_err(|err| format!("read source failed: {err}"))?;
    session.notify(
        "textDocument/didOpen",
        Some(serde_json::json!({
            "textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}
        })),
    )?;
    Ok(uri)
}

fn change_folders(
    session: &mut LspSession,
    added: &[&Path],
    removed: &[&Path],
) -> Result<(), String> {
    let folders = |paths: &[&Path]| {
        paths
            .iter()
            .map(|path| Ok(serde_json::json!({"uri": compat_file_uri(path)?, "name": "folder"})))
            .collect::<Result<Vec<_>, String>>()
    };
    session.notify(
        "workspace/didChangeWorkspaceFolders",
        Some(serde_json::json!({
            "event": {"added": folders(added)?, "removed": folders(removed)?}
        })),
    )
}

/// Read until the server publishes a list for `uri` that carries `code`.
fn await_published_code(session: &mut LspSession, uri: &str, code: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut last = serde_json::Value::Null;
    loop {
        let message = session
            .await_message(deadline, &format!("a `{code}` diagnostic for {uri}"))
            .map_err(|err| format!("{err}; last list shown for the open file: {last}"))?;
        if message["method"] != "textDocument/publishDiagnostics" || message["params"]["uri"] != uri
        {
            continue;
        }
        last = message["params"]["diagnostics"].clone();
        let carries = last
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["code"] == code));
        if carries {
            return Ok(());
        }
    }
}

#[test]
fn removing_the_extra_folder_analyzes_the_file_already_open() -> Result<(), String> {
    let extra = changed_repository("folder-extra")?;
    let kept = changed_repository("folder-kept")?;
    let mut session = start_push_client(&[&extra.path, &kept.path])?;
    let uri = open_source(&mut session, &kept.path)?;
    // Two folders and no choice between them: the open file says it waits.
    await_published_code(&mut session, &uri, "ripr-diagnostic-analysis-pending")?;

    change_folders(&mut session, &[], &[&extra.path])?;
    await_published_code(&mut session, &uri, "no_static_path")?;
    session.request("shutdown", serde_json::Value::Null)?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn switching_the_folder_leaves_a_marker_on_the_file_already_open() -> Result<(), String> {
    let first = changed_repository("folder-first")?;
    let second = changed_repository("folder-second")?;
    let mut session = start_push_client(&[&first.path])?;
    let uri = open_source(&mut session, &first.path)?;
    await_published_code(&mut session, &uri, "no_static_path")?;

    // A direct switch waits for an explicit refresh by design, so the open
    // file must say that nothing has been analyzed for the new root.
    change_folders(&mut session, &[&second.path], &[&first.path])?;
    await_published_code(&mut session, &uri, "ripr-diagnostic-analysis-pending")?;
    session.request("shutdown", serde_json::Value::Null)?;
    shutdown_exit_and_wait(&mut session)
}
