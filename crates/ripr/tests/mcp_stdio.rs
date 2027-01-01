use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "common/mod.rs"]
mod common;
use common::fixture_git::fixture_git_ok;

#[cfg(feature = "lang-typescript")]
#[path = "support/typescript_related_rows.rs"]
mod typescript_related_rows;

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_rows_reach_mcp_gap_evidence() -> Result<(), String> {
    let dir = typescript_related_rows::workspace(false)?;
    let findings = typescript_related_rows::findings(dir.path())?;
    let mut session = SequentialStdio::spawn(dir.path())?;
    let timeout = Duration::from_mins(3);
    session.call("discover", "server/discover", json!({}), timeout)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), timeout)?;
    let refreshed = structured_tool_success(&refresh, "TypeScript refresh")?;
    assert_eq!(refreshed["attempt"]["state"], "completed");
    for (index, finding) in findings.iter().enumerate() {
        let id = finding["id"].as_str().ok_or("missing finding id")?;
        let response = session.call_tool(
            &format!("finding-{index}"),
            "ripr_get_gap",
            json!({"canonical_id": id}),
            timeout,
        )?;
        let gap = structured_tool_success(&response, "TypeScript gap")?;
        typescript_related_rows::verify_rows(
            &finding["related_tests"],
            &gap["item"]["related_tests"],
        )?;
    }
    Ok(())
}

#[path = "support/mcp_stdio_observation.rs"]
mod process_observation;

#[cfg(feature = "lang-rust")]
#[path = "support/mcp_scope_contract.rs"]
mod scope_contract;

#[path = "support/mcp_followed_recovery.rs"]
mod followed_recovery;
#[cfg(feature = "lang-rust")]
#[path = "support/mcp_index_reuse.rs"]
mod index_reuse;
#[path = "support/mcp_renamed_tool_call.rs"]
mod renamed_tool_call;
#[cfg(feature = "lang-rust")]
#[path = "support/mcp_worktree_recovery.rs"]
mod worktree_recovery;
use process_observation::Observation;

fn workspace_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "crate manifest directory has no workspace parent".to_string())
}

/// One spawn constructor for every worktree-built `ripr` launch in this
/// harness (`mcp --stdio` and `agent card`). Process policy counts
/// constructor sites, not call sites.
fn worktree_ripr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
}

fn run_mcp(root: &Path, chunks: &[&[u8]]) -> Result<Output, String> {
    run_mcp_with_input_custody(root, chunks, false, None, None)
}

fn run_mcp_with_observation_retention(
    root: &Path,
    chunks: &[&[u8]],
    retention_directory: &Path,
) -> Result<Output, String> {
    run_mcp_with_input_custody(root, chunks, false, Some(retention_directory), None)
}

fn run_mcp_with_input_custody(
    root: &Path,
    chunks: &[&[u8]],
    hold_input_until_exit: bool,
    retention_directory: Option<&Path>,
    git_ceiling: Option<&Path>,
) -> Result<Output, String> {
    let (executable, executable_sha256) =
        Observation::executable_custody(Path::new(env!("CARGO_BIN_EXE_ripr")))?;
    let launched = Instant::now();
    let mut command = worktree_ripr();
    // A marker-less fixture must not be answered for by an enclosing checkout
    // (#20434): the cargo config points the temp directory inside this one.
    if let Some(ceiling) = git_ceiling {
        command.env("GIT_CEILING_DIRECTORIES", ceiling);
    }
    let mut child = command
        .args(["mcp", "--stdio", "--root"])
        .arg(root)
        // The default listing must not depend on the caller's environment.
        .env_remove("RIPR_MCP_TOOLS_LIST")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("spawn ripr mcp: {error}"))?;
    let observation = Arc::new(Observation::new(
        launched,
        executable,
        executable_sha256,
        child.id(),
        hold_input_until_exit,
        retention_directory.map(Path::to_path_buf),
    ));
    observation.record("child_spawn_returned", None, None);
    let Some(mut stdin) = child.stdin.take() else {
        return Err("spawned MCP process did not expose stdin".to_string());
    };
    // Write requests from a thread and drain both output pipes
    // concurrently: combined replies can exceed the OS pipe capacity
    // (Windows anonymous pipes are small), and a server blocked writing
    // stdout while the harness waits for exit would deadlock the test
    // (#3587 review).
    let stdin_chunks: Vec<Vec<u8>> = chunks.iter().map(|chunk| chunk.to_vec()).collect();
    let (response_sender, response_receiver) = std::sync::mpsc::channel();
    let (input_release, input_retention) = std::sync::mpsc::channel();
    let mut stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "spawned MCP process did not expose stdout".to_string())?;
    let mut stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "spawned MCP process did not expose stderr".to_string())?;
    let stdout_observation = observation.clone();
    let stdout_reader = std::thread::spawn(move || {
        use std::io::BufRead;
        let mut reader = std::io::BufReader::new(&mut stdout_pipe);
        let mut buffer = Vec::new();
        loop {
            let mut frame = Vec::new();
            match reader.read_until(b'\n', &mut frame) {
                Ok(0) => {
                    stdout_observation.record("stdout_eof", None, None);
                    break;
                }
                Err(error) => {
                    stdout_observation.record("stdout_read_failed", None, Some(error.kind()));
                    break;
                }
                Ok(_) => {
                    stdout_observation.record("stdout_line_read", None, None);
                    if let Ok(value) = serde_json::from_slice::<Value>(&frame) {
                        let _ = response_sender.send(value.get("id").cloned());
                    }
                    buffer.extend_from_slice(&frame);
                }
            }
        }
        buffer
    });
    // SDK EOF terminates service work. Keep stdin alive until each actual
    // response arrives; closing a prewritten script is not a reply oracle.
    let input_observation = observation.clone();
    let writer = std::thread::spawn(move || {
        input_observation.record("input_writer_started", None, None);
        let mut write_script = || {
            let mut pending = Vec::new();
            let mut sent = 0_usize;
            let mut input_line = 0_usize;
            for chunk in &stdin_chunks {
                for byte in chunk {
                    pending.push(*byte);
                    if *byte != b'\n' {
                        continue;
                    }
                    input_line = input_line.saturating_add(1);
                    if let Err(error) = stdin.write_all(pending.get(sent..).unwrap_or_default()) {
                        input_observation.record(
                            "input_line_write_failed",
                            Some(input_line),
                            Some(error.kind()),
                        );
                        return;
                    }
                    input_observation.record("input_line_written", Some(input_line), None);
                    if let Err(error) = stdin.flush() {
                        input_observation.record(
                            "input_line_flush_failed",
                            Some(input_line),
                            Some(error.kind()),
                        );
                        return;
                    }
                    input_observation.record("input_line_flushed", Some(input_line), None);
                    if let Ok(request) = serde_json::from_slice::<Value>(&pending)
                        && let Some(id) = request.get("id")
                    {
                        input_observation.record(
                            "matching_reply_wait_started",
                            Some(input_line),
                            None,
                        );
                        match response_receiver.recv_timeout(Duration::from_secs(10)) {
                            Ok(Some(response_id)) if &response_id == id => {
                                input_observation.record(
                                    "matching_reply_received",
                                    Some(input_line),
                                    None,
                                );
                            }
                            Ok(_) => {
                                input_observation.record(
                                    "reply_id_did_not_match",
                                    Some(input_line),
                                    None,
                                );
                                return;
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                input_observation.record(
                                    "matching_reply_timeout",
                                    Some(input_line),
                                    None,
                                );
                                return;
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                input_observation.record(
                                    "reply_channel_closed",
                                    Some(input_line),
                                    None,
                                );
                                return;
                            }
                        }
                    }
                    pending.clear();
                    sent = 0;
                }
                if let Err(error) = stdin.write_all(pending.get(sent..).unwrap_or_default()) {
                    input_observation.record(
                        "input_fragment_write_failed",
                        None,
                        Some(error.kind()),
                    );
                    return;
                }
                input_observation.record("input_fragment_written", None, None);
                if let Err(error) = stdin.flush() {
                    input_observation.record(
                        "input_fragment_flush_failed",
                        None,
                        Some(error.kind()),
                    );
                    return;
                }
                input_observation.record("input_fragment_flushed", None, None);
                sent = pending.len();
            }
            input_observation.record("input_script_completed", None, None);
        };
        write_script();
        if hold_input_until_exit {
            // Only the parent's observed child exit or owned timeout cleanup
            // releases this pipe. Reply timeout cannot supply a helpful EOF.
            input_observation.record("input_retained_until_parent_release", None, None);
            let _ = input_retention.recv();
        }
        drop(stdin);
        input_observation.record("stdin_released", None, None);
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stderr_pipe, &mut buffer);
        buffer
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    observation.record("owned_deadline_started", None, None);
    let mut status = None;
    let mut timed_out = false;
    loop {
        match child
            .try_wait()
            .map_err(|error| format!("poll ripr mcp: {error}"))?
        {
            Some(exit) => {
                observation.record("child_exit_observed", None, None);
                status = Some(exit);
                break;
            }
            None if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            None => {
                observation.record("owned_deadline_reached", None, None);
                child
                    .kill()
                    .map_err(|error| format!("kill hung ripr mcp: {error}"))?;
                child
                    .wait()
                    .map_err(|error| format!("reap hung ripr mcp: {error}"))?;
                observation.record("child_terminated_and_reaped", None, None);
                timed_out = true;
                break;
            }
        }
    }
    let _ = input_release.send(());
    let _ = writer.join();
    let stdout = stdout_reader
        .join()
        .map_err(|_join_error| "stdout reader panicked")?;
    let stderr = stderr_reader
        .join()
        .map_err(|_join_error| "stderr reader panicked")?;
    let custody = observation.finish(timed_out, status.as_ref().and_then(|exit| exit.code()));
    if timed_out {
        return Err(format!(
            "ripr mcp exceeded its owned process deadline\nstdout:\n{}\nstderr:\n{}\nprocess observation:\n{}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr),
            custody.unwrap_or_else(|error| format!("observation retention failed: {error}"))
        ));
    }
    let _retained_custody = custody?;
    let status = status.ok_or("ripr mcp status was not collected")?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Prefix of the single operator warning for an unusable root (RIPR-SPEC-0211).
/// The reason and next step that follow are asserted per cause (#9895).
const UNUSABLE_ROOT_WARNING_PREFIX: &str = "ripr mcp: warning: workspace root unavailable (";

fn response_lines(output: &Output) -> Result<Vec<Value>, String> {
    response_lines_expecting_stderr(output, "")
}

/// Like `response_lines`, but for a session started on an unusable root: stderr
/// must be exactly the one startup warning, nothing more.
fn response_lines_with_root_warning(output: &Output) -> Result<Vec<Value>, String> {
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !stderr.starts_with(UNUSABLE_ROOT_WARNING_PREFIX)
        || !stderr.ends_with('\n')
        || stderr.lines().count() != 1
    {
        return Err(format!(
            "expected exactly one unusable-root warning line, got {stderr:?}"
        ));
    }
    response_lines_expecting_stderr(output, &stderr)
}

fn response_lines_expecting_stderr(
    output: &Output,
    expected_stderr: &str,
) -> Result<Vec<Value>, String> {
    if !output.status.success() {
        return Err(format!(
            "ripr mcp failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if output.stderr != expected_stderr.as_bytes() {
        return Err(format!(
            "successful MCP session stderr differs from the expected {expected_stderr:?}:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let stdout = std::str::from_utf8(&output.stdout)
        .map_err(|error| format!("MCP stdout is not UTF-8: {error}"))?;
    stdout
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line)
                .map_err(|error| format!("MCP stdout line is not JSON-RPC: {error}: {line}"))
        })
        .collect()
}

fn current_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {
            "name": "ripr-integration-test",
            "version": "1"
        }
    })
}

/// A model-fixable argument problem is an `isError: true` tool result with
/// the typed `invalid_argument` failure (#11621), never a JSON-RPC error that
/// hosts may flatten. `detail` names the problem; `recovery` names the fix.
fn require_invalid_argument(response: &Value, label: &str) -> Result<(), String> {
    let failure = |key: &str| {
        response
            .pointer(&format!("/result/structuredContent/failure/{key}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    if response.get("error").is_some()
        || response.pointer("/result/isError") != Some(&json!(true))
        || failure("code") != "invalid_argument"
        || failure("detail").is_empty()
        || failure("recovery").is_empty()
        || response
            .pointer("/result/structuredContent/failure/data")
            .is_none_or(|data| !data.is_object())
        || !response
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .is_some_and(|text| text.starts_with("invalid_argument:"))
    {
        return Err(format!(
            "{label} must be an invalid_argument tool result: {response}"
        ));
    }
    // The text form is two sentences: the detail ends with a stop before the
    // recovery starts, never "...non-empty string Recovery: ..." (#19449).
    let text = response
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let cause = text.split(" Recovery: ").next().unwrap_or_default();
    if cause == text || !cause.ends_with(['.', '!', '?']) {
        return Err(format!(
            "{label} text must close the detail before `Recovery:`: {text}"
        ));
    }
    Ok(())
}

fn line(value: Value) -> Result<Vec<u8>, String> {
    let mut encoded = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
    encoded.push(b'\n');
    Ok(encoded)
}

/// JSON-RPC conformance of the error replies a client can otherwise only
/// observe as a hang or an unhelpful message: every unreadable or rejected
/// message gets exactly one correlated reply, and the session survives all of
/// them to answer a final valid request.
#[test]
fn json_rpc_rejections_are_answered_with_spec_codes_and_the_session_survives() -> Result<(), String>
{
    let root = workspace_root()?;
    let deep = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":\"deep\",\"method\":\"tools/list\",\"params\":{}{}}}\n",
        "[".repeat(5000),
        "]".repeat(5000)
    );
    let oversized = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":\"big\",\"method\":\"tools/list\",\"params\":{{\"x\":\"{}\"}}}}\n",
        "a".repeat(300_000)
    );
    let initialize = line(json!({
        "jsonrpc": "2.0", "id": "init", "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": { "name": "ripr-integration-test", "version": "1" }
        }
    }))?;
    let initialized = line(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
    let tool_call = |id: &str, name: &str, arguments: Value| {
        line(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }))
    };
    let exchanges: Vec<(Vec<u8>, Value, i64)> = vec![
        (b"{not json\n".to_vec(), Value::Null, -32700),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"tools/list\"}\n".to_vec(),
            Value::Null,
            -32600,
        ),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":1.5,\"method\":\"tools/list\"}\n".to_vec(),
            Value::Null,
            -32600,
        ),
        (deep.into_bytes(), Value::Null, -32700),
        (oversized.into_bytes(), json!("big"), -32600),
        (
            b"{\"jsonrpc\":\"1.0\",\"id\":\"v1\",\"method\":\"tools/list\"}\n".to_vec(),
            json!("v1"),
            -32600,
        ),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":\"init-again\",\"method\":\"initialize\"}\n".to_vec(),
            json!("init-again"),
            -32602,
        ),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":\"nope\",\"method\":\"nope/never\"}\n".to_vec(),
            json!("nope"),
            -32601,
        ),
        (
            tool_call("unknown-tool", "ripr_everything", json!({}))?,
            json!("unknown-tool"),
            -32602,
        ),
    ];
    let timeout = Duration::from_secs(30);
    let mut session = SequentialStdio::spawn(&root)?;
    let first = session.raw_exchange(&initialize, timeout)?;
    if first.get("id") != Some(&json!("init")) || first.get("error").is_some() {
        return Err(format!("initialize failed: {first}"));
    }
    session.send_raw(&initialized)?;
    let mut messages = Vec::new();
    for (bytes, id, code) in exchanges {
        let response = session.raw_exchange(&bytes, timeout)?;
        if response.get("id") != Some(&id)
            || response.pointer("/error/code").and_then(Value::as_i64) != Some(code)
            || response.get("jsonrpc") != Some(&json!("2.0"))
        {
            return Err(format!(
                "wrong reply, expected id {id} code {code}: {response}"
            ));
        }
        messages.push(
            response
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        );
    }
    // A bad enum token on a known tool is a typed tool failure, not a
    // protocol error: the model sees the vocabulary it must use (#11621).
    let bad_language = session.raw_exchange(
        &tool_call(
            "bad-language",
            "ripr_list_gaps",
            json!({"language": "cobol"}),
        )?,
        timeout,
    )?;
    require_invalid_argument(&bad_language, "unknown language")?;
    let detail = bad_language
        .pointer("/result/structuredContent/failure/detail")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if bad_language.get("id") != Some(&json!("bad-language"))
        || !detail.contains("unknown language \"cobol\"")
        || !detail.contains("rust")
        || !detail.contains("perl")
        || bad_language
            .pointer("/result/structuredContent/failure/data/allowed")
            .and_then(Value::as_array)
            .is_none_or(|allowed| !allowed.contains(&json!("rust")))
    {
        return Err(format!("unknown language failure drifted: {bad_language}"));
    }
    // Every rejection left the session up and answering.
    let alive = session.raw_exchange(
        &line(json!({"jsonrpc": "2.0", "id": "alive", "method": "ping"}))?,
        timeout,
    )?;
    if alive.get("id") != Some(&json!("alive")) || alive.get("result") != Some(&json!({})) {
        return Err(format!("the session did not survive: {alive}"));
    }
    // Messages say what is wrong, not just which method was named.
    if messages[0] != "Parse error"
        // A repeated `initialize` without params names the shape to send,
        // through the same field hint a malformed first `initialize` gets.
        || !messages[6].contains("params must be an object with `protocolVersion`")
        || messages[7] != "Method not found: nope/never"
        || !messages[8].starts_with("unknown tool")
    {
        return Err(format!("rejection messages drifted: {messages:?}"));
    }
    Ok(())
}

/// A client-supplied pagination cursor on the static catalog lists used to
/// parse fine and then be silently dropped, so an agent could believe paging
/// worked while always re-reading page one (#9895). The lists are static and
/// small — tools, prompts, resources, and resource templates alike: the
/// server never issues a `nextCursor`, so any non-null cursor can only be stale or
/// fabricated and the request must fail closed with the recovery spelled out,
/// while the same lists still answer normally without a cursor.
#[test]
fn catalog_list_cursors_fail_closed_over_stdio() -> Result<(), String> {
    let root = workspace_root()?;
    let timeout = Duration::from_secs(30);
    for legacy in [true, false] {
        let mut session = SequentialStdio::spawn(&root)?;
        let first = if legacy {
            session.raw_exchange(
                &line(json!({
                    "jsonrpc": "2.0", "id": "init", "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25", "capabilities": {},
                        "clientInfo": { "name": "ripr-cursor-test", "version": "1" }
                    }
                }))?,
                timeout,
            )?
        } else {
            session.call("init", "server/discover", json!({}), timeout)?
        };
        if first.get("id") != Some(&json!("init")) || first.get("result").is_none() {
            return Err(format!("session setup failed (legacy={legacy}): {first}"));
        }
        if legacy {
            session.send_raw(&line(
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            )?)?;
        }
        let call = |session: &mut SequentialStdio, id: &str, method: &str, mut params: Value| {
            if !legacy && let Some(object) = params.as_object_mut() {
                object.insert("_meta".to_string(), current_meta());
            }
            session.raw_exchange(
                &line(json!({
                    "jsonrpc": "2.0", "id": id, "method": method, "params": params
                }))?,
                timeout,
            )
        };
        for (method, field, count) in [
            ("tools/list", "tools", 10),
            ("prompts/list", "prompts", 0),
            ("resources/list", "resources", 1),
            ("resources/templates/list", "resourceTemplates", 6),
        ] {
            let baseline = call(&mut session, "plain", method, json!({}))?;
            let catalog = baseline
                .pointer(&format!("/result/{field}"))
                .filter(|value| value.as_array().is_some_and(|rows| rows.len() == count))
                .ok_or_else(|| format!("{method} lost complete catalog: {baseline}"))?
                .clone();
            for (index, cursor) in [
                json!("stale-page"),
                json!(""),
                json!("雪"),
                json!(false),
                json!(42),
                json!([]),
                json!(true),
                json!(1.5),
                json!({}),
            ]
            .into_iter()
            .enumerate()
            {
                let id = format!("cursor-{index}");
                let response = call(&mut session, &id, method, json!({"cursor": cursor}))?;
                let message = response
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if response.get("id") != Some(&json!(id))
                    || response.pointer("/error/code").and_then(Value::as_i64) != Some(-32602)
                    || response.pointer("/error/data")
                        != Some(&json!({
                            "argument": "cursor", "expected": "omit; the complete list fits one page"
                        }))
                    || !message.contains(method)
                    || !message.contains("does not paginate")
                    || !message.contains("nextCursor")
                    || !message.contains("drop the cursor")
                {
                    return Err(format!(
                        "{method} cursor {cursor} must fail with recovery (legacy={legacy}): {response}"
                    ));
                }
                let alive = call(&mut session, "recovered", method, json!({}))?;
                if alive.get("id") != Some(&json!("recovered"))
                    || alive.get("error").is_some()
                    || alive.pointer(&format!("/result/{field}")) != Some(&catalog)
                    || alive.pointer("/result/nextCursor").is_some()
                {
                    return Err(format!(
                        "{method} lost same-session complete recovery: {alive}"
                    ));
                }
            }
            // SDK Option semantics retain null as omission; legacy also permits
            // missing/null params. Discovery requests still require metadata.
            let mut defaults = vec![json!({"cursor": null})];
            if legacy {
                defaults.push(Value::Null);
            }
            for params in defaults {
                let reply = call(&mut session, "default", method, params)?;
                if reply.pointer(&format!("/result/{field}")) != Some(&catalog)
                    || reply.pointer("/result/nextCursor").is_some()
                {
                    return Err(format!("{method} default semantics changed: {reply}"));
                }
            }
            if legacy {
                let reply = session.raw_exchange(
                    &line(json!({
                        "jsonrpc": "2.0", "id": "omitted", "method": method
                    }))?,
                    timeout,
                )?;
                if reply.pointer(&format!("/result/{field}")) != Some(&catalog) {
                    return Err(format!("{method} omitted params changed: {reply}"));
                }
            }
        }
    }
    Ok(())
}

/// Raw cursor fidelity must not bypass the SDK's lifecycle checks or the
/// transport's envelope/ID rules, nor expand the four-catalog routing boundary.
#[test]
fn malformed_catalog_cursors_preserve_protocol_validation_and_recover() -> Result<(), String> {
    let mut session = SequentialStdio::spawn(&workspace_root()?)?;
    let timeout = Duration::from_secs(30);
    let mut unsupported = current_meta();
    unsupported
        .as_object_mut()
        .ok_or_else(|| "fixture metadata must be an object".to_string())?
        .insert(
            "io.modelcontextprotocol/protocolVersion".into(),
            json!("2099-01-01"),
        );
    let unsupported_code =
        serde_json::to_value(rmcp::model::ErrorCode::UNSUPPORTED_PROTOCOL_VERSION)
            .map_err(|error| error.to_string())?;
    for (id, meta, code) in [
        ("missing", json!({}), json!(-32602)),
        ("unsupported", unsupported, unsupported_code),
    ] {
        let baseline_id = format!("baseline-{id}");
        let baseline = session.raw_exchange(
            &line(json!({
                "jsonrpc": "2.0", "id": baseline_id, "method": "tools/list",
                "params": {"_meta": meta}
            }))?,
            timeout,
        )?;
        if baseline.get("id") != Some(&json!(baseline_id))
            || baseline.pointer("/error/code") != Some(&code)
            || (id == "missing"
                && !baseline
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains("request _meta")))
        {
            return Err(format!("{id} SDK baseline refusal changed: {baseline}"));
        }
        let reply = session.raw_exchange(
            &line(json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/list",
                "params": {"_meta": meta, "cursor": false}
            }))?,
            timeout,
        )?;
        if reply.get("id") != Some(&json!(id)) || reply.get("error") != baseline.get("error") {
            return Err(format!(
                "{id} SDK refusal must precede cursor validation: {reply}"
            ));
        }
    }
    // A valid inline request also selects the current lifecycle without a
    // preceding server/discover, even when its raw cursor requires refusal.
    let first = session.call(
        "first-inline",
        "tools/list",
        json!({"cursor": false}),
        timeout,
    )?;
    if first.pointer("/error/code").and_then(Value::as_i64) != Some(-32602)
        || first.pointer("/error/data/argument") != Some(&json!("cursor"))
    {
        return Err(format!(
            "first inline request lost cursor validation: {first}"
        ));
    }
    let discovered = session.call("discover", "server/discover", json!({}), timeout)?;
    if discovered.get("result").is_none() {
        return Err(format!("discovery did not recover: {discovered}"));
    }
    for id in [json!("o".repeat(16 * 1024)), json!(null), json!([])] {
        let reply = session.raw_exchange(
            &line(json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/list",
                "params": {"_meta": current_meta(), "cursor": false}
            }))?,
            timeout,
        )?;
        if reply.get("id") != Some(&Value::Null)
            || reply.pointer("/error/code").and_then(Value::as_i64) != Some(-32600)
            || reply.to_string().len() > 512
        {
            return Err(format!(
                "malformed cursor bypassed bounded envelope refusal: {reply}"
            ));
        }
    }
    // A notification must not acquire a response; raw_exchange below sees the
    // next response and therefore catches an invented notification reply.
    session.send_raw(&line(json!({
        "jsonrpc": "2.0", "method": "tools/list",
        "params": {"_meta": current_meta(), "cursor": false}
    }))?)?;
    let unknown = session.raw_exchange(
        &line(json!({
            "jsonrpc": "2.0", "id": "unknown", "method": "nope/never",
            "params": {"_meta": current_meta(), "cursor": false}
        }))?,
        timeout,
    )?;
    if unknown.get("id") != Some(&json!("unknown"))
        || unknown.pointer("/error/code").and_then(Value::as_i64) != Some(-32601)
    {
        return Err(format!(
            "unknown method was rerouted as a catalog: {unknown}"
        ));
    }
    let recovered = session.raw_exchange(
        &line(json!({
            "jsonrpc": "2.0", "id": "recovered", "method": "tools/list",
            "params": {"_meta": current_meta()}
        }))?,
        timeout,
    )?;
    if recovered.get("id") != Some(&json!("recovered"))
        || recovered
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .is_none_or(|tools| tools.len() != 10)
    {
        return Err(format!(
            "protocol controls lost same-session recovery: {recovered}"
        ));
    }
    Ok(())
}

/// Optional tool fields may be omitted, but their advertised string, integer,
/// and boolean types do not accept explicit null. Pin the schemas and dispatch
/// separately against literal expectations through actual stdio (#7314).
#[test]
fn optional_tool_arguments_reject_null_and_recover_over_stdio() -> Result<(), String> {
    let root = workspace_root()?;
    let cases = [
        (
            "ripr_list_gaps",
            "snapshot_id",
            json!({}),
            json!(format!("snapshot:sha256:{}", "c".repeat(64))),
            "string",
        ),
        ("ripr_list_gaps", "offset", json!({}), json!(0), "integer"),
        ("ripr_list_gaps", "limit", json!({}), json!(1), "integer"),
        (
            "ripr_list_gaps",
            "independent_pages",
            json!({}),
            json!(true),
            "boolean",
        ),
        (
            "ripr_list_gaps",
            "file",
            json!({}),
            json!("src/input-control.rs"),
            "string",
        ),
        (
            "ripr_list_gaps",
            "class",
            json!({}),
            json!("weakly_exposed"),
            "string",
        ),
        (
            "ripr_list_gaps",
            "language",
            json!({}),
            json!("rust"),
            "string",
        ),
        (
            "ripr_get_gap",
            "snapshot_id",
            json!({"canonical_id": "gap:input-control"}),
            json!(format!("snapshot:sha256:{}", "c".repeat(64))),
            "string",
        ),
        (
            "ripr_prepare_repair",
            "snapshot_id",
            json!({"canonical_id": "gap:input-control"}),
            json!(format!("snapshot:sha256:{}", "c".repeat(64))),
            "string",
        ),
        (
            "ripr_get_repair_card",
            "snapshot_id",
            json!({"canonical_id": "gap:input-control"}),
            json!(format!("snapshot:sha256:{}", "c".repeat(64))),
            "string",
        ),
    ];
    let tool_call = |id: &str, name: &str, arguments: Value| {
        line(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "_meta": current_meta(), "name": name, "arguments": arguments }
        }))
    };
    let mut requests = vec![
        line(json!({
            "jsonrpc": "2.0", "id": "discover", "method": "server/discover",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0", "id": "tools", "method": "tools/list",
            "params": { "_meta": current_meta() }
        }))?,
    ];
    for (index, (tool, field, omitted, valid, _kind)) in cases.iter().enumerate() {
        for (variant, value) in [
            ("omitted", None),
            ("valid", Some(valid.clone())),
            ("null", Some(Value::Null)),
        ] {
            let mut arguments = omitted.clone();
            if let Some(value) = value {
                arguments
                    .as_object_mut()
                    .ok_or("control arguments must be an object")?
                    .insert((*field).into(), value);
            }
            requests.push(tool_call(&format!("{index}-{variant}"), tool, arguments)?);
        }
    }
    requests.push(tool_call(
        "wrong-type",
        "ripr_list_gaps",
        json!({"limit": false}),
    )?);
    requests.push(tool_call("recovery", "ripr_workspace_status", json!({}))?);
    let input = requests.concat();
    let output = run_mcp(&root, &[&input])?;
    let responses = response_lines(&output)?;
    if responses.len() != requests.len() {
        return Err(format!(
            "expected {} correlated replies, got {}",
            requests.len(),
            responses.len()
        ));
    }
    if output
        .stdout
        .split(|byte| *byte == b'\n')
        .any(|frame| frame.len() > 128 * 1024)
    {
        return Err("argument control exceeded the literal 128-KiB response bound".into());
    }
    let reply = |id: &str| {
        responses
            .iter()
            .find(|response| response.get("id").and_then(Value::as_str) == Some(id))
            .ok_or_else(|| format!("missing correlated response for {id}"))
    };
    let discovered = reply("discover")?;
    if discovered.get("error").is_some()
        || !discovered
            .pointer("/result/supportedVersions")
            .and_then(Value::as_array)
            .is_some_and(|versions| {
                versions
                    .iter()
                    .any(|version| version.as_str() == Some("2026-07-28"))
            })
    {
        return Err("control did not reach real server discovery".into());
    }
    let tools = reply("tools")?
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .ok_or("discovery omitted tools")?;
    for (index, (tool, field, _omitted, _valid, kind)) in cases.iter().enumerate() {
        let descriptor = tools
            .iter()
            .find(|descriptor| descriptor.get("name").and_then(Value::as_str) == Some(*tool))
            .ok_or_else(|| format!("discovery omitted {tool}"))?;
        let schema = descriptor
            .get("inputSchema")
            .ok_or("tool omitted input schema")?;
        if schema
            .pointer(&format!("/properties/{field}/type"))
            .and_then(Value::as_str)
            != Some(*kind)
            || schema
                .get("required")
                .and_then(Value::as_array)
                .is_some_and(|fields| fields.iter().any(|value| value.as_str() == Some(*field)))
        {
            return Err(format!(
                "{tool}.{field} must stay optional with non-null {kind} type: {schema}"
            ));
        }
        for variant in ["omitted", "valid"] {
            let accepted = reply(&format!("{index}-{variant}"))?;
            if accepted.get("error").is_some()
                || accepted.pointer("/result/isError").and_then(Value::as_bool) != Some(true)
                || accepted
                    .pointer("/result/structuredContent/failure/code")
                    .and_then(Value::as_str)
                    != Some("no_snapshot")
            {
                return Err(format!(
                    "{tool}.{field} {variant} must reach session lookup: {accepted}"
                ));
            }
        }
        let rejected = reply(&format!("{index}-null"))?;
        let expected_message = format!(
            "{field} must be a {}",
            if *kind == "integer" {
                "whole JSON integer"
            } else {
                *kind
            }
        );
        let message = rejected
            .pointer("/result/structuredContent/failure/detail")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // Every null refusal says null is the problem and that the fix is to
        // leave the field out.
        let message_matches = if *kind == "integer" {
            message.starts_with(expected_message.as_str()) && message.ends_with(", not null")
        } else {
            message == format!("{expected_message}, not null; omit {field} to use its default")
        };
        require_invalid_argument(rejected, &format!("{tool}.{field} null"))?;
        if !message_matches || rejected.get("id") != Some(&json!(format!("{index}-null"))) {
            return Err(format!(
                "{tool}.{field} null must be a correlated invalid_argument failure before session lookup: {rejected}"
            ));
        }
    }
    require_invalid_argument(reply("wrong-type")?, "boolean paging limit")?;
    let recovered = reply("recovery")?;
    if recovered.get("error").is_some()
        || recovered
            .pointer("/result/isError")
            .and_then(Value::as_bool)
            != Some(false)
        || recovered
            .pointer("/result/structuredContent/schema_version")
            .and_then(Value::as_str)
            != Some("ripr-mcp-workspace-status-v1")
        || recovered
            .pointer("/result/structuredContent/session/attempt_state")
            .and_then(Value::as_str)
            != Some("no_snapshot")
    {
        return Err(format!(
            "status must succeed unchanged after argument errors: {recovered}"
        ));
    }
    Ok(())
}

#[test]
fn oversized_request_id_is_rejected_with_null_id_and_the_session_survives() -> Result<(), String> {
    // A 128 KiB id fits the input cap but no correlated reply can echo it
    // under the output cap. It must be refused at receive (id never echoed)
    // while an id exactly at the serialized boundary still round-trips.
    const ID_BOUND: usize = 16 * 1024;
    let root = workspace_root()?;
    let timeout = Duration::from_secs(30);
    let boundary_id = "b".repeat(ID_BOUND - 2);
    let over_id = "o".repeat(ID_BOUND - 1);
    let huge_id = "i".repeat(128 * 1024);
    let ping = |id: &str| line(json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }));
    let mut session = SequentialStdio::spawn(&root)?;
    let discovery = session.call("discover", "server/discover", json!({}), timeout)?;
    if discovery.get("result").is_none() {
        return Err(format!("discovery failed: {discovery}"));
    }
    for id in [&huge_id, &over_id] {
        session.send_raw(&ping(id)?)?;
        let reply = session.next_reply(timeout)?;
        if reply.get("id") != Some(&Value::Null)
            || reply.pointer("/error/code").and_then(Value::as_i64) != Some(-32600)
            || reply.to_string().len() > 512
        {
            return Err(format!("oversized id was not rejected boundedly: {reply}"));
        }
    }
    for id in [boundary_id.as_str(), "after"] {
        session.send_raw(&ping(id)?)?;
        let reply = session.next_reply(timeout)?;
        if reply.get("id") != Some(&json!(id)) || reply.get("result") != Some(&json!({})) {
            return Err(format!("ping {} was not answered: {reply}", id.len()));
        }
    }
    Ok(())
}

/// #13803: the listing every session pays at start is slim by default: no
/// tool advertises an `outputSchema`, and the whole `tools/list` reply line
/// stays under the pinned wire budget (45,938 bytes before the cut).
/// `RIPR_MCP_TOOLS_LIST=full` restores a schema on every tool.
#[test]
fn default_tools_list_is_slim_and_full_is_the_opt_in() -> Result<(), String> {
    const DEFAULT_TOOLS_LIST_WIRE_BUDGET: usize = 12_500;
    let root = workspace_root()?;
    let requests = [
        line(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": { "name": "slim-default-test", "version": "1" } }
        }))?,
        line(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?,
        line(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&requests])?;
    let stdout = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    let wire = stdout
        .lines()
        .find(|line| line.contains("\"id\":2"))
        .ok_or_else(|| format!("no tools/list reply: {stdout}"))?;
    let reply: Value = serde_json::from_str(wire).map_err(|error| error.to_string())?;
    let tools = reply
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("tools/list omitted tools: {reply}"))?;
    if tools.len() != 10 {
        return Err(format!("expected ten tools, got {}", tools.len()));
    }
    if let Some(tool) = tools.iter().find(|tool| tool.get("outputSchema").is_some()) {
        return Err(format!(
            "default listing advertised an outputSchema: {}",
            tool["name"]
        ));
    }
    if wire.len() > DEFAULT_TOOLS_LIST_WIRE_BUDGET {
        return Err(format!(
            "default tools/list line is {} bytes, over {DEFAULT_TOOLS_LIST_WIRE_BUDGET}",
            wire.len()
        ));
    }
    // The quickstart quotes the whole default reply line in rounded decimal KB.
    // Descriptor edits within that range do not change the published guidance.
    let quickstart = std::fs::read_to_string(root.join("docs/AGENT_QUICKSTART.md"))
        .map_err(|error| format!("read AGENT_QUICKSTART.md: {error}"))?;
    let quickstart = quickstart.replace("\r\n", "\n");
    let cost = quickstart
        .split("\n\n")
        .map(|paragraph| paragraph.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|paragraph| paragraph.contains("default MCP tool list"))
        .ok_or("AGENT_QUICKSTART.md is missing the default MCP tool list cost")?;
    let rounded_kb = (wire.len() + 500) / 1000;
    let numbers: Vec<_> = cost
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect();
    if numbers != [rounded_kb.to_string()] || !cost.contains(&format!("about {rounded_kb} KB")) {
        return Err(format!(
            "AGENT_QUICKSTART.md should quote about {rounded_kb} KB for a {}-byte default reply, without a byte-exact count: {cost}",
            wire.len()
        ));
    }
    let mut session = SequentialStdio::spawn_with_env(&root, &[("RIPR_MCP_TOOLS_LIST", "full")])?;
    let timeout = Duration::from_mins(1);
    session.call("discover", "server/discover", json!({}), timeout)?;
    let full = session.call("tools", "tools/list", json!({}), timeout)?;
    let full_tools = full
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("full tools/list omitted tools: {full}"))?;
    if full_tools.len() != 10
        || full_tools
            .iter()
            .any(|tool| tool.get("outputSchema").is_none())
    {
        return Err(format!(
            "the full listing must carry every outputSchema: {full}"
        ));
    }
    Ok(())
}

#[test]
fn pre_call_contract_discloses_committed_scope_on_wire_and_help() -> Result<(), String> {
    let root = workspace_root()?;
    let requests = [
        line(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": { "name": "scope-contract-test", "version": "1" } }
        }))?,
        line(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?,
        line(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&requests])?;
    let replies = response_lines(&output)?;
    if replies.len() != 2 {
        return Err(format!(
            "expected initialize and tools/list replies: {replies:?}"
        ));
    }
    let instructions = replies[0]
        .pointer("/result/instructions")
        .and_then(Value::as_str)
        .ok_or_else(|| "initialize omitted instructions".to_string())?;
    let refresh = replies[1]
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == "ripr_refresh"))
        .ok_or_else(|| "tools/list omitted ripr_refresh".to_string())?;
    let description = refresh
        .get("description")
        .and_then(Value::as_str)
        .ok_or_else(|| "ripr_refresh omitted its description".to_string())?;
    let source_description = refresh
        .pointer("/inputSchema/properties/source/description")
        .and_then(Value::as_str)
        .ok_or_else(|| "ripr_refresh source omitted its description".to_string())?;
    if refresh
        .pointer("/inputSchema/properties")
        .and_then(Value::as_object)
        .is_none_or(|properties| {
            properties.len() != 2
                || !properties.contains_key("base")
                || !properties.contains_key("source")
        })
        || refresh.pointer("/inputSchema/properties/source/enum")
            != Some(&json!(["committed", "worktree"]))
        || refresh.pointer("/inputSchema/required").is_some()
    {
        return Err(format!(
            "refresh must accept exactly the optional base and source arguments: {refresh}"
        ));
    }
    let discovery = line(json!({ "jsonrpc": "2.0", "id": 1,
        "method": "server/discover", "params": { "_meta": current_meta() } }))?;
    let discover_output = run_mcp(&root, &[&discovery])?;
    let discovered = response_lines(&discover_output)?;
    let discover_instructions = discovered
        .first()
        .and_then(|reply| reply.pointer("/result/instructions"))
        .and_then(Value::as_str)
        .ok_or_else(|| "server/discover omitted instructions".to_string())?;
    let help = worktree_ripr()
        .args(["mcp", "--help"])
        .output()
        .map_err(|error| format!("run MCP help: {error}"))?;
    if !help.status.success() {
        return Err(format!("MCP help failed: {:?}", help.status.code()));
    }
    let help = String::from_utf8(help.stdout).map_err(|error| error.to_string())?;
    // Literal acceptance expectations, independent of descriptor constants.
    // Test the delivered surfaces before any analysis call, even on a clean root.
    // #10541: the detailed scope routes stay pinned on the INSTRUCTIONS-bearing
    // surfaces and the help; the tools/list description names the boundary and
    // points at INSTRUCTIONS instead of duplicating the routes into every
    // session's payload.
    let mut failures = Vec::new();
    let normalized = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    for (surface, text) in [
        ("initialize", instructions),
        ("server/discover", discover_instructions),
        ("mcp --help", help.as_str()),
    ] {
        let text = normalized(text);
        for required in [
            "default-branch diff",
            "saved staged and unstaged tracked edits when any exist",
            "source: \"committed\"",
            "source: \"worktree\"",
            "unsaved buffers and untracked files remain outside",
            "`ripr check --committed`",
        ] {
            if !text.contains(required) {
                failures.push(format!("{surface} omitted {required:?}"));
            }
        }
        if text.contains("Scope: committed input only") {
            failures.push(format!(
                "{surface} unconditionally excludes the advertised worktree input"
            ));
        }
        if text.contains("the same analysis `ripr check`") {
            failures.push(format!("{surface} promises identical CLI input"));
        }
    }
    let description = normalized(description);
    for required in [
        "By default, like `ripr check`",
        "source: \"committed\"",
        "source: \"worktree\"",
        "INSTRUCTIONS",
    ] {
        if !description.contains(required) {
            failures.push(format!("tools/list ripr_refresh omitted {required:?}"));
        }
    }
    if description.contains("Scope: committed input only") {
        failures.push("refresh unconditionally excludes its advertised worktree input".to_string());
    }
    if description.contains("the same analysis `ripr check`") {
        failures.push("tools/list ripr_refresh promises identical CLI input".to_string());
    }
    // #13194: discovery must agree with the real saved-worktree card journey
    // and the source/test-oracle/HEAD-movement custody refusal controls. Input
    // mode alone establishes neither refusal nor readiness. Card admission
    // requires custody, but an admitted card may still report not ready.
    for (surface, text) in [
        ("initialize", instructions),
        ("server/discover", discover_instructions),
        ("mcp --help", help.as_str()),
        ("tools/list ripr_refresh", description.as_str()),
        ("source schema", source_description),
    ] {
        let text = normalized(text).to_ascii_lowercase();
        for required in [
            "cards require established producer custody",
            "otherwise withheld with the cause",
            "readiness depends on per-item gates",
        ] {
            if !text.contains(required) {
                failures.push(format!(
                    "{surface} omitted conditional custody: {required:?}"
                ));
            }
        }
        for forbidden in [
            "worktree repair cards/readiness are withheld",
            "with no repair cards",
            "repair cards and readiness are withheld",
            "worktree snapshots withhold repair cards and readiness",
            "cards and readiness require",
            "always available",
            "always ready",
            "always established",
        ] {
            if text.contains(forbidden) {
                failures.push(format!(
                    "{surface} overclaims worktree custody: {forbidden:?}"
                ));
            }
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }
    Ok(())
}

#[test]
fn legacy_stdio_lifecycle_lists_and_reads_the_same_bounded_status() -> Result<(), String> {
    let root = workspace_root()?;
    let initialize = line(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "ripr-integration-test", "version": "1" }
        }
    }))?;
    let split = initialize.len() / 2;
    let remaining = [
        line(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/list",
            "params": {}
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "ripr_workspace_status",
                "arguments": {}
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "resources/read",
            "params": { "uri": "ripr://workspace/status" }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "ping",
            "params": {}
        }))?,
    ]
    .concat();
    let output = run_mcp(
        &root,
        &[&initialize[..split], &initialize[split..], &remaining],
    )?;
    let responses = response_lines(&output)?;
    if responses.len() != 6 {
        return Err(format!("expected 6 MCP responses, got {}", responses.len()));
    }
    if responses[0]
        .pointer("/result/protocolVersion")
        .and_then(Value::as_str)
        != Some("2025-11-25")
    {
        return Err("legacy initialize did not negotiate the requested version".to_string());
    }
    if responses[1]
        .pointer("/result/tools/0/name")
        .and_then(Value::as_str)
        != Some("ripr_workspace_status")
    {
        return Err("tools/list did not expose the status tool".to_string());
    }
    if responses[2]
        .pointer("/result/resources/0/uri")
        .and_then(Value::as_str)
        != Some("ripr://workspace/status")
    {
        return Err("resources/list did not expose the status resource".to_string());
    }
    let structured = responses[3]
        .pointer("/result/structuredContent")
        .ok_or_else(|| "tool result omitted structuredContent".to_string())?;
    // A ready workspace needs no recovery text: the document is the only content.
    if responses[3].pointer("/result/content/1").is_some() {
        return Err(format!(
            "ready status must not carry recovery text: {}",
            responses[3]
        ));
    }
    if structured
        .pointer("/workspace/authority/source_edit_capability")
        .and_then(Value::as_str)
        != Some("none")
        || structured
            .pointer("/workspace/authority/verification_execution_capability")
            .and_then(Value::as_str)
            != Some("none")
        || structured
            .pointer("/workspace/authority/mutation_execution_capability")
            .and_then(Value::as_str)
            != Some("none")
        || structured
            .pointer("/workspace/authority/model_provider")
            .and_then(Value::as_str)
            != Some("none")
    {
        return Err("status authority boundary drifted".to_string());
    }
    let resource_text = responses[4]
        .pointer("/result/contents/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| "resource result omitted JSON text".to_string())?;
    let resource_status: Value = serde_json::from_str(resource_text)
        .map_err(|error| format!("resource status is not JSON: {error}"))?;
    if &resource_status != structured {
        return Err("tool and resource projected different status payloads".to_string());
    }
    let canonical = root
        .canonicalize()
        .map_err(|error| error.to_string())?
        .to_string_lossy()
        .into_owned();
    // Match a JSON string, not a raw substring: `ripr://workspace/status`
    // contains `/workspace` when this checkout's canonical path is that.
    // Serialize so Windows backslashes are escaped the same way stdout is.
    let encoded_canonical = serde_json::to_string(&canonical).map_err(|error| error.to_string())?;
    if String::from_utf8_lossy(&output.stdout).contains(&encoded_canonical) {
        return Err("MCP stdout leaked the canonical repository path".to_string());
    }
    if responses[5].get("result") != Some(&json!({})) {
        return Err("legacy ping did not return an empty result".to_string());
    }
    Ok(())
}

/// After `initialize`, `ping` is identified by method name. A client that
/// attaches the handshake `_meta` this server requires pre-init (#5267)
/// must still receive an empty result; empty or omitted params are not
/// sufficient proof (#6022).
#[test]
fn post_initialize_ping_with_handshake_meta_returns_an_empty_result() -> Result<(), String> {
    let root = workspace_root()?;
    let request_bytes = [
        line(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "ripr-integration-test", "version": "1" }
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "ping-meta",
            "method": "ping",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "ping-empty",
            "method": "ping",
            "params": {}
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "ping-omitted",
            "method": "ping"
        }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&request_bytes])?;
    let responses = response_lines(&output)?;
    if responses.len() != 4 {
        return Err(format!(
            "expected initialize plus three ping replies, got {}: {responses:?}",
            responses.len()
        ));
    }
    if responses[0]
        .pointer("/result/protocolVersion")
        .and_then(Value::as_str)
        != Some("2025-11-25")
    {
        return Err("initialize did not negotiate 2025-11-25".to_string());
    }
    for (index, id) in [
        (1usize, "ping-meta"),
        (2, "ping-empty"),
        (3, "ping-omitted"),
    ] {
        let response = responses
            .get(index)
            .ok_or_else(|| format!("missing ping reply for {id}"))?;
        if response.get("id") != Some(&json!(id)) {
            return Err(format!("ping reply lost its request id: {response}"));
        }
        if response.get("result") != Some(&json!({})) {
            return Err(format!(
                "post-initialize ping {id} must return an empty result, not {response}"
            ));
        }
    }
    Ok(())
}

/// A second well-formed `initialize` on an initialized session is a state
/// violation, not a missing method (#9895): it answers `-32600` naming the
/// already-initialized session and the session keeps serving.
#[test]
fn second_initialize_answers_already_initialized_and_the_session_recovers() -> Result<(), String> {
    let root = workspace_root()?;
    let initialize = |id: u64| {
        line(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "ripr-integration-test", "version": "1" }
            }
        }))
    };
    let request_bytes = [
        initialize(1)?,
        line(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?,
        initialize(2)?,
        line(json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }))?,
        line(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&request_bytes])?;
    let responses = response_lines(&output)?;
    if responses.len() != 4 {
        return Err(format!(
            "expected four replies, got {}: {responses:?}",
            responses.len()
        ));
    }
    if responses[0].get("result").is_none() {
        return Err(format!("first initialize must succeed: {}", responses[0]));
    }
    let second = &responses[1];
    if second.get("id") != Some(&json!(2)) {
        return Err(format!("second initialize lost its id: {second}"));
    }
    if second.pointer("/error/code").and_then(Value::as_i64) != Some(-32600) {
        return Err(format!(
            "second initialize must answer -32600 invalid request: {second}"
        ));
    }
    if !second
        .pointer("/error/message")
        .and_then(Value::as_str)
        .is_some_and(|message| message.contains("already initialized"))
    {
        return Err(format!(
            "second initialize message must say already initialized: {second}"
        ));
    }
    if responses[2].get("result") != Some(&json!({})) {
        return Err(format!("ping must still work afterwards: {}", responses[2]));
    }
    if responses[3]
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .is_none_or(|tools| tools.is_empty())
    {
        return Err(format!(
            "tools/list must still work afterwards: {}",
            responses[3]
        ));
    }
    Ok(())
}

#[test]
fn malformed_tool_argument_objects_are_rejected_before_dispatch_and_recover() -> Result<(), String>
{
    let root = workspace_root()?;
    // Status comes first so the pre-repair witness fails before a malformed
    // refresh can start analysis of this repository.
    let mut cases: Vec<(&str, Value)> = [
        "ripr_workspace_status",
        "ripr_refresh",
        "ripr_list_gaps",
        "ripr_get_gap",
        "ripr_prepare_repair",
        "ripr_get_repair_attempt",
        "ripr_get_receipt_status",
        "ripr_get_repair_card",
        "ripr_list_repair_attempts",
    ]
    .into_iter()
    .map(|name| (name, Value::Null))
    .collect();
    cases.extend(
        [json!(false), json!(7), json!("oops"), json!([])]
            .into_iter()
            .map(|arguments| ("ripr_workspace_status", arguments)),
    );
    for legacy in [false, true] {
        let setup = if legacy {
            [
                line(json!({
                    "jsonrpc": "2.0", "id": "setup", "method": "initialize",
                    "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                        "clientInfo": {"name": "argument-object-control", "version": "1"}}
                }))?,
                line(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?,
            ]
            .concat()
        } else {
            line(json!({
                "jsonrpc": "2.0", "id": "setup", "method": "server/discover",
                "params": {"_meta": current_meta()}
            }))?
        };
        // Keep the safe red control in its own process; batch the remaining
        // cases so executable custody is measured four times, not 26 times.
        for cases in [&cases[..1], &cases[1..]] {
            let mut requests = setup.clone();
            let mut expected_ids = Vec::new();
            for (index, (tool, arguments)) in cases.iter().enumerate() {
                let id = if index % 2 == 0 {
                    json!(format!("bad-\"\\\n雪-{index}"))
                } else {
                    json!(index)
                };
                let mut params = json!({"name": tool, "arguments": arguments});
                if !legacy {
                    params["_meta"] = current_meta();
                }
                requests.extend(line(json!({
                    "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params
                }))?);
                expected_ids.push(id);
            }
            // Both omission and an explicit empty object remain valid.
            for (recovery_id, arguments) in [("omitted", None), ("empty", Some(json!({})))] {
                let mut params = json!({"name": "ripr_workspace_status"});
                if let Some(arguments) = arguments {
                    params["arguments"] = arguments;
                }
                if !legacy {
                    params["_meta"] = current_meta();
                }
                requests.extend(line(json!({
                    "jsonrpc": "2.0", "id": recovery_id, "method": "tools/call", "params": params
                }))?);
            }
            let output = run_mcp(&root, &[&requests])?;
            let replies = response_lines(&output)?;
            if replies.len() != cases.len() + 3 || replies[0].get("result").is_none() {
                return Err(format!(
                    "argument-object fixture did not initialize: {replies:?}"
                ));
            }
            for ((rejected, id), (tool, arguments)) in replies[1..=cases.len()]
                .iter()
                .zip(&expected_ids)
                .zip(cases)
            {
                if rejected.get("id") != Some(id)
                    || rejected.pointer("/error/code") != Some(&json!(-32602))
                    || rejected.pointer("/error/data/method") != Some(&json!("tools/call"))
                    || rejected.get("result").is_some()
                {
                    return Err(format!(
                        "legacy={legacy}, {tool} arguments={arguments} must be Invalid Params with its original id: {rejected}"
                    ));
                }
            }
            for (reply, expected_id) in replies[cases.len() + 1..].iter().zip(["omitted", "empty"])
            {
                let text = reply
                    .pointer("/result/content/0/text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("status recovery omitted JSON text: {reply}"))?;
                let document: Value =
                    serde_json::from_str(text).map_err(|error| error.to_string())?;
                if reply.get("id") != Some(&json!(expected_id))
                    || reply.pointer("/result/isError") != Some(&json!(false))
                    || reply.pointer("/result/structuredContent") != Some(&document)
                    || document.pointer("/session/attempt_state") != Some(&json!("no_snapshot"))
                {
                    return Err(format!(
                        "argument-object rejection lost clean status recovery: {reply}"
                    ));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn malformed_tool_argument_objects_preserve_protocol_validation_and_recover() -> Result<(), String>
{
    let mut session = SequentialStdio::spawn(&workspace_root()?)?;
    let timeout = Duration::from_secs(30);
    let mut unsupported = current_meta();
    unsupported["io.modelcontextprotocol/protocolVersion"] = json!("2099-01-01");
    let mut malformed_required = current_meta();
    malformed_required["io.modelcontextprotocol/clientCapabilities"] = Value::Null;
    let mut unsupported_missing = unsupported.clone();
    unsupported_missing["io.modelcontextprotocol/clientCapabilities"] = Value::Null;
    let metadata_cases = [
        ("absent", None, -32602, -32602),
        ("empty", Some(json!({})), -32602, -32602),
        ("unsupported", Some(unsupported), -32022, -32022),
        ("required", Some(malformed_required), -32602, -32602),
        (
            "unsupported-missing",
            Some(unsupported_missing),
            -32602,
            -32022,
        ),
        ("scalar", Some(json!("bad")), -32600, -32600),
        ("null", Some(Value::Null), -32602, -32602),
    ];
    // Pin SDK refusals on both sides of inline lifecycle selection. The
    // SDK deliberately changes version/required-field ordering at that edge.
    for established in [false, true] {
        for (label, meta, before_code, after_code) in &metadata_cases {
            let id = format!("baseline-{established}-{label}");
            let mut params = json!({"name": "ripr_workspace_status", "arguments": {}});
            if let Some(meta) = meta {
                params["_meta"] = meta.clone();
            }
            let baseline = session.raw_exchange(
                &line(json!({
                    "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params
                }))?,
                timeout,
            )?;
            let code = if established { after_code } else { before_code };
            if baseline.get("id") != Some(&json!(id))
                || baseline.pointer("/error/code") != Some(&json!(code))
                || baseline.get("result").is_some()
            {
                return Err(format!("SDK metadata baseline changed: {baseline}"));
            }
            for (index, arguments) in [
                Value::Null,
                json!(false),
                json!(7),
                json!("oops"),
                json!([]),
            ]
            .into_iter()
            .enumerate()
            {
                let id = format!("bad-{established}-{label}-{index}");
                params["arguments"] = arguments;
                let reply = session.raw_exchange(
                    &line(json!({
                        "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params
                    }))?,
                    timeout,
                )?;
                if reply.get("id") != Some(&json!(id))
                    || reply.get("error") != baseline.get("error")
                    || reply.get("result").is_some()
                {
                    return Err(format!(
                        "argument validation displaced the SDK metadata refusal: {reply}"
                    ));
                }
            }
        }
        if !established {
            // An invalid argument object can itself select the inline
            // lifecycle, while refusing the call before application dispatch.
            let first = session.call_tool(
                "first-inline",
                "ripr_workspace_status",
                Value::Null,
                timeout,
            )?;
            if first.pointer("/error/code") != Some(&json!(-32602))
                || first.pointer("/error/data/method") != Some(&json!("tools/call"))
            {
                return Err(format!("first inline argument refusal changed: {first}"));
            }
        }
    }
    for (id, expected_id) in [
        (Value::Null, Value::Null),
        (json!(false), Value::Null),
        (json!(1.25), Value::Null),
        (json!([]), Value::Null),
        (json!({}), Value::Null),
        (json!("o".repeat(16 * 1024)), Value::Null),
        (json!(u64::MAX), json!(u64::MAX)),
    ] {
        let reply = session.raw_exchange(
            &line(json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"_meta": current_meta(), "name": "ripr_refresh", "arguments": null}
            }))?,
            timeout,
        )?;
        if reply.get("id") != Some(&expected_id)
            || reply.pointer("/error/code") != Some(&json!(-32600))
            || reply.get("result").is_some()
            || reply.to_string().len() > 512
        {
            return Err(format!(
                "tool arguments bypassed the bounded ID refusal: {reply}"
            ));
        }
    }
    // A malformed notification must not acquire a reply or trigger refresh.
    // raw_exchange observes the next reply without filtering mismatched IDs.
    session.send_raw(&line(json!({
        "jsonrpc": "2.0", "method": "tools/call",
        "params": {"_meta": current_meta(), "name": "ripr_refresh", "arguments": null}
    }))?)?;
    let recovered = session.raw_exchange(
        &line(json!({
            "jsonrpc": "2.0", "id": "recovered", "method": "tools/call",
            "params": {"_meta": current_meta(), "name": "ripr_workspace_status"}
        }))?,
        timeout,
    )?;
    if recovered.get("id") != Some(&json!("recovered"))
        || recovered.pointer("/result/isError") != Some(&json!(false))
        || recovered.pointer("/result/structuredContent/session/attempt_state")
            != Some(&json!("no_snapshot"))
    {
        return Err(format!(
            "protocol refusals lost clean status recovery: {recovered}"
        ));
    }
    Ok(())
}

#[test]
fn malformed_params_of_a_served_method_answer_invalid_params_and_the_session_recovers()
-> Result<(), String> {
    let root = workspace_root()?;
    let request_bytes = [
        line(json!({
            "jsonrpc": "2.0", "id": "discover", "method": "server/discover",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0", "id": "string-arguments", "method": "tools/call",
            "params": { "_meta": current_meta(), "name": "ripr_workspace_status", "arguments": "oops" }
        }))?,
        line(json!({
            "jsonrpc": "2.0", "id": "no-name", "method": "tools/call",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0", "id": "unserved", "method": "nope/never",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0", "id": "recovered-status", "method": "resources/read",
            "params": { "_meta": current_meta(), "uri": "ripr://workspace/status" }
        }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&request_bytes])?;
    let responses = response_lines(&output)?;
    let expected: [(&str, i64); 3] = [
        ("string-arguments", -32602),
        ("no-name", -32602),
        ("unserved", -32601),
    ];
    if responses.len() != 5 {
        return Err(format!("expected 5 MCP responses, got {}", responses.len()));
    }
    for (index, (id, code)) in expected.iter().enumerate() {
        let response = &responses[index + 1];
        if response.pointer("/id").and_then(Value::as_str) != Some(id) {
            return Err(format!(
                "rejection for {id} must echo the request id: {response}"
            ));
        }
        if response.pointer("/error/code").and_then(Value::as_i64) != Some(*code) {
            return Err(format!(
                "rejection for {id} must use code {code}: {response}"
            ));
        }
    }
    if !responses[1]
        .pointer("/error/message")
        .and_then(Value::as_str)
        .is_some_and(|message| message.contains("tools/call"))
    {
        return Err(format!(
            "invalid-params message must name the method: {}",
            responses[1]
        ));
    }
    if responses[4].get("result").is_none() {
        return Err(format!(
            "session must recover after rejections: {}",
            responses[4]
        ));
    }
    Ok(())
}

#[test]
fn non_object_params_keep_the_request_id_and_the_session_recovers() -> Result<(), String> {
    let root = workspace_root()?;
    let mut request_bytes = line(json!({
        "jsonrpc": "2.0", "id": "discover", "method": "server/discover",
        "params": { "_meta": current_meta() }
    }))?;
    let mut expected: Vec<Value> = Vec::new();
    let shapes = [
        json!("oops"),
        json!(7),
        json!([1, 2]),
        json!(true),
        json!(1.5),
    ];
    let methods = ["tools/list", "tools/call", "resources/read"];
    for (index, shape) in shapes.iter().enumerate() {
        let method = methods[index % methods.len()];
        let id = if index % 2 == 0 {
            json!(100 + index)
        } else {
            json!(format!("req-{index}"))
        };
        request_bytes.extend(line(json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": shape
        }))?);
        expected.push(id);
    }
    request_bytes.extend(line(json!({
        "jsonrpc": "2.0", "id": "recovered-status", "method": "resources/read",
        "params": { "_meta": current_meta(), "uri": "ripr://workspace/status" }
    }))?);
    let output = run_mcp(&root, &[&request_bytes])?;
    let responses = response_lines(&output)?;
    if responses.len() != expected.len() + 2 {
        return Err(format!(
            "expected {} MCP responses, got {}: {responses:?}",
            expected.len() + 2,
            responses.len()
        ));
    }
    if responses[0].get("id") != Some(&json!("discover")) {
        return Err(format!(
            "first response must answer the discover request: {}",
            responses[0]
        ));
    }
    for (index, id) in expected.iter().enumerate() {
        let response = &responses[index + 1];
        if response.get("id") != Some(id) {
            return Err(format!(
                "non-object params rejection must echo request id {id}: {response}"
            ));
        }
        // A frame the SDK cannot type is Invalid Request (docs/interop/mcp.md),
        // and it keeps the request id (#8725) so the client can correlate it.
        if response.pointer("/error/code").and_then(Value::as_i64) != Some(-32600) {
            return Err(format!(
                "non-object params rejection for {id} must use -32600: {response}"
            ));
        }
    }
    let last = &responses[expected.len() + 1];
    if last.get("id") != Some(&json!("recovered-status")) {
        return Err(format!(
            "last response must answer the recovered-status request: {last}"
        ));
    }
    if last.get("result").is_none() {
        return Err(format!("session must recover after rejections: {last}"));
    }
    Ok(())
}

#[test]
fn rejection_arms_survive_the_stdio_transport() -> Result<(), String> {
    let root = workspace_root()?;
    let request_bytes = [
        line(json!({
            "jsonrpc": "2.0",
            "id": "discover",
            "method": "server/discover",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "unknown-tool",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_everything",
                "arguments": {}
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "with-arguments",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_workspace_status",
                "arguments": { "verbose": true }
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "unknown-resource",
            "method": "resources/read",
            "params": {
                "_meta": current_meta(),
                "uri": "ripr://workspace/missing"
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0", "id": "missing-snapshot", "method": "resources/read",
            "params": { "_meta": current_meta(), "uri": "ripr://snapshot/snapshot:sha256:absent" }
        }))?,
        line(json!({
            "jsonrpc": "2.0", "id": "recovered-status", "method": "resources/read",
            "params": { "_meta": current_meta(), "uri": "ripr://workspace/status" }
        }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&request_bytes])?;
    let responses = response_lines(&output)?;
    if responses.len() != 6 {
        return Err(format!("expected 6 MCP responses, got {}", responses.len()));
    }
    // An argument problem on a known tool is a typed tool failure; an unknown
    // tool and an unknown resource stay protocol errors (no tool result
    // exists for either) (#11621).
    require_invalid_argument(&responses[2], "status with an argument")?;
    let expected: [(&str, i64); 2] = [("unknown-tool", -32602), ("unknown-resource", -32602)];
    for (id, code) in expected {
        let response = responses
            .iter()
            .find(|response| response.pointer("/id").and_then(Value::as_str) == Some(id))
            .ok_or_else(|| format!("missing rejection for {id}"))?;
        if response.pointer("/error/code").and_then(Value::as_i64) != Some(code) {
            return Err(format!(
                "rejection for {id} must retain error code {code}: {response}"
            ));
        }
        if response.pointer("/id").and_then(Value::as_str) != Some(id) {
            return Err(format!(
                "rejection for {id} must echo the request id: {response}"
            ));
        }
    }
    let by_id = responses
        .iter()
        .map(|response| {
            response
                .get("id")
                .and_then(Value::as_str)
                .map(|id| (id, response))
                .ok_or_else(|| format!("response lost its string id: {response}"))
        })
        .collect::<Result<std::collections::BTreeMap<_, _>, _>>()?;
    if by_id.len() != 6 {
        return Err("resource recovery responses must have distinct ids".to_string());
    }
    let discover = by_id.get("discover").ok_or("missing discovery response")?;
    if !discover.get("result").is_some_and(Value::is_object) || discover.get("error").is_some() {
        return Err(format!(
            "discovery failed before recovery controls: {discover}"
        ));
    }
    let snapshot = by_id
        .get("missing-snapshot")
        .ok_or("missing snapshot response")?;
    // #9854: `no_snapshot` is a session state, not an identity miss, so the
    // JSON-RPC code is InternalError; the typed state stays in `data.code`
    // and the human sentence is unchanged.
    if snapshot.pointer("/error/code").and_then(Value::as_i64) != Some(-32603)
        || snapshot.pointer("/error/message").and_then(Value::as_str)
            != Some("unavailable snapshot resource: no_snapshot")
        || snapshot.pointer("/error/data/code").and_then(Value::as_str) != Some("no_snapshot")
        || snapshot.pointer("/error/data/available").is_some()
        || snapshot.pointer("/error/data/resource_templates").is_some()
    {
        return Err(format!(
            "recognized snapshot lost its typed refusal: {snapshot}"
        ));
    }
    let status = by_id
        .get("recovered-status")
        .ok_or("missing status recovery response")?;
    if status.get("error").is_some()
        || status
            .pointer("/result/contents/0/uri")
            .and_then(Value::as_str)
            != Some("ripr://workspace/status")
    {
        return Err(format!(
            "valid status read failed after resource miss: {status}"
        ));
    }
    let status_text = status
        .pointer("/result/contents/0/text")
        .and_then(Value::as_str)
        .ok_or("recovered status omitted JSON document")?;
    let status_document: Value =
        serde_json::from_str(status_text).map_err(|error| error.to_string())?;
    if status_document
        .pointer("/workspace/authority/source_edit_capability")
        .and_then(Value::as_str)
        != Some("none")
        || status_document
            .get("schema_version")
            .and_then(Value::as_str)
            != Some("ripr-mcp-workspace-status-v1")
        || status_document
            .pointer("/session/attempt_state")
            .and_then(Value::as_str)
            != Some("no_snapshot")
    {
        return Err(format!(
            "recovered status lost its read-only contract: {status_document}"
        ));
    }
    // Literal consumer contract, independent of the production template registry.
    let miss = by_id
        .get("unknown-resource")
        .ok_or("missing unknown-resource response")?;
    let expected_message = "unknown resource; available: ripr://workspace/status; templates: ripr://snapshot/{snapshot_id}, ripr://gap/{canonical_id}, ripr://gap/{canonical_id}/limitation, ripr://repair-attempt/{attempt_id}, ripr://receipt/{receipt_id}, ripr://repair-card/{canonical_id}";
    if miss.pointer("/error/data/available") != Some(&json!(["ripr://workspace/status"]))
        || miss.pointer("/error/data/resource_templates")
            != Some(&json!([
                "ripr://snapshot/{snapshot_id}",
                "ripr://gap/{canonical_id}",
                "ripr://gap/{canonical_id}/limitation",
                "ripr://repair-attempt/{attempt_id}",
                "ripr://receipt/{receipt_id}",
                "ripr://repair-card/{canonical_id}"
            ]))
    {
        return Err(format!(
            "resource miss changed structured recovery routes: {miss}"
        ));
    }
    if miss.pointer("/error/message").and_then(Value::as_str) != Some(expected_message) {
        return Err(format!(
            "unknown-resource message hides valid recovery routes: {miss}"
        ));
    }
    Ok(())
}

#[test]
fn current_discovery_requires_metadata_and_rejects_legacy_ping() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-mcp-missing-root-{}", std::process::id()));
    if root.is_dir() {
        std::fs::remove_dir_all(&root)
            .map_err(|error| format!("remove stale test root directory: {error}"))?;
    } else if root.exists() {
        std::fs::remove_file(&root)
            .map_err(|error| format!("remove stale test root file: {error}"))?;
    }
    let request_bytes = [
        line(json!({
            "jsonrpc": "2.0",
            "id": "discover",
            "method": "server/discover",
            "params": { "_meta": current_meta() }
        }))?,
        // The rejection row proves discovery cannot pass without the
        // required `_meta` metadata (negative experiment for the gate).
        line(json!({
            "jsonrpc": "2.0",
            "id": "discover-no-meta",
            "method": "server/discover",
            "params": {}
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": { "requestId": "unused", "reason": "test" }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "tools",
            "method": "tools/list",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "status",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_workspace_status",
                "arguments": {}
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "ping",
            "method": "ping",
            "params": { "_meta": current_meta() }
        }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&request_bytes])?;
    let responses = response_lines_with_root_warning(&output)?;
    if responses.len() != 5 {
        return Err(format!(
            "cancellation notification must not emit a response; got {} lines",
            responses.len()
        ));
    }
    if responses[0]
        .pointer("/result/supportedVersions")
        .and_then(Value::as_array)
        .is_none_or(|versions| !versions.iter().any(|value| value == "2026-07-28"))
    {
        return Err("discovery omitted the current protocol version".to_string());
    }
    // The missing-metadata discovery must be rejected by protocol error,
    // never accepted (negative experiment for the _meta gate).
    if responses[1].pointer("/error/code").and_then(Value::as_i64) != Some(-32602) {
        return Err(format!(
            "discovery without _meta must be invalid-params: {}",
            responses[1]
        ));
    }
    if responses[1].pointer("/id").and_then(Value::as_str) != Some("discover-no-meta") {
        return Err(format!(
            "discovery without _meta must retain its request id: {}",
            responses[1]
        ));
    }
    if responses[2]
        .pointer("/result/resultType")
        .and_then(Value::as_str)
        != Some("complete")
    {
        return Err("current tools/list result omitted resultType".to_string());
    }
    if responses[3]
        .pointer("/result/structuredContent/workspace/workspace_state")
        .and_then(Value::as_str)
        != Some("unavailable")
        || responses[3]
            .pointer("/result/structuredContent/workspace/root/error_code")
            .and_then(Value::as_str)
            != Some("root_missing")
    {
        return Err("invalid explicit root did not fail closed in status".to_string());
    }
    // The text a host shows the model names the cause and the recovery.
    let recovery = responses[3]
        .pointer("/result/content/1/text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !recovery.contains("Workspace unavailable (root_missing)")
        || !recovery.contains("ripr mcp --stdio --root <repository>")
    {
        return Err(format!(
            "unavailable status must carry a recovery: {}",
            responses[3]
        ));
    }
    let rejected_root = root.to_string_lossy();
    if String::from_utf8_lossy(&output.stdout).contains(rejected_root.as_ref()) {
        return Err("invalid explicit root leaked into MCP stdout".to_string());
    }
    if responses[4].pointer("/error/code").and_then(Value::as_i64) != Some(-32601) {
        return Err("current lifecycle ping must be method-not-found".to_string());
    }
    Ok(())
}

fn unsupported_inline_version_request_script() -> Result<Vec<u8>, String> {
    let mut unsupported = current_meta();
    unsupported
        .as_object_mut()
        .ok_or_else(|| "fixture metadata must be an object".to_string())?
        .insert(
            "io.modelcontextprotocol/protocolVersion".into(),
            json!("2099-01-01"),
        );
    Ok([
        line(
            json!({"jsonrpc":"2.0","id":"discover","method":"server/discover",
            "params":{"_meta":current_meta()}}),
        )?,
        line(
            json!({"jsonrpc":"2.0","id":"unsupported","method":"tools/list",
            "params":{"_meta":unsupported}}),
        )?,
        line(
            json!({"jsonrpc":"2.0","id":"recovered","method":"tools/list",
            "params":{"_meta":current_meta()}}),
        )?,
    ]
    .concat())
}

fn assert_unsupported_inline_version_protocol_outcome(responses: &[Value]) -> Result<(), String> {
    if responses.len() != 3 {
        return Err("inline version control did not produce three correlated replies".into());
    }
    let refused = responses
        .get(1)
        .ok_or_else(|| "version refusal missing".to_string())?;
    let expected = serde_json::to_value(rmcp::model::ErrorCode::UNSUPPORTED_PROTOCOL_VERSION)
        .map_err(|error| error.to_string())?;
    if refused.get("id") != Some(&json!("unsupported"))
        || refused.pointer("/error/code") != Some(&expected)
    {
        return Err(
            "unsupported inline version was not rejected with its correlated SDK code".into(),
        );
    }
    let recovered = responses
        .get(2)
        .ok_or_else(|| "recovered response missing".to_string())?;
    if recovered.get("id") != Some(&json!("recovered"))
        || recovered
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .is_none_or(|tools| tools.len() != 10)
    {
        return Err("valid inline request did not recover the ten-tool slice surface".into());
    }
    Ok(())
}

fn load_investigation_disposition_fixture() -> Result<Value, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mcp_stdio_investigation_disposition.v1.json");
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("read investigation disposition fixture: {error}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse investigation disposition fixture: {error}"))
}

/// Pins the committed #4914 owner disposition and runs one bounded Linux
/// observation of the historical exact stdio case under the unchanged contract.
#[test]
fn mcp_stdio_investigation_disposition_records_not_established_and_stage_witness()
-> Result<(), String> {
    let fixture = load_investigation_disposition_fixture()?;
    if fixture.get("governing_issue").and_then(Value::as_u64) != Some(4914) {
        return Err("disposition fixture must name governing issue #4914".into());
    }
    if fixture
        .pointer("/native_windows_historical_cause/status")
        .and_then(Value::as_str)
        != Some("NOT_ESTABLISHED")
    {
        return Err("native Windows historical cause must remain NOT_ESTABLISHED".into());
    }
    let owner_disposition = fixture
        .pointer("/native_windows_historical_cause/owner_disposition")
        .and_then(Value::as_str)
        .ok_or_else(|| "disposition fixture missing owner_disposition".to_string())?;
    if !owner_disposition.contains("#3922") {
        return Err("owner disposition must coordinate with #3922".into());
    }
    let contract = fixture
        .get("stage_contract_v1")
        .and_then(Value::as_array)
        .ok_or_else(|| "disposition fixture missing stage_contract_v1".to_string())?;
    for required in process_observation::INVESTIGATION_STAGE_CONTRACT_V1 {
        if !contract
            .iter()
            .any(|stage| stage.as_str() == Some(required))
        {
            return Err(format!(
                "fixture stage_contract_v1 must include `{required}`"
            ));
        }
    }

    let temp = std::env::temp_dir().join(format!(
        "ripr-4914-stdio-observations-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&temp)
        .map_err(|error| format!("create observation directory: {error}"))?;
    struct RemoveDir(PathBuf);
    impl Drop for RemoveDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = RemoveDir(temp.clone());

    let requests = unsupported_inline_version_request_script()?;
    let output = run_mcp_with_observation_retention(&workspace_root()?, &[&requests], &temp)?;
    let responses = response_lines(&output)?;
    assert_unsupported_inline_version_protocol_outcome(&responses)?;

    let entries = std::fs::read_dir(&temp)
        .map_err(|error| format!("list observation directory: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("read observation directory entry: {error}"))?;
    let observation_path = entries
        .into_iter()
        .find_map(|entry| {
            let path = entry.path();
            path.extension()
                .is_some_and(|ext| ext == "json")
                .then_some(path)
        })
        .ok_or_else(|| "expected one retained MCP observation JSON file".to_string())?;
    let observation_json = std::fs::read_to_string(&observation_path)
        .map_err(|error| format!("read observation JSON: {error}"))?;
    process_observation::assert_investigation_stage_contract(&observation_json)?;

    Ok(())
}

#[test]
fn unsupported_inline_version_is_rejected_and_next_request_recovers() -> Result<(), String> {
    let requests = unsupported_inline_version_request_script()?;
    let output = run_mcp(&workspace_root()?, &[&requests])?;
    let responses = response_lines(&output)?;
    assert_unsupported_inline_version_protocol_outcome(&responses)?;
    Ok(())
}

/// The first evidence read must name the root problem and a recovery that
/// can change it, on tools and resources alike (#7346).
#[test]
fn unavailable_workspace_evidence_names_restart_before_any_refresh() -> Result<(), String> {
    struct FixtureRoot(PathBuf);
    impl Drop for FixtureRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let temp = std::env::temp_dir();
    std::fs::create_dir_all(&temp).map_err(|error| format!("create temp root: {error}"))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let path = temp.join(format!(
        "ripr-mcp-unavailable-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&path).map_err(|error| format!("create markerless root: {error}"))?;
    let fixture = FixtureRoot(path);
    let missing = fixture.0.join("missing");
    for (root, root_error) in [
        (fixture.0.as_path(), "repository_marker_missing"),
        (missing.as_path(), "root_missing"),
    ] {
        let mut requests = vec![
            line(json!({
                "jsonrpc": "2.0", "id": "discover", "method": "server/discover",
                "params": { "_meta": current_meta() }
            }))?,
            line(json!({
                "jsonrpc": "2.0", "id": "status", "method": "tools/call",
                "params": { "_meta": current_meta(), "name": "ripr_workspace_status", "arguments": {} }
            }))?,
        ];
        for phase in ["before", "after"] {
            if phase == "after" {
                requests.push(line(json!({
                    "jsonrpc": "2.0", "id": "refresh", "method": "tools/call",
                    "params": { "_meta": current_meta(), "name": "ripr_refresh", "arguments": {} }
                }))?);
            }
            for (name, arguments) in [
                ("ripr_list_gaps", json!({})),
                ("ripr_get_gap", json!({ "canonical_id": "gap:any" })),
                ("ripr_prepare_repair", json!({ "canonical_id": "gap:any" })),
                ("ripr_get_repair_card", json!({ "canonical_id": "gap:any" })),
            ] {
                requests.push(line(json!({
                    "jsonrpc": "2.0", "id": format!("{phase}-{name}"), "method": "tools/call",
                    "params": { "_meta": current_meta(), "name": name, "arguments": arguments }
                }))?);
            }
            for uri in [
                "ripr://snapshot/snapshot:sha256:any",
                "ripr://gap/gap:any",
                "ripr://repair-card/gap:any",
            ] {
                requests.push(line(json!({
                    "jsonrpc": "2.0", "id": format!("{phase}-{uri}"), "method": "resources/read",
                    "params": { "_meta": current_meta(), "uri": uri }
                }))?);
            }
        }
        requests.push(line(json!({
            "jsonrpc": "2.0", "id": "status-resource", "method": "resources/read",
            "params": { "_meta": current_meta(), "uri": "ripr://workspace/status" }
        }))?);
        requests.push(line(json!({
            "jsonrpc": "2.0", "id": "survivor", "method": "tools/call",
            "params": { "_meta": current_meta(), "name": "ripr_workspace_status", "arguments": {} }
        }))?);
        let output =
            run_mcp_with_input_custody(root, &[&requests.concat()], false, None, Some(&temp))?;
        let responses = response_lines_with_root_warning(&output)?;
        if responses.len() != 19 {
            return Err(format!(
                "expected 19 replies for {root_error}, got {}",
                responses.len()
            ));
        }
        let by_id: std::collections::HashMap<&str, &Value> = responses
            .iter()
            .filter_map(|response| {
                response
                    .get("id")
                    .and_then(Value::as_str)
                    .map(|id| (id, response))
            })
            .collect();
        if by_id.len() != 19 {
            return Err(format!(
                "expected 19 unique reply ids for {root_error}, got {}",
                by_id.len()
            ));
        }
        for phase in ["before", "after"] {
            for subject in [
                "ripr_list_gaps",
                "ripr_get_gap",
                "ripr_prepare_repair",
                "ripr_get_repair_card",
                "ripr://snapshot/snapshot:sha256:any",
                "ripr://gap/gap:any",
                "ripr://repair-card/gap:any",
            ] {
                let id = format!("{phase}-{subject}");
                if !by_id.contains_key(id.as_str()) {
                    return Err(format!(
                        "missing intended evidence reply {id} for {root_error}"
                    ));
                }
            }
        }
        for id in ["status", "survivor"] {
            let reply = by_id.get(id).ok_or_else(|| format!("missing {id} reply"))?;
            if reply
                .pointer("/result/structuredContent/workspace/workspace_state")
                .and_then(Value::as_str)
                != Some("unavailable")
                || reply
                    .pointer("/result/structuredContent/workspace/root/error_code")
                    .and_then(Value::as_str)
                    != Some(root_error)
                || reply
                    .pointer("/result/structuredContent/session/attempt_state")
                    .and_then(Value::as_str)
                    != Some("no_snapshot")
            {
                return Err(format!(
                    "fixture or survivor state lost {root_error}: {reply}"
                ));
            }
        }
        // #8737: the status resource carries the same restart recovery as the
        // tool result, not only the bare `workspace_state: unavailable`
        // document with its opaque error code.
        let status_resource = by_id
            .get("status-resource")
            .ok_or_else(|| "missing status-resource reply".to_string())?;
        if status_resource.pointer("/result/contents/0/text").is_none() {
            return Err(format!(
                "status resource lost its document payload: {status_resource}"
            ));
        }
        let resource_recovery = status_resource
            .pointer("/result/contents/1/text")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!(
                    "unavailable status resource must carry the restart recovery: {status_resource}"
                )
            })?;
        if !resource_recovery.contains("Workspace unavailable")
            || !resource_recovery.contains("ripr mcp --stdio --root")
        {
            return Err(format!(
                "status resource recovery must name the cause and restart route: {status_resource}"
            ));
        }
        let recovery = "restart the server with `ripr mcp --stdio --root <repository>`";
        let refresh = by_id
            .get("refresh")
            .ok_or_else(|| "missing refresh reply".to_string())?;
        let expected_failure = refresh
            .pointer("/result/structuredContent/failure")
            .ok_or_else(|| format!("refresh lost typed root failure: {refresh}"))?;
        if expected_failure.get("code").and_then(Value::as_str) != Some("workspace_unavailable")
            || expected_failure.get("recovery").and_then(Value::as_str) != Some(recovery)
        {
            return Err(format!("refresh lost the actionable recovery: {refresh}"));
        }
        for (id, reply) in &by_id {
            if !id.starts_with("before-") && !id.starts_with("after-") && *id != "refresh" {
                continue;
            }
            let resource = id.contains("ripr://");
            let failure = if resource {
                // #9854: an unavailable root is a server state, so the
                // resource read answers InternalError; the shared typed
                // failure (with the restart recovery) rides `data.failure`.
                if reply.pointer("/error/code").and_then(Value::as_i64) != Some(-32603) {
                    return Err(format!("{id} lost resource failure semantics: {reply}"));
                }
                reply.pointer("/error/data/failure")
            } else {
                if reply.pointer("/result/isError").and_then(Value::as_bool) != Some(true) {
                    return Err(format!("{id} lost typed tool failure: {reply}"));
                }
                let text = reply
                    .pointer("/result/content/0/text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !text.contains("workspace_unavailable") || !text.contains(recovery) {
                    return Err(format!("{id} rendered an unusable recovery: {reply}"));
                }
                reply.pointer("/result/structuredContent/failure")
            };
            if failure
                .and_then(|value| value.get("code"))
                .and_then(Value::as_str)
                != Some("workspace_unavailable")
                || failure
                    .and_then(|value| value.get("recovery"))
                    .and_then(Value::as_str)
                    != Some(recovery)
                || failure != Some(expected_failure)
            {
                return Err(format!(
                    "{id} must share refresh's root failure before and after refresh: {reply}"
                ));
            }
        }
    }
    Ok(())
}

/// The evidence tools fail closed on the wire before the first refresh:
/// a stock-shaped raw client gets typed structured failures (never a
/// partial document), and the snapshot/gap resource reads route through the
/// same typed state. No analysis runs in this control.
#[test]
fn gap_tools_fail_closed_before_the_first_refresh() -> Result<(), String> {
    let root = workspace_root()?;
    let request_bytes = [
        line(json!({
            "jsonrpc": "2.0",
            "id": "discover",
            "method": "server/discover",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "templates",
            "method": "resources/templates/list",
            "params": { "_meta": current_meta() }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "list",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_list_gaps",
                "arguments": {}
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "get",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_get_gap",
                "arguments": { "canonical_id": "gap:any" }
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "prepare",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_prepare_repair",
                "arguments": { "canonical_id": "gap:any" }
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "attempt",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_get_repair_attempt",
                "arguments": { "attempt_id": "repair-attempt:absent" }
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "receipt",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_get_receipt_status",
                "arguments": { "receipt_id": "receipt:absent" }
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "card",
            "method": "tools/call",
            "params": {
                "_meta": current_meta(),
                "name": "ripr_get_repair_card",
                "arguments": { "canonical_id": "gap:any" }
            }
        }))?,
        line(json!({
            "jsonrpc": "2.0",
            "id": "snapshot",
            "method": "resources/read",
            "params": {
                "_meta": current_meta(),
                "uri": "ripr://snapshot/snapshot:sha256:absent"
            }
        }))?,
    ]
    .concat();
    let output = run_mcp(&root, &[&request_bytes])?;
    let responses = response_lines(&output)?;
    if responses.len() != 9 {
        return Err(format!("expected 9 MCP responses, got {}", responses.len()));
    }
    // rmcp answers concurrently, so key every response by request id instead
    // of assuming positional order.
    let by_id: std::collections::HashMap<&str, &Value> = responses
        .iter()
        .filter_map(|response| {
            response
                .pointer("/id")
                .and_then(Value::as_str)
                .map(|id| (id, response))
        })
        .collect();
    let templates = by_id
        .get("templates")
        .and_then(|response| response.pointer("/result/resourceTemplates"))
        .and_then(Value::as_array)
        .ok_or_else(|| "resources/templates/list omitted resourceTemplates".to_string())?;
    let template_uris = templates
        .iter()
        .filter_map(|template| template.pointer("/uriTemplate").and_then(Value::as_str))
        .collect::<Vec<_>>();
    for expected in [
        "ripr://snapshot/{snapshot_id}",
        "ripr://gap/{canonical_id}",
        "ripr://repair-attempt/{attempt_id}",
        "ripr://receipt/{receipt_id}",
        "ripr://repair-card/{canonical_id}",
    ] {
        if !template_uris.contains(&expected) {
            return Err(format!(
                "resource templates lost {expected}: {template_uris:?}"
            ));
        }
    }
    for id in ["list", "get", "prepare", "card"] {
        let response = by_id
            .get(id)
            .ok_or_else(|| format!("{id} response missing: {responses:?}"))?;
        if response.pointer("/result/isError").and_then(Value::as_bool) != Some(true) {
            return Err(format!(
                "{id} must fail closed with isError before refresh: {response}"
            ));
        }
        if response
            .pointer("/result/structuredContent/failure/code")
            .and_then(Value::as_str)
            != Some("no_snapshot")
        {
            return Err(format!(
                "{id} must fail closed with typed no_snapshot: {response}"
            ));
        }
    }
    // The repair-attempt and receipt lookups route through the durable
    // read-only store, so before any refresh they fail closed with the typed
    // not-found code instead of no_snapshot.
    for id in ["attempt", "receipt"] {
        let response = by_id
            .get(id)
            .ok_or_else(|| format!("{id} response missing: {responses:?}"))?;
        if response.pointer("/result/isError").and_then(Value::as_bool) != Some(true) {
            return Err(format!(
                "{id} must fail closed with isError before refresh: {response}"
            ));
        }
        if response
            .pointer("/result/structuredContent/failure/code")
            .and_then(Value::as_str)
            != Some("attempt_not_found")
        {
            return Err(format!(
                "{id} must fail closed with typed attempt_not_found: {response}"
            ));
        }
    }
    let snapshot = by_id
        .get("snapshot")
        .ok_or_else(|| format!("snapshot response missing: {responses:?}"))?;
    // #9854: before the first refresh the snapshot resource is a session
    // state (`no_snapshot`), so the code is InternalError with the typed
    // state preserved in `data.code` — not a resource-miss categorization.
    if snapshot.pointer("/error/code").and_then(Value::as_i64) != Some(-32603) {
        return Err(format!(
            "unknown snapshot resource must answer InternalError with its typed state: {snapshot}"
        ));
    }
    if snapshot.pointer("/error/data/code").and_then(Value::as_str) != Some("no_snapshot") {
        return Err(format!(
            "unknown snapshot resource lost its typed state: {snapshot}"
        ));
    }
    Ok(())
}

/// Refresh on a small fixture can outlive the scripted `run_mcp` 10s
/// deadline; this session writes one request only after the previous
/// matching reply, the same production-stdio custody as `mcp_workspace_config`.
struct SequentialStdio {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    replies: std::sync::mpsc::Receiver<Value>,
    stdout: Option<std::thread::JoinHandle<Vec<u8>>>,
    stderr: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl SequentialStdio {
    fn spawn(root: &Path) -> Result<Self, String> {
        Self::spawn_with_env(root, &[])
    }

    fn spawn_with_env(root: &Path, env: &[(&str, &str)]) -> Result<Self, String> {
        let mut command = worktree_ripr();
        command.args(["mcp", "--stdio", "--root"]).arg(root);
        // An ambient text-content mode must not leak into a session that
        // does not ask for one (#9360).
        command.env_remove("RIPR_MCP_TEXT_CONTENT");
        // These sessions check results against the advertised `outputSchema`
        // contracts, which only the opt-in full listing carries (#13803).
        command.env("RIPR_MCP_TOOLS_LIST", "full");
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("spawn ripr mcp: {error}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "spawned MCP process did not expose stdin".to_string())?;
        let mut stdout_pipe = child
            .stdout
            .take()
            .ok_or_else(|| "spawned MCP process did not expose stdout".to_string())?;
        let mut stderr_pipe = child
            .stderr
            .take()
            .ok_or_else(|| "spawned MCP process did not expose stderr".to_string())?;
        let (sender, receiver) = std::sync::mpsc::channel();
        let stdout = std::thread::spawn(move || {
            use std::io::BufRead;
            let mut reader = std::io::BufReader::new(&mut stdout_pipe);
            let mut buffer = Vec::new();
            loop {
                let mut frame = Vec::new();
                match reader.read_until(b'\n', &mut frame) {
                    Ok(0) => break,
                    Err(_) => break,
                    Ok(_) => {
                        if let Ok(value) = serde_json::from_slice::<Value>(&frame) {
                            let _ = sender.send(value);
                        }
                        buffer.extend_from_slice(&frame);
                    }
                }
            }
            buffer
        });
        let stderr = std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stderr_pipe, &mut buffer);
            buffer
        });
        Ok(Self {
            child,
            stdin: Some(stdin),
            replies: receiver,
            stdout: Some(stdout),
            stderr: Some(stderr),
        })
    }

    fn call(
        &mut self,
        id: &str,
        method: &str,
        mut params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        if let Some(object) = params.as_object_mut() {
            object.insert("_meta".to_string(), current_meta());
        }
        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut encoded = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
        encoded.push(b'\n');
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "the session stdin was already released".to_string())?;
        stdin
            .write_all(&encoded)
            .map_err(|error| format!("write {method}: {error}"))?;
        stdin
            .flush()
            .map_err(|error| format!("flush {method}: {error}"))?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "timed out waiting for the {method} reply id {id:?}"
                ));
            }
            let reply = self
                .replies
                .recv_timeout(remaining)
                .map_err(|_disconnected| {
                    format!("reply channel closed before the {method} reply id {id:?}")
                })?;
            if reply.get("id").and_then(Value::as_str) == Some(id) {
                return Ok(reply);
            }
        }
    }

    fn send_raw(&mut self, bytes: &[u8]) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "the session stdin was already released".to_string())?;
        stdin
            .write_all(bytes)
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("write raw line: {error}"))
    }

    /// Write one raw line and return the next reply, whatever its id: the
    /// exchange for messages whose reply id is under test.
    fn raw_exchange(&mut self, bytes: &[u8], timeout: Duration) -> Result<Value, String> {
        self.send_raw(bytes)?;
        self.replies
            .recv_timeout(timeout)
            .map_err(|error| format!("no reply to a raw line ({error}): the client would hang"))
    }

    fn next_reply(&mut self, timeout: Duration) -> Result<Value, String> {
        self.replies
            .recv_timeout(timeout)
            .map_err(|error| format!("no further reply: {error}"))
    }

    fn call_tool(
        &mut self,
        id: &str,
        name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.call(
            id,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
            timeout,
        )
    }
}

impl Drop for SequentialStdio {
    fn drop(&mut self) {
        // Closing stdin lets the server exit on its own; give an exiting
        // instrumented process time to finish writing its coverage profile
        // before the owned kill, which would otherwise truncate it (#4978).
        self.stdin = None;
        let grace = Instant::now() + Duration::from_secs(2);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < grace {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(stdout) = self.stdout.take() {
            let _ = stdout.join();
        }
        if let Some(stderr) = self.stderr.take() {
            let _ = stderr.join();
        }
    }
}

struct FixtureGuard {
    root: PathBuf,
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn commit_fixture(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=ripr fixture",
            "-c",
            "user.email=fixture@ripr.invalid",
            "commit",
            "-qm",
            message,
        ],
    )
}

/// B4 repair-ready fixture: main holds `>=`, the checked-out `journey`
/// branch narrows to `>`, and `discounted_total(100, 100) == 90` pins the
/// boundary. Same shape as `agentic_bench_mcp`'s B4 control.
fn install_b4_repair_ready_fixture() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-stdio-repair-card-b4-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"mcp-journey-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nname = \"mcp_journey_fixture\"\npath = \"src/lib.rs\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "use mcp_journey_fixture::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n\n#[test]\nfn exact_boundary_gets_the_discount() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@ripr.invalid"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "open boundary")?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "journey"])?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount > discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    commit_fixture(&root, "closed boundary")?;
    Ok(root)
}

/// #22115: committed `main` holds `10 <= value`, `journey` narrows to
/// `11 <= value`, with no `tests/` layout — the shape exercised over MCP
/// stdio for moved-threshold stub `--was` parity.
#[cfg(feature = "lang-rust")]
fn install_moved_threshold_no_tests_fixture() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-stdio-moved-threshold-was-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"mcp_moved_threshold_fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nname = \"mcp_moved_threshold_fixture\"\npath = \"src/lib.rs\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), "target/\n.ripr/\n")
        .map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@ripr.invalid"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "open threshold")?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn gate(value: u32) -> bool {\n    11 <= value\n}\n",
    )
    .map_err(|error| error.to_string())?;
    commit_fixture(&root, "raised threshold")?;
    Ok(root)
}

/// Real committed multi-item input for RIPR-SPEC-0211 / #7464. The two
/// pricing boundaries have strong test sites; the uncovered Rust predicates
/// and (when compiled) Python predicate provide distinct excluded subjects.
fn install_gap_filter_fixture() -> Result<PathBuf, String> {
    let root = install_b4_repair_ready_fixture()?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub mod pricing;\npub mod uncovered;\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), ".ripr/\ntarget/\n")
        .map_err(|error| error.to_string())?;
    let pricing = "pub fn discount(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\npub fn fee(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount + 5 } else { amount }\n}\n";
    let uncovered =
        "pub fn accepts(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n";
    std::fs::write(root.join("src/pricing.rs"), pricing).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/uncovered.rs"), uncovered).map_err(|error| error.to_string())?;
    // Three pinned inputs per function, the B4 shape: the shared seam
    // validator behind `ripr repair` admits that seam as a weak boundary,
    // while a lone boundary assertion grips the seam outright and `ripr
    // repair` refuses it (#8717), so the two ready subjects need this shape.
    std::fs::write(root.join("tests/pricing.rs"), "use mcp_journey_fixture::pricing::{discount, fee};\n#[test]\nfn discount_below() {\n    assert_eq!(discount(50, 100), 50);\n}\n#[test]\nfn discount_far_above() {\n    assert_eq!(discount(10_000, 100), 9_990);\n}\n#[test]\nfn discount_boundary() {\n    assert_eq!(discount(100, 100), 90);\n}\n#[test]\nfn fee_below() {\n    assert_eq!(fee(50, 100), 50);\n}\n#[test]\nfn fee_far_above() {\n    assert_eq!(fee(10_000, 100), 10_005);\n}\n#[test]\nfn fee_boundary() {\n    assert_eq!(fee(100, 100), 105);\n}\n").map_err(|error| error.to_string())?;
    let languages = if cfg!(feature = "lang-python") {
        std::fs::write(
            root.join("pyproject.toml"),
            "[project]\nname = \"mcp-filter-fixture\"\nversion = \"0.0.0\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/cart.py"), "def accepts(amount, threshold):\n    if amount > threshold:\n        return amount - 1\n    return amount\n").map_err(|error| error.to_string())?;
        "[languages]\nenabled = [\"rust\", \"python\"]\n"
    } else {
        "[languages]\nenabled = [\"rust\"]\n"
    };
    std::fs::write(root.join("ripr.toml"), languages).map_err(|error| error.to_string())?;
    commit_fixture(&root, "filter baseline")?;
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    std::fs::write(root.join("src/pricing.rs"), pricing.replace(">=", ">"))
        .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/uncovered.rs"), uncovered.replace(">=", ">"))
        .map_err(|error| error.to_string())?;
    if cfg!(feature = "lang-python") {
        std::fs::write(root.join("src/cart.py"), "def accepts(amount, threshold):\n    if amount >= threshold:\n        return amount - 1\n    return amount\n").map_err(|error| error.to_string())?;
    }
    commit_fixture(&root, "narrow Rust and widen Python boundaries")?;
    Ok(root)
}

/// A real committed diff with enough same-file candidates to exceed the
/// shared per-document selection budget and fill more than one omission page.
#[cfg(feature = "lang-rust")]
fn install_independent_pages_fixture() -> Result<PathBuf, String> {
    let root = install_b4_repair_ready_fixture()?;
    let mut source = String::new();
    for index in 0..300 {
        source.push_str(&format!(
            "pub fn boundary_{index}(x: i32) -> i32 {{ if x >= 10 {{ 1 }} else {{ 0 }} }}\n"
        ));
    }
    std::fs::write(root.join("src/lib.rs"), &source).map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/pricing.rs"), "").map_err(|error| error.to_string())?;
    commit_fixture(&root, "pagination baseline")?;
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    std::fs::write(root.join("src/lib.rs"), source.replace(">=", ">"))
        .map_err(|error| error.to_string())?;
    commit_fixture(&root, "pagination candidate")?;
    Ok(root)
}

/// Real stdio continuation replay: both saved routes retain the snapshot and
/// each other-axis window stays closed in every text mode. Complete structured
/// documents and default continuations must agree across those modes.
#[cfg(feature = "lang-rust")]
#[test]
fn independent_gap_pages_walk_both_axes_over_stdio() -> Result<(), String> {
    let root = install_independent_pages_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut first_document = None;
    for text_mode in ["full", "summary", "brief"] {
        let first = walk_independent_gap_pages(&root, text_mode)?;
        if let Some(expected) = &first_document {
            if expected != &first {
                return Err(format!(
                    "{text_mode} changed the structured independent page"
                ));
            }
        } else {
            first_document = Some(first);
        }
    }
    Ok(())
}

#[cfg(feature = "lang-rust")]
fn walk_independent_gap_pages(root: &Path, text_mode: &str) -> Result<Value, String> {
    use std::collections::BTreeSet;

    let timeout = Duration::from_mins(1);
    let mut session =
        SequentialStdio::spawn_with_env(root, &[("RIPR_MCP_TEXT_CONTENT", text_mode)])?;
    let refresh = session.call_tool(
        "refresh-pages",
        "ripr_refresh",
        json!({}),
        Duration::from_mins(3),
    )?;
    let refresh = structured_tool_success(&refresh, "pagination refresh")?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("pagination fixture did not refresh: {refresh}"));
    }
    let read = |doc: &Value, key: &str, seen: &mut BTreeSet<String>| -> Result<(), String> {
        for entry in doc[key].as_array().ok_or("missing page array")? {
            let id = entry["canonical_id"]
                .as_str()
                .ok_or("missing canonical id")?;
            if !seen.insert(id.to_string()) {
                return Err(format!("replayed {key} identity {id}"));
            }
        }
        Ok(())
    };
    let reply = session.call_tool(
        "first-independent",
        "ripr_list_gaps",
        json!({"limit": 1, "independent_pages": true}),
        timeout,
    )?;
    let first = structured_tool_success(&reply, "first independent page")?;
    let snapshot = first["snapshot_id"]
        .as_str()
        .ok_or("missing snapshot")?
        .to_string();
    let selected = first["filtered"].as_u64().ok_or("missing filtered")? as usize;
    let omitted_count = first["omitted"].as_u64().ok_or("missing omitted")? as usize;
    if selected < 2 || omitted_count < 201 {
        return Err(format!(
            "fixture did not populate both multipage axes: {selected} selected, {omitted_count} omitted"
        ));
    }
    let mut items = BTreeSet::new();
    let mut omissions = BTreeSet::new();
    read(&first, "items", &mut items)?;
    read(&first, "omitted_items", &mut omissions)?;
    let first_item_route = first
        .pointer("/continuation/next_page")
        .cloned()
        .ok_or("missing item route")?;
    let first_omission_route = first
        .pointer("/continuation/next_omitted_page")
        .cloned()
        .ok_or("missing omission route")?;
    for (label, initial, page_key, other_key, route_key) in [
        (
            "items",
            first_item_route,
            "items",
            "omitted_items",
            "next_page",
        ),
        (
            "omissions",
            first_omission_route,
            "omitted_items",
            "items",
            "next_omitted_page",
        ),
    ] {
        let mut route = Some(initial);
        let mut pages = 0usize;
        while let Some(next) = route {
            if next["tool"] != "ripr_list_gaps"
                || next["arguments"]["snapshot_id"] != snapshot
                || next["arguments"]["independent_pages"] != true
                || next["arguments"]["limit"] != 1
            {
                return Err(format!("lost continuation bindings: {next}"));
            }
            let reply = session.call_tool(
                "walk-page",
                "ripr_list_gaps",
                next["arguments"].clone(),
                timeout,
            )?;
            let doc = structured_tool_success(&reply, "continued page")?;
            let other_page = if label == "items" {
                "omitted_page"
            } else {
                "page"
            };
            if doc[other_key] != json!([]) || doc[other_page]["has_more"] != false {
                return Err(format!("{label} replayed opposite axis: {doc}"));
            }
            if label == "items" {
                read(&doc, page_key, &mut items)?;
            } else {
                read(&doc, page_key, &mut omissions)?;
            }
            route = doc.pointer(&format!("/continuation/{route_key}")).cloned();
            pages += 1;
            if pages > selected + omitted_count {
                return Err("page walk failed to terminate".into());
            }
        }
    }
    if items.len() != selected || omissions.len() != omitted_count {
        return Err(format!(
            "walk omitted identities: {} / {selected}, {} / {omitted_count}",
            items.len(),
            omissions.len()
        ));
    }
    let legacy = session.call_tool(
        "legacy-first",
        "ripr_list_gaps",
        json!({"limit": 1}),
        timeout,
    )?;
    let legacy = structured_tool_success(&legacy, "legacy page")?;
    let explicit_false = session.call_tool(
        "explicit-false",
        "ripr_list_gaps",
        json!({"limit": 1, "independent_pages": false}),
        timeout,
    )?;
    if structured_tool_success(&explicit_false, "explicit false page")? != legacy {
        return Err("explicit false changed the default gap-list document".into());
    }
    let legacy_next = legacy
        .pointer("/continuation/next_page/arguments")
        .ok_or("missing legacy next")?;
    if legacy_next.get("independent_pages").is_some() || legacy_next.get("omitted_offset").is_some()
    {
        return Err(format!("default continuation changed: {legacy_next}"));
    }
    let replay = session.call_tool(
        "legacy-next",
        "ripr_list_gaps",
        legacy_next.clone(),
        timeout,
    )?;
    let replay = structured_tool_success(&replay, "legacy continuation")?;
    if replay["omitted_items"] != legacy["omitted_items"] {
        return Err("legacy item continuation did not replay omission window".into());
    }
    Ok(first)
}

fn check_filtered_gap_page(
    document: &Value,
    expected_ids: &[&str],
    selected: usize,
    filtered: usize,
    snapshot_id: &str,
) -> Result<(), String> {
    let items = document["items"].as_array().ok_or("list omitted items")?;
    let ids = items
        .iter()
        .map(|item| item["canonical_id"].as_str().ok_or("item omitted ID"))
        .collect::<Result<Vec<_>, _>>()?;
    if ids != expected_ids
        || document["selected"] != json!(selected)
        || document["filtered"] != json!(filtered)
        || document["page"]["returned"] != json!(expected_ids.len())
        || document["snapshot_id"] != snapshot_id
        || document["schema_version"] != "ripr-mcp-gap-list-v5"
    {
        return Err(format!(
            "filtered transport page differs from exact IDs/counts: expected {expected_ids:?}, selected={selected}, filtered={filtered}: {document}"
        ));
    }
    Ok(())
}

/// #7768: an empty page still carries its echoed filters. Exercise the
/// interval where that document fits but its required structured envelope
/// does not, using the real CLI transport and an independently sized result.
#[test]
fn empty_gap_pages_keep_structured_outcomes_at_the_response_bound() -> Result<(), String> {
    const RESPONSE_BOUND: usize = 128 * 1024;
    let timeout = Duration::from_secs(30);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let (binary, digest) = Observation::executable_custody(Path::new(env!("CARGO_BIN_EXE_ripr")))?;
    eprintln!(
        "empty-page control binary={} sha256={digest}",
        binary.display()
    );
    let mut session = SequentialStdio::spawn(&root)?;
    let discovery = session.call("empty-discover", "server/discover", json!({}), timeout)?;
    if discovery.get("result").is_none() {
        return Err("empty-page fixture failed discovery".into());
    }
    let refresh = session.call_tool("empty-refresh", "ripr_refresh", json!({}), timeout)?;
    let refresh = structured_tool_success(&refresh, "empty-page refresh")?;
    if refresh["attempt"]["state"] != "completed"
        || refresh["snapshot"]["outcome_kind"] != "complete_with_findings"
    {
        return Err(format!(
            "empty-page fixture did not complete analysis: {refresh}"
        ));
    }
    let all = session.call_tool("empty-baseline", "ripr_list_gaps", json!({}), timeout)?;
    let all = structured_tool_success(&all, "empty-page baseline")?;
    let items = all["items"].as_array().ok_or("baseline omitted items")?;
    if items.is_empty() || all["selected"] != json!(items.len()) {
        return Err("empty-page fixture must first expose a nonempty selected set".into());
    }
    let snapshot_id = all["snapshot_id"]
        .as_str()
        .ok_or("baseline omitted snapshot ID")?;

    // `class` and `language` are not here: an unknown value is rejected as
    // Invalid Params before any page is built (an oversized class token is
    // covered by `list_gaps_bounds_the_echoed_unknown_class_token`), so
    // neither can carry the filler.
    for field in ["file"] {
        let fitting_filter = "\u{1}".repeat(9_500);
        let mut arguments = json!({});
        arguments[field] = json!(fitting_filter);
        let fitting = session.call_tool("empty-fitting", "ripr_list_gaps", arguments, timeout)?;
        if serde_json::to_vec(&fitting)
            .map_err(|error| error.to_string())?
            .len()
            > RESPONSE_BOUND
        {
            return Err(format!(
                "fitting empty {field} page exceeded the response cap"
            ));
        }
        let fitting = structured_tool_success(&fitting, "fitting empty page")?;
        if fitting["items"] != json!([])
            || fitting["filtered"] != 0
            || fitting["selected"] != all["selected"]
            || fitting["filters"][field] != fitting_filter
            || fitting["snapshot_id"] != snapshot_id
            || fitting["page"]["has_more"] != false
            || fitting["page"]["next_offset"] != Value::Null
        {
            return Err(format!(
                "fitting empty {field} page lost its counts, echo, or identity"
            ));
        }

        // Size the consumer-required envelope independently of the pager's
        // fit helper. This stimulus must sit below the raw-document ceiling
        // and above the complete structured-envelope cap before testing refusal.
        let overflowing_filter = "\u{1}".repeat(10_000);
        let mut expected = fitting;
        expected["filters"][field] = json!(overflowing_filter);
        let text = serde_json::to_string(&expected).map_err(|error| error.to_string())?;
        let raw_bytes = text.len();
        let envelope = json!({
            "content": [{"type": "text", "text": text}],
            "structuredContent": expected,
            "isError": false,
        });
        let structured_bytes = serde_json::to_vec(&envelope)
            .map_err(|error| error.to_string())?
            .len();
        if raw_bytes > RESPONSE_BOUND / 2 - 256 || structured_bytes <= RESPONSE_BOUND {
            return Err(format!(
                "{field} overflow fixture missed its interval: raw={raw_bytes}, structured={structured_bytes}"
            ));
        }
        eprintln!(
            "empty {field} page raw={raw_bytes} structured={structured_bytes} bound={RESPONSE_BOUND}"
        );
        for filter in [overflowing_filter, "\u{1}".repeat(11_000)] {
            let mut arguments = json!({});
            arguments[field] = json!(filter);
            let refused =
                session.call_tool("empty-refused", "ripr_list_gaps", arguments, timeout)?;
            if refused.get("error").is_some()
                || refused.pointer("/result/isError") != Some(&json!(true))
                || refused.pointer("/result/structuredContent/schema_version")
                    != Some(&json!("ripr-mcp-gap-list-v5"))
                || refused.pointer("/result/structuredContent/failure/code")
                    != Some(&json!("result_too_large"))
                || refused.pointer("/result/structuredContent/failure/data/current_snapshot_id")
                    != Some(&json!(snapshot_id))
            {
                return Err(format!(
                    "empty {field} overflow must return typed result_too_large: isError={:?}, has_structured={}, code={:?}",
                    refused.pointer("/result/isError"),
                    refused.pointer("/result/structuredContent").is_some(),
                    refused.pointer("/result/structuredContent/failure/code")
                ));
            }
            let recovery = refused
                .pointer("/result/structuredContent/failure/recovery")
                .and_then(Value::as_str)
                .ok_or("empty-page refusal omitted recovery")?;
            // #9895 discrimination: this overflow is the echoed filter's
            // fault — the same shell with an empty echo fits — so the
            // recovery must name the shrinkable cause (narrow the filter
            // and retry ripr_list_gaps), not the snapshot identity route,
            // and the refusal itself must stay inside the wire bound.
            if !recovery.contains("narrow the file/class/language filter")
                || !recovery.contains("retry ripr_list_gaps")
                || recovery.contains("ripr://snapshot/")
                || serde_json::to_vec(&refused)
                    .map_err(|error| error.to_string())?
                    .len()
                    > RESPONSE_BOUND
            {
                return Err(format!(
                    "empty {field} refusal must name the filter, not the identity route: {recovery}"
                ));
            }
        }
    }
    let recovered = session.call_tool("empty-recovered", "ripr_list_gaps", json!({}), timeout)?;
    if structured_tool_success(&recovered, "same-session recovery")? != all {
        return Err("empty-page refusals changed the completed snapshot or selection".into());
    }
    Ok(())
}

/// #15983 over real stdio: while one `ripr_refresh` runs, workspace status
/// (tool and resource) and the catalog answer at once, a repeated refresh is
/// refused `analysis_in_flight` without starting a second analysis, and a
/// snapshot read written during the refresh is answered after it, bound to the
/// snapshot it committed. Input is read past one held read (#17790): status
/// and the catalog behind it answer during the refresh, a cancelled held read is
/// never answered, and a second held read stops input until the release.
///
/// The refresh is held inside its own `git diff` by a PATH shim until every
/// during-refresh reply has been read, so each reply below was produced while
/// the attempt was running. Before the fix none arrives until the release.
#[cfg(unix)]
#[test]
fn running_refresh_answers_status_and_orders_snapshot_reads() -> Result<(), String> {
    held_refresh_orders_stdio(json!({ "source": "committed" }), "diff")
}

/// Pause the default-source probe itself. A later explicit refresh must be
/// refused while the first caller still has no resolved source.
#[cfg(unix)]
#[test]
fn omitted_source_claims_refresh_before_its_probe() -> Result<(), String> {
    held_refresh_orders_stdio(json!({}), "status")
}

#[cfg(unix)]
fn held_refresh_orders_stdio(arguments: Value, held_git_command: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let timeout = Duration::from_secs(30);
    let root = install_gap_filter_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let control = root.with_extension("refresh-hold");
    let _control_guard = FixtureGuard {
        root: control.clone(),
    };
    std::fs::create_dir_all(&control).map_err(|error| error.to_string())?;
    let path = std::env::var_os("PATH").ok_or("PATH unavailable")?;
    let git = std::env::split_paths(&path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .ok_or("git executable unavailable")?;
    let git = git
        .to_str()
        .filter(|text| !text.contains('\''))
        .ok_or("git executable cannot be quoted in the shim")?;
    // Arm after discovery and hold only the first matching Git command.
    // The loop also ends when the control directory is removed, so a failed
    // run leaves no polling shim behind.
    let shim = format!(
        r#"#!/bin/sh
for arg in "$@"; do
  if [ "$arg" = "{held_git_command}" ] && [ -e "$RIPR_REFRESH_HOLD/armed" ] && mkdir "$RIPR_REFRESH_HOLD/held" 2>/dev/null; then
    while [ -d "$RIPR_REFRESH_HOLD" ] && [ ! -e "$RIPR_REFRESH_HOLD/release" ]; do sleep 0.05; done
  fi
done
exec '{git}' "$@"
"#
    );
    std::fs::write(control.join("git"), shim).map_err(|error| error.to_string())?;
    std::fs::set_permissions(control.join("git"), std::fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let shimmed_path =
        std::env::join_paths(std::iter::once(control.clone()).chain(std::env::split_paths(&path)))
            .map_err(|error| error.to_string())?;
    let shimmed_path = shimmed_path.to_str().ok_or("PATH is not UTF-8")?;
    let control_text = control.to_str().ok_or("control path is not UTF-8")?;
    let mut session = SequentialStdio::spawn_with_env(
        &root,
        &[
            ("PATH", shimmed_path),
            ("RIPR_REFRESH_HOLD", control_text),
            // A known git deadline longer than the hold, whatever is ambient.
            ("RIPR_GIT_TIMEOUT", "300"),
        ],
    )?;
    let discovery = session.call("discover-hold", "server/discover", json!({}), timeout)?;
    if discovery.get("result").is_none() {
        return Err(format!("discovery failed: {discovery}"));
    }
    let defaulted = arguments.get("source").is_none();
    if defaulted {
        // A prior worktree snapshot stays available in status, but its source
        // must not be reported as the still-unresolved input of this attempt.
        let prior = session.call_tool(
            "prior-worktree",
            "ripr_refresh",
            json!({ "source": "worktree" }),
            timeout,
        )?;
        structured_tool_success(&prior, "prior worktree refresh")?;
        std::fs::write(
            root.join("src/uncovered.rs"),
            "pub fn accepts() -> bool { true }\n",
        )
        .map_err(|error| error.to_string())?;
    }
    std::fs::write(control.join("armed"), b"").map_err(|error| error.to_string())?;
    let tool_line = |id: &str, name: &str, arguments: Value| {
        line(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": name, "arguments": arguments, "_meta": current_meta() }
        }))
    };
    session.send_raw(&tool_line("held-refresh", "ripr_refresh", arguments)?)?;
    let deadline = Instant::now() + timeout;
    while !control.join("held").is_dir() {
        if Instant::now() > deadline {
            return Err(format!(
                "the refresh never reached its held git {held_git_command}"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let repeated = session.call_tool(
        "refresh-repeated",
        "ripr_refresh",
        json!({ "source": "committed" }),
        timeout,
    )?;
    if repeated.pointer("/result/isError") != Some(&json!(true))
        || repeated.pointer("/result/structuredContent/failure/code")
            != Some(&json!("analysis_in_flight"))
        // #21903: the remedy names the tool to poll, not the refused one.
        || repeated.pointer("/result/structuredContent/failure/remedy/tool")
            != Some(&json!("ripr_workspace_status"))
    {
        return Err(format!(
            "a repeated refresh was not refused in flight: {repeated}"
        ));
    }

    // #20442: a request reusing the running refresh's id is refused without
    // running, under a null id so the refusal cannot settle the refresh; that
    // refresh still gets its own reply after the release below.
    session.send_raw(&tool_line(
        "held-refresh",
        "ripr_workspace_status",
        json!({}),
    )?)?;
    let duplicate = session.next_reply(timeout)?;
    if duplicate.get("id") != Some(&Value::Null)
        || duplicate.pointer("/error/code") != Some(&json!(-32600))
        || !duplicate
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.contains("\"held-refresh\" is already in flight"))
    {
        return Err(format!(
            "a reused in-flight id was not refused by name: {duplicate}"
        ));
    }
    // The id of an answered request is free again.
    for _ in 0..2 {
        let reused =
            session.call_tool("status-reused", "ripr_workspace_status", json!({}), timeout)?;
        structured_tool_success(&reused, "status under an answered id")?;
    }

    let status = session.call_tool("status-during", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "status during refresh")?;
    if status.pointer("/session/attempt_state") != Some(&json!("in_flight")) {
        return Err(format!(
            "status during a refresh is not in_flight: {status}"
        ));
    }
    if defaulted
        && (status
            .pointer("/session/current_desired_input/source")
            .is_some()
            || status.pointer("/session/last_completed_snapshot/source")
                != Some(&json!("worktree")))
    {
        return Err(format!(
            "status confused pending and captured sources: {status}"
        ));
    }
    let resource = session.call(
        "resource-during",
        "resources/read",
        json!({ "uri": "ripr://workspace/status" }),
        timeout,
    )?;
    if resource.pointer("/result/contents/0/uri") != Some(&json!("ripr://workspace/status")) {
        return Err(format!(
            "status resource was not answered during a refresh: {resource}"
        ));
    }
    // The one-trailing-slash spelling the server also serves is an observer.
    let slashed = session.call(
        "resource-slash-during",
        "resources/read",
        json!({ "uri": "ripr://workspace/status/" }),
        timeout,
    )?;
    if slashed.pointer("/result/contents/0/uri").is_none() {
        return Err(format!(
            "the trailing-slash status resource was not answered during a refresh: {slashed}"
        ));
    }
    let catalog = session.call("catalog-during", "tools/list", json!({}), timeout)?;
    if catalog.pointer("/result/tools/0/name").is_none() {
        return Err(format!(
            "tools/list was not answered during a refresh: {catalog}"
        ));
    }
    // #17790: a cancelled held read is dropped unanswered, and one held read
    // does not stop input: status and the catalog written behind it answer
    // while the refresh runs. Before the fix the status below never arrived
    // until the release (the cancelled read also kept the held slot).
    session.send_raw(&tool_line("list-cancelled", "ripr_list_gaps", json!({}))?)?;
    session.send_raw(&line(json!({
        "jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": { "requestId": "list-cancelled", "reason": "client timeout" }
    }))?)?;
    session.send_raw(&tool_line("list-behind", "ripr_list_gaps", json!({}))?)?;
    // A held read's id is in flight too (#20442).
    session.send_raw(&tool_line(
        "list-behind",
        "ripr_workspace_status",
        json!({}),
    )?)?;
    let duplicate = session.next_reply(timeout)?;
    if duplicate.get("id") != Some(&Value::Null)
        || duplicate.pointer("/error/code") != Some(&json!(-32600))
    {
        return Err(format!(
            "a reused held-read id was not refused: {duplicate}"
        ));
    }
    let beside = session.call_tool("status-behind", "ripr_workspace_status", json!({}), timeout)?;
    let beside = structured_tool_success(&beside, "status behind a held read")?;
    if beside.pointer("/session/attempt_state") != Some(&json!("in_flight")) {
        return Err(format!(
            "status behind a held read was not answered in flight: {beside}"
        ));
    }
    let catalog = session.call("catalog-behind", "tools/list", json!({}), timeout)?;
    if catalog.pointer("/result/tools/0/name").is_none() {
        return Err(format!(
            "tools/list behind a held read was not answered: {catalog}"
        ));
    }
    // The bound: a second held read stops input, so nothing behind it is
    // answered before the refresh ends.
    session.send_raw(&tool_line("list-behind-2", "ripr_list_gaps", json!({}))?)?;
    session.send_raw(&tool_line(
        "status-blocked",
        "ripr_workspace_status",
        json!({}),
    )?)?;
    if let Ok(early) = session.next_reply(Duration::from_millis(500)) {
        return Err(format!(
            "a reply arrived behind two held reads while the refresh was still held: {early}"
        ));
    }
    std::fs::write(control.join("release"), b"").map_err(|error| error.to_string())?;

    let refresh = session.next_reply(Duration::from_mins(3))?;
    if refresh.get("id") != Some(&json!("held-refresh")) {
        return Err(format!(
            "the refresh reply was not the first after release: {refresh}"
        ));
    }
    let refresh = structured_tool_success(&refresh, "held refresh")?;
    if defaulted
        && (refresh.get("requested_source") != Some(&json!("default"))
            || refresh.get("captured_source") != Some(&json!("worktree")))
    {
        return Err(format!(
            "the first caller lost its default worktree input: {refresh}"
        ));
    }
    let snapshot = refresh
        .pointer("/snapshot/snapshot_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the held refresh committed no snapshot: {refresh}"))?
        .to_owned();
    for held in ["list-behind", "list-behind-2"] {
        let list = session.next_reply(timeout)?;
        if list.get("id") != Some(&json!(held)) {
            return Err(format!(
                "the held read {held} was not answered in order: {list}"
            ));
        }
        let list = structured_tool_success(&list, "list behind refresh")?;
        if list.pointer("/snapshot_id") != Some(&json!(snapshot)) {
            return Err(format!(
                "the held read {held} did not bind {snapshot}: {list}"
            ));
        }
    }
    let after = session.next_reply(timeout)?;
    if after.get("id") != Some(&json!("status-blocked")) {
        return Err(format!(
            "the status behind the held reads was not last: {after}"
        ));
    }
    let after = structured_tool_success(&after, "status behind refresh")?;
    if after.pointer("/session/attempt_state") != Some(&json!("completed"))
        || after.pointer("/session/last_completed_snapshot/snapshot_id") != Some(&json!(snapshot))
    {
        return Err(format!(
            "status after the refresh is not completed on {snapshot}: {after}"
        ));
    }
    // The cancelled held read is never answered.
    if let Ok(late) = session.next_reply(Duration::from_millis(500)) {
        return Err(format!("a cancelled held read was answered: {late}"));
    }
    Ok(())
}

/// A successful raw-stdio discriminator, including actual continuation replay.
/// Dropping only the forwarded filter after validation must return excluded
/// subjects and fail these literal ID/count oracles. No synthetic snapshot is
/// injected and no WorkspaceSession method is called by this test.
#[test]
fn refreshed_gap_filters_narrow_real_stdio_and_replay_bound_continuation() -> Result<(), String> {
    const DISCOUNT: &str =
        "gap:rust:src/pricing.rs:discount:predicate_boundary:predicate:amount==threshold";
    const FEE: &str = "gap:rust:src/pricing.rs:fee:predicate_boundary:predicate:amount==threshold";
    const UNCOVERED: &str =
        "gap:rust:src/uncovered.rs:accepts:predicate_boundary:predicate:amount==threshold";
    const RETURN: &str =
        "gap:rust:src/uncovered.rs:accepts:return_value:return_value:amount>threshold";
    const PYTHON: &str =
        "gap:python:src/cart.py:accepts:predicate_boundary:predicate:amount>=threshold";
    let timeout = Duration::from_mins(1);
    let root = install_gap_filter_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let (binary, digest) = Observation::executable_custody(Path::new(env!("CARGO_BIN_EXE_ripr")))?;
    let fixture_tree =
        common::fixture_git::fixture_git_output(&root, &["rev-parse", "HEAD^{tree}"])?;
    eprintln!(
        "filter control fixture_tree={} binary={} sha256={digest}",
        fixture_tree.trim(),
        binary.display()
    );
    let mut session = SequentialStdio::spawn(&root)?;
    let discovery = session.call("discover-filters", "server/discover", json!({}), timeout)?;
    if discovery.get("result").is_none() {
        return Err(format!("discovery failed: {discovery}"));
    }
    let refresh = session.call_tool(
        "refresh-filters",
        "ripr_refresh",
        json!({}),
        Duration::from_mins(3),
    )?;
    let refresh = structured_tool_success(&refresh, "filter refresh")?;
    if refresh["attempt"]["state"] != "completed"
        || refresh["snapshot"]["outcome_kind"] != "complete_with_findings"
    {
        return Err(format!(
            "fixture must complete analysis before filter assertions: {refresh}"
        ));
    }
    let all = session.call_tool("all-gaps", "ripr_list_gaps", json!({}), timeout)?;
    let all = structured_tool_success(&all, "unfiltered list")?;
    let snapshot_id = all["snapshot_id"]
        .as_str()
        .ok_or("list omitted snapshot ID")?;
    let mut all_ids = vec![DISCOUNT, FEE, UNCOVERED, RETURN];
    let mut unready = vec![UNCOVERED, RETURN];
    if cfg!(feature = "lang-python") {
        all_ids.insert(0, PYTHON);
        unready.insert(0, PYTHON);
    }
    let selected = all_ids.len();
    check_filtered_gap_page(&all, &all_ids, selected, selected, snapshot_id)?;
    for item in all["items"].as_array().ok_or("list omitted items")? {
        let id = item["canonical_id"].as_str().ok_or("item omitted ID")?;
        let ready = [DISCOUNT, FEE].contains(&id);
        if item["repair_packet_ready"] != ready
            || item["repair_ineligibility"]
                != if ready {
                    Value::Null
                } else if id == PYTHON {
                    // #10718: the seam inventory covers Rust files only, so
                    // `ripr repair` resolves the Python item to no seam.
                    json!("seam_not_found")
                } else {
                    // #10718: the shared repair gate's cause (route not
                    // ready), not the producer-side fix-site gate.
                    json!("seam_gate_refused")
                }
            || item["class"] != if ready { "exposed" } else { "no_static_path" }
        {
            return Err(format!(
                "fixture lost distinct class/readiness subjects: {item}"
            ));
        }
        let gap = session.call_tool(
            "readiness",
            "ripr_get_gap",
            json!({"canonical_id": id, "snapshot_id": snapshot_id}),
            timeout,
        )?;
        let gap = structured_tool_success(&gap, "get gap readiness")?;
        if gap.pointer("/item/readiness/repair_packet_ready") != Some(&json!(ready)) {
            return Err(format!("summary and full-gap readiness disagree: {gap}"));
        }
    }

    // Frozen pre-feature v1 success schema, from a7ed66f6e. Its closed top
    // level rejects the two added fields even when they are called additive.
    let v1: Value = serde_json::from_str(include_str!("fixtures/mcp-gap-list-v1.schema.json"))
        .map_err(|error| error.to_string())?;
    let properties = v1["properties"]
        .as_object()
        .ok_or("v1 fixture omitted properties")?;
    let required = v1["required"]
        .as_array()
        .ok_or("v1 fixture omitted required")?;
    let accepts_v1_shape = |document: &Value| {
        document.as_object().is_some_and(|object| {
            object.keys().all(|key| properties.contains_key(key))
                && required
                    .iter()
                    .all(|key| key.as_str().is_some_and(|key| object.contains_key(key)))
        })
    };
    let mut legacy = all.clone();
    let legacy_object = legacy.as_object_mut().ok_or("list must be an object")?;
    // Strip every post-v1 field so the synthesized document is a true
    // v1-era envelope: v2 added `filtered`/`filters`, v3 added `outcome`.
    legacy_object.remove("filtered");
    legacy_object.remove("filters");
    legacy_object.remove("outcome");
    // v4 added the independently windowed omission disclosure (#9360).
    legacy_object.remove("omitted_page");
    legacy_object.insert("schema_version".into(), json!("ripr-mcp-gap-list-v1"));
    if v1["additionalProperties"] != false || !accepts_v1_shape(&legacy) || accepts_v1_shape(&all) {
        return Err(
            "strict v1 top-level closure must accept legacy keys and reject the extended envelope"
                .into(),
        );
    }

    let mut cases = vec![
        (json!({"file": "./src/pricing.rs"}), vec![DISCOUNT, FEE]),
        (json!({"file": "pricing.rs"}), vec![DISCOUNT, FEE]),
        (json!({"file": "src/uncovered.rs"}), vec![UNCOVERED, RETURN]),
        (json!({"class": "exposed"}), vec![DISCOUNT, FEE]),
        (json!({"class": "no_static_path"}), unready.clone()),
        (
            json!({"language": "rust"}),
            vec![DISCOUNT, FEE, UNCOVERED, RETURN],
        ),
        (json!({"repair_ready": true}), vec![DISCOUNT, FEE]),
        (json!({"repair_ready": false}), unready),
        (
            json!({"file": "src/pricing.rs", "class": "exposed", "language": "rust", "repair_ready": true}),
            vec![DISCOUNT, FEE],
        ),
        (
            json!({"file": "src/pricing.rs", "class": "no_static_path"}),
            vec![],
        ),
        // An unknown language wire string is Invalid Params, pinned by
        // `json_rpc_rejections_are_answered_with_spec_codes_and_the_session_survives`.
        (json!({"language": "typescript"}), vec![]),
        (json!({"file": "missing.rs"}), vec![]),
    ];
    if cfg!(feature = "lang-python") {
        cases.push((json!({"language": "python"}), vec![PYTHON]));
    }
    for (arguments, expected) in cases {
        let reply = session.call_tool("filtered", "ripr_list_gaps", arguments.clone(), timeout)?;
        let document = structured_tool_success(&reply, "filtered list")?;
        check_filtered_gap_page(&document, &expected, selected, expected.len(), snapshot_id)?;
        for field in ["file", "class", "language", "repair_ready"] {
            if document["filters"][field] != arguments[field] {
                return Err(format!("filter echo lost {field}: {document}"));
            }
        }
        if document["page"]["has_more"] != false || document["page"]["next_offset"] != Value::Null {
            return Err(format!(
                "complete filtered page must close its window: {document}"
            ));
        }
    }
    // An agent usually holds the absolute path its editor gave it. Under the
    // root it narrows exactly as the relative spelling does and the echo
    // names the relative form the server applied; outside the root it is
    // refused instead of answering with an empty page that reads like "no
    // gaps in that file".
    let canonical_root = std::fs::canonicalize(&root).map_err(|error| error.to_string())?;
    let absolute = canonical_root.join("src").join("pricing.rs");
    let absolute = absolute.to_str().ok_or("fixture root is not UTF-8")?;
    let reply = session.call_tool(
        "filtered-absolute",
        "ripr_list_gaps",
        json!({"file": absolute}),
        timeout,
    )?;
    let document = structured_tool_success(&reply, "absolute file filter")?;
    check_filtered_gap_page(&document, &[DISCOUNT, FEE], selected, 2, snapshot_id)?;
    if document["filters"]["file"] != json!("src/pricing.rs") {
        return Err(format!(
            "absolute filter must echo the applied relative path: {document}"
        ));
    }
    let outside = canonical_root
        .parent()
        .ok_or("fixture root has no parent")?
        .join("ripr-mcp-outside-root")
        .join("src")
        .join("pricing.rs");
    let outside = outside.to_str().ok_or("fixture root is not UTF-8")?;
    let reply = session.call_tool(
        "filtered-outside",
        "ripr_list_gaps",
        json!({"file": outside}),
        timeout,
    )?;
    require_invalid_argument(&reply, "absolute file filter outside the root")?;
    let detail = reply
        .pointer("/result/structuredContent/failure/detail")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !detail.contains("relative to the repository root") || detail.contains(outside) {
        return Err(format!(
            "outside-root refusal must name the relative form and echo no host path: {reply}"
        ));
    }
    let first_args = json!({"file":"src/pricing.rs", "class":"exposed", "language":"rust", "repair_ready":true, "limit":1, "snapshot_id":snapshot_id});
    let first = session.call_tool("filtered-first", "ripr_list_gaps", first_args, timeout)?;
    let first = structured_tool_success(&first, "first filtered page")?;
    check_filtered_gap_page(&first, &[DISCOUNT], selected, 2, snapshot_id)?;
    let next = first
        .pointer("/continuation/next_page")
        .ok_or("first page omitted bound continuation")?;
    let expected_args = json!({"snapshot_id":snapshot_id, "offset":1, "limit":1, "file":"src/pricing.rs", "class":"exposed", "language":"rust", "repair_ready":true});
    if first["page"]
        != json!({"offset":0, "limit":1, "returned":1, "has_more":true, "next_offset":1})
        || next["tool"] != "ripr_list_gaps"
        || next["arguments"] != expected_args
    {
        return Err(format!(
            "filtered continuation lost its exact window/binding: {first}"
        ));
    }
    let next_tool = next["tool"].as_str().ok_or("continuation omitted tool")?;
    let replay = session.call_tool(
        "filtered-replay",
        next_tool,
        next["arguments"].clone(),
        timeout,
    )?;
    let replay = structured_tool_success(&replay, "replayed filtered page")?;
    check_filtered_gap_page(&replay, &[FEE], selected, 2, snapshot_id)?;
    if replay["page"]
        != json!({"offset":1, "limit":1, "returned":1, "has_more":false, "next_offset":null})
        || replay.pointer("/continuation/next_page").is_some()
    {
        return Err(format!(
            "filtered replay must finish exactly once: {replay}"
        ));
    }
    let status = session.call_tool("filter-status", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "status after filters")?;
    if status.pointer("/session/last_completed_snapshot/snapshot_id") != Some(&json!(snapshot_id)) {
        return Err(format!(
            "filter reads changed the completed snapshot: {status}"
        ));
    }
    // #6475: the status session serves the producer's per-language
    // completeness. Rust (and Python when compiled and enabled) each ran
    // and produced gaps, so each row is literally `complete`.
    let expected_languages = if cfg!(feature = "lang-python") {
        json!([
            {"language": "python", "status": "complete"},
            {"language": "rust", "status": "complete"}
        ])
    } else {
        json!([{"language": "rust", "status": "complete"}])
    };
    if status.pointer("/session/language_completeness") != Some(&expected_languages) {
        return Err(format!(
            "status must serve per-language completeness from the producer view: {status}"
        ));
    }
    // The status resource renders the same session block.
    let resource = read_resource_document(
        &mut session,
        "filter-status-resource",
        "ripr://workspace/status",
        timeout,
    )?;
    if resource.pointer("/session/language_completeness") != Some(&expected_languages) {
        return Err(format!(
            "the status resource must carry the same per-language completeness: {resource}"
        ));
    }
    // A different committed input replaces the snapshot. Replay the actual
    // old continuation unchanged; no fabricated stale identity is supplied.
    std::fs::write(
        root.join("src/uncovered.rs"),
        "pub fn accepts(amount: i32, threshold: i32) -> bool {\n    amount < threshold\n}\n",
    )
    .map_err(|error| error.to_string())?;
    commit_fixture(&root, "replace uncovered predicate")?;
    let replaced = session.call_tool(
        "replace-refresh",
        "ripr_refresh",
        json!({}),
        Duration::from_mins(3),
    )?;
    let replaced = structured_tool_success(&replaced, "replacement refresh")?;
    if replaced["attempt"]["state"] != "completed"
        || replaced["snapshot"]["snapshot_id"] == snapshot_id
    {
        return Err(format!(
            "changed committed input must replace the snapshot: {replaced}"
        ));
    }
    let stale = session.call_tool(
        "stale-replay",
        next_tool,
        next["arguments"].clone(),
        timeout,
    )?;
    if stale.pointer("/result/isError") != Some(&json!(true))
        || stale.pointer("/result/structuredContent/failure/code") != Some(&json!("stale_snapshot"))
    {
        return Err(format!(
            "old generated continuation must fail stale: {stale}"
        ));
    }
    Ok(())
}

fn structured_tool_success(reply: &Value, context: &str) -> Result<Value, String> {
    let result = reply
        .get("result")
        .ok_or_else(|| format!("{context} lost its result: {reply}"))?;
    // A refresh document whose attempt failed is data (the typed failure and
    // the last-known-good snapshot) AND an error on the wire: `isError` must
    // be true exactly then (#11571). Every other success must be isError:false.
    let failed_refresh = result.pointer("/structuredContent/attempt/state")
        == Some(&json!("failed"))
        && result.pointer("/structuredContent/schema_version")
            == Some(&json!("ripr-mcp-refresh-v1"));
    let is_error = result
        .pointer("/isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if is_error != failed_refresh {
        return Err(format!(
            "{context} returned an error instead of a card (or a failed refresh was not isError): {result}"
        ));
    }
    result
        .get("structuredContent")
        .cloned()
        .ok_or_else(|| format!("{context} omitted structuredContent: {result}"))
}

/// The `ripr_prepare_repair` contract: a result is an error exactly when it
/// created no transaction. Returns the structured document either way, after
/// pinning that `isError` agrees with `repair_packet_ready` and `attempt`.
fn structured_prepare_document(reply: &Value, context: &str) -> Result<Value, String> {
    let result = reply
        .get("result")
        .ok_or_else(|| format!("{context} lost its result: {reply}"))?;
    let document = result
        .get("structuredContent")
        .cloned()
        .ok_or_else(|| format!("{context} omitted structuredContent: {result}"))?;
    let is_error = result
        .pointer("/isError")
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{context} omitted isError: {result}"))?;
    if document.pointer("/failure").is_some() {
        return Err(format!("{context} returned a typed failure: {document}"));
    }
    let ready = document["repair_packet_ready"] == true;
    if is_error == ready || ready == document["attempt"].is_null() {
        return Err(format!(
            "{context}: isError={is_error} must be the opposite of repair_packet_ready={ready} and attempt must exist exactly when ready: {document}"
        ));
    }
    if !ready && document["next"]["kind"].as_str().is_none() {
        return Err(format!(
            "{context}: a refusal must carry a machine-readable next.kind: {document}"
        ));
    }
    Ok(document)
}

#[cfg(feature = "lang-rust")]
fn advertised_prepare_schema(catalog: &Value) -> Result<Value, String> {
    catalog
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .and_then(|tools| {
            tools
                .iter()
                .find(|tool| tool["name"] == "ripr_prepare_repair")
        })
        .and_then(|tool| tool.get("outputSchema"))
        .cloned()
        .ok_or_else(|| format!("tools/list omitted the prepare output schema: {catalog}"))
}

/// #13351: inspect the advertised closed top-level fields and the nullable
/// inline-module boundary against real producer documents. This targeted
/// contract oracle is not a general JSON Schema validator.
#[cfg(feature = "lang-rust")]
fn check_prepare_schema_fields(schema: &Value, document: &Value) -> Result<(), String> {
    let branches = schema["oneOf"]
        .as_array()
        .filter(|branches| branches.len() == 2)
        .ok_or("prepare schema must retain packet and typed-failure branches")?;
    let failure = document.get("failure").is_some();
    let branch = &branches[if failure { 1 } else { 0 }];
    if branch["type"] != "object" || branch["additionalProperties"] != false {
        return Err("prepare output branches must remain closed objects".into());
    }
    let properties = branch["properties"]
        .as_object()
        .ok_or("prepare schema omitted properties")?;
    let required = branch["required"]
        .as_array()
        .ok_or("prepare schema omitted required fields")?;
    let object = document
        .as_object()
        .ok_or("prepare document is not an object")?;
    let closed_shape = |declared: &serde_json::Map<String, Value>| {
        object.keys().all(|key| declared.contains_key(key))
            && required
                .iter()
                .all(|key| key.as_str().is_some_and(|key| object.contains_key(key)))
    };
    if !closed_shape(properties)
        || branch.pointer("/properties/schema_version/const") != document.get("schema_version")
    {
        return Err(format!(
            "prepare output schema does not admit the emitted fields/version: {document}"
        ));
    }
    if failure {
        return Ok(());
    }
    let expected_inline = json!({
        "type": ["object", "null"],
        "properties": {
            "file": { "type": "string" },
            "module": { "type": "string" },
            "boundary": { "type": "string" }
        },
        "required": ["file", "module", "boundary"],
        "additionalProperties": false
    });
    if properties.get("inline_test_module") != Some(&expected_inline)
        || required.iter().any(|key| key == "inline_test_module")
    {
        return Err("inline_test_module must be an optional nullable closed object".into());
    }
    let boundary = document.get("inline_test_module");
    if boundary.is_none() && document["repair_packet_ready"] == true {
        return Err("a ready packet must retain its emitted inline_test_module field".into());
    }
    if let Some(module) = boundary.and_then(Value::as_object) {
        if module.len() != 3
            || ["file", "module", "boundary"]
                .iter()
                .any(|key| module.get(*key).and_then(Value::as_str).is_none())
        {
            return Err(format!(
                "inline module boundary lost its three string fields: {document}"
            ));
        }
    } else if boundary.is_some_and(|value| !value.is_null()) {
        return Err(format!(
            "inline module boundary must be null or an object: {document}"
        ));
    }
    if boundary.is_some() {
        // Removing only the declaration reproduces the observed bad
        // advertisement while preserving this actual null/object packet.
        let mut undeclared = properties.clone();
        undeclared.remove("inline_test_module");
        if closed_shape(&undeclared) {
            return Err("the undeclared-field control accepted a real prepared packet".into());
        }
    }
    Ok(())
}

/// Keep the wording tied to actual input selection: on the same dirty fixture
/// an explicit committed MCP refresh is committed-only with scope disclosure,
/// and an omitted source reads the saved edits like the CLI default (#13096).
#[cfg(feature = "lang-rust")]
#[test]
fn dirty_tree_cli_and_mcp_share_the_default_input() -> Result<(), String> {
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    commit_fixture(&root, "ignore generated analysis artifacts")?;
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    let committed_diff = common::fixture_git::fixture_git_output(&root, &["diff", "main...HEAD"])?;
    if !committed_diff.trim().is_empty() {
        return Err("fixture must have an empty committed default-branch diff".to_string());
    }
    let source = root.join("src/lib.rs");
    let committed = std::fs::read_to_string(&source).map_err(|error| error.to_string())?;
    std::fs::write(&source, committed.replace("amount - 10", "amount - 20"))
        .map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    std::fs::write(
        &source,
        committed.replace("amount - 10", "amount - 20").replace(
            "amount > discount_threshold",
            "amount >= discount_threshold",
        ),
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/untracked.rs"),
        "pub fn untracked() -> i32 { 42 }\n",
    )
    .map_err(|error| error.to_string())?;
    let before = common::fixture_git::fixture_git_output(&root, &["status", "--porcelain"])?;
    if !before.contains("MM src/lib.rs") || !before.contains("?? src/untracked.rs") {
        return Err(format!(
            "fixture lost staged/unstaged/untracked subjects: {before}"
        ));
    }
    let before_head = common::fixture_git::fixture_git_output(&root, &["rev-parse", "HEAD"])?;
    let before_diff =
        common::fixture_git::fixture_git_output(&root, &["diff", "--binary", "HEAD"])?;
    let before_index =
        common::fixture_git::fixture_git_output(&root, &["diff", "--cached", "--binary"])?;
    let before_untracked =
        std::fs::read(root.join("src/untracked.rs")).map_err(|error| error.to_string())?;
    let check = |committed_only: bool| -> Result<Value, String> {
        let mut command = worktree_ripr();
        command
            .args(["check", "--format", "json", "--root"])
            .arg(&root);
        if committed_only {
            command.arg("--committed");
        }
        let output = command.output().map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "check failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
    };
    let live = check(false)?;
    if live.pointer("/head/source").and_then(Value::as_str) != Some("working_tree")
        || live
            .get("findings")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    {
        return Err(format!(
            "dirty default CLI must analyze real findings: {live}"
        ));
    }
    let committed_cli = check(true)?;
    if committed_cli
        .get("findings")
        .and_then(Value::as_array)
        .is_none_or(|items| !items.is_empty())
        || committed_cli.get("unanalyzed_working_tree") != Some(&json!(true))
    {
        return Err(format!(
            "--committed must exclude dirty edits and disclose them: {committed_cli}"
        ));
    }
    let mut session = SequentialStdio::spawn(&root)?;
    let timeout = Duration::from_mins(1);
    session.call("discover", "server/discover", json!({}), timeout)?;
    let refresh = session.call_tool(
        "refresh",
        "ripr_refresh",
        json!({ "source": "committed" }),
        timeout,
    )?;
    let refresh = structured_tool_success(&refresh, "ripr_refresh")?;
    if refresh.pointer("/attempt/state").and_then(Value::as_str) != Some("completed")
        || refresh
            .pointer("/snapshot/outcome_kind")
            .and_then(Value::as_str)
            != Some("no_scope")
        || refresh
            .pointer("/snapshot/total_items")
            .and_then(Value::as_u64)
            != Some(0)
        || refresh.pointer("/scope/analyzed").and_then(Value::as_str)
            != Some("committed default-branch diff")
        || refresh
            .pointer("/scope/untracked_edits/total")
            .and_then(Value::as_u64)
            != Some(1)
    {
        return Err(format!(
            "MCP must retain committed-only no_scope with dirty disclosure: {refresh}"
        ));
    }
    let status = session.call_tool("status", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "ripr_workspace_status")?;
    if status.pointer("/session/scope") != refresh.get("scope") {
        return Err(format!("status lost refresh scope disclosure: {status}"));
    }
    // #13280: the list that follows the empty committed refresh must say
    // nothing was analyzed, in the same snapshot, with literal wire output.
    let listed = session.call_tool("list-empty", "ripr_list_gaps", json!({}), timeout)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    if listed.pointer("/outcome/kind").and_then(Value::as_str) != Some("no_scope")
        || listed.pointer("/total").and_then(Value::as_u64) != Some(0)
        || listed.pointer("/outcome/analysis_status") != Some(&json!("not_analyzed"))
        || listed.pointer("/outcome/clean") != Some(&json!(false))
        || listed.pointer("/snapshot_id") != refresh.pointer("/snapshot/snapshot_id")
    {
        return Err(format!(
            "an empty committed list must say not_analyzed on the same snapshot: {listed}"
        ));
    }
    // #13096: with no `source`, MCP makes the CLI's default choice on the
    // same dirty tree: the saved tracked edits, with the CLI's findings.
    let defaulted = session.call_tool("refresh-default", "ripr_refresh", json!({}), timeout)?;
    let defaulted = structured_tool_success(&defaulted, "ripr_refresh")?;
    let live_count = live
        .get("findings")
        .and_then(Value::as_array)
        .map(Vec::len)
        .ok_or("CLI default output lost findings")?;
    if defaulted.get("requested_source") != Some(&json!("default"))
        || defaulted.get("captured_source") != Some(&json!("worktree"))
        || defaulted
            .pointer("/snapshot/finding_count")
            .and_then(Value::as_u64)
            != u64::try_from(live_count).ok()
    {
        return Err(format!(
            "an omitted source must read the dirty tree like the CLI default ({live_count} findings): {defaulted}"
        ));
    }
    drop(session);
    let after = common::fixture_git::fixture_git_output(&root, &["status", "--porcelain"])?;
    let after_head = common::fixture_git::fixture_git_output(&root, &["rev-parse", "HEAD"])?;
    let after_diff = common::fixture_git::fixture_git_output(&root, &["diff", "--binary", "HEAD"])?;
    let after_index =
        common::fixture_git::fixture_git_output(&root, &["diff", "--cached", "--binary"])?;
    let after_untracked =
        std::fs::read(root.join("src/untracked.rs")).map_err(|error| error.to_string())?;
    if before != after
        || before_head != after_head
        || before_diff != after_diff
        || before_index != after_index
        || before_untracked != after_untracked
    {
        return Err(format!(
            "analysis changed the dirty fixture: before={before:?}, after={after:?}"
        ));
    }
    Ok(())
}

/// Presentation-only command displays bind the portable `.` on MCP and the
/// selected checkout on the CLI (#3999). They never enter `repair_card_id`.
fn blank_presentation_displays(card: &mut Value) {
    if let Some(display) = card.pointer_mut("/next_action/display") {
        *display = json!("");
    }
    if let Some(display) = card.pointer_mut("/canonical_next_action/command/display") {
        *display = json!("");
    }
}

fn run_cli_agent_card(root: &Path, seam_id: &str) -> Result<Value, String> {
    let output = worktree_ripr()
        .args([
            "agent",
            "card",
            "--root",
            &root.display().to_string(),
            "--seam-id",
            seam_id,
            "--json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr agent card: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr agent card failed for seam {seam_id}: status {:?}\nstdout:\n{}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr agent card stdout is not JSON: {error}: {}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

/// After refresh on the B4 repair-ready fixture, `ripr_get_repair_card`
/// must ship `ripr-mcp-repair-card-v1` whose inner card matches
/// `ripr agent card` for the same seam. A wrong schema, an error instead
/// of a card, or a diverging card fails this control (#7144).
#[test]
fn get_repair_card_after_refresh_matches_cli_agent_card() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;

    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    let refresh = structured_tool_success(&refresh, "ripr_refresh")?;
    if refresh
        .pointer("/snapshot/finding_count")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        == 0
    {
        return Err(format!(
            "B4 refresh must yield a gap before the card success path can run: {refresh}"
        ));
    }

    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("ripr_list_gaps omitted items: {list}"))?;
    let canonical_id = items
        .iter()
        .find(|item| {
            item.pointer("/file")
                .and_then(Value::as_str)
                // Exact: the served file is the plain workspace-relative path,
                // never `./src/lib.rs` (#15645).
                .is_some_and(|file| file == "src/lib.rs")
        })
        .and_then(|item| item.pointer("/canonical_id").and_then(Value::as_str))
        .ok_or_else(|| format!("B4 list_gaps has no exact src/lib.rs item: {list}"))?
        .to_string();

    let card_reply = session.call_tool(
        "card",
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    drop(session);
    let document = structured_tool_success(&card_reply, "ripr_get_repair_card")?;
    if document.pointer("/schema_version").and_then(Value::as_str)
        != Some("ripr-mcp-repair-card-v1")
    {
        return Err(format!(
            "repair-card success path lost schema ripr-mcp-repair-card-v1: {document}"
        ));
    }
    let mcp_card = document
        .get("card")
        .cloned()
        .ok_or_else(|| format!("repair-card document omitted card: {document}"))?;
    let repair_card_id = mcp_card
        .pointer("/repair_card_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("repair-card success path omitted repair_card_id: {mcp_card}"))?;
    let seam_id = mcp_card
        .pointer("/subject/seam_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("repair-card success path omitted subject.seam_id: {mcp_card}"))?;

    let cli_card = run_cli_agent_card(&root, seam_id)?;
    if cli_card.pointer("/schema_version").and_then(Value::as_str) != Some("repair_card.v1") {
        return Err(format!("ripr agent card lost repair_card.v1: {cli_card}"));
    }
    // #8638: one gap id scheme across surfaces. The card reports the readable
    // id `ripr_list_gaps` returned (the id agents pass back), on both the MCP
    // and CLI cards; the old seam-side content hash rides additively under
    // `seam_content_gap_id` and is never what a gap tool accepts.
    for (surface, card) in [("MCP", &mcp_card), ("CLI", &cli_card)] {
        let card_gap_id = card
            .pointer("/subject/canonical_gap_id")
            .and_then(Value::as_str);
        if card_gap_id != Some(canonical_id.as_str()) {
            return Err(format!(
                "{surface} card subject.canonical_gap_id {card_gap_id:?} != ripr_list_gaps canonical_id {canonical_id}"
            ));
        }
        let legacy = card
            .pointer("/subject/seam_content_gap_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let is_hash_id = legacy
            .strip_prefix("gap:")
            .is_some_and(|hash| hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit()));
        if !is_hash_id || legacy == canonical_id {
            return Err(format!(
                "{surface} card lost the additive seam_content_gap_id hash: {legacy:?}"
            ));
        }
    }
    if cli_card.pointer("/repair_card_id").and_then(Value::as_str) != Some(repair_card_id) {
        return Err(format!(
            "MCP card diverged from `ripr agent card` identity: mcp={repair_card_id} cli={}",
            cli_card.pointer("/repair_card_id").unwrap_or(&Value::Null)
        ));
    }
    let mut mcp_compared = mcp_card;
    let mut cli_compared = cli_card;
    blank_presentation_displays(&mut mcp_compared);
    blank_presentation_displays(&mut cli_compared);
    if mcp_compared != cli_compared {
        return Err(format!(
            "MCP card diverged from `ripr agent card` after blanking presentation displays:\nmcp={mcp_compared}\ncli={cli_compared}"
        ));
    }
    Ok(())
}

/// #8638 review (Devin): a changed `let _ = amount >= limit;` keys the
/// finding's gap id from the whole changed line, while the seam keeps only the
/// parser expression. The card must report the bound finding's own id, so for
/// every listed item the card's `subject.canonical_gap_id` equals the
/// `ripr_list_gaps` and `ripr_get_gap` id, on a `let _ =` predicate shape.
#[test]
fn card_gap_id_equals_list_and_get_gap_id_for_let_underscore_predicate() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn gate(amount: i32, limit: i32) -> bool {\n    let _ = amount >= limit;\n    true\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "use mcp_journey_fixture::gate;\n\n#[test]\nfn gate_runs() {\n    assert!(gate(1, 2));\n}\n",
    )
    .map_err(|error| error.to_string())?;
    commit_fixture(&root, "let underscore predicate")?;
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("ripr_list_gaps omitted items: {list}"))?;
    let mut compared = 0_usize;
    for (index, item) in items.iter().enumerate() {
        let listed = item
            .pointer("/canonical_id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("list item omitted canonical_id: {item}"))?;
        let get = session.call_tool(
            &format!("get-{index}"),
            "ripr_get_gap",
            json!({ "canonical_id": listed }),
            REPLY_TIMEOUT,
        )?;
        let get = structured_tool_success(&get, "ripr_get_gap")?;
        let got = get
            .pointer("/item/canonical_id")
            .or_else(|| get.pointer("/canonical_id"))
            .and_then(Value::as_str)
            .ok_or_else(|| format!("ripr_get_gap omitted canonical_id: {get}"))?;
        if got != listed {
            return Err(format!("get_gap id {got} != list id {listed}"));
        }
        let card = session.call_tool(
            &format!("card-{index}"),
            "ripr_get_repair_card",
            json!({ "canonical_id": listed }),
            REPLY_TIMEOUT,
        )?;
        let Ok(card) = structured_tool_success(&card, "ripr_get_repair_card") else {
            continue;
        };
        let card_id = card
            .pointer("/card/subject/canonical_gap_id")
            .and_then(Value::as_str);
        if card_id != Some(listed) {
            return Err(format!(
                "card subject.canonical_gap_id {card_id:?} != list/get id {listed}"
            ));
        }
        compared += 1;
    }
    drop(session);
    if compared == 0 {
        return Err(format!(
            "no listed item produced a card for the let-underscore shape: {list}"
        ));
    }
    if !items.iter().any(|item| {
        item.pointer("/canonical_id")
            .and_then(Value::as_str)
            .is_some_and(|id| id.contains("let_"))
    }) {
        return Err(format!(
            "fixture lost the whole-line (`let_`) finding id shape: {list}"
        ));
    }
    Ok(())
}

fn read_resource_document(
    session: &mut SequentialStdio,
    id: &str,
    uri: &str,
    timeout: Duration,
) -> Result<Value, String> {
    let reply = session.call(id, "resources/read", json!({ "uri": uri }), timeout)?;
    let text = reply
        .pointer("/result/contents/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("resource {uri} omitted JSON text: {reply}"))?;
    serde_json::from_str(text)
        .map_err(|error| format!("resource {uri} text is not JSON: {error}: {text}"))
}

/// An unknown `class` token used to narrow to an empty page that read like
/// "no such gaps". It is now an `invalid_argument` tool failure naming the vocabulary, while every
/// real wire token still passes validation (before or after a refresh).
#[test]
fn list_gaps_rejects_unknown_class_tokens_with_the_vocabulary() -> Result<(), String> {
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    for bad in ["weak", "Exposed", "bogus"] {
        let reply = session.call_tool(
            "bad-class",
            "ripr_list_gaps",
            json!({ "class": bad }),
            REPLY_TIMEOUT,
        )?;
        require_invalid_argument(&reply, &format!("class {bad:?}"))?;
        let message = reply
            .pointer("/result/structuredContent/failure/detail")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !message.contains("weakly_exposed")
            || reply
                .pointer("/result/structuredContent/failure/data/allowed")
                .and_then(Value::as_array)
                .is_none_or(|allowed| !allowed.contains(&json!("weakly_exposed")))
        {
            return Err(format!("class {bad:?} must name the vocabulary: {reply}"));
        }
    }
    let refresh = session.call_tool("refresh-class", "ripr_refresh", json!({}), REPLY_TIMEOUT)?;
    let refresh = structured_tool_success(&refresh, "class refresh")?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("fixture must complete analysis: {refresh}"));
    }
    let all = session.call_tool("all-class", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let all = structured_tool_success(&all, "unfiltered class list")?;
    let items = all["items"].as_array().ok_or("list omitted items")?;
    if items.is_empty() {
        return Err("fixture must expose a nonempty selection".into());
    }
    for good in ["exposed", "weakly_exposed", "static_unknown"] {
        let reply = session.call_tool(
            "good-class",
            "ripr_list_gaps",
            json!({ "class": good }),
            REPLY_TIMEOUT,
        )?;
        let document = structured_tool_success(&reply, "valid class list")?;
        let kept = document["items"].as_array().ok_or("list omitted items")?;
        let expected = items.iter().filter(|item| item["class"] == good).count();
        if kept.len() != expected
            || document["filtered"] != json!(expected)
            || kept.iter().any(|item| item["class"] != good)
            || document["filters"]["class"] != good
        {
            return Err(format!(
                "class {good:?} must keep exactly its {expected} gaps: {document}"
            ));
        }
    }
    Ok(())
}

/// The invalid-argument detail echoes the caller's class token; it must stay
/// bounded (a near-cap or escape-heavy token must not push the failure past the
/// writer's 128 KiB response cap and turn it into -32603) and correlated.
#[test]
fn list_gaps_bounds_the_echoed_unknown_class_token() -> Result<(), String> {
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    for (label, token) in [
        ("near-cap", "x".repeat(130_000)),
        ("escape-heavy", "\u{1}\"\\".repeat(22_000)),
        ("multibyte", "\u{1f600}".repeat(30_000)),
    ] {
        let id = format!("big-class-{label}");
        let reply = session.call_tool(
            &id,
            "ripr_list_gaps",
            json!({ "class": token }),
            REPLY_TIMEOUT,
        )?;
        let bytes = serde_json::to_vec(&reply)
            .map_err(|error| error.to_string())?
            .len();
        require_invalid_argument(&reply, &format!("{label} class"))?;
        let message = reply
            .pointer("/result/structuredContent/failure/detail")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if reply.get("id") != Some(&json!(id))
            || !message.contains("weakly_exposed")
            || bytes > 8 * 1024
        {
            return Err(format!(
                "{label} class must be a bounded correlated invalid_argument failure (bytes={bytes}): id={:?}",
                reply.get("id")
            ));
        }
    }
    Ok(())
}

/// #13154: an unknown key can fit the input cap while its diagnostic would
/// exceed the output cap. Both lifecycles must retain typed recovery, then
/// answer a valid call without having started analysis.
#[test]
fn unknown_argument_names_stay_typed_bounded_and_recover() -> Result<(), String> {
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = workspace_root()?;
    for legacy in [false, true] {
        let mut session = SequentialStdio::spawn(&root)?;
        if legacy {
            let initialized = session.raw_exchange(
                &line(json!({
                    "jsonrpc": "2.0", "id": "setup", "method": "initialize",
                    "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                        "clientInfo": {"name": "argument-name-control", "version": "1"}}
                }))?,
                REPLY_TIMEOUT,
            )?;
            if initialized.pointer("/result/protocolVersion") != Some(&json!("2025-11-25")) {
                return Err(format!("legacy initialization failed: {initialized}"));
            }
            session.send_raw(&line(json!({
                "jsonrpc": "2.0", "method": "notifications/initialized"
            }))?)?;
        }
        // The modern connection deliberately starts with tools/call plus
        // inline metadata, without initialize or server/discover.
        for (label, name, preview) in [
            ("ascii", "x".repeat(150_000), "x".repeat(128)),
            (
                "escaped",
                "\u{1}\"\\".repeat(22_000),
                format!("{}\u{1}\"", "\u{1}\"\\".repeat(42)),
            ),
            ("unicode", "😀".repeat(40_000), "😀".repeat(128)),
        ] {
            let name_bytes = name.len();
            let encoded_name = serde_json::to_vec(&name).map_err(|error| error.to_string())?;
            if encoded_name.len() <= 128 * 1024 {
                return Err(format!("{label} control does not exceed the output cap"));
            }
            let id = json!(format!("unknown-key-\"\\\n雪-{label}"));
            let mut params = json!({
                "name": "ripr_refresh", "arguments": { name: true }
            });
            if !legacy {
                params["_meta"] = current_meta();
            }
            let request = line(json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params
            }))?;
            if request.len() > 256 * 1024 {
                return Err(format!("{label} control exceeds the input cap"));
            }
            let reply = session.raw_exchange(&request, REPLY_TIMEOUT)?;
            require_invalid_argument(&reply, label)?;
            let bytes = serde_json::to_vec(&reply)
                .map_err(|error| error.to_string())?
                .len();
            let data = reply
                .pointer("/result/structuredContent/failure/data")
                .ok_or("typed failure omitted data")?;
            if reply.get("id") != Some(&id)
                || bytes > 8 * 1024
                || data["argument_truncated"] != json!(true)
                || data["argument_bytes"] != json!(name_bytes)
                || data["argument"] != json!(preview)
                || data["allowed"] != json!(["base", "source"])
            {
                return Err(format!(
                    "{label} legacy={legacy} lost bounded correlated recovery (bytes={bytes}): {reply}"
                ));
            }
            let recovery_id = json!(format!("recovered-{label}"));
            let mut params = json!({"name": "ripr_workspace_status", "arguments": {}});
            if !legacy {
                params["_meta"] = current_meta();
            }
            let recovered = session.raw_exchange(
                &line(json!({
                    "jsonrpc": "2.0", "id": recovery_id, "method": "tools/call", "params": params
                }))?,
                REPLY_TIMEOUT,
            )?;
            let document = structured_tool_success(&recovered, "status after unknown key")?;
            if recovered.get("id") != Some(&recovery_id)
                || document.pointer("/session/attempt_state") != Some(&json!("no_snapshot"))
            {
                return Err(format!(
                    "unknown argument must not start analysis: {recovered}"
                ));
            }
        }
    }
    Ok(())
}

/// #13220: an admitted unknown method must keep its protocol category even
/// when echoing the complete name would exceed the response cap.
#[test]
fn unknown_method_names_stay_bounded_and_recover() -> Result<(), String> {
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = workspace_root()?;
    for legacy in [false, true] {
        let mut session = SequentialStdio::spawn(&root)?;
        if legacy {
            let initialized = session.raw_exchange(
                &line(json!({
                    "jsonrpc": "2.0", "id": "setup", "method": "initialize",
                    "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                        "clientInfo": {"name": "method-name-control", "version": "1"}}
                }))?,
                REPLY_TIMEOUT,
            )?;
            if initialized.pointer("/result/protocolVersion") != Some(&json!("2025-11-25")) {
                return Err(format!("legacy initialization failed: {initialized}"));
            }
            session.send_raw(&line(json!({
                "jsonrpc": "2.0", "method": "notifications/initialized"
            }))?)?;
        }
        // The modern session starts with an unknown method plus valid inline
        // metadata, without initialize or server/discover.
        for (label, method, preview) in [
            ("ascii", "x".repeat(150_000), "x".repeat(128)),
            (
                "escaped",
                "\u{1}\"\\".repeat(22_000),
                format!("{}\u{1}\"", "\u{1}\"\\".repeat(42)),
            ),
            ("unicode", "😀".repeat(40_000), "😀".repeat(128)),
            (
                "known-prefix",
                format!("tools/list{}", "x".repeat(150_000)),
                format!("tools/list{}", "x".repeat(118)),
            ),
        ] {
            let method_bytes = method.len();
            let encoded_method = serde_json::to_vec(&method).map_err(|error| error.to_string())?;
            if encoded_method.len() <= 128 * 1024 {
                return Err(format!("{label} control does not exceed the output cap"));
            }
            let id = json!(format!("unknown-method-\"\\\n雪-{label}"));
            let params = if legacy {
                json!({})
            } else {
                json!({"_meta": current_meta()})
            };
            let request = line(json!({
                "jsonrpc": "2.0", "id": id, "method": method, "params": params
            }))?;
            if request.len() > 256 * 1024 {
                return Err(format!("{label} control exceeds the input cap"));
            }
            let reply = session.raw_exchange(&request, REPLY_TIMEOUT)?;
            let bytes = serde_json::to_vec(&reply)
                .map_err(|error| error.to_string())?
                .len();
            if reply.get("id") != Some(&id)
                || reply.get("result").is_some()
                || reply.pointer("/error/code") != Some(&json!(-32601))
                || reply.pointer("/error/message")
                    != Some(&json!(format!(
                        "Method not found: {preview} (name truncated)"
                    )))
                || reply.pointer("/error/data")
                    != Some(&json!({
                        "method": preview,
                        "method_truncated": true,
                        "method_bytes": method_bytes,
                    }))
                || bytes > 8 * 1024
            {
                return Err(format!(
                    "{label} legacy={legacy} lost bounded Method Not Found (bytes={bytes}): {reply}"
                ));
            }
            let recovery_id = json!(format!("recovered-{label}"));
            let mut params = json!({"name": "ripr_workspace_status", "arguments": {}});
            if !legacy {
                params["_meta"] = current_meta();
            }
            let recovered = session.raw_exchange(
                &line(json!({
                    "jsonrpc": "2.0", "id": recovery_id, "method": "tools/call", "params": params
                }))?,
                REPLY_TIMEOUT,
            )?;
            let document = structured_tool_success(&recovered, "status after unknown method")?;
            if recovered.get("id") != Some(&recovery_id)
                || document.pointer("/session/attempt_state") != Some(&json!("no_snapshot"))
            {
                return Err(format!(
                    "unknown method must not start analysis: {recovered}"
                ));
            }
        }
        if !legacy {
            let mut unsupported = current_meta();
            unsupported["io.modelcontextprotocol/protocolVersion"] = json!("2099-01-01");
            for (label, params, expected_code) in [
                ("missing-meta", json!({}), json!(-32602)),
                (
                    "unsupported-version",
                    json!({"_meta": unsupported}),
                    serde_json::to_value(rmcp::model::ErrorCode::UNSUPPORTED_PROTOCOL_VERSION)
                        .map_err(|error| error.to_string())?,
                ),
            ] {
                let reply = session.raw_exchange(
                    &line(json!({
                        "jsonrpc": "2.0", "id": label, "method": "x".repeat(150_000),
                        "params": params
                    }))?,
                    REPLY_TIMEOUT,
                )?;
                if reply.get("id") != Some(&json!(label))
                    || reply.get("result").is_some()
                    || reply.pointer("/error/code") != Some(&expected_code)
                    || reply.pointer("/error/data/method_truncated").is_some()
                {
                    return Err(format!("method diagnostics bypassed {label}: {reply}"));
                }
                let recovered = session.raw_exchange(
                    &line(json!({
                        "jsonrpc": "2.0", "id": "metadata-recovered", "method": "tools/list",
                        "params": {"_meta": current_meta()}
                    }))?,
                    REPLY_TIMEOUT,
                )?;
                if recovered.get("id") != Some(&json!("metadata-recovered"))
                    || recovered.get("error").is_some()
                    || recovered
                        .pointer("/result/tools")
                        .and_then(Value::as_array)
                        .is_none_or(|tools| tools.len() != 10)
                {
                    return Err(format!(
                        "session did not recover after {label}: {recovered}"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// #14186: a method the pinned SDK can type but this server does not serve
/// used to answer `-32601` with only the bare method name as its message,
/// while a method the SDK cannot type said `Method not found: <method>`.
/// Both groups share the conventional wording, in an `initialize` session and
/// for the discovery-session `ping`, and the session keeps serving.
#[test]
fn sdk_typed_unserved_methods_say_method_not_found() -> Result<(), String> {
    let root = workspace_root()?;
    let unserved: [(&str, Value); 6] = [
        ("prompts/get", json!({"name": "any"})),
        ("logging/setLevel", json!({"level": "debug"})),
        (
            "resources/subscribe",
            json!({"uri": "ripr://workspace/status"}),
        ),
        (
            "resources/unsubscribe",
            json!({"uri": "ripr://workspace/status"}),
        ),
        ("tasks/get", json!({"taskId": "any"})),
        // The control: a method the SDK cannot type already used the wording.
        ("nope/never", json!({})),
    ];
    let mut script = line(json!({
        "jsonrpc": "2.0", "id": "setup", "method": "initialize",
        "params": {"protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "unserved-method-control", "version": "1"}}
    }))?;
    script.extend(line(
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )?);
    for (method, params) in &unserved {
        script.extend(line(json!({
            "jsonrpc": "2.0", "id": method, "method": method, "params": params
        }))?);
    }
    script.extend(line(
        json!({"jsonrpc": "2.0", "id": "alive", "method": "ping"}),
    )?);
    let responses = response_lines(&run_mcp(&root, &[&script])?)?;
    if responses.len() != unserved.len() + 2 {
        return Err(format!(
            "expected one reply per request, got {}: {responses:?}",
            responses.len()
        ));
    }
    for (index, (method, _params)) in unserved.iter().enumerate() {
        let reply = &responses[index + 1];
        if reply.get("id") != Some(&json!(method))
            || reply.pointer("/error/code") != Some(&json!(-32601))
            || reply.pointer("/error/message")
                != Some(&json!(format!("Method not found: {method}")))
        {
            return Err(format!(
                "unserved `{method}` must answer -32601 `Method not found: {method}`: {reply}"
            ));
        }
    }
    if responses[unserved.len() + 1] != json!({"jsonrpc": "2.0", "id": "alive", "result": {}}) {
        return Err(format!(
            "session did not recover after unserved methods: {responses:?}"
        ));
    }

    // A `server/discover` session does not serve `ping`: the same wording.
    let mut discovery = line(json!({
        "jsonrpc": "2.0", "id": "discover", "method": "server/discover",
        "params": {"_meta": current_meta()}
    }))?;
    for (id, method) in [("tools", "tools/list"), ("ping", "ping")] {
        discovery.extend(line(json!({
            "jsonrpc": "2.0", "id": id, "method": method,
            "params": {"_meta": current_meta()}
        }))?);
    }
    let responses = response_lines(&run_mcp(&root, &[&discovery])?)?;
    if responses.len() != 3
        || responses[0].get("result").is_none()
        || responses[1].get("result").is_none()
        || responses[2].pointer("/error/code") != Some(&json!(-32601))
        || responses[2].pointer("/error/message") != Some(&json!("Method not found: ping"))
    {
        return Err(format!(
            "discovery-session ping must answer -32601 `Method not found: ping`: {responses:?}"
        ));
    }
    Ok(())
}

/// Send one `tools/call` whose `arguments` object is raw JSON text, so number
/// literals such as `18446744073709551616` and `1e30` reach the server exactly
/// as a client could write them. A `serde_json::Value` cannot hold
/// `18446744073709551616` as an integer (it degrades to floating-point data,
/// as `1e30` also is), so it could not state the literal the client wrote.
fn call_tool_with_raw_arguments(
    session: &mut SequentialStdio,
    id: &str,
    tool: &str,
    arguments: &str,
) -> Result<Value, String> {
    let meta = serde_json::to_string(&current_meta()).map_err(|error| error.to_string())?;
    let request = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":\"{id}\",\"method\":\"tools/call\",\"params\":{{\"name\":\"{tool}\",\"arguments\":{arguments},\"_meta\":{meta}}}}}\n"
    );
    session.send_raw(request.as_bytes())?;
    let deadline = Instant::now() + Duration::from_mins(1);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let reply = session.next_reply(remaining)?;
        if reply.get("id").and_then(Value::as_str) == Some(id) {
            return Ok(reply);
        }
    }
}

/// #9895: every malformed `limit` states the real constraint (a whole JSON
/// integer in the accepted range) and a recovery, instead of the old single
/// "must be a non-negative integer" sentence that also answered `limit:
/// 18446744073709551616` (which is non-negative and an integer) and `-1`
/// (which the sentence did not name as the problem). `ripr_list_gaps` accepts
/// up to the 500-item working-set bound (the effective bound `data.maximum`, the
/// message and the recovery all name; #11621 replaced the `usize::MAX` cap);
/// `ripr_list_repair_attempts` caps at 256. Each refusal is an
/// `invalid_argument` tool failure carrying that data.
#[test]
fn limit_errors_state_the_real_constraint_and_recovery_over_stdio() -> Result<(), String> {
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let too_large = "is larger than the largest accepted integer";
    let whole = "must be a whole JSON integer";
    let platform_max = 500_u64;
    // (tool, literal, message fragment, expected data.maximum); list_gaps
    // is capped at the working-set bound
    let cases: [(&str, &str, &str, u64); 12] = [
        (
            "ripr_list_gaps",
            "0",
            "limit must be at least 1",
            platform_max,
        ),
        ("ripr_list_gaps", "-1", "-1 is negative", platform_max),
        (
            "ripr_list_gaps",
            "1.5",
            "without a fraction or exponent, not 1.5",
            platform_max,
        ),
        ("ripr_list_gaps", "\"10\"", "not a string", platform_max),
        (
            "ripr_list_gaps",
            "18446744073709551616",
            too_large,
            platform_max,
        ),
        ("ripr_list_gaps", "1e30", too_large, platform_max),
        ("ripr_list_gaps", "null", "not null", platform_max),
        ("ripr_list_repair_attempts", "-1", "-1 is negative", 256),
        ("ripr_list_repair_attempts", "\"10\"", whole, 256),
        (
            "ripr_list_repair_attempts",
            "18446744073709551615",
            "limit must be at most 256",
            256,
        ),
        (
            "ripr_list_repair_attempts",
            "18446744073709551616",
            too_large,
            256,
        ),
        ("ripr_list_repair_attempts", "1e30", too_large, 256),
    ];
    for (tool, literal, fragment, maximum) in cases {
        let reply = call_tool_with_raw_arguments(
            &mut session,
            "bad-limit",
            tool,
            &format!("{{\"limit\":{literal}}}"),
        )?;
        require_invalid_argument(&reply, &format!("{tool} limit {literal}"))?;
        let message = reply
            .pointer("/result/structuredContent/failure/detail")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let data = reply
            .pointer("/result/structuredContent/failure/data")
            .cloned()
            .unwrap_or(Value::Null);
        let recovery = reply
            .pointer("/result/structuredContent/failure/recovery")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !message.contains(fragment)
            || message.contains("non-negative integer")
            || data.pointer("/argument") != Some(&json!("limit"))
            || data.pointer("/minimum") != Some(&json!(1))
            || data.pointer("/maximum") != Some(&json!(maximum))
            || !recovery.contains(&format!("from 1 to {maximum}"))
        {
            return Err(format!(
                "{tool} limit {literal} must name its constraint: {reply}"
            ));
        }
    }
    // The largest accepted value is a valid request, not an error; one past
    // it is refused (the cap is a real bound, not usize::MAX).
    let reply = call_tool_with_raw_arguments(
        &mut session,
        "max-limit",
        "ripr_list_gaps",
        &format!("{{\"limit\":{platform_max}}}"),
    )?;
    // Accepted means the argument validated: the call may still fail for an
    // unrelated reason (no snapshot here), but never as invalid_argument.
    if reply.get("error").is_some()
        || reply.pointer("/result/structuredContent/failure/code")
            == Some(&json!("invalid_argument"))
    {
        return Err(format!(
            "the working-set bound is an accepted limit: {reply}"
        ));
    }
    let reply = call_tool_with_raw_arguments(
        &mut session,
        "over-limit",
        "ripr_list_gaps",
        &format!("{{\"limit\":{}}}", platform_max + 1),
    )?;
    require_invalid_argument(&reply, "limit one past the working-set bound")?;
    // The session survives the whole sweep.
    let reply = session.call_tool("after", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    if reply.get("error").is_some() {
        return Err(format!("the session must survive bad limits: {reply}"));
    }
    Ok(())
}

/// After refresh on the B4 repair-ready fixture, every tool/resource pair
/// returns the same document: `ripr_get_gap` with `ripr://gap/{id}`,
/// `ripr_get_repair_attempt` with `ripr://repair-attempt/{id}`,
/// `ripr_get_receipt_status` with `ripr://receipt/{id}`, and
/// `ripr_get_repair_card` with `ripr://repair-card/{id}`. The snapshot
/// resource has no tool twin, so it pins its envelope instead
/// (`ripr-mcp-snapshot-v1`, identity, typed outcome). A drift in URI
/// parsing, resource envelopes, or error mapping fails this control (#7145).
/// #8736 review follow-up: with both `src/a b.py` and `src/a%20b.py`
/// carrying matching Python gaps, one raw `ripr://gap/` segment resolves as
/// both the literal-percent file and the decoded space file. The routes
/// must fail closed with `id_ambiguous` on that collision instead of
/// silently returning one item, while the unambiguous spellings (raw space,
/// fully encoded `%2520`) keep resolving to their own files, and the tool
/// route with a plain JSON string id works for both.
#[cfg(feature = "lang-python")]
#[test]
fn encoded_resource_ids_fail_closed_when_raw_and_decoded_both_exist() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-stdio-id-collision-{}-{stamp}",
        std::process::id()
    ));
    let _guard = FixtureGuard { root: root.clone() };
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("pyproject.toml"),
        "[project]\nname = \"id-collision-fixture\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), ".ripr/\ntarget/\n")
        .map_err(|error| error.to_string())?;
    let open_boundary = "def accepts(amount, threshold):\n    if amount >= threshold:\n        return amount - 1\n    return amount\n";
    let closed_boundary = open_boundary.replace(">=", ">");
    for file in ["a b.py", "a%20b.py"] {
        std::fs::write(root.join("src").join(file), open_boundary)
            .map_err(|error| error.to_string())?;
    }
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "open boundary")?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "journey"])?;
    for file in ["a b.py", "a%20b.py"] {
        std::fs::write(root.join("src").join(file), &closed_boundary)
            .map_err(|error| error.to_string())?;
    }
    commit_fixture(&root, "closed boundary")?;

    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    let refresh = structured_tool_success(&refresh, "ripr_refresh")?;
    if refresh
        .pointer("/snapshot/finding_count")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        != 2
    {
        return Err(format!(
            "collision fixture must yield exactly two gaps: {refresh}"
        ));
    }
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("ripr_list_gaps omitted items: {list}"))?;
    let mut space_id: Option<String> = None;
    let mut percent_id: Option<String> = None;
    for item in items {
        let id = item
            .pointer("/canonical_id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("list item lost its canonical id: {item}"))?;
        if id.contains("src/a b.py") {
            space_id = Some(id.to_string());
        } else if id.contains("src/a%20b.py") {
            percent_id = Some(id.to_string());
        }
    }
    let (space_id, percent_id) = match (space_id, percent_id) {
        (Some(space), Some(percent)) => (space, percent),
        _ => {
            return Err(format!(
                "collision fixture must list both file spellings: {list}"
            ));
        }
    };

    // Ground truth through the tool route (plain JSON string ids).
    let gap_for = |session: &mut SequentialStdio, label: &str, id: &str| -> Result<Value, String> {
        let reply = session.call_tool(
            label,
            "ripr_get_gap",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        structured_tool_success(&reply, "ripr_get_gap")
    };
    let space_document = gap_for(&mut session, "space-tool", &space_id)?;
    let percent_document = gap_for(&mut session, "percent-tool", &percent_id)?;

    // The raw percent spelling is ambiguous between the literal-percent
    // file and the decoded space file. The gap route resolves both lookups
    // and fails closed with `id_ambiguous`. The repair-card route shares
    // the same resolution helper; until Python items bind card seams it
    // fails earlier with `seam_not_found` — either way it must never
    // silently return the other file's card.
    let reply = session.call(
        "gap-ambiguous",
        "resources/read",
        json!({ "uri": format!("ripr://gap/{percent_id}") }),
        REPLY_TIMEOUT,
    )?;
    if reply.pointer("/error/data/code").and_then(Value::as_str) != Some("id_ambiguous") {
        return Err(format!(
            "raw percent id must fail closed as id_ambiguous on the gap route: {reply}"
        ));
    }
    let reply = session.call(
        "card-ambiguous",
        "resources/read",
        json!({ "uri": format!("ripr://repair-card/{percent_id}") }),
        REPLY_TIMEOUT,
    )?;
    if reply.pointer("/error").is_none() {
        return Err(format!(
            "raw percent id must fail closed on the repair-card route: {reply}"
        ));
    }

    // The fully encoded spelling names only the literal-percent file.
    let encoded_percent = percent_id.replace('%', "%25");
    let resolved = read_resource_document(
        &mut session,
        "gap-encoded",
        &format!("ripr://gap/{encoded_percent}"),
        REPLY_TIMEOUT,
    )?;
    if resolved != percent_document {
        return Err(
            "fully encoded percent id must resolve to the percent file's document".to_string(),
        );
    }

    // The raw space spelling has no decodable escape and stays legacy-raw.
    let resolved = read_resource_document(
        &mut session,
        "gap-space",
        &format!("ripr://gap/{space_id}"),
        REPLY_TIMEOUT,
    )?;
    if resolved != space_document {
        return Err("raw space id must resolve to the space file's document".to_string());
    }
    Ok(())
}

#[test]
fn resource_reads_match_tools_after_refresh() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;

    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    let refresh = structured_tool_success(&refresh, "ripr_refresh")?;
    if refresh
        .pointer("/snapshot/finding_count")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        == 0
    {
        return Err(format!(
            "B4 refresh must yield a gap before the equivalence control can run: {refresh}"
        ));
    }

    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let snapshot_id = list
        .pointer("/snapshot_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("ripr_list_gaps omitted snapshot_id: {list}"))?
        .to_string();
    let items = list
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("ripr_list_gaps omitted items: {list}"))?;
    let canonical_id = items
        .iter()
        .find(|item| {
            item.pointer("/file")
                .and_then(Value::as_str)
                .is_some_and(|file| file.ends_with("src/lib.rs"))
        })
        .and_then(|item| item.pointer("/canonical_id").and_then(Value::as_str))
        .ok_or_else(|| format!("B4 list_gaps has no src/lib.rs item: {list}"))?
        .to_string();

    // Snapshot: envelope pin (no tool twin exists).
    let snapshot = read_resource_document(
        &mut session,
        "snapshot-resource",
        &format!("ripr://snapshot/{snapshot_id}"),
        REPLY_TIMEOUT,
    )?;
    if snapshot.pointer("/schema_version").and_then(Value::as_str) != Some("ripr-mcp-snapshot-v1") {
        return Err(format!(
            "snapshot resource lost ripr-mcp-snapshot-v1: {snapshot}"
        ));
    }
    if snapshot.pointer("/snapshot_id").and_then(Value::as_str) != Some(snapshot_id.as_str()) {
        return Err(format!("snapshot resource lost its identity: {snapshot}"));
    }
    if snapshot
        .pointer("/outcome/kind")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(format!(
            "snapshot resource lost the typed outcome: {snapshot}"
        ));
    }

    // #13229: simple expansion of the advertised snapshot template encodes
    // its colons. Read the actual producer id through both URI spellings,
    // with independent parsed-document equality and original-URI checks.
    if !snapshot_id.starts_with("snapshot:sha256:") {
        return Err(format!(
            "fixture lost the canonical snapshot id: {snapshot_id}"
        ));
    }
    let encoded_snapshot_id = snapshot_id.replace(':', "%3A");
    for uri in [
        format!("ripr://snapshot/{snapshot_id}"),
        format!("ripr://snapshot/{encoded_snapshot_id}"),
        format!(
            "ripr://snapshot/{}",
            encoded_snapshot_id.replace("%3A", "%3a")
        ),
        format!("ripr://snapshot/{encoded_snapshot_id}/"),
    ] {
        let reply = session.call(
            "snapshot-spelling",
            "resources/read",
            json!({ "uri": uri }),
            REPLY_TIMEOUT,
        )?;
        if reply
            .pointer("/result/contents/0/uri")
            .and_then(Value::as_str)
            != Some(uri.as_str())
        {
            return Err(format!(
                "snapshot response lost the original URI {uri}: {reply}"
            ));
        }
        let text = reply
            .pointer("/result/contents/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("snapshot resource omitted JSON text: {reply}"))?;
        let document: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if document != snapshot {
            return Err(format!(
                "snapshot spelling {uri} changed the document: {document} != {snapshot}"
            ));
        }
    }

    // Decode exactly once. Invalid encodings and unknown identities retain
    // the snapshot route's typed refusal and the canonical recovery id.
    let stale_snapshot_id = format!("snapshot:sha256:{}", "0".repeat(64));
    if stale_snapshot_id == snapshot_id {
        return Err("the stale-id control must differ from the current snapshot".to_string());
    }
    for invalid in [
        snapshot_id.replace(':', "%253A"),
        format!("{encoded_snapshot_id}%"),
        format!("{encoded_snapshot_id}%3"),
        format!("{encoded_snapshot_id}%GG"),
        format!("{encoded_snapshot_id}%FF"),
        format!("{encoded_snapshot_id}%2F"),
        stale_snapshot_id.replace(':', "%3A"),
    ] {
        let reply = session.call(
            "snapshot-invalid-id",
            "resources/read",
            json!({ "uri": format!("ripr://snapshot/{invalid}") }),
            REPLY_TIMEOUT,
        )?;
        if reply.pointer("/error/code").and_then(Value::as_i64) != Some(-32603)
            || reply.pointer("/error/data/code").and_then(Value::as_str) != Some("stale_snapshot")
            || reply
                .pointer("/error/data/current_snapshot_id")
                .and_then(Value::as_str)
                != Some(snapshot_id.as_str())
            || reply
                .pointer("/error/data/recovery")
                .and_then(Value::as_str)
                != Some(
                    "re-read ripr_workspace_status for the current snapshot identity, then retry",
                )
        {
            return Err(format!(
                "invalid snapshot id {invalid} lost typed recovery: {reply}"
            ));
        }
    }
    for uri in [
        format!("ripr://%73napshot/{encoded_snapshot_id}"),
        format!("ripr:%2F%2Fsnapshot/{encoded_snapshot_id}"),
        format!("ripr://snapshot/{encoded_snapshot_id}//"),
    ] {
        let reply = session.call(
            "snapshot-invalid-route",
            "resources/read",
            json!({ "uri": uri }),
            REPLY_TIMEOUT,
        )?;
        if reply.get("result").is_some()
            || reply
                .pointer("/error/data/resource_templates")
                .and_then(Value::as_array)
                .is_none_or(|templates| {
                    !templates.contains(&json!("ripr://snapshot/{snapshot_id}"))
                })
        {
            return Err(format!(
                "an encoded namespace must not become a route: {reply}"
            ));
        }
    }

    // Tool arguments are canonical JSON ids, not URI segments. A percent-encoded
    // id is not of the `snapshot:sha256:<64 hex>` shape, so it is a malformed
    // argument (#15289), not a stale identity. A valid pinned read after the
    // refusals also checks the session is still usable.
    let encoded_tool = session.call_tool(
        "snapshot-encoded-tool-id",
        "ripr_list_gaps",
        json!({ "snapshot_id": encoded_snapshot_id }),
        REPLY_TIMEOUT,
    )?;
    if encoded_tool
        .pointer("/result/isError")
        .and_then(Value::as_bool)
        != Some(true)
        || encoded_tool
            .pointer("/result/structuredContent/failure/code")
            .and_then(Value::as_str)
            != Some("invalid_argument")
    {
        return Err(format!(
            "encoded tool snapshot id must be a malformed argument: {encoded_tool}"
        ));
    }
    let pinned_list = session.call_tool(
        "snapshot-raw-tool-id",
        "ripr_list_gaps",
        json!({ "snapshot_id": snapshot_id }),
        REPLY_TIMEOUT,
    )?;
    let mut expected_pinned_list = list.clone();
    expected_pinned_list["requested_snapshot_id"] = json!(snapshot_id);
    if structured_tool_success(&pinned_list, "ripr_list_gaps")? != expected_pinned_list {
        return Err(format!(
            "raw snapshot pin changed the gap listing: {pinned_list}"
        ));
    }

    // Gap pair.
    let gap_tool = session.call_tool(
        "gap-tool",
        "ripr_get_gap",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let gap_tool = structured_tool_success(&gap_tool, "ripr_get_gap")?;
    let gap_resource = read_resource_document(
        &mut session,
        "gap-resource",
        &format!("ripr://gap/{canonical_id}"),
        REPLY_TIMEOUT,
    )?;
    if gap_tool != gap_resource {
        return Err(format!(
            "gap tool and resource diverged:\ntool={gap_tool}\nresource={gap_resource}"
        ));
    }

    // Limitation pair (#1898): the tool and the `/limitation` resource return
    // one document, the `/limitation` suffix does not shadow the plain gap
    // route (the gap resource above still returned the gap document), and the
    // typed limitation block is present rather than `null`.
    let limitation_tool = session.call_tool(
        "limitation-tool",
        "ripr_get_top_limitation",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let limitation_tool = structured_tool_success(&limitation_tool, "ripr_get_top_limitation")?;
    let limitation_resource = read_resource_document(
        &mut session,
        "limitation-resource",
        &format!("ripr://gap/{canonical_id}/limitation"),
        REPLY_TIMEOUT,
    )?;
    if limitation_tool != limitation_resource {
        return Err(format!(
            "limitation tool and resource diverged:\ntool={limitation_tool}\nresource={limitation_resource}"
        ));
    }
    if limitation_tool
        .pointer("/schema_version")
        .and_then(Value::as_str)
        != Some("ripr-mcp-gap-limitation-v1")
        || limitation_tool
            .pointer("/canonical_id")
            .and_then(Value::as_str)
            != Some(canonical_id.as_str())
        || limitation_tool
            .pointer("/limitation/kind")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        || limitation_tool.pointer("/limitation/stage").is_none()
        || limitation_tool == gap_tool
    {
        return Err(format!(
            "limitation document lost its typed contract: {limitation_tool}"
        ));
    }

    // Card pair.
    let card_tool = session.call_tool(
        "card-tool",
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let card_tool = structured_tool_success(&card_tool, "ripr_get_repair_card")?;
    let card_resource = read_resource_document(
        &mut session,
        "card-resource",
        &format!("ripr://repair-card/{canonical_id}"),
        REPLY_TIMEOUT,
    )?;
    if card_tool != card_resource {
        return Err(format!(
            "repair-card tool and resource diverged:\ntool={card_tool}\nresource={card_resource}"
        ));
    }

    // Encoded id reads (#8736): canonical ids embed raw workspace-relative
    // paths, so a URI-emitting client percent-encodes characters like `:`,
    // `/`, space, and `#`. The resource route must decode the captured
    // segment once and resolve to the same documents the raw id addressed.
    let encoded_id = canonical_id
        .replace('%', "%25")
        .replace(':', "%3A")
        .replace('/', "%2F")
        .replace(' ', "%20")
        .replace('#', "%23");
    if encoded_id == canonical_id {
        return Err("B4 canonical id must contain encodable characters".into());
    }
    let gap_encoded = read_resource_document(
        &mut session,
        "gap-resource-encoded",
        &format!("ripr://gap/{encoded_id}"),
        REPLY_TIMEOUT,
    )?;
    if gap_encoded != gap_tool {
        return Err(format!(
            "encoded gap resource id did not decode to the same document:\nencoded={gap_encoded}\ntool={gap_tool}"
        ));
    }
    let card_encoded = read_resource_document(
        &mut session,
        "card-resource-encoded",
        &format!("ripr://repair-card/{encoded_id}"),
        REPLY_TIMEOUT,
    )?;
    if card_encoded != card_tool {
        return Err(format!(
            "encoded repair-card resource id did not decode to the same document:\nencoded={card_encoded}\ntool={card_tool}"
        ));
    }

    // Trailing-slash tolerance (#9895): clients — especially LLMs
    // hand-assembling links — not uncommonly append one slash to a resource
    // URI. Every id route normalizes exactly one; the document must be
    // identical to the slash-less read.
    let snapshot_slash = read_resource_document(
        &mut session,
        "snapshot-resource-slash",
        &format!("ripr://snapshot/{snapshot_id}/"),
        REPLY_TIMEOUT,
    )?;
    if snapshot_slash != snapshot {
        return Err(format!(
            "one trailing slash must not change the snapshot document:\nslash={snapshot_slash}\nplain={snapshot}"
        ));
    }
    let gap_slash = read_resource_document(
        &mut session,
        "gap-resource-slash",
        &format!("ripr://gap/{canonical_id}/"),
        REPLY_TIMEOUT,
    )?;
    if gap_slash != gap_tool {
        return Err(format!(
            "one trailing slash must not change the gap document:\nslash={gap_slash}\ntool={gap_tool}"
        ));
    }
    let card_slash = read_resource_document(
        &mut session,
        "card-resource-slash",
        &format!("ripr://repair-card/{canonical_id}/"),
        REPLY_TIMEOUT,
    )?;
    if card_slash != card_tool {
        return Err(format!(
            "one trailing slash must not change the repair-card document:\nslash={card_slash}\ntool={card_tool}"
        ));
    }
    // A second slash is not a normalization artifact: the read must fail
    // closed instead of resolving to a near-miss id.
    if read_resource_document(
        &mut session,
        "gap-resource-double-slash",
        &format!("ripr://gap/{canonical_id}//"),
        REPLY_TIMEOUT,
    )
    .is_ok()
    {
        return Err("two trailing slashes must not resolve".into());
    }

    // Attempt pair: prepare the B4 item, then read both routes.
    let prepared = session.call_tool(
        "prepare",
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let prepared = structured_prepare_document(&prepared, "ripr_prepare_repair")?;
    let attempt_id = prepared
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("B4 prepare must yield an attempt: {prepared}"))?
        .to_string();
    let attempt_tool = session.call_tool(
        "attempt-tool",
        "ripr_get_repair_attempt",
        json!({ "attempt_id": attempt_id }),
        REPLY_TIMEOUT,
    )?;
    let attempt_tool = structured_tool_success(&attempt_tool, "ripr_get_repair_attempt")?;
    let attempt_resource = read_resource_document(
        &mut session,
        "attempt-resource",
        &format!("ripr://repair-attempt/{attempt_id}"),
        REPLY_TIMEOUT,
    )?;
    if attempt_tool != attempt_resource {
        return Err(format!(
            "repair-attempt tool and resource diverged:\ntool={attempt_tool}\nresource={attempt_resource}"
        ));
    }

    // Receipt pair: session receipt ids are attempt-bound.
    let receipt_tool = session.call_tool(
        "receipt-tool",
        "ripr_get_receipt_status",
        json!({ "receipt_id": attempt_id }),
        REPLY_TIMEOUT,
    )?;
    let receipt_tool = structured_tool_success(&receipt_tool, "ripr_get_receipt_status")?;
    let receipt_resource = read_resource_document(
        &mut session,
        "receipt-resource",
        &format!("ripr://receipt/{attempt_id}"),
        REPLY_TIMEOUT,
    )?;
    if receipt_tool != receipt_resource {
        return Err(format!(
            "receipt tool and resource diverged:\ntool={receipt_tool}\nresource={receipt_resource}"
        ));
    }

    // Miss mapping: unknown ids fail closed with typed data codes.
    for (id, uri, kind) in [
        ("gap-miss", "ripr://gap/no-such-item", "gap"),
        (
            "card-miss",
            "ripr://repair-card/no-such-item",
            "repair-card",
        ),
    ] {
        let miss = session.call(id, "resources/read", json!({ "uri": uri }), REPLY_TIMEOUT)?;
        let code = miss.pointer("/error/data/code").and_then(Value::as_str);
        if code != Some("item_not_found") {
            return Err(format!("{kind} resource miss lost item_not_found: {miss}"));
        }
    }
    Ok(())
}

/// An unusable `--root` must announce itself once on stderr at startup while
/// stdout stays protocol-only; a usable root stays silent (docs/interop/mcp.md:
/// "operational failures use stderr").
#[test]
fn unusable_root_warns_once_on_stderr_and_keeps_stdout_clean() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let base =
        std::env::temp_dir().join(format!("ripr-mcp-root-warn-{}-{stamp}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    // The cargo config points TMPDIR inside this checkout, so the run is
    // ceilinged at `base` to leave the plain directory in no repository.
    let plain_dir = base.join("plain");
    let git_dir = base.join("repo");
    std::fs::create_dir_all(&plain_dir).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&git_dir).map_err(|error| error.to_string())?;
    let file = base.join("file.txt");
    std::fs::write(&file, "x").map_err(|error| error.to_string())?;
    fixture_git_ok(&git_dir, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    std::fs::write(
        git_dir.join("Cargo.toml"),
        "[package]\nname = \"w\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;

    let run = |root: &Path| -> Result<Output, String> {
        worktree_ripr()
            .args(["mcp", "--stdio", "--root"])
            .arg(root)
            .env("GIT_CEILING_DIRECTORIES", &base)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| error.to_string())
    };
    let mut failures = Vec::new();
    // Each cause must state its own reason and a concrete next step, and must
    // not collapse to the old circular "not a usable repository root" (#9895).
    for (label, root, code, reason, next_step) in [
        (
            "nonexistent",
            base.join("missing"),
            "root_missing",
            "the configured root does not exist",
            "check the path for typos",
        ),
        (
            "file",
            file.clone(),
            "root_not_directory",
            "the configured root is not a directory",
            "not a file inside it",
        ),
        (
            "non-git dir",
            plain_dir.clone(),
            "repository_marker_missing",
            "no repository marker (.git, Cargo.toml",
            "run `git init` there",
        ),
    ] {
        let output = run(&root)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.lines().count() != 1 || !stderr.contains("workspace root unavailable") {
            failures.push(format!(
                "{label}: expected one warning line, got {stderr:?}"
            ));
        }
        for needle in [code, reason, next_step] {
            if !stderr.contains(needle) {
                failures.push(format!("{label}: warning lacks {needle:?}: {stderr:?}"));
            }
        }
        if stderr.contains("not a usable repository root") {
            failures.push(format!("{label}: warning is still circular: {stderr:?}"));
        }
        let path_text = root.to_string_lossy();
        if stderr.contains(path_text.as_ref()) {
            failures.push(format!("{label}: warning must not carry the path"));
        }
        if !output.stdout.is_empty() {
            failures.push(format!("{label}: stdout must stay protocol-only"));
        }
    }
    let usable = run(&git_dir)?;
    if !usable.stderr.is_empty() {
        failures.push(format!(
            "usable root must stay silent, got {:?}",
            String::from_utf8_lossy(&usable.stderr)
        ));
    }
    let _ = std::fs::remove_dir_all(&base);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// An unwritable stderr must not abort startup: the warning write is fallible
/// and ignored, and the typed `workspace_unavailable` replies still arrive.
/// `/dev/full` fails every write with ENOSPC, which makes `eprintln!` panic
/// (a merely closed fd is swallowed by std, so it would not discriminate).
#[cfg(target_os = "linux")]
#[test]
fn unwritable_stderr_does_not_abort_unusable_root_session() -> Result<(), String> {
    let missing = std::env::temp_dir().join(format!(
        "ripr-mcp-unwritable-stderr-{}-missing",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&missing);
    let mut requests = line(json!({
        "jsonrpc": "2.0", "id": "status", "method": "tools/call",
        "params": { "_meta": current_meta(), "name": "ripr_workspace_status", "arguments": {} }
    }))?;
    requests.extend(line(json!({
        "jsonrpc": "2.0", "id": "gaps", "method": "tools/call",
        "params": { "_meta": current_meta(), "name": "ripr_list_gaps", "arguments": {} }
    }))?);
    // Every stderr write to /dev/full fails with ENOSPC.
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .map_err(|error| format!("open /dev/full: {error}"))?;
    let mut child = worktree_ripr()
        .args(["mcp", "--stdio", "--root"])
        .arg(&missing)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(full))
        .spawn()
        .map_err(|error| format!("spawn ripr mcp with unwritable stderr: {error}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("stdin was not piped")?;
        std::io::Write::write_all(&mut stdin, &requests)
            .map_err(|error| format!("write requests: {error}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("wait for ripr mcp: {error}"))?;
    let responses = response_lines(&output)?;
    if responses.len() != 2 {
        return Err(format!("expected 2 replies, got {responses:?}"));
    }
    let text = serde_json::to_string(&responses).map_err(|error| error.to_string())?;
    if !text.contains("workspace_unavailable") {
        return Err(format!("replies lost workspace_unavailable: {text}"));
    }
    Ok(())
}

/// #17007: a failed refresh after a good one must not present the retained
/// snapshot and scope as the answer to the failed request.
#[cfg(feature = "lang-rust")]
#[test]
fn failed_refresh_marks_retained_snapshot_and_scope_stale() -> Result<(), String> {
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    fixture_git_ok(&root, &["branch", "-m", "main", "trunk"])?;
    let mut session = SequentialStdio::spawn(&root)?;
    let timeout = Duration::from_mins(3);
    session.call("discover", "server/discover", json!({}), timeout)?;

    let good = session.call_tool("good", "ripr_refresh", json!({ "base": "trunk" }), timeout)?;
    let good = structured_tool_success(&good, "good ripr_refresh")?;
    if good.pointer("/attempt/state").and_then(Value::as_str) != Some("completed")
        || good.pointer("/snapshot/stale").is_some()
        || good.pointer("/scope/stale").is_some()
    {
        return Err(format!("a good refresh must carry no stale marker: {good}"));
    }

    let bad = session.call_tool(
        "bad",
        "ripr_refresh",
        json!({ "base": "no-such-base-17007" }),
        timeout,
    )?;
    let bad = structured_tool_success(&bad, "failed ripr_refresh")?;
    if bad.pointer("/attempt/state").and_then(Value::as_str) != Some("failed") {
        return Err(format!("the bad-base refresh must fail: {bad}"));
    }
    for pointer in ["/snapshot", "/scope"] {
        let value = bad.pointer(pointer).unwrap_or(&Value::Null);
        if value.is_null() && pointer == "/scope" {
            continue;
        }
        if value.get("stale") != Some(&json!(true))
            || value.get("freshness_state") != Some(&json!("stale_after_failed_attempt"))
            || value.get("retained_from") != Some(&json!("last_good"))
            || value.get("failed_request_base") != Some(&json!("no-such-base-17007"))
        {
            return Err(format!(
                "{pointer} must be marked stale after failure: {bad}"
            ));
        }
    }
    // #18296: the reads served from the same retained snapshot carry the
    // same marker at their document root, so none looks fresher than status.
    let item = marked_snapshot_reads(&mut session, timeout, Some("no-such-base-17007"))?;
    let status = session.call_tool("status", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "ripr_workspace_status")?;
    if status.pointer("/session/last_completed_snapshot/stale") != Some(&json!(true))
        || status.pointer("/session/last_completed_snapshot/retained_from")
            != Some(&json!("last_good"))
        || status.pointer("/session/scope/stale") != Some(&json!(true))
        || status.pointer("/session/scope/retained_from") != Some(&json!("last_good"))
    {
        return Err(format!(
            "status must mark the retained snapshot and scope stale: {status}"
        ));
    }

    // The issue's main scenario: a DEFAULT-base request fails after an
    // explicit-base snapshot. The marker must name the failed request's base
    // as `default` even though no base was passed.
    let default_bad = session.call_tool("default-bad", "ripr_refresh", json!({}), timeout)?;
    let default_bad = structured_tool_success(&default_bad, "default-base ripr_refresh")?;
    if default_bad
        .pointer("/attempt/state")
        .and_then(Value::as_str)
        != Some("failed")
        || default_bad.pointer("/snapshot/stale") != Some(&json!(true))
        || default_bad.pointer("/snapshot/failed_request_base") != Some(&json!("default"))
        || default_bad.pointer("/snapshot/retained_from") != Some(&json!("last_good"))
    {
        return Err(format!(
            "a failed default-base request must be marked failed_request_base default: {default_bad}"
        ));
    }

    // Recovery: a good refresh clears every marker key.
    let recovered = session.call_tool(
        "recovered",
        "ripr_refresh",
        json!({ "base": "trunk" }),
        timeout,
    )?;
    let recovered = structured_tool_success(&recovered, "recovered ripr_refresh")?;
    for pointer in ["/snapshot", "/scope"] {
        let value = recovered.pointer(pointer).unwrap_or(&Value::Null);
        for key in [
            "stale",
            "freshness_state",
            "retained_from",
            "failed_request_base",
        ] {
            if value.get(key).is_some() {
                return Err(format!("{pointer} kept {key} after recovery: {recovered}"));
            }
        }
    }
    let recovered_item = marked_snapshot_reads(&mut session, timeout, None)?;
    if recovered_item != item {
        return Err(format!(
            "the recovered snapshot must serve the same item: {item} vs {recovered_item}"
        ));
    }
    let status = session.call_tool("status-2", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "recovered ripr_workspace_status")?;
    if status
        .pointer("/session/last_completed_snapshot/stale")
        .is_some()
        || status.pointer("/session/scope/stale").is_some()
    {
        return Err(format!(
            "status kept the stale marker after recovery: {status}"
        ));
    }
    Ok(())
}

/// #18296: reads the gap list, the first item's gap and repair card, and the
/// snapshot resource. With `failed_base` each must carry the stale marker
/// naming that base; without it none may carry any marker key. Returns the
/// item read.
#[cfg(feature = "lang-rust")]
fn marked_snapshot_reads(
    session: &mut SequentialStdio,
    timeout: Duration,
    failed_base: Option<&str>,
) -> Result<String, String> {
    let tag = failed_base.unwrap_or("recovered");
    let list = session.call_tool(&format!("{tag}-list"), "ripr_list_gaps", json!({}), timeout)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let item = list
        .pointer("/items/0/canonical_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the fixture must list an item: {list}"))?
        .to_string();
    let snapshot_id = list
        .get("snapshot_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the gap list lost snapshot_id: {list}"))?
        .to_string();
    let gap = session.call_tool(
        &format!("{tag}-gap"),
        "ripr_get_gap",
        json!({ "canonical_id": item }),
        timeout,
    )?;
    let gap = structured_tool_success(&gap, "ripr_get_gap")?;
    let card = session.call_tool(
        &format!("{tag}-card"),
        "ripr_get_repair_card",
        json!({ "canonical_id": item }),
        timeout,
    )?;
    let card = structured_tool_success(&card, "ripr_get_repair_card")?;
    let resource = session.call(
        &format!("{tag}-snapshot"),
        "resources/read",
        json!({ "uri": format!("ripr://snapshot/{snapshot_id}") }),
        timeout,
    )?;
    let snapshot = resource
        .pointer("/result/contents/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the snapshot resource returned no text: {resource}"))
        .and_then(|text| {
            serde_json::from_str::<Value>(text)
                .map_err(|error| format!("snapshot resource text is not JSON: {error}"))
        })?;
    for (surface, document) in [
        ("ripr_list_gaps", &list),
        ("ripr_get_gap", &gap),
        ("ripr_get_repair_card", &card),
        ("ripr://snapshot", &snapshot),
    ] {
        match failed_base {
            Some(base) => {
                if document.get("stale") != Some(&json!(true))
                    || document.get("freshness_state") != Some(&json!("stale_after_failed_attempt"))
                    || document.get("retained_from") != Some(&json!("last_good"))
                    || document.get("failed_request_base") != Some(&json!(base))
                {
                    return Err(format!(
                        "{surface} after a failed refresh must carry the stale marker: {document}"
                    ));
                }
            }
            None => {
                for key in [
                    "stale",
                    "freshness_state",
                    "retained_from",
                    "failed_request_base",
                ] {
                    if document.get(key).is_some() {
                        return Err(format!(
                            "{surface} kept {key} after a good refresh: {document}"
                        ));
                    }
                }
            }
        }
    }
    Ok(item)
}

/// Cold-agent recovery journey for a repository whose default branch is
/// `trunk` (no main/master/origin): the failed refresh must name a route the
/// MCP session can take, and that route must work. `ripr mcp` has no `--base`
/// flag, so a recovery that only says `--base trunk` can never succeed.
#[cfg(feature = "lang-rust")]
#[test]
fn refresh_base_argument_recovers_a_repository_without_a_main_default_branch() -> Result<(), String>
{
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    fixture_git_ok(&root, &["branch", "-m", "main", "trunk"])?;
    let mut session = SequentialStdio::spawn(&root)?;
    let timeout = Duration::from_mins(3);
    session.call("discover", "server/discover", json!({}), timeout)?;

    let failed = session.call_tool("plain", "ripr_refresh", json!({}), timeout)?;
    let failed = structured_tool_success(&failed, "plain ripr_refresh")?;
    if failed.pointer("/attempt/state").and_then(Value::as_str) != Some("failed")
        || failed
            .pointer("/attempt/failure/detail")
            .and_then(Value::as_str)
            .is_none_or(|detail| !detail.contains("trunk"))
    {
        return Err(format!("default refresh must fail naming trunk: {failed}"));
    }
    let recovery = failed
        .pointer("/attempt/failure/recovery")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !recovery.contains("`base` argument") || recovery.contains("retry with ripr_refresh;") {
        return Err(format!(
            "recovery must name the reachable `base` argument route: {recovery}"
        ));
    }
    if failed.get("requested_base").is_some() {
        return Err(format!("plain refresh keeps the v1 shape: {failed}"));
    }

    // The named route works, and the session states what it analyzed.
    let refreshed = session.call_tool(
        "with-base",
        "ripr_refresh",
        json!({ "base": "trunk" }),
        timeout,
    )?;
    let refreshed = structured_tool_success(&refreshed, "ripr_refresh base=trunk")?;
    if refreshed.pointer("/attempt/state").and_then(Value::as_str) != Some("completed")
        || refreshed.get("requested_base") != Some(&json!("trunk"))
        || refreshed
            .pointer("/snapshot/total_items")
            .and_then(Value::as_u64)
            .is_none_or(|total| total == 0)
    {
        return Err(format!(
            "refresh with base=trunk must complete with findings: {refreshed}"
        ));
    }
    let status = session.call_tool("status", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "ripr_workspace_status")?;
    let desired = status
        .pointer("/session/current_desired_input")
        .ok_or_else(|| format!("status lost current_desired_input: {status}"))?;
    if desired.get("base") != Some(&json!("explicit"))
        || desired.get("base_revision") != Some(&json!("trunk"))
    {
        return Err(format!("status must name the explicit base: {desired}"));
    }
    // The committed snapshot itself names the base it analyzed, and refresh
    // scope carries the same fact when the worktree is clean (#9190).
    if status.pointer("/session/analysis_outcome/identity/base_revision") != Some(&json!("trunk")) {
        return Err(format!("snapshot outcome must name its base: {status}"));
    }
    let scope = refreshed
        .pointer("/scope")
        .ok_or_else(|| format!("refresh lost scope on explicit base: {refreshed}"))?;
    if scope.get("analyzed_base") != Some(&json!("trunk")) {
        return Err(format!(
            "refresh scope must name the analyzed base on a clean worktree: {scope}"
        ));
    }

    // An unresolvable base fails the attempt closed and keeps the snapshot.
    for hostile in ["--output=/tmp/ripr-mcp-base-probe", "no-such-ref"] {
        let refused = session.call_tool(
            "bad-base",
            "ripr_refresh",
            json!({ "base": hostile }),
            timeout,
        )?;
        let refused = structured_tool_success(&refused, "ripr_refresh bad base")?;
        if refused.pointer("/attempt/state").and_then(Value::as_str) != Some("failed")
            || refused.get("requested_base") != Some(&json!(hostile))
            || refused
                .pointer("/last_known_good/snapshot_id")
                .and_then(Value::as_str)
                .is_none()
            || refused
                .pointer("/attempt/failure/recovery")
                .and_then(Value::as_str)
                .is_none_or(|recovery| !recovery.contains("different `base`"))
        {
            return Err(format!("base {hostile:?} must fail closed: {refused}"));
        }
    }
    if std::path::Path::new("/tmp/ripr-mcp-base-probe").exists() {
        return Err("an option-shaped base reached Git as an option".to_string());
    }

    // Argument shapes are typed `invalid_argument` tool failures.
    for bad in [
        json!({ "base": "" }),
        json!({ "base": 7 }),
        json!({ "base": "a".repeat(257) }),
        json!({ "other": 1 }),
    ] {
        let reply = session.call_tool("bad-args", "ripr_refresh", bad.clone(), timeout)?;
        require_invalid_argument(&reply, &format!("{bad}"))?;
    }
    Ok(())
}

/// The recovery a failed refresh reported, from the attempt or the typed
/// tool failure, whichever this reply carries.
fn refresh_failure_recovery(reply: &Value) -> Option<String> {
    let content = reply.pointer("/result/structuredContent")?;
    content
        .pointer("/attempt/failure/recovery")
        .or_else(|| content.pointer("/failure/recovery"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// #15321: a root deleted after the server started fails every refresh the
/// same way, so the real stdio session must say restart with a valid
/// `--root`, never retry; the attempt inventory answers the same typed
/// `workspace_unavailable` instead of blaming the durable store.
#[test]
fn deleted_root_after_start_recovers_by_restart_not_retry() -> Result<(), String> {
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    let timeout = Duration::from_mins(3);
    session.call("discover", "server/discover", json!({}), timeout)?;
    // Control: the same session refreshes while the root exists.
    let healthy = session.call_tool("healthy", "ripr_refresh", json!({"base": "main"}), timeout)?;
    let healthy = structured_tool_success(&healthy, "healthy ripr_refresh")?;
    if healthy.pointer("/attempt/state").and_then(Value::as_str) != Some("completed") {
        return Err(format!("control refresh must complete: {healthy}"));
    }

    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    if root.exists() {
        return Err(format!(
            "fixture root remained after removal: {}",
            root.display()
        ));
    }
    let gone = session.call_tool("gone", "ripr_refresh", json!({"base": "main"}), timeout)?;
    let recovery = refresh_failure_recovery(&gone)
        .ok_or_else(|| format!("refresh on a deleted root lost its recovery: {gone}"))?;
    if !recovery.contains("restart the server")
        || !recovery.contains("--root")
        || recovery.starts_with("retry")
    {
        return Err(format!(
            "a deleted root must recover by restart, not retry: {recovery}"
        ));
    }
    // The structured remedy carries the same no-retry verdict as the prose.
    let gone_remedy = gone
        .pointer("/result/structuredContent/attempt/failure/remedy/retry_stated")
        .or_else(|| gone.pointer("/result/structuredContent/failure/remedy/retry_stated"));
    if gone_remedy != Some(&Value::Bool(false)) {
        return Err(format!(
            "a deleted root's remedy must state no retry: {gone}"
        ));
    }

    let attempts =
        session.call_tool("attempts", "ripr_list_repair_attempts", json!({}), timeout)?;
    if attempts.pointer("/result/isError").and_then(Value::as_bool) != Some(true) {
        return Err(format!(
            "attempt list on a deleted root must refuse: {attempts}"
        ));
    }
    let failure = attempts
        .pointer("/result/structuredContent/failure")
        .ok_or_else(|| format!("attempt list lost its typed failure: {attempts}"))?;
    let failure_recovery = failure
        .get("recovery")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if failure.get("code").and_then(Value::as_str) != Some("workspace_unavailable")
        || !failure_recovery.contains("restart the server")
        || !failure_recovery.contains("--root")
        || failure.pointer("/remedy/retry_stated") != Some(&Value::Bool(false))
    {
        return Err(format!(
            "attempt list on a deleted root must be workspace_unavailable with restart: {attempts}"
        ));
    }
    Ok(())
}

/// #15321: on a shallow clone whose base tip was fetched alone, the real
/// `git diff base...HEAD` finds no merge base; the refresh recovery must
/// name the history fetch, not a bare retry that fails the same way.
#[test]
fn shallow_clone_without_merge_base_recovers_by_fetching_history() -> Result<(), String> {
    let origin = install_b4_repair_ready_fixture()?;
    let _origin_cleanup = FixtureGuard {
        root: origin.clone(),
    };
    // Move `main` on so its tip is not on `journey`'s history either.
    fixture_git_ok(&origin, &["checkout", "-q", "main"])?;
    std::fs::write(origin.join("README"), "main moves on\n").map_err(|error| error.to_string())?;
    commit_fixture(&origin, "main moves")?;
    fixture_git_ok(&origin, &["checkout", "-q", "journey"])?;

    // A spaced clone path: the fetch command must keep it one argument.
    let clone = origin.with_file_name(format!(
        "{} shallow",
        origin
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("fixture root has no name")?
    ));
    let _clone_cleanup = FixtureGuard {
        root: clone.clone(),
    };
    let parent = origin.parent().ok_or("fixture root has no parent")?;
    let origin_url = format!("file://{}", origin.display());
    let clone_arg = clone.to_string_lossy().to_string();
    fixture_git_ok(
        parent,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--branch",
            "journey",
            &origin_url,
            &clone_arg,
        ],
    )?;
    fixture_git_ok(
        &clone,
        &[
            "fetch",
            "-q",
            "--depth",
            "1",
            "origin",
            "main:refs/remotes/origin/main",
        ],
    )?;
    if !clone.join(".git").join("shallow").is_file() {
        return Err("the fixture clone must be shallow".to_string());
    }

    let mut session = SequentialStdio::spawn(&clone)?;
    let timeout = Duration::from_mins(3);
    session.call("discover", "server/discover", json!({}), timeout)?;
    let failed = session.call_tool(
        "shallow",
        "ripr_refresh",
        json!({"base": "origin/main"}),
        timeout,
    )?;
    let failed = structured_tool_success(&failed, "shallow ripr_refresh")?;
    if failed.pointer("/attempt/state").and_then(Value::as_str) != Some("failed")
        || failed
            .pointer("/attempt/failure/detail")
            .and_then(Value::as_str)
            .is_none_or(|detail| !detail.contains("no merge base"))
    {
        return Err(format!(
            "shallow refresh must fail on the merge base: {failed}"
        ));
    }
    let recovery = failed
        .pointer("/attempt/failure/recovery")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !recovery.starts_with("fetch the missing history")
        || !recovery.contains("fetch --unshallow")
        || !recovery.contains("fetch-depth: 0")
        || !recovery.contains(r#""base":"origin/main""#)
    {
        return Err(format!(
            "shallow recovery must name the history fetch before the retry: {recovery}"
        ));
    }
    // The whole spaced root arrives quoted as one `-C` argument.
    // On Windows the command spells the root as every printed command does:
    // forward slashes and no verbatim prefix (#15601).
    // The server prints the canonical root, not a short name like `RUNNER~1`.
    let clone_text = clone
        .canonicalize()
        .map_err(|error| error.to_string())?
        .display()
        .to_string();
    let clone_text = clone_text.trim_start_matches(r"\\?\").to_string();
    let quoted_root = if cfg!(windows) {
        format!("\"{}\"", clone_text.replace('\\', "/"))
    } else {
        format!("'{clone_text}'")
    };
    if !clone_text.contains(' ')
        || !recovery.contains(&format!("git -C {quoted_root} fetch --unshallow"))
    {
        return Err(format!(
            "shallow recovery must quote the spaced root {clone_text:?} as one argument: {recovery}"
        ));
    }

    // The printed root is one Git accepts: run the fetch with exactly that
    // spelling, then the named retry finds the merge base.
    let printed_root = quoted_root.trim_matches(['\'', '"']);
    fixture_git_ok(
        Path::new("."),
        &["-C", printed_root, "fetch", "-q", "--unshallow"],
    )?;
    if clone.join(".git").join("shallow").is_file() {
        return Err("the printed history fetch must leave the clone complete".to_string());
    }
    let retried = session.call_tool(
        "retry",
        "ripr_refresh",
        json!({"base": "origin/main"}),
        timeout,
    )?;
    let retried = structured_tool_success(&retried, "retried ripr_refresh")?;
    if retried
        .pointer("/attempt/failure/detail")
        .and_then(Value::as_str)
        .is_some_and(|detail| detail.contains("no merge base"))
    {
        return Err(format!(
            "the retry after the history fetch must find the merge base: {retried}"
        ));
    }
    Ok(())
}

/// A directory with a project marker but no Git work tree is a validated root,
/// yet refresh can never succeed there; status must say so up front.
#[test]
fn status_reports_the_missing_git_work_tree_precondition() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    // The repository's cargo config points TMPDIR inside its own work tree, so
    // the default temp dir is not Git-free; the system `/tmp` is.
    let base = std::path::PathBuf::from("/tmp");
    if !cfg!(unix) || !base.is_dir() {
        return Ok(());
    }
    let root = base.join(format!(
        "ripr-mcp-stdio-nogit-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"nogit\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n")
        .map_err(|error| error.to_string())?;
    if root
        .ancestors()
        .any(|ancestor| ancestor.join(".git").exists())
    {
        return Err("the temp directory sits inside a Git work tree".to_string());
    }
    let mut session = SequentialStdio::spawn(&root)?;
    let timeout = Duration::from_mins(1);
    session.call("discover", "server/discover", json!({}), timeout)?;
    let status = session.call_tool("status", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "ripr_workspace_status")?;
    if status.pointer("/workspace/workspace_state") != Some(&json!("ready"))
        || status.pointer("/workspace/root/git_work_tree") != Some(&json!("not_detected"))
        || !status
            .pointer("/workspace/limitations")
            .and_then(Value::as_array)
            .is_some_and(|limitations| {
                limitations
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|text| text.contains("no Git work tree"))
            })
    {
        return Err(format!("status must report the Git precondition: {status}"));
    }
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), timeout)?;
    let refresh = structured_tool_success(&refresh, "ripr_refresh")?;
    let recovery = refresh
        .pointer("/attempt/failure/recovery")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if refresh.pointer("/attempt/state").and_then(Value::as_str) != Some("failed")
        || !recovery.contains("Git work tree")
        || recovery.contains("`base` argument")
    {
        return Err(format!(
            "refresh must fail naming the Git root precondition: {refresh}"
        ));
    }

    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    let mut inside = SequentialStdio::spawn(&root)?;
    inside.call("discover", "server/discover", json!({}), timeout)?;
    let status = inside.call_tool("status", "ripr_workspace_status", json!({}), timeout)?;
    let status = structured_tool_success(&status, "ripr_workspace_status")?;
    if status.pointer("/workspace/root/git_work_tree").is_some() {
        return Err(format!("a Git work tree keeps the v1 shape: {status}"));
    }
    Ok(())
}

/// `ripr_prepare_repair` transactions are in-memory session state; the
/// not-found wording must not imply a durable store ever held them.
#[test]
fn unknown_attempt_wording_does_not_claim_a_durable_store_for_session_ids() -> Result<(), String> {
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    let timeout = Duration::from_mins(1);
    session.call("discover", "server/discover", json!({}), timeout)?;
    let attempt_id = format!("repair-attempt:sha256:{}", "0".repeat(64));
    for (tool, argument) in [
        ("ripr_get_repair_attempt", "attempt_id"),
        ("ripr_get_receipt_status", "receipt_id"),
    ] {
        let reply = session.call_tool(tool, tool, json!({ argument: attempt_id }), timeout)?;
        let failure = reply
            .pointer("/result/structuredContent/failure")
            .ok_or_else(|| format!("{tool} must fail typed: {reply}"))?;
        let text = failure.to_string();
        if failure.get("code") != Some(&json!("attempt_not_found"))
            || !text.contains("memory")
            || !text.contains("ripr_prepare_repair")
            || text.contains("exists in this session or in the durable store")
        {
            return Err(format!("{tool} wording is inaccurate: {failure}"));
        }
    }
    Ok(())
}

/// Exposed-match-arm fixture (#8717): main holds `price` with the old arm
/// values, the checked-out `feat` branch changes them, and `tests/t.rs`
/// asserts `price(Kind::A) == 1` so the shared seam classifier grips the
/// changed arm. The producer's finding-level facts still carry a strong
/// directly-related test on a test-surface path, which is exactly the shape
/// that used to make MCP report the item repair-ready while `ripr repair`
/// refused its seam.
fn install_exposed_match_arm_fixture() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-stdio-repair-parity-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"parity-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nname = \"parity_fixture\"\npath = \"src/lib.rs\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub enum Kind { A, B, C }\npub fn price(k: Kind) -> u32 {\n    match k { Kind::A => 1, Kind::B => 2, Kind::C => 3 }\n}\npub fn total(v: &[u32]) -> u32 { v.iter().sum() }\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/t.rs"),
        "use parity_fixture::*;\n#[test] fn a() { assert_eq!(price(Kind::A), 1); }\n#[test] fn t() { assert!(total(&[1, 2]) >= 3 && total(&[1, 2]) <= 3); }\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), "/target\n").map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@ripr.invalid"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "base")?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "feat"])?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub enum Kind { A, B, C }\npub fn price(k: Kind) -> u32 {\n    match k { Kind::A => 1, Kind::B => 5, Kind::C => 30 }\n}\npub fn total(v: &[u32]) -> u32 { v.iter().sum::<u32>() + 1 }\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/t.rs"),
        "use parity_fixture::*;\n#[test] fn a() { assert_eq!(price(Kind::A), 1); }\n#[test] fn t() { assert!(total(&[1, 2]) >= 3 && total(&[1, 2]) <= 3); }\n#[test] fn b() { assert_eq!(price(Kind::B), 5); assert_eq!(price(Kind::A), 1); }\n",
    )
    .map_err(|error| error.to_string())?;
    commit_fixture(&root, "change arms")?;
    Ok(root)
}

/// What `ripr repair <item>` says about one finding id: `None` when the
/// shared gate admits it, else the refusal text. The CLI is the authority
/// the MCP readiness projection must never exceed (#8717).
fn cli_repair_refusal(root: &Path, finding_id: &str) -> Result<Option<String>, String> {
    let output = worktree_ripr()
        .args(["repair", finding_id, "--root"])
        .arg(root)
        .output()
        .map_err(|error| format!("spawn ripr repair: {error}"))?;
    if output.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&output.stderr).into_owned()))
}

/// #22115: over stdio, `ripr_prepare_repair` on a moved threshold names
/// input `10` and keeps `--was '10 <= value'` on the manual stub route the
/// server actually produces — not the new `11` condition without `--was`.
#[cfg(feature = "lang-rust")]
#[test]
fn mcp_prepare_repair_names_was_and_ten_on_moved_threshold() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_moved_threshold_no_tests_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool(
        "refresh",
        "ripr_refresh",
        json!({ "base": "HEAD~1" }),
        REFRESH_TIMEOUT,
    )?;
    let refresh = structured_tool_success(&refresh, "ripr_refresh moved-threshold")?;
    if refresh["attempt"]["state"] != "completed" {
        return Err(format!("refresh must complete: {refresh}"));
    }
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps moved-threshold")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    let item = items
        .iter()
        .find(|item| {
            item["class"].as_str() != Some("exposed")
                && item["canonical_id"]
                    .as_str()
                    .is_some_and(|id| id.contains("predicate") || id.contains("gate"))
        })
        .ok_or_else(|| format!("fixture must yield a non-exposed predicate gap: {list}"))?;
    let canonical_id = item["canonical_id"]
        .as_str()
        .ok_or("item omitted canonical_id")?;
    let prepare = session.call_tool(
        "prepare-moved-threshold",
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair moved-threshold")?;
    if prepare["repair_packet_ready"] != false {
        return Err(format!("moved-threshold prepare must refuse: {prepare}"));
    }
    let reason = prepare["ineligibility"]["reason"]
        .as_str()
        .ok_or_else(|| format!("prepare must name an ineligibility reason: {prepare}"))?;
    if reason != "seam_gate_refused" {
        return Err(format!(
            "moved-threshold uses the shared gate refusal on this fixture, got {reason}: {prepare}"
        ));
    }
    let command = prepare["next"]["stub_route"]["command"]
        .as_str()
        .ok_or_else(|| format!("prepare must carry stub_route.command: {prepare}"))?;
    let expected_command = if cfg!(windows) {
        "ripr agent stub --at src/lib.rs:2 --kind predicate --was \"10 <= value\""
    } else {
        "ripr agent stub --at src/lib.rs:2 --kind predicate --was '10 <= value'"
    };
    if command != expected_command {
        return Err(format!(
            "prepare must name the exact stub command\nexpected: {expected_command}\ngot: {command}"
        ));
    }
    let stub = worktree_ripr()
        .current_dir(&root)
        .args([
            "agent",
            "stub",
            "--at",
            "src/lib.rs:2",
            "--kind",
            "predicate",
            "--was",
            "10 <= value",
        ])
        .output()
        .map_err(|error| format!("spawn stub command: {error}"))?;
    let stdout = String::from_utf8_lossy(&stub.stdout);
    if !stdout.contains("Inputs from the changed code: value = 10") {
        return Err(format!(
            "the stub the server named must suggest input 10, not 11:\n{stdout}\n{}",
            String::from_utf8_lossy(&stub.stderr)
        ));
    }
    if stdout.contains("value = 11") {
        return Err(format!("stub must not suggest 11:\n{stdout}"));
    }
    Ok(())
}

/// #8717: `ripr_prepare_repair`, the `ripr_list_gaps` summary and
/// `ripr_get_gap` must not call an item repair-ready when the shared repair
/// gate behind `ripr repair` refuses its seam. Before the fix MCP returned a
/// ready packet with an `awaiting_edit` attempt while the CLI refused the
/// same item. The `price` arms share one line, so the arm reading cannot
/// show which arm `a`'s input selects (#15359): the gate refuses the arm as
/// route-not-ready, never as gripped.
#[cfg(feature = "lang-rust")]
#[test]
fn mcp_readiness_never_exceeds_the_cli_repair_gate() -> Result<(), String> {
    const ARM: &str = "gap:rust:src/lib.rs:price:match_arm:match_arm:kind_a";
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_exposed_match_arm_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    let refresh = structured_tool_success(&refresh, "ripr_refresh")?;
    if refresh["snapshot"]["finding_count"].as_u64().unwrap_or(0) < 2 {
        return Err(format!(
            "fixture must yield the arm and total findings: {refresh}"
        ));
    }
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    if !items.iter().any(|item| item["canonical_id"] == ARM) {
        return Err(format!("fixture lost the match-arm item {ARM}: {list}"));
    }

    let mut cli_refusals = 0;
    for item in items {
        let id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        let gap = session.call_tool(
            &format!("gap-{id}"),
            "ripr_get_gap",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let gap = structured_tool_success(&gap, "ripr_get_gap")?;
        let finding_id = gap["item"]["finding_id"]
            .as_str()
            .ok_or("gap omitted finding_id")?
            .to_string();
        let prepare = session.call_tool(
            &format!("prepare-{id}"),
            "ripr_prepare_repair",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
        let list_ready = item["repair_packet_ready"] == true;
        // One readiness fact across the three MCP surfaces.
        if gap["item"]["readiness"]["repair_packet_ready"] != item["repair_packet_ready"]
            || prepare["repair_packet_ready"] != item["repair_packet_ready"]
        {
            return Err(format!(
                "MCP surfaces disagree on readiness for {id}: list={item} gap={} prepare={prepare}",
                gap["item"]["readiness"]
            ));
        }
        let refusal = cli_repair_refusal(&root, &finding_id)?;
        // The projection is conservative: a CLI refusal is never MCP-ready.
        if refusal.is_some() {
            cli_refusals += 1;
            if list_ready || !prepare["attempt"].is_null() {
                return Err(format!(
                    "MCP called {id} repair-ready (attempt {}) but `ripr repair {finding_id}` refuses: {}",
                    prepare["attempt"],
                    refusal.unwrap_or_default()
                ));
            }
            if item["repair_ineligibility"].as_str().is_none()
                || prepare["ineligibility"]["reason"] != item["repair_ineligibility"]
            {
                return Err(format!(
                    "the refusal must be typed and identical on list and prepare for {id}: {item} {prepare}"
                ));
            }
        }
        if id == ARM {
            let refusal = refusal.ok_or("`ripr repair` must refuse the one-line arm")?;
            if !refusal.contains("not ready for an automatic repair")
                || !refusal.contains("cannot show that its input reaches the changed branch")
            {
                return Err(format!("CLI refusal changed shape: {refusal}"));
            }
            // The gate refuses the arm, so the typed next step is a by-hand
            // test with the worktree re-check, as data rather than a prose
            // retry hint.
            if prepare["next"]["kind"] != "write_test_by_hand"
                || prepare["next"]["reason"] != "seam_gate_refused"
                || prepare["next"]["after_editing_tests"]["mcp"]["arguments"]["source"]
                    != "worktree"
            {
                return Err(format!(
                    "one-line arm refusal lost its next step: {prepare}"
                ));
            }
            if item["repair_ineligibility"] != "seam_gate_refused"
                || prepare["ineligibility"]["reason"] != "seam_gate_refused"
                || prepare["repair_packet_ready"] != false
                || !prepare["attempt"].is_null()
            {
                return Err(format!(
                    "the one-line arm must refuse typed with no attempt: {item} {prepare}"
                ));
            }
            let reason = gap["item"]["readiness"]["reason"].as_str().unwrap_or("");
            if !reason.contains("cannot show that its input reaches the changed branch") {
                return Err(format!(
                    "get_gap readiness must carry the shared validator's reason: {reason}"
                ));
            }
        }
    }
    if cli_refusals < 2 {
        return Err(format!(
            "both fixture items are refused by `ripr repair`; observed {cli_refusals}"
        ));
    }
    Ok(())
}

/// Positive half of the parity control (#8717): the B4 boundary item MCP
/// reports repair-ready is the item `ripr repair` starts.
#[cfg(feature = "lang-rust")]
#[test]
fn mcp_ready_item_is_the_item_the_cli_repair_gate_admits() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    // The before phase's premise check wants Cargo's `target/` ignored; the
    // admission this control compares is the resolver's, which runs first.
    std::fs::write(root.join(".gitignore"), "/target\n").map_err(|error| error.to_string())?;
    commit_fixture(&root, "ignore target")?;
    let mut session = SequentialStdio::spawn_with_env(&root, &[("RIPR_MCP_TOOLS_LIST", "full")])?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let catalog = session.call("catalog", "tools/list", json!({}), REPLY_TIMEOUT)?;
    let schema = advertised_prepare_schema(&catalog)?;
    let before_refresh = session.call_tool(
        "before-refresh",
        "ripr_prepare_repair",
        json!({ "canonical_id": "gap:before-first-refresh" }),
        REPLY_TIMEOUT,
    )?;
    if before_refresh.pointer("/result/isError") != Some(&json!(true))
        || before_refresh.pointer("/result/structuredContent/failure/code")
            != Some(&json!("no_snapshot"))
    {
        return Err(format!(
            "prepare before refresh lost its typed failure: {before_refresh}"
        ));
    }
    let failure = before_refresh
        .pointer("/result/structuredContent")
        .ok_or("prepare failure omitted structuredContent")?;
    check_prepare_schema_fields(&schema, failure)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let ready: Vec<&Value> = list["items"]
        .as_array()
        .ok_or("list omitted items")?
        .iter()
        .filter(|item| item["repair_packet_ready"] == true)
        .collect();
    if ready.is_empty() {
        return Err(format!("B4 must yield a repair-ready item: {list}"));
    }
    for item in ready {
        let id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        let prepare = session.call_tool(
            "prepare",
            "ripr_prepare_repair",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
        check_prepare_schema_fields(&schema, &prepare)?;
        if prepare.get("inline_test_module") != Some(&Value::Null) {
            return Err(format!(
                "external-test packet must emit inline_test_module: null: {prepare}"
            ));
        }
        let replay = session.call_tool(
            "prepare-replay",
            "ripr_prepare_repair",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let replay = structured_prepare_document(&replay, "prepare replay")?;
        if replay != prepare {
            return Err(format!(
                "prepare replay changed the stored packet: {replay}"
            ));
        }
        check_prepare_schema_fields(&schema, &replay)?;
        let finding_id = prepare["attempt"]["finding_id"]
            .as_str()
            .ok_or_else(|| format!("ready prepare lost its finding id: {prepare}"))?;
        if let Some(refusal) = cli_repair_refusal(&root, finding_id)? {
            return Err(format!(
                "MCP-ready {id} must be admitted by `ripr repair {finding_id}`: {refusal}"
            ));
        }
    }
    Ok(())
}

/// #5516 fixture: the weak-boundary shape (`age > 18` widened to `>= 18`,
/// pinned only by `is_adult(30)`), but the only test is the crate's own inline
/// `#[cfg(test)] mod tests` in `src/lib.rs` (the default `cargo new --lib`
/// layout). `second_module` adds a second candidate inline module, which the
/// CLI cage refuses as ambiguous.
fn install_inline_test_fixture(second_module: bool) -> Result<PathBuf, String> {
    let root = install_weak_boundary_fixture()?;
    std::fs::remove_file(root.join("tests/adult.rs")).map_err(|error| error.to_string())?;
    std::fs::remove_dir(root.join("tests")).map_err(|error| error.to_string())?;
    let mut source = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n\n#[cfg(test)]\nmod tests {\n    use super::is_adult;\n\n    #[test]\n    fn adult_is_recognized() {\n        assert!(is_adult(30));\n    }\n}\n".to_string();
    if second_module {
        source.push_str("\n#[cfg(test)]\nmod more_tests {\n    use super::is_adult;\n\n    #[test]\n    fn child_is_not_recognized() {\n        assert!(!is_adult(3));\n    }\n}\n");
    }
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    commit_fixture(&root, "inline tests")?;
    Ok(root)
}

/// Agent-experience MCP audit findings 2, 4a: a failed refresh is an error on
/// the wire (not `isError:false` with the failure buried in `attempt`), keeps
/// the last-known-good pointer, and every refresh states top-level whether it
/// is fresh for the working tree and how to re-check after editing tests.
/// #13273: the retained zero-item snapshot's `empty_scope_hint.why` describes
/// the base THAT snapshot analyzed, never a later failed request's base; the
/// failed request stays honest through `requested_base` and the typed
/// `attempt.failure`.
#[cfg(feature = "lang-rust")]
#[test]
fn failed_refresh_is_an_error_and_refresh_states_freshness_and_verify_route() -> Result<(), String>
{
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_exposed_match_arm_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    // Point the default branch at HEAD so the default-base committed diff is
    // empty: the good refresh commits a real zero-item `no_scope` snapshot
    // whose hint names the default base (the source identity the failed
    // requests below must not relabel).
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    let committed_diff = common::fixture_git::fixture_git_output(&root, &["diff", "main...HEAD"])?;
    if !committed_diff.trim().is_empty() {
        return Err("fixture must have an empty committed default-branch diff".to_string());
    }
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;

    let good = session.call_tool("good", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    if good.pointer("/result/isError") != Some(&json!(false)) {
        return Err(format!(
            "a completed refresh must stay isError:false: {good}"
        ));
    }
    let good = structured_tool_success(&good, "ripr_refresh")?;
    if good["fresh_for_working_tree"] != json!(true)
        || good["verify"]["mcp"]["tool"] != "ripr_refresh"
        || good["verify"]["mcp"]["arguments"]["source"] != "worktree"
    {
        return Err(format!(
            "a clean committed refresh must state freshness and the verify route: {good}"
        ));
    }
    // Non-vacuous source identity: the good refresh really is the default-base
    // empty-scope snapshot, so the retained-hint assertions below have a real
    // sentence to defend.
    if good.pointer("/snapshot/outcome_kind") != Some(&json!("no_scope"))
        || good.pointer("/snapshot/analysis_status") != Some(&json!("not_analyzed"))
        || good.pointer("/snapshot/total_items") != Some(&json!(0))
    {
        return Err(format!(
            "default-base refresh must commit a zero-item no_scope snapshot: {good}"
        ));
    }
    let good_hint = good
        .pointer("/empty_scope_hint/why")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("default-base no_scope refresh must carry a hint: {good}"))?;
    if !good_hint.contains("default base") || good_hint.contains("requested base") {
        return Err(format!(
            "default-base hint must name the default base, not a requested one: {good_hint}"
        ));
    }
    // #13096: a default-base no_scope snapshot names the last-commit retry.
    if !good
        .pointer("/empty_scope_hint/pass_base_last_commit")
        .and_then(Value::as_str)
        .is_some_and(|route| route.contains("HEAD~1"))
    {
        return Err(format!("default-base hint must name HEAD~1: {good}"));
    }
    let snapshot_id = good["snapshot"]["snapshot_id"].clone();
    let good_snapshot = good["snapshot"].clone();
    let good_why = good["empty_scope_hint"]["why"].clone();

    // A wrong base fails closed: the typed failure and the honest
    // `requested_base` describe THIS request, while the retained snapshot and
    // its hint stay byte-identical to the good refresh.
    let failed = session.call_tool(
        "failed",
        "ripr_refresh",
        json!({ "base": "no-such-ref-for-the-audit" }),
        REFRESH_TIMEOUT,
    )?;
    if failed.pointer("/result/isError") != Some(&json!(true)) {
        return Err(format!("a failed refresh must be isError:true: {failed}"));
    }
    let failed = failed
        .pointer("/result/structuredContent")
        .cloned()
        .ok_or("failed refresh omitted structuredContent")?;
    if failed["attempt"]["state"] != "failed"
        || failed["attempt"]["failure"]["code"].as_str().is_none()
        || failed["last_known_good"]["snapshot_id"] != snapshot_id
        || failed["fresh_for_working_tree"] != json!(false)
    {
        return Err(format!(
            "a failed refresh keeps the typed failure and last-known-good and is not fresh: {failed}"
        ));
    }
    if failed.get("requested_base") != Some(&json!("no-such-ref-for-the-audit")) {
        return Err(format!(
            "the failed request must stay honest about the base it asked for: {failed}"
        ));
    }
    // #13273 removal control: deriving the retained hint from the request's
    // base again names `no-such-ref-for-the-audit` here and fails this check.
    // #17007: the retained summary is unchanged except for the additive
    // stale marker that says it does not answer the failed request.
    let mut failed_snapshot = failed["snapshot"].clone();
    if failed_snapshot["stale"] != json!(true) {
        return Err(format!(
            "the retained snapshot must be marked stale: {failed}"
        ));
    }
    if let Some(object) = failed_snapshot.as_object_mut() {
        for key in [
            "stale",
            "freshness_state",
            "retained_from",
            "failed_request_base",
        ] {
            object.remove(key);
        }
    }
    if failed_snapshot != good_snapshot {
        return Err(format!(
            "a failed attempt must never replace the retained snapshot object: {failed}"
        ));
    }
    let retained_why = &failed["empty_scope_hint"]["why"];
    if retained_why != &good_why {
        return Err(format!(
            "retained hint inherited the failed request's base: good {good_why} vs failed {retained_why}"
        ));
    }

    // The issue's literal repro: a malformed ripr.toml fails a nondefault-base
    // request with `config_invalid` and still retains the default-base
    // snapshot, unchanged and still explained by its own base.
    std::fs::write(root.join("ripr.toml"), "not valid toml =\n")
        .map_err(|error| error.to_string())?;
    let invalid = session.call_tool(
        "invalid-config",
        "ripr_refresh",
        json!({ "base": "HEAD~1" }),
        REFRESH_TIMEOUT,
    )?;
    if invalid.pointer("/result/isError") != Some(&json!(true)) {
        return Err(format!(
            "a config_invalid refresh must be isError:true: {invalid}"
        ));
    }
    let invalid = invalid
        .pointer("/result/structuredContent")
        .cloned()
        .ok_or("config_invalid refresh omitted structuredContent")?;
    let mut invalid_snapshot = invalid["snapshot"].clone();
    if let Some(object) = invalid_snapshot.as_object_mut() {
        for key in [
            "stale",
            "freshness_state",
            "retained_from",
            "failed_request_base",
        ] {
            object.remove(key);
        }
    }
    if invalid_snapshot != good_snapshot {
        return Err(format!(
            "a config_invalid attempt must never replace the retained snapshot object: {invalid}"
        ));
    }
    if invalid.pointer("/attempt/failure/code") != Some(&json!("config_invalid"))
        || invalid.get("requested_base") != Some(&json!("HEAD~1"))
        || invalid.pointer("/last_known_good/snapshot_id") != Some(&snapshot_id)
        || invalid["snapshot"]["stale"] != json!(true)
        || invalid["snapshot"]["failed_request_base"] != json!("HEAD~1")
        || invalid.get("empty_scope_hint") != good.get("empty_scope_hint")
    {
        return Err(format!(
            "config_invalid must keep the typed failure, the honest requested_base and the unchanged retained hint: {invalid}"
        ));
    }
    // Recovery: with the configuration fixed, the default-base refresh keeps
    // the original no-scope identity and its default-base explanation.
    std::fs::remove_file(root.join("ripr.toml")).map_err(|error| error.to_string())?;
    let recovered = session.call_tool("recovered", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    let recovered = structured_tool_success(&recovered, "recovered ripr_refresh")?;
    if recovered.pointer("/snapshot/snapshot_id") != Some(&snapshot_id)
        || recovered.pointer("/snapshot/outcome_kind") != Some(&json!("no_scope"))
        || recovered.get("empty_scope_hint") != good.get("empty_scope_hint")
        || recovered.get("requested_base").is_some()
        || recovered.pointer("/snapshot/stale").is_some()
        || recovered.pointer("/snapshot/retained_from").is_some()
    {
        return Err(format!(
            "the recovered default-base refresh must keep the original no-scope identity and hint: {recovered}"
        ));
    }
    Ok(())
}

/// #5516: `ripr_prepare_repair` accepts the inline-only seam the CLI before
/// phase accepts, states the module confinement, and refuses the same
/// ambiguous two-module case. The admission is the shared seam validator, so
/// MCP-ready never exceeds `ripr repair`.
#[cfg(feature = "lang-rust")]
#[test]
fn mcp_prepare_repair_agrees_with_the_cli_on_inline_test_seams() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    for (second_module, expect_ready) in [(false, true), (true, false)] {
        let root = install_inline_test_fixture(second_module)?;
        let _guard = FixtureGuard { root: root.clone() };
        let mut session =
            SequentialStdio::spawn_with_env(&root, &[("RIPR_MCP_TOOLS_LIST", "full")])?;
        session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
        let catalog = session.call("catalog", "tools/list", json!({}), REPLY_TIMEOUT)?;
        let schema = advertised_prepare_schema(&catalog)?;
        let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
        structured_tool_success(&refresh, "ripr_refresh")?;
        let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
        let list = structured_tool_success(&list, "ripr_list_gaps")?;
        let items = list["items"].as_array().ok_or("list omitted items")?;
        if items.is_empty() {
            return Err(format!("inline fixture must yield an item: {list}"));
        }
        let mut ready_count = 0;
        for item in items {
            let id = item["canonical_id"].as_str().ok_or("item omitted id")?;
            let prepare = session.call_tool(
                "prepare",
                "ripr_prepare_repair",
                json!({ "canonical_id": id }),
                REPLY_TIMEOUT,
            )?;
            let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
            check_prepare_schema_fields(&schema, &prepare)?;
            if prepare["repair_packet_ready"] == true {
                // Replay before the CLI starts a durable attempt: identical bytes.
                let replay = session.call_tool(
                    "prepare-replay-early",
                    "ripr_prepare_repair",
                    json!({ "canonical_id": id }),
                    REPLY_TIMEOUT,
                )?;
                let replay = structured_prepare_document(&replay, "inline prepare replay")?;
                if replay != prepare {
                    return Err(format!(
                        "inline prepare replay changed the packet: {replay}"
                    ));
                }
            }
            let gap = session.call_tool(
                "gap",
                "ripr_get_gap",
                json!({ "canonical_id": id }),
                REPLY_TIMEOUT,
            )?;
            let gap = structured_tool_success(&gap, "ripr_get_gap")?;
            let finding_id = gap["item"]["finding_id"].as_str().ok_or("no finding id")?;
            let refusal = cli_repair_refusal(&root, finding_id)?;
            if second_module && refusal.is_none() {
                return Err(format!(
                    "two candidate inline modules: the CLI must refuse {finding_id}"
                ));
            }
            let ready = prepare["repair_packet_ready"] == true;
            if ready && refusal.is_some() {
                return Err(format!(
                    "MCP-ready {id} exceeds the CLI gate: {}",
                    refusal.unwrap_or_default()
                ));
            }
            if ready {
                ready_count += 1;
                if prepare["allowed_edit_surface"] != json!(["src/lib.rs"])
                    || prepare["inline_test_module"]["file"] != "src/lib.rs"
                    || prepare["inline_test_module"]["module"] != "tests"
                    || !prepare["must_not_change"][0]
                        .as_str()
                        .unwrap_or("")
                        .contains("only insert new test functions inside the existing `#[cfg(test)] mod tests`")
                {
                    return Err(format!("inline boundary not stated: {prepare}"));
                }
                let replay = session.call_tool(
                    "prepare-replay",
                    "ripr_prepare_repair",
                    json!({ "canonical_id": id }),
                    REPLY_TIMEOUT,
                )?;
                let replay = structured_prepare_document(&replay, "inline prepare replay")?;
                // The CLI start above made a live durable attempt for this
                // seam (#15244): prepare now discloses it instead of replaying.
                if replay["ineligibility"]["reason"] != "durable_attempt_awaiting"
                    || !replay["attempt"].is_null()
                    || replay["existing_attempt"]["origin"] != "durable_cli"
                {
                    return Err(format!(
                        "prepare after the CLI start must disclose the durable attempt: {replay}"
                    ));
                }
                check_prepare_schema_fields(&schema, &replay)?;
            } else if prepare.get("inline_test_module").is_some() {
                return Err(format!(
                    "ineligible packet must omit its inline boundary: {prepare}"
                ));
            }
        }
        if (ready_count > 0) != expect_ready {
            return Err(format!(
                "second_module={second_module}: expected ready={expect_ready}, saw {ready_count} ready of {list}"
            ));
        }
    }
    Ok(())
}

/// #9108 production path: a refresh under `RIPR_REPO_EXPOSURE_SEAM_LIMIT=1`
/// truncates the repo-wide inventory (`gather_seam_inventory` reads the same
/// authority `ripr repair` does), so every item refuses with the typed
/// `seam_inventory_truncated` reason and no attempt, exactly where
/// `ripr repair` errors. The same repository without the limit is the control:
/// the B4 item is repair-ready and not refused for truncation.
#[cfg(feature = "lang-rust")]
#[test]
fn truncated_seam_inventory_refuses_repair_readiness_over_stdio() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    const TRUNCATED: &str = "seam_inventory_truncated";
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target\n").map_err(|error| error.to_string())?;
    // A second seam makes `limit=1` a real truncation (analyzed 1 < total 2).
    // It is private so the producer admits it no new-test proposal (#13538: a
    // public proposal-only seam is now ready on a complete inventory), keeping
    // the control's finding-level-unready item.
    let mut source =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    source.push_str("\nfn sign(x: i32) -> i32 {\n    if x > 0 { 1 } else { 2 }\n}\n");
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    commit_fixture(&root, "add a second seam")?;

    // Control: complete inventory, the B4 boundary item is repair-ready.
    let mut control = SequentialStdio::spawn(&root)?;
    control.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = control.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = control.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    let ready_id = items
        .iter()
        .find(|item| item["repair_packet_ready"] == true)
        .and_then(|item| item["canonical_id"].as_str())
        .ok_or_else(|| format!("control must yield a repair-ready item: {list}"))?
        .to_string();
    let control_unready_items = items
        .iter()
        .filter(|item| item["repair_packet_ready"] != true)
        .count();
    if items
        .iter()
        .any(|item| item["repair_ineligibility"] == TRUNCATED)
    {
        return Err(format!(
            "complete inventory must never refuse as truncated: {list}"
        ));
    }
    let finding_id = {
        let gap = control.call_tool(
            "gap",
            "ripr_get_gap",
            json!({ "canonical_id": ready_id }),
            REPLY_TIMEOUT,
        )?;
        let gap = structured_tool_success(&gap, "ripr_get_gap")?;
        gap["item"]["finding_id"]
            .as_str()
            .ok_or("gap omitted finding_id")?
            .to_string()
    };
    drop(control);
    if let Some(refusal) = cli_repair_refusal(&root, &finding_id)? {
        return Err(format!(
            "control: the CLI must admit {finding_id}: {refusal}"
        ));
    }

    // Truncated: same repository, seam limit 1.
    let mut session =
        SequentialStdio::spawn_with_env(&root, &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")])?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    // No `class` filter (#14327): a truncation-refused `exposed` item is not
    // an already-gripped one, so the default list must keep it.
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    let item = items
        .iter()
        .find(|item| item["canonical_id"] == ready_id.as_str())
        .ok_or_else(|| format!("truncated refresh lost {ready_id}: {list}"))?;
    if item["class"] != "exposed" {
        return Err(format!(
            "precondition (#14327): the truncation-refused item must be exposed: {item}"
        ));
    }
    if item["repair_packet_ready"] != false || item["repair_ineligibility"] != TRUNCATED {
        return Err(format!(
            "truncated inventory must refuse {ready_id} with {TRUNCATED}: {item}"
        ));
    }
    // Precedence: the truncation refusal outranks every finding-level gate
    // (the CLI errors before resolving any item), so every item, including
    // those that fail a finding-level gate on a complete inventory, carries it
    // on list, get and prepare.
    if control_unready_items == 0 {
        return Err("control must include a finding-level-unready item".to_string());
    }
    for item in items {
        let id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        if item["repair_packet_ready"] != false || item["repair_ineligibility"] != TRUNCATED {
            return Err(format!("list must refuse {id} as {TRUNCATED}: {item}"));
        }
        let gap = session.call_tool(
            &format!("gap-{id}"),
            "ripr_get_gap",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let gap = structured_tool_success(&gap, "ripr_get_gap")?;
        if gap["item"]["readiness"]["repair_packet_ready"] != false
            || !gap["item"]["readiness"]["reason"]
                .as_str()
                .unwrap_or("")
                .contains("seam inventory")
        {
            return Err(format!("get_gap must refuse {id} as {TRUNCATED}: {gap}"));
        }
        let prepare = session.call_tool(
            &format!("prepare-{id}"),
            "ripr_prepare_repair",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
        if prepare["repair_packet_ready"] != false
            || !prepare["attempt"].is_null()
            || prepare["ineligibility"]["reason"] != TRUNCATED
        {
            return Err(format!(
                "prepare must refuse {id} typed with no attempt under truncation: {prepare}"
            ));
        }
    }
    // The CLI refuses the same item for the same condition.
    let refusal = cli_repair_refusal_with_env(&root, &finding_id, "1")?
        .ok_or("`ripr repair` must refuse under the same seam limit")?;
    if !refusal.contains("inventory is truncated") {
        return Err(format!("CLI truncation refusal changed shape: {refusal}"));
    }
    Ok(())
}

/// #23758 production path: the seam limit is judged on the change, so a small
/// change in a repository past the repair ceiling keeps its repair item. The
/// B4 fixture gains `src/zbulk.rs` on `main` (10,200 generated comparisons,
/// two seams each, the generator the seam-inventory unit tests measure past
/// the ceiling), merged into `journey`, so the diff is still the one boundary
/// line. The module sorts after `src/lib.rs`, so the changed seam is inside
/// the capped whole-repository inventory of a repository the cap cuts. Over stdio the item is repair-ready and no item is refused as
/// truncated; the CLI resolver's half of the same rule is pinned by
/// `named_gap_item_resolves_in_a_repository_past_the_seam_ceiling`. The same
/// server under
/// `RIPR_REPO_EXPOSURE_SEAM_LIMIT=1` is the negative control: the change's own
/// seams are then past the limit, every item is refused, and the refusal
/// names the step an MCP client can take.
#[cfg(feature = "lang-rust")]
#[test]
fn small_change_past_the_seam_ceiling_is_repair_ready_over_stdio() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(5);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    const TRUNCATED: &str = "seam_inventory_truncated";
    const BULK_FUNCTIONS: usize = 10_200;
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    fixture_git_ok(&root, &["checkout", "-q", "main"])?;
    std::fs::write(root.join(".gitignore"), "/target\n").map_err(|error| error.to_string())?;
    let mut bulk = String::new();
    for n in 0..BULK_FUNCTIONS {
        bulk.push_str(&format!("pub fn bulk_{n}(v: i32) -> bool {{ v > {n} }}\n"));
    }
    std::fs::write(root.join("src/zbulk.rs"), bulk).map_err(|error| error.to_string())?;
    let mut lib =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    lib.push_str("\n\n\n\npub mod zbulk;\n");
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    commit_fixture(&root, "a large unrelated module")?;
    fixture_git_ok(&root, &["checkout", "-q", "journey"])?;
    fixture_git_ok(
        &root,
        &[
            "-c",
            "user.name=ripr fixture",
            "-c",
            "user.email=fixture@ripr.invalid",
            "merge",
            "-q",
            "--no-edit",
            "main",
        ],
    )?;

    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    if items
        .iter()
        .any(|item| item["repair_ineligibility"] == TRUNCATED)
    {
        return Err(format!(
            "a small change must not be refused for the repository's size: {list}"
        ));
    }
    let ready_id = items
        .iter()
        .find(|item| item["repair_packet_ready"] == true)
        .and_then(|item| item["canonical_id"].as_str())
        .ok_or_else(|| format!("the boundary item must be repair-ready: {list}"))?
        .to_string();
    if !ready_id.starts_with("gap:rust:src/lib.rs:") {
        return Err(format!(
            "the ready item must be the changed line's: {ready_id}"
        ));
    }
    // #23777: the CLI attempt still reads the capped whole-repository
    // inventory. The changed seam sorts before the 20,400 seams of
    // `src/zbulk.rs`, so the before phase would find it, but the after phase
    // refuses a snapshot the cap cut. The packet is ready and names no CLI
    // start that could not finish.
    let prepare = session.call_tool(
        "prepare",
        "ripr_prepare_repair",
        json!({ "canonical_id": ready_id }),
        REPLY_TIMEOUT,
    )?;
    let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
    if prepare["repair_packet_ready"] != true {
        return Err(format!("prepare must serve the ready packet: {prepare}"));
    }
    if !prepare["next"]["cli_repair_route"].is_null()
        || !prepare.to_string().contains("capped at the seam limit")
    {
        return Err(format!(
            "prepare must withhold the CLI start in a repository the cap cuts, with the reason: {prepare}"
        ));
    }
    drop(session);

    // The CLI start of the same item refuses before it writes an attempt, and
    // names the budget a shell user can set.
    let cli = worktree_ripr()
        .args(["repair", ready_id.as_str(), "--root"])
        .arg(&root)
        .env_remove("RIPR_REPO_EXPOSURE_SEAM_LIMIT")
        .output()
        .map_err(|error| format!("spawn ripr repair: {error}"))?;
    let cli_refusal = String::from_utf8_lossy(&cli.stderr);
    if cli.status.success()
        || !cli_refusal.contains("truncated at the seam limit")
        || !cli_refusal.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT")
    {
        return Err(format!(
            "`ripr repair` must refuse the start in a repository the cap cuts: {cli_refusal}"
        ));
    }
    if root
        .join("target/ripr/workflow/before.repo-exposure.json")
        .exists()
    {
        return Err("the refused start must not write a before snapshot".to_string());
    }

    // Negative control: under a limit of one the change itself is past it.
    let mut limited =
        SequentialStdio::spawn_with_env(&root, &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")])?;
    limited.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = limited.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = limited.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    if items.is_empty()
        || items
            .iter()
            .any(|item| item["repair_ineligibility"] != TRUNCATED)
    {
        return Err(format!(
            "a change past the limit must refuse every item: {list}"
        ));
    }
    let gap = limited.call_tool(
        "gap-limited",
        "ripr_get_gap",
        json!({ "canonical_id": ready_id }),
        REPLY_TIMEOUT,
    )?;
    let gap = structured_tool_success(&gap, "ripr_get_gap")?;
    let reason = gap["item"]["readiness"]["reason"].as_str().unwrap_or("");
    if !reason.contains("change's seam inventory is truncated")
        || !reason.contains("retry ripr_refresh with a nearer `base`")
    {
        return Err(format!(
            "the refusal must name the change and a step the client can take: {reason}"
        ));
    }
    let refusal = cli_repair_refusal_with_env(&root, &ready_id, "1")?
        .ok_or("`ripr repair` must refuse the gap id under the same seam limit")?;
    if !refusal.contains("inventory is truncated") {
        return Err(format!("CLI truncation refusal changed shape: {refusal}"));
    }
    Ok(())
}

/// #9231 production path: `ripr_get_repair_card` shares the truncation fact
/// with list/get/prepare. Under `RIPR_REPO_EXPOSURE_SEAM_LIMIT=1` the card
/// refuses with the `incomplete_inventory` kind `ripr agent card` itself
/// uses, where the complete-inventory control ships a ready card.
#[cfg(feature = "lang-rust")]
#[test]
fn truncated_seam_inventory_refuses_repair_card_over_stdio() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target\n").map_err(|error| error.to_string())?;
    // A second seam makes `limit=1` a real truncation (analyzed 1 < total 2).
    let mut source =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    source.push_str("\npub fn sign(x: i32) -> i32 {\n    if x > 0 { 1 } else { 2 }\n}\n");
    std::fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    commit_fixture(&root, "add a second seam")?;

    // Control: complete inventory, the card ships with repair_ready true.
    let mut control = SequentialStdio::spawn(&root)?;
    control.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = control.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = control.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let ready_id = list["items"]
        .as_array()
        .ok_or("list omitted items")?
        .iter()
        .find(|item| item["repair_packet_ready"] == true)
        .and_then(|item| item["canonical_id"].as_str())
        .ok_or_else(|| format!("control must yield a repair-ready item: {list}"))?
        .to_string();
    let card = control.call_tool(
        "card",
        "ripr_get_repair_card",
        json!({ "canonical_id": ready_id }),
        REPLY_TIMEOUT,
    )?;
    let card = structured_tool_success(&card, "ripr_get_repair_card")?;
    if card.pointer("/card/readiness/repair_ready") != Some(&json!(true)) {
        return Err(format!("control card must be repair-ready: {card}"));
    }
    let seam_id = card
        .pointer("/card/subject/seam_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("control card omitted subject.seam_id: {card}"))?
        .to_string();
    drop(control);

    // Truncated: same repository, seam limit 1.
    let mut session =
        SequentialStdio::spawn_with_env(&root, &[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")])?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    // No `class` filter (#14327): a truncation-refused `exposed` item is not
    // an already-gripped one, so the default list must keep it.
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    if !items
        .iter()
        .any(|item| item["canonical_id"] == ready_id.as_str() && item["class"] == "exposed")
    {
        return Err(format!(
            "truncated refresh lost exposed item {ready_id}: {list}"
        ));
    }
    for item in items {
        let id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        let reply = session.call_tool(
            &format!("card-{id}"),
            "ripr_get_repair_card",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let failure = reply
            .pointer("/result/structuredContent/failure")
            .ok_or_else(|| format!("card for {id} must refuse under truncation: {reply}"))?;
        if failure.get("code") != Some(&json!("incomplete_inventory"))
            || reply.pointer("/result/structuredContent/card").is_some()
            || !failure.to_string().contains("seam inventory is truncated")
        {
            return Err(format!(
                "card for {id} must refuse as incomplete_inventory: {reply}"
            ));
        }
    }
    drop(session);

    // The CLI refuses the same seam's card for the same condition.
    let output = worktree_ripr()
        .args(["agent", "card", "--root"])
        .arg(&root)
        .args(["--seam-id", &seam_id, "--json"])
        .env("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "1")
        .output()
        .map_err(|error| format!("spawn ripr agent card: {error}"))?;
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() || !combined.contains("truncated by the repo seam limit") {
        return Err(format!(
            "`ripr agent card` must refuse under the same seam limit: {combined}"
        ));
    }
    Ok(())
}

fn cli_repair_refusal_with_env(
    root: &Path,
    finding_id: &str,
    seam_limit: &str,
) -> Result<Option<String>, String> {
    let output = worktree_ripr()
        .args(["repair", finding_id, "--root"])
        .arg(root)
        .env("RIPR_REPO_EXPOSURE_SEAM_LIMIT", seam_limit)
        .output()
        .map_err(|error| format!("spawn ripr repair: {error}"))?;
    if output.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&output.stderr).into_owned()))
}

/// #8847: literal producer totals survive both gap routes and refreshes.
/// The equal-window digest discriminator lives beside the shared projection;
/// this control reaches the analyzer, committed refresh and actual stdio server.
#[cfg(feature = "lang-rust")]
#[test]
fn gap_details_disclose_pre_cap_related_test_totals_across_refreshes() -> Result<(), String> {
    let timeout = Duration::from_mins(3);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), ".ripr/\ntarget/\n")
        .map_err(|error| error.to_string())?;
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), timeout)?;
    let tools = session.call("tools", "tools/list", json!({}), timeout)?;
    let mut previous_snapshot: Option<String> = None;
    let mut first_rows: Option<Value> = None;
    let mut first_id: Option<String> = None;
    for (total, retained) in [(12, 8), (13, 8), (1, 1), (0, 0)] {
        let mut tests = "use mcp_journey_fixture::discounted_total;\n".to_string();
        for index in 0..total {
            tests.push_str(&format!(
                "#[test]\nfn discounted_total_{index:02}() {{\n    assert_eq!(discounted_total(50, 100), 50);\n}}\n"
            ));
        }
        std::fs::write(root.join("tests/pricing.rs"), tests).map_err(|error| error.to_string())?;
        commit_fixture(&root, &format!("retain {total} related tests"))?;
        let cli = worktree_ripr()
            .args(["check", "--committed", "--format", "json", "--root"])
            .arg(&root)
            .output()
            .map_err(|error| error.to_string())?;
        if !cli.status.success() {
            return Err(format!(
                "CLI fixture failed: {}",
                String::from_utf8_lossy(&cli.stderr)
            ));
        }
        let cli: Value = serde_json::from_slice(&cli.stdout).map_err(|error| error.to_string())?;
        let findings = cli["findings"].as_array().ok_or("CLI omitted findings")?;
        assert_eq!(
            findings.len(),
            1,
            "fixture must analyze one changed predicate"
        );
        let finding = &findings[0];
        assert_eq!(
            finding["related_tests_total"],
            json!(total),
            "literal CLI total"
        );
        assert_eq!(
            finding["related_tests"].as_array().map(Vec::len),
            Some(retained)
        );
        let canonical_id = finding
            .pointer("/canonical_gap/id")
            .or_else(|| finding.get("id"))
            .and_then(Value::as_str)
            .ok_or("CLI finding omitted its identity")?;
        if total == 12 {
            first_id = Some(canonical_id.to_string());
        } else if total == 13 {
            assert_eq!(
                Some(canonical_id),
                first_id.as_deref(),
                "count alone preserves item identity"
            );
        }
        let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), timeout)?;
        let refresh = structured_tool_success(&refresh, "count refresh")?;
        assert_eq!(refresh.pointer("/attempt/state"), Some(&json!("completed")));
        let reply = session.call_tool(
            "gap",
            "ripr_get_gap",
            json!({"canonical_id": canonical_id}),
            timeout,
        )?;
        let reply_bytes = serde_json::to_vec(&reply).map_err(|error| error.to_string())?;
        assert!(reply_bytes.len() < 128 * 1024);
        let gap = structured_tool_success(&reply, "count gap")?;
        assert_eq!(
            gap.pointer("/item/related_tests_total"),
            Some(&json!(total)),
            "MCP must disclose literal pre-cap total {total} beside {retained} rows"
        );
        let rows = gap
            .pointer("/item/related_tests")
            .ok_or("gap omitted retained rows")?;
        assert_eq!(rows.as_array().map(Vec::len), Some(retained));
        if total == 12 {
            first_rows = Some(rows.clone());
        } else if total == 13 {
            assert_eq!(
                Some(rows),
                first_rows.as_ref(),
                "12/8 and 13/8 must retain identical rows"
            );
        }
        let resource = read_resource_document(
            &mut session,
            "gap-resource",
            &format!("ripr://gap/{canonical_id}"),
            timeout,
        )?;
        assert_eq!(gap, resource);
        let repeated = session.call_tool(
            "repeat",
            "ripr_get_gap",
            json!({"canonical_id": canonical_id}),
            timeout,
        )?;
        assert_eq!(
            gap,
            structured_tool_success(&repeated, "repeated count gap")?
        );
        let snapshot = gap["snapshot_id"]
            .as_str()
            .ok_or("gap omitted snapshot identity")?;
        if let Some(old) = previous_snapshot {
            assert_ne!(snapshot, old);
            let stale = session.call_tool(
                "stale",
                "ripr_get_gap",
                json!({"canonical_id": canonical_id, "snapshot_id": old}),
                timeout,
            )?;
            assert_eq!(stale.pointer("/result/isError"), Some(&json!(true)));
            assert_eq!(
                stale.pointer("/result/structuredContent/failure/code"),
                Some(&json!("stale_snapshot"))
            );
        }
        previous_snapshot = Some(snapshot.to_string());
    }
    let tool = tools
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == "ripr_get_gap"))
        .ok_or("tools/list omitted ripr_get_gap")?;
    let item = tool
        .pointer("/outputSchema/oneOf/0/properties/item")
        .ok_or("gap schema omitted item")?;
    assert_eq!(
        item.pointer("/properties/related_tests_total/type"),
        Some(&json!("integer"))
    );
    assert_eq!(
        item.pointer("/properties/related_tests_total/minimum"),
        Some(&json!(0))
    );
    assert!(
        item["required"]
            .as_array()
            .is_some_and(|fields| fields.contains(&json!("related_tests_total")))
    );
    Ok(())
}

/// #8717 weak-boundary fixture: `is_adult` narrows `> 18` to `>= 18` and the
/// lone test `assert!(is_adult(30))` never pins the boundary, so the seam is a
/// weakly gripped predicate boundary the CLI repair gate admits.
fn install_weak_boundary_fixture() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-stdio-weak-boundary-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"weak-boundary-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nname = \"weak_boundary_fixture\"\npath = \"src/lib.rs\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/adult.rs"),
        "use weak_boundary_fixture::is_adult;\n\n#[test]\nfn adult_is_recognized() {\n    assert!(is_adult(30));\n    assert!(is_adult(40) == true);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), "/target\n").map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@ripr.invalid"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "base")?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "feat"])?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n",
    )
    .map_err(|error| error.to_string())?;
    commit_fixture(&root, "widen boundary")?;
    Ok(root)
}

/// #15244: a live durable attempt (made by `ripr repair`) for the item's seam
/// is disclosed by `ripr_prepare_repair` instead of a rival session attempt
/// being created; without one the same call still creates the session attempt.
#[cfg(feature = "lang-rust")]
#[test]
fn prepare_repair_discloses_a_live_durable_attempt_instead_of_a_rival() -> Result<(), String> {
    const BOUNDARY: &str = "gap:rust:src/lib.rs:is_adult:predicate_boundary:predicate:age==18";
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_weak_boundary_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let gap = session.call_tool(
        "gap",
        "ripr_get_gap",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let gap = structured_tool_success(&gap, "ripr_get_gap")?;
    let finding_id = gap["item"]["finding_id"]
        .as_str()
        .ok_or("gap omitted finding_id")?
        .to_string();

    // Negative control: no durable attempt, so prepare creates the session one.
    let before = session.call_tool(
        "prepare-before",
        "ripr_prepare_repair",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let before = structured_prepare_document(&before, "ripr_prepare_repair")?;
    if before["repair_packet_ready"] != true
        || before["attempt"]["origin"] != "mcp_session"
        || !before["existing_attempt"].is_null()
    {
        return Err(format!(
            "no durable attempt must keep the session route: {before}"
        ));
    }

    // The CLI starts the durable attempt for the same seam.
    if let Some(refusal) = cli_repair_refusal(&root, &finding_id)? {
        return Err(format!("`ripr repair` must admit the boundary: {refusal}"));
    }
    let refresh = session.call_tool("refresh2", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let after = session.call_tool(
        "prepare-after",
        "ripr_prepare_repair",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let after = structured_prepare_document(&after, "ripr_prepare_repair")?;
    let durable_id = after["existing_attempt"]["attempt_id"]
        .as_str()
        .ok_or_else(|| format!("prepare must disclose the durable attempt: {after}"))?
        .to_string();
    if after["repair_packet_ready"] != false
        || !after["attempt"].is_null()
        || after["ineligibility"]["reason"] != "durable_attempt_awaiting"
        || after["existing_attempt"]["origin"] != "durable_cli"
        || after["next"]["kind"] != "resume_durable_attempt"
        || after["next"]["mcp"]["tool"] != "ripr_get_repair_attempt"
        || after["next"]["mcp"]["arguments"]["attempt_id"] != durable_id.as_str()
        || after["links"]["repair_attempt"] != format!("ripr://repair-attempt/{durable_id}")
    {
        return Err(format!("durable attempt disclosure drifted: {after}"));
    }
    // The disclosed id is the one the card and attempt read serve, and it
    // survives the refresh that supersedes session attempts.
    let card = session.call_tool(
        "card",
        "ripr_get_repair_card",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let card = structured_tool_success(&card, "ripr_get_repair_card")?;
    if card["card"]["attempt"]["attempt_id"] != durable_id.as_str() {
        return Err(format!(
            "card and prepare disagree on the attempt: {card} {after}"
        ));
    }
    let read = session.call_tool(
        "attempt",
        "ripr_get_repair_attempt",
        json!({ "attempt_id": durable_id }),
        REPLY_TIMEOUT,
    )?;
    structured_tool_success(&read, "ripr_get_repair_attempt")?;
    Ok(())
}

/// #15244: an unreadable manifest in the durable store could be a live
/// attempt for this seam, so `ripr_prepare_repair` refuses with a typed
/// failure naming it and creates no session attempt; once the store reads
/// cleanly the same call creates the session attempt.
#[cfg(feature = "lang-rust")]
#[test]
fn prepare_repair_fails_closed_on_an_unreadable_durable_manifest() -> Result<(), String> {
    const BOUNDARY: &str = "gap:rust:src/lib.rs:is_adult:predicate_boundary:predicate:age==18";
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_weak_boundary_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let corrupt = root.join("target/ripr/repair-attempts/corrupt-attempt");
    std::fs::create_dir_all(&corrupt).map_err(|error| error.to_string())?;
    std::fs::write(corrupt.join("attempt.json"), "{ not a manifest")
        .map_err(|error| error.to_string())?;

    let refused = session.call_tool(
        "prepare-corrupt",
        "ripr_prepare_repair",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let failure = refused
        .pointer("/result/structuredContent/failure")
        .ok_or_else(|| format!("an unreadable manifest must refuse typed: {refused}"))?;
    let detail = failure["detail"].as_str().unwrap_or("");
    if refused.pointer("/result/isError") != Some(&json!(true))
        || failure["code"] != "analysis_failed"
        || !detail.contains("no session attempt was created")
        || !detail.contains("corrupt-attempt")
    {
        return Err(format!("unreadable manifest refusal drifted: {refused}"));
    }
    // No session attempt: the gap's attempt link stays unbound.
    let gap = session.call_tool(
        "gap-refused",
        "ripr_get_gap",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let gap = structured_tool_success(&gap, "ripr_get_gap")?;
    if !gap["item"]["links"]["repair_attempt"].is_null() {
        return Err(format!("a refusal must not bind a session attempt: {gap}"));
    }

    // Control: the same call against a cleanly readable store creates it.
    std::fs::remove_dir_all(&corrupt).map_err(|error| error.to_string())?;
    let created = session.call_tool(
        "prepare-clean",
        "ripr_prepare_repair",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let created = structured_prepare_document(&created, "ripr_prepare_repair")?;
    let attempt_id = created["attempt"]["attempt_id"]
        .as_str()
        .filter(|_| created["attempt"]["origin"] == "mcp_session")
        .ok_or_else(|| format!("a readable store must keep the session route: {created}"))?;
    let gap = session.call_tool(
        "gap-created",
        "ripr_get_gap",
        json!({ "canonical_id": BOUNDARY }),
        REPLY_TIMEOUT,
    )?;
    let gap = structured_tool_success(&gap, "ripr_get_gap")?;
    if gap["item"]["links"]["repair_attempt"] != format!("ripr://repair-attempt/{attempt_id}") {
        return Err(format!("the created session attempt must bind: {gap}"));
    }
    Ok(())
}

/// #8717: a weakly gripped boundary that names its missing discriminator is
/// the repair target. MCP reports it repair-ready and binds an `awaiting_edit`
/// attempt exactly when `ripr repair` admits the same item, and an item the
/// CLI refuses (the sibling return-value gap on the same line) stays refused
/// with the shared validator's typed reason and no attempt.
#[cfg(feature = "lang-rust")]
#[test]
fn weak_boundary_naming_its_discriminator_is_repair_ready_only_where_the_cli_admits()
-> Result<(), String> {
    const BOUNDARY: &str = "gap:rust:src/lib.rs:is_adult:predicate_boundary:predicate:age==18";
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let root = install_weak_boundary_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let items = list["items"].as_array().ok_or("list omitted items")?;
    if !items.iter().any(|item| item["canonical_id"] == BOUNDARY) {
        return Err(format!("fixture lost the boundary item {BOUNDARY}: {list}"));
    }
    let mut cli_admitted = 0;
    let mut cli_refused = 0;
    for item in items {
        let id = item["canonical_id"].as_str().ok_or("item omitted id")?;
        if item["class"] != "weakly_exposed" {
            return Err(format!("fixture items must be weakly exposed: {item}"));
        }
        let gap = session.call_tool(
            &format!("gap-{id}"),
            "ripr_get_gap",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let gap = structured_tool_success(&gap, "ripr_get_gap")?;
        // Stimulus precondition: the producer names the missing value.
        if gap["item"]["missing"]
            .as_array()
            .is_none_or(|missing| missing.is_empty())
        {
            return Err(format!(
                "fixture item {id} must name a missing value: {gap}"
            ));
        }
        let finding_id = gap["item"]["finding_id"]
            .as_str()
            .ok_or("gap omitted finding_id")?
            .to_string();
        let prepare = session.call_tool(
            &format!("prepare-{id}"),
            "ripr_prepare_repair",
            json!({ "canonical_id": id }),
            REPLY_TIMEOUT,
        )?;
        let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
        if gap["item"]["readiness"]["repair_packet_ready"] != item["repair_packet_ready"]
            || prepare["repair_packet_ready"] != item["repair_packet_ready"]
        {
            return Err(format!(
                "MCP surfaces disagree on readiness for {id}: {item} {gap} {prepare}"
            ));
        }
        match cli_repair_refusal(&root, &finding_id)? {
            None => {
                cli_admitted += 1;
                if item["repair_packet_ready"] != true
                    || !item["repair_ineligibility"].is_null()
                    || prepare["attempt"]["state"] != "awaiting_edit"
                    || prepare["fix_site"]["file"] != "tests/adult.rs"
                {
                    return Err(format!(
                        "`ripr repair` admits {id}; MCP must be ready with an attempt and the weak test as fix site: {item} {prepare}"
                    ));
                }
            }
            Some(refusal) => {
                cli_refused += 1;
                if item["repair_packet_ready"] != false
                    || !prepare["attempt"].is_null()
                    || item["repair_ineligibility"].as_str().is_none()
                    || item["repair_ineligibility"] == "missing_discriminator"
                {
                    return Err(format!(
                        "`ripr repair` refuses {id} ({refusal}); MCP must stay not-ready with the shared validator's typed reason and no attempt: {item} {prepare}"
                    ));
                }
            }
        }
        if id == BOUNDARY && item["repair_packet_ready"] != true {
            return Err(format!(
                "the weak boundary naming its discriminator must be repair-ready: {item}"
            ));
        }
    }
    if cli_admitted == 0 || cli_refused == 0 {
        return Err(format!(
            "control needs one CLI-admitted and one CLI-refused item; admitted={cli_admitted} refused={cli_refused}"
        ));
    }
    Ok(())
}

/// #13096 worktree leg: a worktree refresh over a tests-only range names the
/// base retry, and following it keeps worktree custody. The checkout has no
/// tracked edit, where an omitted `source` would select committed input.
#[cfg(feature = "lang-rust")]
#[test]
fn worktree_tests_only_refresh_names_a_retry_that_keeps_the_worktree_source() -> Result<(), String>
{
    const TIMEOUT: Duration = Duration::from_mins(3);
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    let tests = root.join("tests/pricing.rs");
    let mut text = std::fs::read_to_string(&tests).map_err(|error| error.to_string())?;
    text.push_str(
        "\n#[test]\nfn just_above_threshold_discounts() {\n    assert_eq!(discounted_total(101, 100), 91);\n}\n",
    );
    std::fs::write(&tests, text).map_err(|error| error.to_string())?;
    commit_fixture(&root, "tests only, after the production change")?;

    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let mut refresh = |id: &str, arguments: Value| {
        let reply = session.call_tool(id, "ripr_refresh", arguments, TIMEOUT)?;
        structured_tool_success(&reply, "ripr_refresh")
    };
    let tests_only = refresh(
        "tests-only",
        json!({ "source": "worktree", "base": "HEAD~1" }),
    )?;
    let route = tests_only
        .pointer("/worktree_base_hint/pass_base")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if tests_only.pointer("/snapshot/outcome_kind") != Some(&json!("no_behavioral_candidates"))
        || tests_only.get("captured_source") != Some(&json!("worktree"))
        || !route.contains("{\"source\": \"worktree\", \"base\": \"HEAD~1\"}")
        || tests_only.get("empty_scope_hint").is_some()
    {
        return Err(format!(
            "a tests-only worktree refresh must name the worktree base retry: {tests_only}"
        ));
    }
    // Follow the route with a base before the production change.
    let widened = refresh("widened", json!({ "source": "worktree", "base": "HEAD~2" }))?;
    if widened.get("captured_source") != Some(&json!("worktree"))
        || widened.pointer("/snapshot/outcome_kind") != Some(&json!("complete_with_findings"))
        || widened.get("worktree_base_hint").is_some()
    {
        return Err(format!(
            "the retry must analyze the production change from the worktree source: {widened}"
        ));
    }
    Ok(())
}

/// `ripr_refresh` `source: "worktree"` (#7357): the opt-in saved
/// tracked-worktree input. Real temporary tracked Git repository, production
/// stdio, committed -> worktree -> committed switching with an equal-findings
/// control, staged-only / unstaged-only / mixed edits, failed-refresh
/// retention with distinct requested and captured source, and withheld
/// repair claims.
#[cfg(feature = "lang-rust")]
#[test]
fn refresh_source_worktree_analyzes_saved_tracked_edits_without_cross_kind_reuse()
-> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    commit_fixture(&root, "ignore generated analysis artifacts")?;
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    let source = root.join("src/lib.rs");
    let committed_text = std::fs::read_to_string(&source).map_err(|error| error.to_string())?;
    let head_before = common::fixture_git::fixture_git_output(&root, &["rev-parse", "HEAD"])?;

    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let refresh = |session: &mut SequentialStdio, id: &str, arguments: Value| {
        let reply = session.call_tool(id, "ripr_refresh", arguments, TIMEOUT)?;
        structured_tool_success(&reply, "ripr_refresh")
    };
    let snapshot_id = |document: &Value| -> Result<String, String> {
        document
            .pointer("/snapshot/snapshot_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("refresh returned no snapshot id: {document}"))
    };

    // Omitted `source` on a clean checkout selects committed input (the
    // `ripr check` default for a clean tree): empty committed diff, and the
    // answer says which input ran (#20515).
    let committed = refresh(&mut session, "committed-1", json!({}))?;
    let committed_id = snapshot_id(&committed)?;
    if committed.pointer("/snapshot/outcome_kind") != Some(&json!("no_scope"))
        || committed.get("requested_source") != Some(&json!("default"))
        || committed.get("captured_source") != Some(&json!("committed"))
        || committed.pointer("/snapshot/source").is_some()
    {
        return Err(format!(
            "omitted source must say it read the committed input: {committed}"
        ));
    }
    // The explicit committed spelling is the same request.
    let explicit = refresh(
        &mut session,
        "committed-2",
        json!({ "source": "committed" }),
    )?;
    if snapshot_id(&explicit)? != committed_id {
        return Err(format!("explicit committed must equal omitted: {explicit}"));
    }

    // #13096 worktree leg over the real producer and wire: before any saved
    // edit, a worktree refresh captures an empty saved diff. Its primary
    // snapshot, list outcome, and status summary must say `not_analyzed`,
    // while the committed-specific `empty_scope_hint` stays absent.
    let clean_worktree = refresh(&mut session, "wt-clean", json!({ "source": "worktree" }))?;
    if clean_worktree.pointer("/snapshot/outcome_kind") != Some(&json!("no_scope"))
        || clean_worktree.pointer("/snapshot/source") != Some(&json!("worktree"))
        || clean_worktree.pointer("/snapshot/analysis_status") != Some(&json!("not_analyzed"))
        || clean_worktree.pointer("/snapshot/clean") != Some(&json!(false))
        || clean_worktree.get("empty_scope_hint").is_some()
    {
        return Err(format!(
            "clean worktree refresh must disclose its empty scope without the committed hint: {clean_worktree}"
        ));
    }
    let clean_listed = session.call_tool("list-wt-clean", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let clean_listed = structured_tool_success(&clean_listed, "ripr_list_gaps")?;
    if clean_listed.pointer("/outcome/analysis_status") != Some(&json!("not_analyzed"))
        || clean_listed.pointer("/outcome/clean") != Some(&json!(false))
    {
        return Err(format!(
            "clean worktree list must say not_analyzed on the same snapshot: {clean_listed}"
        ));
    }
    let clean_status = session.call_tool(
        "status-wt-clean",
        "ripr_workspace_status",
        json!({}),
        TIMEOUT,
    )?;
    let clean_status = structured_tool_success(&clean_status, "ripr_workspace_status")?;
    if clean_status.pointer("/session/last_completed_snapshot/analysis_status")
        != Some(&json!("not_analyzed"))
        || clean_status.pointer("/session/last_completed_snapshot/clean") != Some(&json!(false))
    {
        return Err(format!(
            "clean worktree status must say not_analyzed on the same snapshot: {clean_status}"
        ));
    }

    // Unstaged-only saved edit.
    std::fs::write(
        &source,
        committed_text.replace("amount - 10", "amount - 15"),
    )
    .map_err(|error| error.to_string())?;
    let porcelain = common::fixture_git::fixture_git_output(&root, &["status", "--porcelain"])?;
    if !porcelain.contains(" M src/lib.rs") {
        return Err(format!("fixture must be unstaged-only: {porcelain}"));
    }
    let unstaged = refresh(&mut session, "wt-unstaged", json!({ "source": "worktree" }))?;
    let unstaged_id = snapshot_id(&unstaged)?;
    if unstaged.pointer("/attempt/state") != Some(&json!("completed"))
        || unstaged.get("requested_source") != Some(&json!("worktree"))
        || unstaged.get("captured_source") != Some(&json!("worktree"))
        || unstaged.pointer("/snapshot/source") != Some(&json!("worktree"))
        || unstaged
            .pointer("/scope/analyzed")
            .and_then(Value::as_str)
            .is_none_or(|analyzed| !analyzed.starts_with("saved tracked-worktree diff"))
        || unstaged.pointer("/scope/consumed_source_commitment") != Some(&json!("established"))
        || unstaged.pointer("/scope/repair_cards") != Some(&json!("available"))
        || unstaged
            .pointer("/snapshot/total_items")
            .and_then(Value::as_u64)
            .is_none_or(|total| total == 0)
    {
        return Err(format!(
            "worktree refresh must analyze the saved edit and disclose its limits: {unstaged}"
        ));
    }
    if unstaged_id == committed_id {
        return Err("a worktree snapshot must never share a committed identity".to_string());
    }

    // Canonical semantics agree with CLI worktree analysis over the same input.
    let cli = worktree_ripr()
        .args(["check", "--worktree", "--format", "json", "--root"])
        .arg(&root)
        .output()
        .map_err(|error| error.to_string())?;
    if !cli.status.success() {
        return Err(format!(
            "CLI worktree check failed: {}",
            String::from_utf8_lossy(&cli.stderr)
        ));
    }
    let cli: Value = serde_json::from_slice(&cli.stdout).map_err(|error| error.to_string())?;
    let cli_count = cli
        .get("findings")
        .and_then(Value::as_array)
        .map(Vec::len)
        .ok_or("CLI worktree output lost findings")?;
    let listed = session.call_tool("list-wt", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    let items = listed["items"].as_array().ok_or("list omitted items")?;
    if items.len() != cli_count || items.is_empty() {
        return Err(format!(
            "MCP worktree items must match the {cli_count} CLI worktree findings: {listed}"
        ));
    }
    for item in items {
        // Agreeing producers (the saved bytes are stable here) establish
        // custody, so no item is refused for the source; each item is ready or
        // carries the shared validator's own typed reason.
        if item["repair_ineligibility"] == json!("worktree_source_not_committed") {
            return Err(format!(
                "established custody must not withhold for the source: {item}"
            ));
        }
        if item["repair_packet_ready"] == json!(false) && item["repair_ineligibility"].is_null() {
            return Err(format!("a refused item must name its reason: {item}"));
        }
    }

    // Requests pinned to the earlier committed snapshot fail stale.
    let stale = session.call_tool(
        "stale",
        "ripr_list_gaps",
        json!({ "snapshot_id": committed_id }),
        TIMEOUT,
    )?;
    if stale
        .pointer("/result/structuredContent/failure/code")
        .and_then(Value::as_str)
        != Some("stale_snapshot")
    {
        return Err(format!("pinned committed id must be stale: {stale}"));
    }

    // Unchanged replay is deterministic; a staged-only copy of the same
    // saved bytes is the same input, so it is the same snapshot.
    let replay = refresh(&mut session, "wt-replay", json!({ "source": "worktree" }))?;
    if snapshot_id(&replay)? != unstaged_id {
        return Err(format!("unchanged replay must be deterministic: {replay}"));
    }
    fixture_git_ok(&root, &["add", "src/lib.rs"])?;
    let porcelain = common::fixture_git::fixture_git_output(&root, &["status", "--porcelain"])?;
    if !porcelain.contains("M  src/lib.rs") {
        return Err(format!("fixture must be staged-only: {porcelain}"));
    }
    let staged = refresh(&mut session, "wt-staged", json!({ "source": "worktree" }))?;
    if staged.pointer("/attempt/state") != Some(&json!("completed"))
        || staged
            .pointer("/snapshot/total_items")
            .and_then(Value::as_u64)
            != unstaged
                .pointer("/snapshot/total_items")
                .and_then(Value::as_u64)
    {
        return Err(format!("staged-only edit must be analyzed: {staged}"));
    }

    // Mixed: the staged edit plus a further unstaged edit changes the input.
    std::fs::write(
        &source,
        committed_text.replace("amount - 10", "amount - 16"),
    )
    .map_err(|error| error.to_string())?;
    let porcelain = common::fixture_git::fixture_git_output(&root, &["status", "--porcelain"])?;
    if !porcelain.contains("MM src/lib.rs") {
        return Err(format!("fixture must be mixed: {porcelain}"));
    }
    let mixed = refresh(&mut session, "wt-mixed", json!({ "source": "worktree" }))?;
    let mixed_id = snapshot_id(&mixed)?;
    if mixed.pointer("/attempt/state") != Some(&json!("completed")) || mixed_id == unstaged_id {
        return Err(format!(
            "a further unstaged edit must move the worktree snapshot identity: {mixed}"
        ));
    }

    // #13096: with tracked edits present, an omitted `source` takes
    // `ripr check`'s default and reads the working tree. It is the explicit
    // worktree request (same identity), disclosed as a default selection.
    let defaulted = refresh(&mut session, "default-dirty", json!({}))?;
    if snapshot_id(&defaulted)? != mixed_id
        || defaulted.get("requested_source") != Some(&json!("default"))
        || defaulted.get("captured_source") != Some(&json!("worktree"))
        || defaulted.pointer("/snapshot/source") != Some(&json!("worktree"))
        || defaulted.get("empty_scope_hint").is_some()
    {
        return Err(format!(
            "an omitted source on a dirty tree must read the saved edits as `ripr check` does: {defaulted}"
        ));
    }
    // A later explicit request is reported as explicit, not as the default.
    let explicit_worktree = refresh(
        &mut session,
        "wt-after-default",
        json!({ "source": "worktree" }),
    )?;
    if snapshot_id(&explicit_worktree)? != mixed_id
        || explicit_worktree.get("requested_source") != Some(&json!("worktree"))
    {
        return Err(format!(
            "an explicit worktree request after a default one must say worktree: {explicit_worktree}"
        ));
    }

    // Explicit committed, with the dirty edits present: still the committed
    // result (empty diff, dirty-tree scope disclosure folded into its own
    // committed identity), never either worktree identity, and stable.
    let again = refresh(
        &mut session,
        "committed-3",
        json!({ "source": "committed" }),
    )?;
    let dirty_committed_id = snapshot_id(&again)?;
    if dirty_committed_id == mixed_id
        || dirty_committed_id == unstaged_id
        || again.pointer("/snapshot/outcome_kind") != Some(&json!("no_scope"))
        || again.get("requested_source") != Some(&json!("committed"))
        || again.get("captured_source") != Some(&json!("committed"))
        || again.pointer("/scope/uncommitted_edits") != Some(&json!("outside this analysis"))
    {
        return Err(format!(
            "committed after worktree must not reuse the worktree result: {again}"
        ));
    }
    // And warm worktree again reproduces the mixed identity.
    let warm = refresh(&mut session, "wt-warm", json!({ "source": "worktree" }))?;
    if snapshot_id(&warm)? != mixed_id {
        return Err(format!("warm worktree must reproduce its identity: {warm}"));
    }

    // Failed committed request over a worktree last-good: the retained
    // snapshot stays tagged worktree and is not relabeled.
    let failed = refresh(
        &mut session,
        "failed-committed",
        json!({ "source": "committed", "base": "no-such-ref" }),
    )?;
    if failed.pointer("/attempt/state") != Some(&json!("failed"))
        || failed.get("requested_source") != Some(&json!("committed"))
        || failed.get("captured_source") != Some(&json!("worktree"))
        || failed.pointer("/last_known_good/snapshot_id") != Some(&json!(mixed_id))
        || failed.pointer("/last_known_good/source") != Some(&json!("worktree"))
    {
        return Err(format!(
            "failed committed request must keep the worktree last-good tagged: {failed}"
        ));
    }
    // Failed worktree request over a committed last-good, the converse.
    let committed_again = refresh(
        &mut session,
        "committed-4",
        json!({ "source": "committed" }),
    )?;
    if snapshot_id(&committed_again)? != dirty_committed_id {
        return Err(format!(
            "committed replay must be deterministic: {committed_again}"
        ));
    }
    let failed = refresh(
        &mut session,
        "failed-worktree",
        json!({ "source": "worktree", "base": "no-such-ref" }),
    )?;
    if failed.pointer("/attempt/state") != Some(&json!("failed"))
        || failed.get("requested_source") != Some(&json!("worktree"))
        || failed.get("captured_source") != Some(&json!("committed"))
        || failed.pointer("/last_known_good/snapshot_id") != Some(&json!(dirty_committed_id))
        || failed.pointer("/last_known_good/source").is_some()
    {
        return Err(format!(
            "failed worktree request must not relabel the committed last-good: {failed}"
        ));
    }
    let status = session.call_tool("status", "ripr_workspace_status", json!({}), TIMEOUT)?;
    let status = structured_tool_success(&status, "ripr_workspace_status")?;
    if status.pointer("/session/current_desired_input/source") != Some(&json!("worktree"))
        || status.pointer("/session/last_known_good/snapshot_id")
            != Some(&json!(dirty_committed_id))
        || status.pointer("/session/last_known_good/source").is_some()
    {
        return Err(format!(
            "status must keep requested and captured source distinct: {status}"
        ));
    }

    // Unsupported or malformed selectors fail structurally.
    for bad in [
        json!({ "source": "staged" }),
        json!({ "source": "Worktree" }),
        json!({ "source": "" }),
        json!({ "source": 1 }),
        json!({ "source": null }),
        json!({ "source": ["worktree"] }),
    ] {
        let reply = session.call_tool("bad-source", "ripr_refresh", bad.clone(), TIMEOUT)?;
        require_invalid_argument(&reply, &format!("{bad}"))?;
    }
    drop(session);

    // MCP only inspects: the repository is exactly as the test left it.
    if common::fixture_git::fixture_git_output(&root, &["rev-parse", "HEAD"])? != head_before {
        return Err("worktree refresh moved HEAD".to_string());
    }
    let after = std::fs::read_to_string(&source).map_err(|error| error.to_string())?;
    if after != committed_text.replace("amount - 10", "amount - 16") {
        return Err("worktree refresh edited the source".to_string());
    }
    Ok(())
}

/// #13280: a default-base `ripr_refresh` that analyzed nothing must not read
/// as clean through `ripr_list_gaps`. Real temporary Git repository over the
/// production stdio transport: with `main` resolved to HEAD the committed
/// default-branch diff is empty, and the listing must carry
/// `outcome.analysis_status = "not_analyzed"` with `outcome.clean = false`
/// beside the typed kind. An explicit parent base then yields the real
/// boundary finding, whose listing (and a filtered-to-zero page and a
/// past-end page over it) stays silent; a failed wrong-base refresh keeps
/// serving that last-good without the label; snapshot identity is preserved
/// across the whole journey.
#[cfg(feature = "lang-rust")]
#[test]
fn gap_list_says_not_analyzed_for_a_default_base_empty_refresh() -> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    let root = install_b4_repair_ready_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    let committed_diff = common::fixture_git::fixture_git_output(&root, &["diff", "main...HEAD"])?;
    if !committed_diff.trim().is_empty() {
        return Err("fixture must have an empty committed default-branch diff".to_string());
    }
    // The parent still holds the open (`>=`) boundary: diffing against it
    // exercises the nonempty real-finding leg.
    let parent = common::fixture_git::fixture_git_output(&root, &["rev-parse", "HEAD~1"])?
        .trim()
        .to_string();

    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let snapshot_id = |document: &Value, context: &str| -> Result<String, String> {
        document
            .pointer("/snapshot/snapshot_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("{context} returned no snapshot id: {document}"))
    };

    // Leg 1: the default base resolved to HEAD, so nothing was analyzed. The
    // refresh surface (#13096) already says so; the list must agree.
    let empty = session.call_tool("empty-refresh", "ripr_refresh", json!({}), TIMEOUT)?;
    let empty = structured_tool_success(&empty, "default-base empty ripr_refresh")?;
    if empty.pointer("/attempt/state") != Some(&json!("completed"))
        || empty.pointer("/snapshot/outcome_kind") != Some(&json!("no_scope"))
        || empty.pointer("/snapshot/analysis_status") != Some(&json!("not_analyzed"))
        || empty.pointer("/snapshot/clean") != Some(&json!(false))
    {
        return Err(format!(
            "default-base refresh must complete as not_analyzed no_scope: {empty}"
        ));
    }
    let empty_id = snapshot_id(&empty, "default-base refresh")?;
    let listed = session.call_tool("empty-list", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps over the empty snapshot")?;
    if listed["schema_version"] != "ripr-mcp-gap-list-v5"
        || listed["snapshot_id"] != json!(empty_id)
        || listed["outcome"]["kind"] != "no_scope"
        || listed["outcome"]["analysis_status"] != "not_analyzed"
        || listed["outcome"]["clean"] != json!(false)
        || listed["total"] != json!(0)
        || listed["selected"] != json!(0)
        || listed["items"] != json!([])
        || serde_json::to_string(&listed)
            .map_err(|error| error.to_string())?
            .contains("\"clean\":true")
    {
        return Err(format!(
            "the empty listing must say not_analyzed, never clean: {listed}"
        ));
    }

    // Leg 2: an explicit valid base gives one real finding. The listing over
    // it is a real answer and stays silent on analysis_status/clean.
    let named = session.call_tool(
        "named-refresh",
        "ripr_refresh",
        json!({ "base": parent }),
        TIMEOUT,
    )?;
    let named = structured_tool_success(&named, "explicit-base ripr_refresh")?;
    if named.pointer("/attempt/state") != Some(&json!("completed"))
        || named.pointer("/snapshot/outcome_kind") != Some(&json!("complete_with_findings"))
        || named.pointer("/snapshot/analysis_status").is_some()
        || named
            .pointer("/snapshot/total_items")
            .and_then(Value::as_u64)
            .is_none_or(|total| total == 0)
    {
        return Err(format!(
            "explicit-base refresh must complete with a real finding and no not_analyzed label: {named}"
        ));
    }
    let named_id = snapshot_id(&named, "explicit-base refresh")?;
    if named_id == empty_id {
        return Err("a real finding must move the snapshot identity".to_string());
    }
    let replay = session.call_tool(
        "named-replay",
        "ripr_refresh",
        json!({ "base": parent }),
        TIMEOUT,
    )?;
    let replay = structured_tool_success(&replay, "explicit-base replay")?;
    if snapshot_id(&replay, "explicit-base replay")? != named_id {
        return Err(
            "an unchanged explicit-base replay must keep the snapshot identity".to_string(),
        );
    }
    let found = session.call_tool("found-list", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let found = structured_tool_success(&found, "ripr_list_gaps over the finding snapshot")?;
    let items = found["items"]
        .as_array()
        .ok_or("finding list omitted items")?;
    if found["snapshot_id"] != json!(named_id)
        || found["outcome"]["kind"] != "complete_with_findings"
        || found["outcome"].get("analysis_status").is_some()
        || found["outcome"].get("clean").is_some()
        || found["total"] == json!(0)
        || found["selected"] != json!(items.len())
        || items.is_empty()
        || items.iter().any(|item| item["canonical_id"].is_null())
    {
        return Err(format!(
            "the finding listing must stay a silent real answer: {found}"
        ));
    }

    // Leg 3: removing every item from the page — by filter or by walking past
    // the end — is not "nothing was analyzed": both keep the nonempty
    // selection's identity and stay silent.
    let mut filtered_zero = Value::Null;
    for (label, arguments) in [
        ("filter", json!({ "class": "no_static_path" })),
        ("past-end", json!({ "offset": 9999 })),
    ] {
        let narrowed = session.call_tool(label, "ripr_list_gaps", arguments, TIMEOUT)?;
        let narrowed = structured_tool_success(&narrowed, label)?;
        if narrowed["snapshot_id"] != json!(named_id)
            || narrowed["selected"] != found["selected"]
            || narrowed["outcome"].get("analysis_status").is_some()
            || narrowed["outcome"].get("clean").is_some()
        {
            return Err(format!(
                "{label} removal control must keep the real selection and stay silent: {narrowed}"
            ));
        }
        if label == "filter" {
            filtered_zero = narrowed;
        }
    }
    if filtered_zero["filtered"] != json!(0) || filtered_zero["items"] != json!([]) {
        return Err(format!(
            "the filter control must really narrow to zero: {filtered_zero}"
        ));
    }
    let past_end = session.call_tool(
        "past-end",
        "ripr_list_gaps",
        json!({ "offset": 9999 }),
        TIMEOUT,
    )?;
    let past_end = structured_tool_success(&past_end, "past-end")?;
    if past_end["page"]["returned"] != json!(0) || past_end["page"]["has_more"] != json!(false) {
        return Err(format!(
            "the past-end control must really page to zero: {past_end}"
        ));
    }

    // Leg 4: a wrong base fails closed and keeps serving the finding
    // last-good; the retained listing still carries no not_analyzed label.
    // A request pinned to the empty snapshot is stale, so its identity is
    // preserved rather than silently remapped.
    let failed = session.call_tool(
        "wrong-base",
        "ripr_refresh",
        json!({ "base": "no-such-ref" }),
        TIMEOUT,
    )?;
    let failed = structured_tool_success(&failed, "wrong-base ripr_refresh")?;
    if failed.pointer("/attempt/state") != Some(&json!("failed"))
        || failed.pointer("/last_known_good/snapshot_id") != Some(&json!(named_id))
    {
        return Err(format!(
            "wrong-base refresh must fail closed on the finding last-good: {failed}"
        ));
    }
    let retained = session.call_tool("retained-list", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let retained = structured_tool_success(&retained, "ripr_list_gaps after the wrong base")?;
    if retained["snapshot_id"] != json!(named_id)
        || retained["outcome"].get("analysis_status").is_some()
    {
        return Err(format!(
            "the retained last-good must not gain a not_analyzed label: {retained}"
        ));
    }
    let stale = session.call_tool(
        "stale",
        "ripr_list_gaps",
        json!({ "snapshot_id": empty_id }),
        TIMEOUT,
    )?;
    if stale
        .pointer("/result/structuredContent/failure/code")
        .and_then(Value::as_str)
        != Some("stale_snapshot")
    {
        return Err(format!("the empty snapshot pin must fail stale: {stale}"));
    }
    Ok(())
}

/// Untracked and excluded input never becomes an all-clear (#7357): an
/// untracked-only change analyzes nothing and says so with the real remedy,
/// and intent-to-add (the named remedy) makes the file analyzable.
#[cfg(feature = "lang-rust")]
#[test]
fn refresh_source_worktree_discloses_untracked_input_and_the_intent_to_add_remedy()
-> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    commit_fixture(&root, "ignore generated analysis artifacts")?;
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    std::fs::write(
        root.join("src/gate.rs"),
        "pub fn gate(x: i32) -> bool {\n    x > 3\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let reply = session.call_tool(
        "wt-untracked",
        "ripr_refresh",
        json!({ "source": "worktree" }),
        TIMEOUT,
    )?;
    let untracked = structured_tool_success(&reply, "ripr_refresh")?;
    if untracked.pointer("/attempt/state") != Some(&json!("completed"))
        || untracked
            .pointer("/snapshot/total_items")
            .and_then(Value::as_u64)
            != Some(0)
        || untracked
            .pointer("/scope/untracked_edits/total")
            .and_then(Value::as_u64)
            != Some(1)
        || untracked
            .pointer("/scope/untracked_edits/remedy")
            .and_then(Value::as_str)
            .is_none_or(|remedy| !remedy.contains("git add -N"))
        || untracked
            .pointer("/scope/note")
            .and_then(Value::as_str)
            .is_none_or(|note| !note.contains("unsaved editor buffers"))
    {
        return Err(format!(
            "untracked-only input must be disclosed, not an all-clear: {untracked}"
        ));
    }
    fixture_git_ok(&root, &["add", "-N", "src/gate.rs"])?;
    let reply = session.call_tool(
        "wt-intent",
        "ripr_refresh",
        json!({ "source": "worktree" }),
        TIMEOUT,
    )?;
    let intent = structured_tool_success(&reply, "ripr_refresh")?;
    if intent.pointer("/attempt/state") != Some(&json!("completed"))
        || intent.pointer("/snapshot/outcome_kind") == Some(&json!("no_scope"))
        || intent.pointer("/scope/untracked_edits").is_some()
    {
        return Err(format!(
            "intent-to-add must make the file analyzable: {intent}"
        ));
    }
    Ok(())
}

/// #20437: a working-tree refresh reads a test file Git does not hold, so its
/// test can close a gap. The answers name the file as read instead of calling
/// it invisible, a committed refresh lists the gap again, and intent-to-add
/// leaves an ordinary all-gripped answer.
#[cfg(feature = "lang-rust")]
#[test]
fn worktree_refresh_names_an_untracked_test_file_that_closes_a_gap() -> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-stdio-untracked-test-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let _cleanup = FixtureGuard { root: root.clone() };
    let write = |relative: &str, body: &str| {
        let path = root.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, body))
            .map_err(|error| format!("write {relative}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"untracked-test-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nname = \"untracked_test_fixture\"\npath = \"src/lib.rs\"\n\n[workspace]\n",
    )?;
    write(".gitignore", "/target/\n")?;
    let label = |text: &str| {
        format!(
            "pub fn label(n: u32) -> &'static str {{\n    if n > 10 {{\n        return \"{text}\";\n    }}\n    \"small\"\n}}\n"
        )
    };
    write("src/lib.rs", &label("big"))?;
    write(
        "tests/a.rs",
        "use untracked_test_fixture::label;\n\n#[test]\nfn small() {\n    assert_eq!(label(1), \"small\");\n}\n",
    )?;
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@ripr.invalid"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "big label")?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "probe"])?;
    write("src/lib.rs", &label("huge"))?;
    commit_fixture(&root, "huge label")?;
    write(
        "tests/new.rs",
        "use untracked_test_fixture::label;\n\n#[test]\nfn big() {\n    assert_eq!(label(11), \"huge\");\n}\n",
    )?;

    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let mut refresh_and_list = |call: &str, source: &str| -> Result<(Value, Value), String> {
        let reply = session.call_tool(
            &format!("{call}-refresh"),
            "ripr_refresh",
            json!({ "source": source }),
            TIMEOUT,
        )?;
        let refresh = structured_tool_success(&reply, "ripr_refresh")?.clone();
        let reply = session.call_tool(
            &format!("{call}-list"),
            "ripr_list_gaps",
            json!({}),
            TIMEOUT,
        )?;
        Ok((
            refresh,
            structured_tool_success(&reply, "ripr_list_gaps")?.clone(),
        ))
    };
    let names_the_file = |list: &Value| {
        list["limitations"].as_array().is_some_and(|all| {
            all.iter().filter_map(Value::as_str).any(|text| {
                text.contains("tests in untracked files (tests/new.rs) were read")
                    && text.contains("git add")
            })
        })
    };

    let (refresh, list) = refresh_and_list("untracked", "worktree")?;
    let remedy = refresh
        .pointer("/scope/untracked_edits/remedy")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !remedy.contains("tests in untracked files (tests/new.rs) were read")
        || remedy.contains("invisible")
    {
        return Err(format!(
            "the refresh must say the untracked test was read: {refresh}"
        ));
    }
    if list["items"]
        .as_array()
        .is_none_or(|items| !items.is_empty())
        || !names_the_file(&list)
        || list
            .pointer("/outcome/label")
            .and_then(Value::as_str)
            .is_none_or(|label| !label.contains("untracked") || label.contains("existing tests"))
    {
        return Err(format!(
            "the empty list must name the untracked test file: {list}"
        ));
    }

    // Control: Git's own content does not hold the test, so the gap is listed.
    let (_, list) = refresh_and_list("committed", "committed")?;
    if list["items"]
        .as_array()
        .is_none_or(|items| items.len() != 1)
        || names_the_file(&list)
    {
        return Err(format!(
            "a committed refresh must list the gap and name no read file: {list}"
        ));
    }

    // Control: once Git knows the file, the plain all-gripped answer returns.
    fixture_git_ok(&root, &["add", "-N", "tests/new.rs"])?;
    let (refresh, list) = refresh_and_list("intent", "worktree")?;
    if refresh.pointer("/scope/untracked_edits").is_some()
        || names_the_file(&list)
        || list.pointer("/outcome/label")
            != Some(&json!(
                "no test gap found: every finding is already gripped by existing tests"
            ))
    {
        return Err(format!(
            "an intent-to-add test file is an ordinary test: {refresh} {list}"
        ));
    }

    // Control: a committed refresh reads `HEAD`, so a test `HEAD` holds is
    // never named as untracked, even with the file out of the index.
    commit_fixture(&root, "add the closing test")?;
    fixture_git_ok(&root, &["rm", "-q", "--cached", "tests/new.rs"])?;
    let (_, list) = refresh_and_list("out-of-index", "committed")?;
    if names_the_file(&list) {
        return Err(format!(
            "a committed refresh must not name a file HEAD holds: {list}"
        ));
    }

    // More related tests than a finding keeps: the untracked file's test may
    // be one the list dropped, so the answer names the file and says a test
    // there may count, instead of calling it unread.
    for index in 1..=11 {
        write(
            &format!("tests/a{index:02}.rs"),
            "use untracked_test_fixture::label;\n\n#[test]\nfn small() {\n    assert_eq!(label(1), \"small\");\n}\n",
        )?;
    }
    fixture_git_ok(
        &root,
        &["add", "tests/a01.rs", "tests/a02.rs", "tests/a03.rs"],
    )?;
    fixture_git_ok(
        &root,
        &["add", "tests/a04.rs", "tests/a05.rs", "tests/a06.rs"],
    )?;
    fixture_git_ok(
        &root,
        &["add", "tests/a07.rs", "tests/a08.rs", "tests/a09.rs"],
    )?;
    fixture_git_ok(&root, &["add", "tests/a10.rs", "tests/a11.rs"])?;
    let (refresh, list) = refresh_and_list("capped", "worktree")?;
    let may_count = |text: &str| {
        text.contains("tests/new.rs")
            && text.contains("a test there may still count toward this snapshot")
            && text.contains("git add")
    };
    let remedy = refresh
        .pointer("/scope/untracked_edits/remedy")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let listed = list["limitations"]
        .as_array()
        .is_some_and(|all| all.iter().filter_map(Value::as_str).any(may_count));
    if !may_count(remedy) || !listed {
        return Err(format!(
            "a capped related-test list must say the untracked test may count: {refresh} {list}"
        ));
    }
    Ok(())
}

/// #15240: `ripr_prepare_repair` re-verifies the consumed-source custody the
/// repair card re-verifies, so it never mints a ready transaction over source
/// that changed (edited source, edited test, deleted file) after the snapshot
/// captured it. Each case first prepares a ready transaction over the same
/// unchanged tree (negative control), then mutates and must see the card and
/// the prepare agree on the typed `stale_snapshot` refusal. The first case
/// also covers a never-prepared item: a stale first prepare mints no attempt
/// (the gap's `repair_attempt` link stays null before and after), and the
/// restored bytes then prepare and bind the matching live attempt link.
#[cfg(feature = "lang-rust")]
#[test]
fn prepare_repair_refuses_source_changed_after_the_snapshot() -> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    commit_fixture(&root, "ignore generated analysis artifacts")?;
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let mut ready_id: Option<String> = None;
    let cases: [(&str, &str, Option<&str>); 3] = [
        (
            "source-edit",
            "src/lib.rs",
            Some("\n// edited after the snapshot\n"),
        ),
        (
            "test-edit",
            "tests/pricing.rs",
            Some("\n// edited after the snapshot\n"),
        ),
        ("deleted", "src/lib.rs", None),
    ];
    for (label, file, appended) in cases {
        let path = root.join(file);
        let original = std::fs::read(&path).map_err(|error| error.to_string())?;
        let reply = session.call_tool(
            &format!("{label}-refresh"),
            "ripr_refresh",
            json!({}),
            TIMEOUT,
        )?;
        structured_tool_success(&reply, "ripr_refresh")?;
        if ready_id.is_none() {
            let listed = session.call_tool("list", "ripr_list_gaps", json!({}), TIMEOUT)?;
            let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
            ready_id = listed["items"]
                .as_array()
                .ok_or("list omitted items")?
                .iter()
                .find(|item| item["repair_packet_ready"] == true)
                .and_then(|item| item["canonical_id"].as_str())
                .map(str::to_string);
        }
        let id = ready_id
            .clone()
            .ok_or("control must yield a repair-ready item")?;
        if label == "source-edit" {
            // The other cases exercise stale replay. This fresh item has not
            // been prepared at all, so check the live link before and after.
            let require_no_attempt = |session: &mut SequentialStdio, call_id: &str| {
                let reply = session.call_tool(
                    call_id,
                    "ripr_get_gap",
                    json!({ "canonical_id": id }),
                    TIMEOUT,
                )?;
                let gap = structured_tool_success(&reply, "ripr_get_gap")?;
                if gap.pointer("/item/links/repair_attempt") != Some(&Value::Null) {
                    return Err(format!("expected an explicit null attempt link: {gap}"));
                }
                Ok::<(), String>(())
            };
            require_no_attempt(&mut session, "first-mint-before")?;
            let mut changed = original.clone();
            changed.extend_from_slice(b"\n// changed before first prepare\n");
            std::fs::write(&path, changed).map_err(|error| error.to_string())?;
            let stale = session.call_tool(
                "first-mint-stale",
                "ripr_prepare_repair",
                json!({ "canonical_id": id }),
                TIMEOUT,
            )?;
            if stale.pointer("/result/isError") != Some(&json!(true))
                || stale.pointer("/result/structuredContent/failure/code")
                    != Some(&json!("stale_snapshot"))
                || stale
                    .pointer("/result/structuredContent/repair_packet_ready")
                    .is_some()
                || stale
                    .pointer("/result/structuredContent/failure/detail")
                    .and_then(Value::as_str)
                    .is_none_or(|detail| !detail.contains("changed on disk"))
            {
                return Err(format!("stale first prepare must refuse: {stale}"));
            }
            // The gap read refuses the changed bytes too (#17439), so the
            // attempt link is re-read once the bytes are restored.
            std::fs::write(&path, &original).map_err(|error| error.to_string())?;
            require_no_attempt(&mut session, "first-mint-after")?;
        }
        // Negative control: the unchanged tree still prepares.
        let control = session.call_tool(
            &format!("{label}-control"),
            "ripr_prepare_repair",
            json!({ "canonical_id": id }),
            TIMEOUT,
        )?;
        let control = structured_prepare_document(&control, "unchanged prepare")?;
        if control.get("repair_packet_ready") != Some(&json!(true)) {
            return Err(format!("{label}: unchanged tree must prepare: {control}"));
        }
        if label == "source-edit" {
            let attempt_id = control
                .pointer("/attempt/attempt_id")
                .and_then(Value::as_str)
                .ok_or("restored bytes did not establish a live attempt ID")?;
            let reply = session.call_tool(
                "first-mint-restored",
                "ripr_get_gap",
                json!({ "canonical_id": id }),
                TIMEOUT,
            )?;
            let gap = structured_tool_success(&reply, "ripr_get_gap")?;
            let expected_uri = format!("ripr://repair-attempt/{attempt_id}");
            if gap
                .pointer("/item/links/repair_attempt")
                .and_then(Value::as_str)
                != Some(expected_uri.as_str())
            {
                return Err(format!(
                    "restored bytes did not bind the attempt link: {gap}"
                ));
            }
        }
        match appended {
            Some(extra) => {
                let mut changed = original.clone();
                changed.extend_from_slice(extra.as_bytes());
                std::fs::write(&path, changed).map_err(|error| error.to_string())?;
            }
            None => std::fs::remove_file(&path).map_err(|error| error.to_string())?,
        }
        // #17439: the evidence reads refuse the same drift, so an agent that
        // edited a test and skipped the refresh is never served the old
        // "missing discriminator" evidence as current.
        for (tool, call_id) in [
            ("ripr_get_repair_card", "card"),
            ("ripr_prepare_repair", "prepare"),
            ("ripr_get_gap", "gap"),
            ("ripr_get_top_limitation", "limitation"),
        ] {
            let reply = session.call_tool(
                &format!("{label}-{call_id}"),
                tool,
                json!({ "canonical_id": id }),
                TIMEOUT,
            )?;
            let result = reply.get("result").ok_or("reply lost its result")?;
            if result.pointer("/isError") != Some(&json!(true))
                || result.pointer("/structuredContent/failure/code")
                    != Some(&json!("stale_snapshot"))
                || result
                    .pointer("/structuredContent/repair_packet_ready")
                    .is_some()
                || result
                    .pointer("/structuredContent/failure/detail")
                    .and_then(Value::as_str)
                    .is_none_or(|detail| !detail.contains("changed on disk"))
            {
                return Err(format!(
                    "{label}: {tool} must refuse changed source as stale_snapshot: {reply}"
                ));
            }
        }
        std::fs::write(&path, original).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// #15240/#15908: on Unix a backslash is a file-name byte. With the library
/// root named `src/a\b.rs`, the captured digest is keyed by that native
/// name, so `ripr_prepare_repair` must re-verify that same file: the
/// unchanged tree prepares (control) and an edit to `src/a\b.rs` is refused
/// as `stale_snapshot`, exactly as the repair card refuses it, instead of the
/// path being folded to `src/a/b.rs` and silently skipped.
#[cfg(all(unix, feature = "lang-rust"))]
#[test]
fn prepare_repair_refuses_an_edited_backslash_named_source_file() -> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    const LIB: &str = "src/a\\b.rs";
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"mcp-journey-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\nname = \"mcp_journey_fixture\"\npath = \"src/a\\\\b.rs\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::rename(root.join("src/lib.rs"), root.join(LIB)).map_err(|error| error.to_string())?;
    commit_fixture(&root, "library root with a backslash in its file name")?;
    if !root.join(LIB).is_file() || root.join("src/a").exists() {
        return Err("fixture must hold one file named `a\\b.rs` inside `src/`".to_string());
    }
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let reply = session.call_tool("refresh", "ripr_refresh", json!({}), TIMEOUT)?;
    structured_tool_success(&reply, "ripr_refresh")?;
    let listed = session.call_tool("list", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    let ready = listed["items"]
        .as_array()
        .ok_or("list omitted items")?
        .iter()
        .find(|item| item["repair_packet_ready"] == true)
        .cloned()
        .ok_or_else(|| format!("control must yield a repair-ready item: {listed}"))?;
    let id = ready["canonical_id"]
        .as_str()
        .ok_or("ready item lost its canonical id")?
        .to_string();
    // Negative control: the unchanged tree prepares a ready transaction.
    let control = session.call_tool(
        "control",
        "ripr_prepare_repair",
        json!({ "canonical_id": id }),
        TIMEOUT,
    )?;
    let control = structured_prepare_document(&control, "unchanged prepare")?;
    if control.get("repair_packet_ready") != Some(&json!(true)) {
        return Err(format!("unchanged tree must prepare: {control}"));
    }
    let path = root.join(LIB);
    let mut changed = std::fs::read(&path).map_err(|error| error.to_string())?;
    changed.extend_from_slice(b"\n// edited after the snapshot\n");
    std::fs::write(&path, changed).map_err(|error| error.to_string())?;
    for (tool, call_id) in [
        ("ripr_get_repair_card", "card"),
        ("ripr_prepare_repair", "prepare"),
    ] {
        let reply = session.call_tool(call_id, tool, json!({ "canonical_id": id }), TIMEOUT)?;
        let result = reply.get("result").ok_or("reply lost its result")?;
        if result.pointer("/isError") != Some(&json!(true))
            || result.pointer("/structuredContent/failure/code") != Some(&json!("stale_snapshot"))
            || result
                .pointer("/structuredContent/repair_packet_ready")
                .is_some()
            || result
                .pointer("/structuredContent/failure/detail")
                .and_then(Value::as_str)
                .is_none_or(|detail| !detail.contains("changed on disk"))
        {
            return Err(format!(
                "{tool} must refuse the edited backslash-named file as stale_snapshot: {reply}"
            ));
        }
    }
    Ok(())
}

/// Worktree repair cards and readiness (#7357): with established producer
/// custody the saved-worktree refresh serves the same repair-ready item, card
/// and attempt the committed refresh serves for the same input, and a dirty
/// saved edit to a consumed test is bound into a fresh snapshot whose card
/// agrees with the shared CLI card for the same seam.
#[cfg(feature = "lang-rust")]
#[test]
fn refresh_source_worktree_serves_repair_card_and_readiness_with_established_custody()
-> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    // `main` holds `>=`, the checked-out `journey` branch narrows to `>`:
    // a clean tree whose committed diff yields a repair-ready item.
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join(".gitignore"), "/target/\n").map_err(|error| error.to_string())?;
    commit_fixture(&root, "ignore generated analysis artifacts")?;
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let reply = session.call_tool("committed", "ripr_refresh", json!({}), TIMEOUT)?;
    structured_tool_success(&reply, "ripr_refresh")?;
    let listed = session.call_tool("list-c", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    let ready_id = listed["items"]
        .as_array()
        .ok_or("list omitted items")?
        .iter()
        .find(|item| item["repair_packet_ready"] == true)
        .and_then(|item| item["canonical_id"].as_str())
        .ok_or_else(|| format!("control must yield a repair-ready item: {listed}"))?
        .to_string();
    let committed_card = session.call_tool(
        "card-c",
        "ripr_get_repair_card",
        json!({ "canonical_id": ready_id }),
        TIMEOUT,
    )?;
    let committed_card = structured_tool_success(&committed_card, "committed card control")?;
    let mut committed_card = committed_card
        .get("card")
        .cloned()
        .ok_or("committed control carried no card")?;

    let reply = session.call_tool(
        "worktree",
        "ripr_refresh",
        json!({ "source": "worktree" }),
        TIMEOUT,
    )?;
    let worktree = structured_tool_success(&reply, "ripr_refresh")?;
    if worktree.pointer("/attempt/state") != Some(&json!("completed"))
        || worktree.get("captured_source") != Some(&json!("worktree"))
        || worktree.pointer("/scope/consumed_source_commitment") != Some(&json!("established"))
        || worktree.pointer("/scope/repair_cards") != Some(&json!("available"))
    {
        return Err(format!(
            "worktree refresh must complete with established custody: {worktree}"
        ));
    }
    let listed = session.call_tool("list-w", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    let items = listed["items"].as_array().ok_or("list omitted items")?;
    if !items.iter().any(|item| {
        item["canonical_id"] == ready_id.as_str() && item["repair_packet_ready"] == json!(true)
    }) {
        return Err(format!(
            "the item the committed refresh readied must be ready under the worktree source: {listed}"
        ));
    }
    let card = session.call_tool(
        "card-w",
        "ripr_get_repair_card",
        json!({ "canonical_id": ready_id }),
        TIMEOUT,
    )?;
    let card = structured_tool_success(&card, "worktree card")?;
    let mut worktree_card = card.get("card").cloned().ok_or("worktree card missing")?;
    // Same input, same shared producers: the clean-tree worktree card is the
    // committed card (presentation displays aside).
    blank_presentation_displays(&mut committed_card);
    blank_presentation_displays(&mut worktree_card);
    if committed_card != worktree_card {
        return Err(format!(
            "clean-tree worktree card diverged from the committed card:\nworktree={worktree_card}\ncommitted={committed_card}"
        ));
    }
    let prepared = session.call_tool(
        "prepare-w",
        "ripr_prepare_repair",
        json!({ "canonical_id": ready_id }),
        TIMEOUT,
    )?;
    let prepared = structured_prepare_document(&prepared, "ripr_prepare_repair")?;
    if prepared.get("repair_packet_ready") != Some(&json!(true))
        || prepared.pointer("/attempt/state") != Some(&json!("awaiting_edit"))
    {
        return Err(format!(
            "an established worktree item must prepare a repair: {prepared}"
        ));
    }

    // A saved unstaged edit to a consumed test (appended, so no line moves):
    // the producers agree on the new bytes, the identity moves, and the card
    // matches the shared CLI card for the same seam.
    let before_id = worktree
        .pointer("/snapshot/snapshot_id")
        .and_then(Value::as_str)
        .ok_or("worktree refresh returned no snapshot id")?
        .to_string();
    let tests_path = root.join("tests/pricing.rs");
    let original_tests = std::fs::read_to_string(&tests_path).map_err(|error| error.to_string())?;
    std::fs::write(
        &tests_path,
        format!("{original_tests}\n// saved but uncommitted edit\n"),
    )
    .map_err(|error| error.to_string())?;
    let dirty = session.call_tool(
        "worktree-dirty",
        "ripr_refresh",
        json!({ "source": "worktree" }),
        TIMEOUT,
    )?;
    let dirty = structured_tool_success(&dirty, "ripr_refresh")?;
    if dirty.pointer("/scope/consumed_source_commitment") != Some(&json!("established"))
        || dirty
            .pointer("/snapshot/snapshot_id")
            .and_then(Value::as_str)
            == Some(&before_id)
    {
        return Err(format!(
            "a saved test edit must produce a new established snapshot: {dirty}"
        ));
    }
    let listed = session.call_tool("list-d", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    let dirty_id = listed["items"]
        .as_array()
        .ok_or("list omitted items")?
        .iter()
        .find(|item| {
            item["repair_packet_ready"] == json!(true)
                && item["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with("src/lib.rs"))
        })
        .and_then(|item| item["canonical_id"].as_str())
        .ok_or_else(|| format!("the dirty refresh must keep a ready boundary item: {listed}"))?
        .to_string();
    let card = session.call_tool(
        "card-d",
        "ripr_get_repair_card",
        json!({ "canonical_id": dirty_id }),
        TIMEOUT,
    )?;
    drop(session);
    let card = structured_tool_success(&card, "dirty worktree card")?;
    let mut mcp_card = card.get("card").cloned().ok_or("dirty card missing")?;
    let seam_id = mcp_card
        .pointer("/subject/seam_id")
        .and_then(Value::as_str)
        .ok_or("dirty card omitted its seam")?
        .to_string();
    if mcp_card.pointer("/snapshot/currentness") != Some(&json!("accepted_dirty_draft")) {
        return Err(format!(
            "a dirty consumed test must project the dirty-draft currentness: {mcp_card}"
        ));
    }
    let mut cli_card = run_cli_agent_card(&root, &seam_id)?;
    blank_presentation_displays(&mut mcp_card);
    blank_presentation_displays(&mut cli_card);
    if mcp_card != cli_card {
        return Err(format!(
            "dirty worktree MCP card diverged from the shared CLI card:\nmcp={mcp_card}\ncli={cli_card}"
        ));
    }
    Ok(())
}

/// #9360: the text companion of a successful tool result is selectable per
/// server process. The default stays the lossless JSON copy (a host that
/// reads only text content loses nothing); `RIPR_MCP_TEXT_CONTENT=summary`
/// opts into a digest that says it is not a copy, while `structuredContent`
/// stays the one complete result and is identical in both modes. An
/// unrecognized spelling keeps the lossless default.
#[cfg(feature = "lang-rust")]
#[test]
fn summary_text_mode_is_opt_in_and_keeps_structured_content_whole_over_stdio() -> Result<(), String>
{
    let timeout = Duration::from_mins(1);
    let root = install_gap_filter_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut observed: Vec<(Value, String, usize)> = Vec::new();
    let mut get_gap_wire: Vec<usize> = Vec::new();
    for env in [
        &[][..],
        &[("RIPR_MCP_TEXT_CONTENT", "summary")][..],
        &[("RIPR_MCP_TEXT_CONTENT", "summry")][..],
    ] {
        let mut session = SequentialStdio::spawn_with_env(&root, env)?;
        session.call("discover", "server/discover", json!({}), timeout)?;
        let refresh =
            session.call_tool("refresh", "ripr_refresh", json!({}), Duration::from_mins(3))?;
        structured_tool_success(&refresh, "refresh")?;
        let list = session.call_tool("list", "ripr_list_gaps", json!({}), timeout)?;
        let result = list
            .get("result")
            .ok_or_else(|| format!("list lost its result: {list}"))?;
        let structured = structured_tool_success(&list, "list")?;
        let text = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("list lost its text content: {result}"))?
            .to_string();
        let wire = serde_json::to_string(&list)
            .map_err(|error| error.to_string())?
            .len();
        let first = structured["items"][0]["canonical_id"]
            .as_str()
            .ok_or("list omitted its first canonical_id")?
            .to_string();
        let gap = session.call_tool(
            "get",
            "ripr_get_gap",
            json!({ "canonical_id": first }),
            timeout,
        )?;
        structured_tool_success(&gap, "get gap")?;
        get_gap_wire.push(
            serde_json::to_string(&gap)
                .map_err(|error| error.to_string())?
                .len(),
        );
        observed.push((structured, text, wire));
    }
    let [
        (default_doc, default_text, default_wire),
        (summary_doc, summary_text, summary_wire),
        (typo_doc, typo_text, _),
    ] = observed.as_slice()
    else {
        return Err("expected three sessions".to_string());
    };
    // The default text is the compact JSON copy of the one document.
    let reparsed: Value = serde_json::from_str(default_text)
        .map_err(|error| format!("default text must stay the JSON copy: {error}"))?;
    if &reparsed != default_doc {
        return Err("default text drifted from structuredContent".to_string());
    }
    // A typo keeps the lossless default.
    if typo_text != default_text || typo_doc != default_doc {
        return Err("an unrecognized mode spelling must keep the default".to_string());
    }
    // Summary: same complete structured result, digest text.
    if summary_doc != default_doc {
        return Err("structuredContent must be identical in both modes".to_string());
    }
    if serde_json::from_str::<Value>(summary_text).is_ok() {
        return Err("summary text must not masquerade as the JSON document".to_string());
    }
    let schema = default_doc["schema_version"]
        .as_str()
        .ok_or("list omitted schema_version")?;
    let first_id = default_doc["items"][0]["canonical_id"]
        .as_str()
        .ok_or("list omitted its first canonical_id")?;
    for needle in [
        schema,
        "not a copy",
        "structuredContent",
        "RIPR_MCP_TEXT_CONTENT=full",
        first_id,
    ] {
        if !summary_text.contains(needle) {
            return Err(format!("summary text lost {needle:?}: {summary_text}"));
        }
    }
    if summary_wire >= default_wire {
        return Err(format!(
            "summary mode must shrink the wire response: {summary_wire} vs {default_wire}"
        ));
    }
    // The single-item evidence document is where the duplicate is large:
    // the digest must cut the whole response by at least a third.
    let [default_get, summary_get, typo_get] = get_gap_wire.as_slice() else {
        return Err("expected three get_gap measurements".to_string());
    };
    if summary_get * 3 > default_get * 2 || typo_get != default_get {
        return Err(format!(
            "ripr_get_gap summary must be at most two thirds of default: default={default_get} summary={summary_get} typo={typo_get}"
        ));
    }
    eprintln!(
        "ripr_list_gaps wire bytes: default={default_wire} summary={summary_wire} (text {} -> {})",
        default_text.len(),
        summary_text.len()
    );
    Ok(())
}

/// #14327: over real stdio, `RIPR_MCP_TEXT_CONTENT=brief` turns the
/// `ripr_get_gap` text into the gap's test-author lines, read from the same
/// `structuredContent` the default session serves unchanged.
#[cfg(feature = "lang-rust")]
#[test]
fn brief_get_gap_text_projects_the_served_document_over_stdio() -> Result<(), String> {
    let timeout = Duration::from_mins(1);
    let root = install_gap_filter_fixture()?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut observed: Vec<(Value, String)> = Vec::new();
    for env in [&[][..], &[("RIPR_MCP_TEXT_CONTENT", "brief")][..]] {
        let mut session = SequentialStdio::spawn_with_env(&root, env)?;
        let refresh =
            session.call_tool("refresh", "ripr_refresh", json!({}), Duration::from_mins(3))?;
        structured_tool_success(&refresh, "refresh")?;
        let list = session.call_tool("list", "ripr_list_gaps", json!({}), timeout)?;
        let listed = structured_tool_success(&list, "list")?;
        let first = listed["items"][0]["canonical_id"]
            .as_str()
            .ok_or_else(|| format!("list omitted its first canonical_id: {listed}"))?
            .to_string();
        let gap = session.call_tool(
            "get",
            "ripr_get_gap",
            json!({ "canonical_id": first }),
            timeout,
        )?;
        let document = structured_tool_success(&gap, "get gap")?;
        let text = gap
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("get gap lost its text content: {gap}"))?
            .to_string();
        observed.push((document, text));
    }
    let [(default_doc, default_text), (brief_doc, brief_text)] = observed.as_slice() else {
        return Err("expected two sessions".to_string());
    };
    // Two sessions over one unchanged fixture: the snapshot id is a content
    // hash, so equal documents mean the same snapshot, not a coincidence.
    if brief_doc != default_doc {
        return Err("structuredContent must be identical in full and brief modes".to_string());
    }
    let item = &default_doc["item"];
    let field = |pointer: &str| -> Result<String, String> {
        match item.pointer(pointer) {
            Some(Value::String(text)) => Ok(text.clone()),
            Some(Value::Number(number)) => Ok(number.to_string()),
            other => Err(format!("served gap lacks {pointer}: {other:?}")),
        }
    };
    let header = format!(
        "ripr gap: {} {}:{} owner={}.",
        field("/class")?,
        field("/location/file")?,
        field("/location/line")?,
        field("/causal_attribution/owner")?,
    );
    let lines: Vec<&str> = brief_text.lines().collect();
    if !lines.first().is_some_and(|line| line.starts_with(&header))
        || !lines.iter().any(|line| {
            line.starts_with("changed: ")
                && field("/changed_behavior/after")
                    .or_else(|_| field("/changed_behavior/expression"))
                    .is_ok_and(|changed| line.contains(&changed))
        })
        || !lines.iter().any(|line| line.starts_with("missing: "))
        || !lines
            .iter()
            .any(|line| line.starts_with("readiness: repair_ready="))
        || !brief_text.contains(&field("/canonical_id")?)
    {
        return Err(format!(
            "brief get_gap text is not the served gap's projection (want {header:?}):\n{brief_text}"
        ));
    }
    if serde_json::from_str::<Value>(brief_text).is_ok()
        || brief_text.len() * 2 > default_text.len()
    {
        return Err(format!(
            "brief get_gap text must be a projection under half the JSON copy: {} vs {}",
            brief_text.len(),
            default_text.len()
        ));
    }
    Ok(())
}

/// #15170: protocol and argument errors say what to send, in one escaping
/// rule, with the real limit, and keep their wire codes.
#[test]
fn error_text_names_the_fix_for_lifecycle_params_snapshot_and_limit_errors() -> Result<(), String> {
    let root = workspace_root()?;
    let init_params = |overrides: Value| {
        let mut params = json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "t", "version": "1"}
        });
        for (key, value) in overrides.as_object().cloned().unwrap_or_default() {
            params[key] = value;
        }
        params
    };
    let request = |id: &str, method: &str, params: Value| {
        line(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
    };
    let tool = |id: &str, name: &str, arguments: Value| {
        request(
            id,
            "tools/call",
            json!({"_meta": current_meta(), "name": name, "arguments": arguments}),
        )
    };
    let mut bytes = Vec::new();
    bytes.extend(line(
        json!({"jsonrpc": "2.0", "id": "pre", "method": "tools/list"}),
    )?);
    bytes.extend(request(
        "bad-version",
        "initialize",
        init_params(json!({"protocolVersion": 5})),
    )?);
    bytes.extend(request(
        "null-info",
        "initialize",
        init_params(json!({"clientInfo": null})),
    )?);
    bytes.extend(request(
        "no-caps",
        "initialize",
        init_params(json!({"capabilities": []})),
    )?);
    bytes.extend(request(
        "discover",
        "server/discover",
        json!({"_meta": current_meta()}),
    )?);
    bytes.extend(request(
        "no-name",
        "tools/call",
        json!({"_meta": current_meta()}),
    )?);
    bytes.extend(request(
        "bad-args",
        "tools/call",
        json!({"_meta": current_meta(), "name": "ripr_list_gaps", "arguments": "x"}),
    )?);
    bytes.extend(request(
        "no-uri",
        "resources/read",
        json!({"_meta": current_meta()}),
    )?);
    bytes.extend(tool(
        "snap-abc",
        "ripr_list_gaps",
        json!({"snapshot_id": "abc"}),
    )?);
    bytes.extend(tool(
        "snap-empty",
        "ripr_get_gap",
        json!({"canonical_id": "x", "snapshot_id": ""}),
    )?);
    bytes.extend(tool(
        "snap-ctl",
        "ripr_list_gaps",
        json!({"snapshot_id": "a\u{1b}b\nc\u{202e}d"}),
    )?);
    // Negative control: a well-formed identity that is not current is not
    // malformed; it reaches the snapshot state (no_snapshot before refresh).
    let well_formed = format!("snapshot:sha256:{}", "0".repeat(64));
    bytes.extend(tool(
        "snap-ok",
        "ripr_list_gaps",
        json!({"snapshot_id": well_formed}),
    )?);
    // An escaped preview larger than the detail bound: the form must still
    // be named, so it comes before the preview.
    bytes.extend(tool(
        "snap-long",
        "ripr_list_gaps",
        json!({"snapshot_id": "\u{200b}".repeat(300)}),
    )?);
    // Non-object params are refused by the SDK before any handler; the
    // rejection still names the shape for the methods whose params are
    // required.
    bytes.extend(request("arr-init", "initialize", json!([]))?);
    bytes.extend(request(
        "arr-call",
        "tools/call",
        json!(["ripr_list_gaps"]),
    )?);
    bytes.extend(request("arr-read", "resources/read", json!([]))?);
    bytes.extend(tool(
        "class-ctl",
        "ripr_list_gaps",
        json!({"class": "a\u{1b}b\nc\u{202e}d"}),
    )?);
    let mut oversized =
        br#"{"jsonrpc":"2.0","id":"big","method":"ping","params":{"pad":""#.to_vec();
    oversized.extend(vec![b'a'; 300 * 1024]);
    oversized.extend(b"\"}}\n");
    bytes.extend(oversized);
    let output = run_mcp(&root, &[&bytes])?;
    let responses = response_lines(&output)?;
    let reply = |id: &str| -> Result<&Value, String> {
        responses
            .iter()
            .find(|response| response.get("id") == Some(&json!(id)))
            .ok_or_else(|| format!("no reply for {id}: {responses:?}"))
    };
    let message = |id: &str| -> Result<String, String> {
        Ok(reply(id)?
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned())
    };
    let detail = |id: &str| -> Result<String, String> {
        Ok(reply(id)?
            .pointer("/result/structuredContent/failure/detail")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned())
    };
    let code = |id: &str| -> Result<String, String> {
        Ok(reply(id)?
            .pointer("/result/structuredContent/failure/code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned())
    };
    let pre = message("pre")?;
    if reply("pre")?.pointer("/error/code") != Some(&json!(-32602))
        || !pre.contains("if no session is established yet, send an `initialize` request first")
        || !pre.contains("io.modelcontextprotocol/protocolVersion")
    {
        return Err(format!(
            "pre-initialize error must name the lifecycle: {pre}"
        ));
    }
    for (id, field) in [
        ("bad-version", "`protocolVersion`"),
        ("null-info", "`clientInfo`"),
        ("no-caps", "`capabilities`"),
    ] {
        let text = message(id)?;
        if reply(id)?.pointer("/error/code") != Some(&json!(-32602))
            || !text.contains(field)
            || text.contains("_meta")
        {
            return Err(format!("malformed initialize must name {field}: {text}"));
        }
    }
    for (id, needles) in [
        ("no-name", ["`name` (string) is required", "`arguments`"]),
        (
            "bad-args",
            ["`name` (string) is required", "must be an object"],
        ),
        ("no-uri", ["`uri` (string) is required", "resources/read"]),
    ] {
        let text = message(id)?;
        if reply(id)?.pointer("/error/code") != Some(&json!(-32602))
            || needles.iter().any(|needle| !text.contains(needle))
        {
            return Err(format!("{id} must say what to pass: {text}"));
        }
    }
    for id in ["snap-abc", "snap-empty", "snap-ctl"] {
        let text = detail(id)?;
        if code(id)? != "invalid_argument" || !text.contains("snapshot:sha256:<64 lowercase hex") {
            return Err(format!(
                "{id} must be invalid_argument naming the form: {text}"
            ));
        }
    }
    let long = detail("snap-long")?;
    if code("snap-long")? != "invalid_argument"
        || !long.contains("snapshot:sha256:<64 lowercase hex characters>")
        || !long.contains("omit snapshot_id for the current snapshot")
        || !long.contains("\\u{200b}")
    {
        return Err(format!(
            "a long escaped snapshot_id preview must not cut off the form: {long}"
        ));
    }
    for (id, needles) in [
        ("arr-init", ["`initialize`", "`protocolVersion` (string)"]),
        ("arr-call", ["`tools/call`", "`name` (string)"]),
        ("arr-read", ["`resources/read`", "`uri` (string)"]),
    ] {
        let text = message(id)?;
        if reply(id)?.pointer("/error/code") != Some(&json!(-32600))
            || !text.contains("params must be an object")
            || needles.iter().any(|needle| !text.contains(needle))
        {
            return Err(format!("{id} must name the params shape: {text}"));
        }
    }
    if code("snap-ok")? != "no_snapshot" {
        return Err(format!(
            "well-formed snapshot_id was misclassified: {}",
            reply("snap-ok")?
        ));
    }
    for id in ["snap-ctl", "class-ctl"] {
        let text = detail(id)?;
        if text.chars().any(|c| c.is_control() || c == '\u{202e}') || !text.contains("\\u{202e}") {
            return Err(format!(
                "{id} echoed raw control or bidi characters: {text:?}"
            ));
        }
    }
    let big = message("big")?;
    if reply("big")?.pointer("/error/code") != Some(&json!(-32600)) || !big.contains("262144 bytes")
    {
        return Err(format!(
            "oversize error must state the limit: {reply_big:?}",
            reply_big = reply("big")?
        ));
    }
    // After a legacy handshake a malformed repeat `initialize` reaches the
    // served-method fallback; it names the bad field the same way.
    let mut legacy = request("init", "initialize", init_params(json!({})))?;
    legacy.extend(line(
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )?);
    legacy.extend(request(
        "re-init",
        "initialize",
        init_params(json!({"capabilities": []})),
    )?);
    let legacy_output = run_mcp(&root, &[&legacy])?;
    let legacy_responses = response_lines(&legacy_output)?;
    let re_init = legacy_responses
        .iter()
        .find(|response| response.get("id") == Some(&json!("re-init")))
        .ok_or_else(|| format!("no reply for re-init: {legacy_responses:?}"))?;
    let re_init_text = re_init
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if re_init.pointer("/error/code") != Some(&json!(-32602))
        || !re_init_text.contains("`capabilities` is required and must be an object")
    {
        return Err(format!(
            "a repeated malformed initialize must name its bad field: {re_init}"
        ));
    }
    Ok(())
}

/// Committed inline-test fixture: `main` holds the old comparison, the
/// checked-out `journey` branch changes it, and the production file owns the
/// only (weak) tests.
fn install_inline_fixture(
    label: &str,
    base_source: &str,
    changed_source: &str,
) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock before Unix epoch: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-stdio-{label}-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"mcp-inline-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[lib]\npath = \"src/lib.rs\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), "target/\n").map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), base_source).map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "ripr fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@ripr.invalid"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_fixture(&root, "base")?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "journey"])?;
    std::fs::write(root.join("src/lib.rs"), changed_source).map_err(|error| error.to_string())?;
    commit_fixture(&root, "change")?;
    Ok(root)
}

const ERRVAR_BASE: &str = "#[derive(Debug, PartialEq)]\npub enum E { Empty, TooLong }\npub fn check(s: &str) -> Result<usize, E> {\n    if s.is_empty() { return Err(E::Empty); }\n    Ok(s.len())\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn empty_is_err() { assert!(check(\"\").is_err()); }\n    #[test]\n    fn ok_len() { assert_eq!(check(\"abc\"), Ok(3)); }\n}\n";

const BOUNDARY_BASE: &str = "pub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn far_above() { assert!(is_adult(50)); }\n    #[test]\n    fn far_below() { assert!(!is_adult(3)); }\n}\n";

/// One item's readiness as every MCP surface reports it.
struct ItemReadiness {
    list_ready: bool,
    list_ineligibility: Value,
    prepare: Value,
    card_reply: Value,
}

fn item_readiness_over_stdio(root: &Path, id_fragment: &str) -> Result<ItemReadiness, String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let mut session = SequentialStdio::spawn(root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool("refresh", "ripr_refresh", json!({}), REFRESH_TIMEOUT)?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let item = list
        .pointer("/items")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find(|item| {
                item.pointer("/canonical_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.contains(id_fragment))
            })
        })
        .ok_or_else(|| format!("no item names {id_fragment}: {list}"))?
        .clone();
    let canonical_id = item
        .pointer("/canonical_id")
        .and_then(Value::as_str)
        .ok_or("item omitted canonical_id")?
        .to_string();
    let prepare = session.call_tool(
        "prepare",
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let prepare = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
    let card_reply = session.call_tool(
        "card",
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    Ok(ItemReadiness {
        list_ready: item
            .pointer("/repair_packet_ready")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        list_ineligibility: item
            .pointer("/repair_ineligibility")
            .cloned()
            .unwrap_or(Value::Null),
        prepare,
        card_reply,
    })
}

/// The card's `readiness.repair_ready` when it served a card, `None` when it
/// refused (a refusal never claims ready).
fn served_card_repair_ready(reply: &Value) -> Option<bool> {
    let result = reply.get("result")?;
    if result.pointer("/isError").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    result
        .pointer("/structuredContent/card/readiness/repair_ready")
        .and_then(Value::as_bool)
}

/// An `error_variant` gap whose `probe:` finding id does not re-mint from the
/// seam must still resolve through the readable gap id, so list, prepare and
/// the card agree it is ready, exactly as `ripr repair` starts it.
#[test]
fn error_variant_item_readiness_agrees_across_list_prepare_and_card() -> Result<(), String> {
    let changed = ERRVAR_BASE.replace("Err(E::Empty)", "Err(E::TooLong)");
    let root = install_inline_fixture("errvar-ready", ERRVAR_BASE, &changed)?;
    let _guard = FixtureGuard { root: root.clone() };
    let state = item_readiness_over_stdio(&root, "err_e_toolong")?;
    let prepare_ready = state.prepare.pointer("/repair_packet_ready") == Some(&json!(true));
    let card_ready = served_card_repair_ready(&state.card_reply) == Some(true);
    // The card's seam is the Err-variant seam of this very item, not another
    // finding's seam the gap id happens to name.
    let card = state
        .card_reply
        .pointer("/result/structuredContent/card")
        .ok_or("card missing")?;
    let subject_gap = card
        .pointer("/subject/canonical_gap_id")
        .and_then(Value::as_str);
    let fix_file = state
        .prepare
        .pointer("/fix_site/file")
        .and_then(Value::as_str);
    if subject_gap.is_none_or(|id| !id.contains("err_e_toolong"))
        || card
            .pointer("/subject/seam_id")
            .and_then(Value::as_str)
            .is_none()
        || fix_file != Some("src/lib.rs")
    {
        return Err(format!(
            "card/prepare name another subject: gap {subject_gap:?} fix {fix_file:?}: {card}"
        ));
    }
    if !state.list_ready || !prepare_ready || !card_ready {
        return Err(format!(
            "list_ready={} (ineligibility {}) prepare_ready={prepare_ready} card_ready={card_ready}: {}",
            state.list_ready, state.list_ineligibility, state.prepare
        ));
    }
    Ok(())
}

/// An uncommitted edit of the inline test target holds the repair start: list
/// and prepare refuse, the card never claims ready, and the next step names
/// the commit (#11397).
#[test]
fn uncommitted_inline_target_refuses_every_surface_and_names_the_commit() -> Result<(), String> {
    let changed = BOUNDARY_BASE.replace("age > 18", "age >= 18");
    let root = install_inline_fixture("inline-held", BOUNDARY_BASE, &changed)?;
    let _guard = FixtureGuard { root: root.clone() };
    // An uncommitted edit of the production file that owns the inline tests;
    // it adds no boundary pin, so the gap stays open.
    let edited = changed.replace(
        "    #[test]\n    fn far_below()",
        "    #[test]\n    fn unrelated_note() { assert!(is_adult(99)); }\n    #[test]\n    fn far_below()",
    );
    std::fs::write(root.join("src/lib.rs"), edited).map_err(|error| error.to_string())?;
    let state = item_readiness_over_stdio(&root, "is_adult")?;
    if state.list_ready
        || state.list_ineligibility != json!("seam_gate_refused")
        || state.prepare.pointer("/repair_packet_ready") != Some(&json!(false))
    {
        return Err(format!(
            "the held item must be refused by list and prepare: {} {}",
            state.list_ineligibility, state.prepare
        ));
    }
    if let Some(ready) = served_card_repair_ready(&state.card_reply) {
        return Err(format!(
            "the card served repair_ready={ready} for a seam the gate refuses: {}",
            state.card_reply
        ));
    }
    let next = state
        .prepare
        .pointer("/next")
        .ok_or("prepare omitted next")?;
    let detail = next
        .pointer("/detail")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if next.pointer("/kind") != Some(&json!("commit_then_refresh"))
        || !detail.contains("commit or stash `src/lib.rs`")
        || next.pointer("/mcp/tool") != Some(&json!("ripr_refresh"))
        || !next
            .pointer("/after_editing_tests")
            .is_some_and(Value::is_null)
    {
        return Err(format!(
            "next must name the commit, not a recheck loop: {next}"
        ));
    }
    let card_text = state.card_reply.to_string();
    if !card_text.contains("commit or stash") {
        return Err(format!(
            "card refusal must name the commit step: {card_text}"
        ));
    }
    Ok(())
}

/// A ready packet carries the route that closes its item: the card's test
/// goal, the worktree re-check with the snapshot's base, and a close-out on
/// the same canonical id. After that re-check the session attempt reads
/// `superseded`, and its data routes to the gap read instead of only to a
/// fresh prepare, so an agent that follows the packet reaches the moved gap.
#[test]
fn ready_packet_routes_the_test_edit_to_a_gap_close_out() -> Result<(), String> {
    const REFRESH_TIMEOUT: Duration = Duration::from_mins(3);
    const REPLY_TIMEOUT: Duration = Duration::from_mins(1);
    let changed = ERRVAR_BASE.replace("Err(E::Empty)", "Err(E::TooLong)");
    let root = install_inline_fixture("errvar-close-out", ERRVAR_BASE, &changed)?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), REPLY_TIMEOUT)?;
    let refresh = session.call_tool(
        "refresh",
        "ripr_refresh",
        json!({ "base": "main" }),
        REFRESH_TIMEOUT,
    )?;
    structured_tool_success(&refresh, "ripr_refresh")?;
    let list = session.call_tool("list", "ripr_list_gaps", json!({}), REPLY_TIMEOUT)?;
    let list = structured_tool_success(&list, "ripr_list_gaps")?;
    let before = list
        .pointer("/items")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find(|item| {
                item.pointer("/canonical_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.contains("err_e_toolong"))
            })
        })
        .ok_or_else(|| format!("no err_e_toolong item: {list}"))?
        .clone();
    let canonical_id = before
        .pointer("/canonical_id")
        .and_then(Value::as_str)
        .ok_or("item omitted canonical_id")?
        .to_string();
    let prepare = session.call_tool(
        "prepare",
        "ripr_prepare_repair",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let packet = structured_prepare_document(&prepare, "ripr_prepare_repair")?;
    if packet["repair_packet_ready"] != true {
        return Err(format!("the fixture item must be ready: {packet}"));
    }
    let card = session.call_tool(
        "card",
        "ripr_get_repair_card",
        json!({ "canonical_id": canonical_id }),
        REPLY_TIMEOUT,
    )?;
    let card = card
        .pointer("/result/structuredContent/card")
        .ok_or_else(|| format!("card missing: {card}"))?
        .clone();
    let next = packet.pointer("/next").ok_or("ready packet omitted next")?;
    let goal = next.pointer("/test_goal").ok_or("next omitted test_goal")?;
    // The packet names the card's own goal, and a real one: the fixture's
    // weak `is_err()` test is missing the variant discriminator.
    let blocker = goal["missing_discriminator"].as_str().unwrap_or_default();
    if next["kind"] != "edit_focused_test"
        || card["exact_blocker"].as_str() != Some(blocker)
        || !blocker.contains("TooLong")
        || goal["suggested_assertion"] != card["assertion_goal_detail"]
    {
        return Err(format!(
            "packet goal must be the card's: {goal} card {card}"
        ));
    }
    if next.pointer("/after_editing_tests/mcp")
        != Some(
            &json!({ "tool": "ripr_refresh", "arguments": { "source": "worktree", "base": "main" } }),
        )
        || next.pointer("/close_out/mcp")
            != Some(
                &json!({ "tool": "ripr_get_gap", "arguments": { "canonical_id": canonical_id } }),
            )
    {
        return Err(format!("next must name the re-check and close-out: {next}"));
    }
    // No stop condition may tell the agent to prepare again after its own
    // re-check; the move away from the snapshot it names excludes the edit.
    let stops = packet["stop_conditions"].to_string();
    if !stops.contains("close_out") || stops.contains("and prepare a fresh transaction") {
        return Err(format!("stop conditions contradict the close-out: {stops}"));
    }
    let attempt_id = packet
        .pointer("/attempt/attempt_id")
        .and_then(Value::as_str)
        .ok_or("ready packet omitted attempt_id")?
        .to_string();

    // The agent's edit: pin the changed variant.
    let edited = changed.replace(
        "    #[test]\n    fn ok_len()",
        "    #[test]\n    fn empty_is_too_long() { assert_eq!(check(\"\"), Err(E::TooLong)); }\n    #[test]\n    fn ok_len()",
    );
    if edited == changed {
        return Err("the fixture edit did not apply".to_string());
    }
    std::fs::write(root.join("src/lib.rs"), edited).map_err(|error| error.to_string())?;
    let recheck = session.call_tool(
        "recheck",
        "ripr_refresh",
        next.pointer("/after_editing_tests/mcp/arguments")
            .cloned()
            .unwrap_or(Value::Null),
        REFRESH_TIMEOUT,
    )?;
    structured_tool_success(&recheck, "ripr_refresh worktree")?;
    let attempt = session.call_tool(
        "attempt",
        "ripr_get_repair_attempt",
        json!({ "attempt_id": attempt_id }),
        REPLY_TIMEOUT,
    )?;
    let receipt = session.call_tool(
        "receipt",
        "ripr_get_receipt_status",
        json!({ "receipt_id": attempt_id }),
        REPLY_TIMEOUT,
    )?;
    // Both reads of the superseded session attempt route to the close-out,
    // in data and in the recovery text a text-only host reads.
    let close_out =
        json!({ "tool": "ripr_get_gap", "arguments": { "canonical_id": canonical_id } });
    for (label, reply) in [("attempt", &attempt), ("receipt", &receipt)] {
        let failure = reply
            .pointer("/result/structuredContent/failure")
            .ok_or_else(|| format!("the session {label} must read superseded: {reply}"))?;
        let recovery = failure["recovery"].as_str().unwrap_or_default();
        if failure["code"] != "superseded"
            || failure.pointer("/data/next/close_out") != Some(&close_out)
            || !recovery.contains("ripr_get_gap")
            || recovery.contains("and prepare a fresh transaction")
        {
            return Err(format!(
                "superseded {label} must route to the close-out: {reply}"
            ));
        }
    }
    let gap = session.call_tool(
        "gap",
        "ripr_get_gap",
        next.pointer("/close_out/mcp/arguments")
            .cloned()
            .unwrap_or(Value::Null),
        REPLY_TIMEOUT,
    )?;
    let gap = structured_tool_success(&gap, "ripr_get_gap close-out")?;
    let class_before = before.pointer("/class").cloned().unwrap_or(Value::Null);
    let class_after = gap.pointer("/item/class").cloned().unwrap_or(Value::Null);
    if class_after != json!("exposed") || class_before == class_after {
        return Err(format!(
            "the close-out must show the moved gap: before {class_before} after {gap}"
        ));
    }
    Ok(())
}

/// #20431: `tally` with its two guards rewritten on the `journey` branch.
/// `second` is the second comparison: `>=` repeats the first guard's text,
/// `<=` differs while normalizing to the same canonical id.
fn install_shared_id_fixture(second: &str) -> Result<PathBuf, String> {
    let root = install_b4_repair_ready_fixture()?;
    let source = format!(
        "pub fn tally(x: i32, limit: i32) -> i32 {{\n    if x >= limit {{\n        return 1;\n    }}\n    if x {second} limit {{\n        return 10;\n    }}\n    0\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), &source).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/pricing.rs"),
        "use mcp_journey_fixture::tally;\n\n#[test]\nfn below() {\n    assert_eq!(tally(5, 10), 10);\n}\n\n#[test]\nfn above() {\n    assert_eq!(tally(50, 10), 1);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), ".ripr/\ntarget/\n")
        .map_err(|error| error.to_string())?;
    commit_fixture(&root, "shared id baseline")?;
    fixture_git_ok(&root, &["update-ref", "refs/heads/main", "HEAD"])?;
    let narrowed = source
        .replace("x >= limit", "x > limit")
        .replace("x <= limit", "x < limit");
    std::fs::write(root.join("src/lib.rs"), narrowed).map_err(|error| error.to_string())?;
    commit_fixture(&root, "narrow both guards")?;
    Ok(root)
}

/// Call one tool and return its structured document, error or not.
fn shared_id_call(
    session: &mut SequentialStdio,
    id: &str,
    name: &str,
    arguments: Value,
) -> Result<Value, String> {
    let reply = session.call_tool(id, name, arguments, Duration::from_secs(120))?;
    reply
        .pointer("/result/structuredContent")
        .cloned()
        .ok_or_else(|| format!("{name} omitted structuredContent: {reply}"))
}

/// The two listed rows of one shared canonical id, as
/// `(canonical_id, [(finding_id, line)])`.
fn shared_id_rows(list: &Value) -> Result<(String, Vec<(String, u64)>), String> {
    let items = list["items"]
        .as_array()
        .filter(|items| items.len() == 2)
        .ok_or_else(|| format!("expected two rows: {list}"))?;
    let canonical = items[0]["canonical_id"]
        .as_str()
        .ok_or_else(|| format!("row without canonical_id: {list}"))?
        .to_string();
    let mut rows = Vec::new();
    for item in items {
        if item["canonical_id"] != json!(canonical) || item["canonical_gap_group_size"] != 2 {
            return Err(format!("rows are not one disclosed group: {list}"));
        }
        let finding = item["finding_id"]
            .as_str()
            .ok_or_else(|| format!("shared row without an address: {item}"))?;
        rows.push((finding.to_string(), item["line"].as_u64().unwrap_or(0)));
    }
    if rows[0].0 == rows[1].0 {
        return Err(format!("the row addresses must differ: {list}"));
    }
    Ok((canonical, rows))
}

/// #20431: for every listed item, the list row, the repair card and
/// `ripr_prepare_repair` give one readiness answer. Returns how many are ready.
fn assert_list_card_prepare_agree(
    session: &mut SequentialStdio,
    list: &Value,
) -> Result<usize, String> {
    let items = list["items"]
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| format!("no listed items: {list}"))?;
    let mut ready_items = 0;
    for item in items {
        let id = item["finding_id"]
            .as_str()
            .or_else(|| item["canonical_id"].as_str())
            .ok_or_else(|| format!("row without an address: {item}"))?;
        let listed = item["repair_packet_ready"] == true;
        let card = shared_id_call(
            session,
            &format!("agree-card-{id}"),
            "ripr_get_repair_card",
            json!({ "canonical_id": id }),
        )?;
        let prepared = shared_id_call(
            session,
            &format!("agree-prepare-{id}"),
            "ripr_prepare_repair",
            json!({ "canonical_id": id }),
        )?;
        let card_ready = card["card"]["readiness"]["repair_ready"] == true;
        assert_eq!(card_ready, listed, "row {item} card {card}");
        assert_eq!(card["repair_route"].is_object(), listed, "{card}");
        assert_eq!(
            prepared["repair_packet_ready"] == true,
            listed,
            "row {item} prepare {prepared}"
        );
        ready_items += usize::from(listed);
    }
    Ok(ready_items)
}

/// #20431: a canonical id that names several items is refused by every
/// single-item tool that cannot list them, with the finding ids to pick from.
fn assert_shared_id_refused(
    session: &mut SequentialStdio,
    canonical: &str,
    rows: &[(String, u64)],
) -> Result<(), String> {
    let members = rows.iter().map(|(finding, _)| finding).collect::<Vec<_>>();
    for tool in [
        "ripr_get_repair_card",
        "ripr_get_top_limitation",
        "ripr_prepare_repair",
    ] {
        let refused = shared_id_call(
            session,
            &format!("shared-{tool}"),
            tool,
            json!({ "canonical_id": canonical }),
        )?;
        assert_eq!(refused["failure"]["code"], "invalid_argument", "{refused}");
        assert_eq!(
            refused["failure"]["data"]["allowed"],
            json!(members),
            "{refused}"
        );
        assert!(refused.get("card").is_none(), "{refused}");
        assert!(refused["attempt"].is_null(), "{refused}");
        for member in &members {
            assert!(refused.to_string().contains(member.as_str()), "{refused}");
        }
    }
    for (index, uri) in [
        format!("ripr://repair-card/{canonical}"),
        format!("ripr://gap/{canonical}/limitation"),
    ]
    .iter()
    .enumerate()
    {
        let reply = session.call(
            &format!("shared-resource-{index}"),
            "resources/read",
            json!({ "uri": uri }),
            Duration::from_secs(60),
        )?;
        assert_eq!(
            reply.pointer("/error/data/code"),
            Some(&json!("invalid_argument")),
            "{reply}"
        );
    }
    Ok(())
}

/// #20431: two findings that share one canonical id are each addressable,
/// a read by the shared id names the group, and a re-check counts each one.
#[test]
fn shared_canonical_id_rows_are_addressable_and_counted_per_item() -> Result<(), String> {
    let root = install_shared_id_fixture(">=")?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    let base = json!({ "base": "main" });
    shared_id_call(&mut session, "refresh", "ripr_refresh", base.clone())?;
    let list = shared_id_call(&mut session, "list", "ripr_list_gaps", json!({}))?;
    let (canonical, rows) = shared_id_rows(&list)?;

    let shared = shared_id_call(
        &mut session,
        "shared",
        "ripr_get_gap",
        json!({ "canonical_id": canonical }),
    )?;
    assert_eq!(shared["item"]["location"]["line"], rows[0].1, "{shared}");
    assert_eq!(
        shared["shared_id"]["members"],
        json!([
            { "finding_id": rows[0].0, "line": rows[0].1 },
            { "finding_id": rows[1].0, "line": rows[1].1 },
        ]),
        "{shared}"
    );
    assert_eq!(shared["shared_id"]["served_finding_id"], rows[0].0.as_str());

    for (finding, line) in &rows {
        let gap = shared_id_call(
            &mut session,
            finding,
            "ripr_get_gap",
            json!({ "canonical_id": finding }),
        )?;
        assert_eq!(gap["item"]["location"]["line"], *line, "{gap}");
        assert_eq!(gap["item"]["canonical_id"], canonical.as_str(), "{gap}");
        assert!(gap.get("shared_id").is_none(), "{gap}");
        assert_eq!(
            gap["item"]["links"]["gap"],
            format!("ripr://gap/{finding}"),
            "{gap}"
        );
        let resource = read_resource_document(
            &mut session,
            &format!("resource-{finding}"),
            &format!("ripr://gap/{finding}"),
            Duration::from_secs(60),
        )?;
        assert_eq!(resource["item"]["location"]["line"], *line, "{resource}");
    }

    assert_shared_id_refused(&mut session, &canonical, &rows)?;
    // Identical guard text: the shared gate resolves each finding to both
    // seams, so no surface may call either item ready.
    for item in list["items"].as_array().into_iter().flatten() {
        assert_eq!(item["repair_ineligibility"], "seam_ambiguous", "{list}");
    }
    assert_eq!(assert_list_card_prepare_agree(&mut session, &list)?, 0);

    // A text-only host sees the addresses and the group too.
    let mut brief = SequentialStdio::spawn_with_env(&root, &[("RIPR_MCP_TEXT_CONTENT", "brief")])?;
    shared_id_call(&mut brief, "refresh", "ripr_refresh", base.clone())?;
    let timeout = Duration::from_secs(60);
    let list_reply = brief.call_tool("list", "ripr_list_gaps", json!({}), timeout)?;
    let gap_reply = brief.call_tool(
        "gap",
        "ripr_get_gap",
        json!({ "canonical_id": canonical }),
        timeout,
    )?;
    for reply in [&list_reply, &gap_reply] {
        let text = reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("brief reply without text: {reply}"))?;
        for (finding, _) in &rows {
            assert!(text.contains(finding.as_str()), "{text}");
        }
    }

    let again = shared_id_call(&mut session, "again", "ripr_refresh", base)?;
    let since = &again["since_previous"];
    assert_eq!(since["unchanged"], 2, "{again}");
    assert_eq!(since["added_total"], 0, "{again}");
    assert_eq!(since["removed_total"], 0, "{again}");

    // Revert only the first guard: one of the two items goes away.
    let source =
        std::fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        source.replacen("x > limit", "x >= limit", 1),
    )
    .map_err(|error| error.to_string())?;
    let reverted = shared_id_call(
        &mut session,
        "reverted",
        "ripr_refresh",
        json!({ "base": "main", "source": "worktree" }),
    )?;
    let since = &reverted["since_previous"];
    assert_eq!(since["removed"], json!([canonical]), "{reverted}");
    assert_eq!(since["removed_total"], 1, "{reverted}");
    assert_eq!(since["added_total"], 0, "{reverted}");
    assert_eq!(since["class_changed_total"], 0, "{reverted}");
    assert_eq!(since["unchanged"], 1, "{reverted}");

    // Control: the lone survivor keeps the unshared row and read shapes.
    let list = shared_id_call(&mut session, "list-one", "ripr_list_gaps", json!({}))?;
    let row = &list["items"][0];
    assert_eq!(row["line"], rows[1].1, "{list}");
    assert!(row.get("finding_id").is_none(), "{list}");
    assert!(row.get("canonical_gap_group_size").is_none(), "{list}");
    let gap = shared_id_call(
        &mut session,
        "lone",
        "ripr_get_gap",
        json!({ "canonical_id": canonical }),
    )?;
    assert!(gap.get("shared_id").is_none(), "{gap}");
    assert_eq!(
        gap["item"]["links"]["gap"],
        format!("ripr://gap/{canonical}")
    );
    Ok(())
}

/// #20431: each member of a shared id binds its own seam. Keyed by canonical
/// id the two claims cancelled out, so a ready row refused its card and its
/// repair start; each now gets its own transaction.
#[test]
fn shared_canonical_id_members_bind_their_own_seams() -> Result<(), String> {
    let root = install_shared_id_fixture("<=")?;
    let _guard = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    shared_id_call(
        &mut session,
        "refresh",
        "ripr_refresh",
        json!({ "base": "main" }),
    )?;
    let list = shared_id_call(&mut session, "list", "ripr_list_gaps", json!({}))?;
    let (canonical, rows) = shared_id_rows(&list)?;
    assert_shared_id_refused(&mut session, &canonical, &rows)?;
    assert_eq!(assert_list_card_prepare_agree(&mut session, &list)?, 2);
    let mut attempts = Vec::new();
    for ((finding, _), comparison) in rows.iter().zip(["x > limit", "x < limit"]) {
        let card = shared_id_call(
            &mut session,
            &format!("card-{finding}"),
            "ripr_get_repair_card",
            json!({ "canonical_id": finding }),
        )?;
        assert_eq!(card["item"]["finding_id"], finding.as_str(), "{card}");
        let other = if comparison == "x > limit" {
            "x < limit"
        } else {
            "x > limit"
        };
        let card_text = card["card"].to_string();
        assert!(
            card_text.contains(comparison) && !card_text.contains(other),
            "the card for {finding} must name only {comparison}: {card}"
        );
        let prepared = shared_id_call(
            &mut session,
            &format!("prepare-{finding}"),
            "ripr_prepare_repair",
            json!({ "canonical_id": finding }),
        )?;
        assert_eq!(prepared["repair_packet_ready"], true, "{prepared}");
        assert_eq!(
            prepared["attempt"]["finding_id"],
            finding.as_str(),
            "{prepared}"
        );
        assert_eq!(
            prepared["next"]["close_out"]["mcp"]["arguments"]["canonical_id"],
            finding.as_str(),
            "{prepared}"
        );
        attempts.push((finding, prepared["attempt"]["attempt_id"].clone()));
    }
    assert_ne!(attempts[0].1, attempts[1].1, "{attempts:?}");
    for (finding, attempt) in &attempts {
        let gap = shared_id_call(
            &mut session,
            &format!("linked-{finding}"),
            "ripr_get_gap",
            json!({ "canonical_id": finding }),
        )?;
        assert_eq!(
            gap["item"]["links"]["repair_attempt"],
            format!(
                "ripr://repair-attempt/{}",
                attempt.as_str().unwrap_or_default()
            ),
            "{gap}"
        );
    }
    Ok(())
}

/// #10760: the whole-row Vitest boundary that fails in the native control
/// must yield the same producer decision in the digest, JSON and MCP.
#[cfg(feature = "lang-typescript")]
#[test]
fn vitest_for_projects_the_boundary_through_check_and_mcp() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = dir.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vitest_for_boundary");
    for path in [
        "src/tier.ts",
        "tests/tier.test.ts",
        "package.json",
        "ripr.toml",
    ] {
        let dest = root.join(path);
        std::fs::create_dir_all(dest.parent().ok_or("missing fixture parent")?)
            .and_then(|()| std::fs::copy(fixture.join(path), &dest))
            .map_err(|error| format!("install {path}: {error}"))?;
    }
    fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
    commit_fixture(root, "Vitest boundary before the owner edit")?;
    let patch = fixture.join("change.patch");
    fixture_git_ok(
        root,
        &["apply", patch.to_str().ok_or("non-UTF-8 fixture path")?],
    )?;

    let render = |format| -> Result<String, String> {
        let output = worktree_ripr()
            .args([
                "check",
                "--worktree",
                "--base",
                "HEAD",
                "--format",
                format,
                "--root",
            ])
            .arg(root)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        String::from_utf8(output.stdout).map_err(|error| error.to_string())
    };
    let human = render("human")?;
    assert!(human.contains("Static exposure: exposed"), "{human}");
    assert!(
        human.contains("Related test: tests/tier.test.ts:4 tier %i"),
        "{human}"
    );
    let json: Value = serde_json::from_str(&render("json")?).map_err(|error| error.to_string())?;
    let [finding] = json["findings"].as_array().ok_or("no findings")?.as_slice() else {
        return Err(format!("expected one changed owner in {json}"));
    };
    assert_eq!(finding["classification"], "exposed");
    assert_eq!(finding["probe"]["owner"], "typescript:src/tier.ts::tier");
    assert_eq!(finding["probe"]["line"], 2);
    assert_eq!(finding["related_tests"][0]["oracle_kind"], "exact_value");
    assert_eq!(
        finding["related_tests"][0]["relation_reason"],
        "direct_owner_call"
    );

    let timeout = Duration::from_secs(90);
    let mut session = SequentialStdio::spawn(root)?;
    let mut read = |id, tool, args| {
        let reply = session.call_tool(id, tool, args, timeout)?;
        structured_tool_success(&reply, tool)
    };
    read(
        "refresh",
        "ripr_refresh",
        json!({"source":"worktree","base":"HEAD"}),
    )?;
    let list = read("list", "ripr_list_gaps", json!({}))?;
    let detail = read(
        "detail",
        "ripr_get_gap",
        json!({"canonical_id": finding["id"]}),
    )?;
    let item = &detail["item"];
    assert_eq!(list["snapshot_id"], detail["snapshot_id"]);
    assert_eq!(list["items"][0]["canonical_id"], finding["id"]);
    assert_eq!(list["items"][0]["class"], finding["classification"]);
    assert_eq!(item["finding_id"], finding["id"]);
    assert_eq!(item["class"], finding["classification"]);
    assert_eq!(item["location"]["file"], finding["probe"]["file"]);
    assert_eq!(item["location"]["line"], finding["probe"]["line"]);
    assert_eq!(item["related_tests_total"], 1);
    for key in ["name", "file", "line", "relation_reason", "oracle_kind"] {
        assert_eq!(
            item["related_tests"][0][key], finding["related_tests"][0][key],
            "{key}"
        );
    }
    assert_eq!(item["readiness"]["repair_packet_ready"], false);
    Ok(())
}

/// One throwaway repository for #20432: `main` holds the
/// base, the checked-out `change` branch changes one predicate in `source`,
/// `test` calls that function and `unrelated` is read by no item.
struct PreviewRepo {
    source: &'static str,
    before: &'static str,
    after: &'static str,
    test: (&'static str, &'static str),
    manifest: &'static [(&'static str, &'static str)],
}

#[cfg(feature = "lang-python")]
const PYTHON_PREVIEW_REPO: PreviewRepo = PreviewRepo {
    source: "pkg/core.py",
    before: "def label(n):\n    if n > 10:\n        return \"big\"\n    return \"small\"\n",
    after: "def label(n):\n    if n >= 10:\n        return \"big\"\n    return \"small\"\n",
    test: (
        "tests/test_core.py",
        "from pkg.core import label\n\n\ndef test_label():\n    assert label(50) == \"big\"\n",
    ),
    manifest: &[
        (
            "pyproject.toml",
            "[project]\nname = \"pkg\"\nversion = \"0.0.0\"\n",
        ),
        ("pkg/__init__.py", ""),
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
    ],
};

/// CRLF source: the digest compares the bytes on disk, not the folded text
/// the adapter parsed, so an untouched CRLF file still reads normally.
#[cfg(feature = "lang-typescript")]
const TYPESCRIPT_PREVIEW_REPO: PreviewRepo = PreviewRepo {
    source: "src/label.ts",
    before: "export function label(n: number): string {\r\n  if (n > 10) return \"big\";\r\n  return \"small\";\r\n}\r\n",
    after: "export function label(n: number): string {\r\n  if (n >= 10) return \"big\";\r\n  return \"small\";\r\n}\r\n",
    test: (
        "test/label.test.ts",
        "import { expect, test } from \"vitest\";\nimport { label } from \"../src/label\";\n\ntest(\"label\", () => {\n  expect(label(50)).toBe(\"big\");\n});\n",
    ),
    manifest: &[
        ("package.json", "{\"name\":\"mini\",\"type\":\"module\"}\n"),
        ("tsconfig.json", "{}\n"),
        ("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n"),
    ],
};

impl PreviewRepo {
    fn install(&self, label: &str) -> Result<PathBuf, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock before Unix epoch: {error}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-mcp-stdio-preview-custody-{label}-{}-{stamp}",
            std::process::id()
        ));
        let files = self.manifest.iter().copied().chain([
            (self.source, self.before),
            self.test,
            ("notes.txt", "unrelated\n"),
            (".gitignore", ".ripr/\ntarget/\n"),
        ]);
        for (file, text) in files {
            let path = root.join(file);
            let parent = path.parent().ok_or("fixture file has no parent")?;
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            std::fs::write(path, text).map_err(|error| error.to_string())?;
        }
        fixture_git_ok(&root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
        fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
        commit_fixture(&root, "base")?;
        fixture_git_ok(&root, &["checkout", "-qb", "change"])?;
        std::fs::write(root.join(self.source), self.after).map_err(|error| error.to_string())?;
        commit_fixture(&root, "change")?;
        Ok(root)
    }
}

const PREVIEW_TIMEOUT: Duration = Duration::from_mins(3);

fn preview_refresh(
    session: &mut SequentialStdio,
    call_id: &str,
    source: &str,
) -> Result<String, String> {
    let reply = session.call_tool(
        &format!("{call_id}-refresh"),
        "ripr_refresh",
        json!({ "source": source }),
        PREVIEW_TIMEOUT,
    )?;
    structured_tool_success(&reply, "ripr_refresh")?;
    let listed = session.call_tool(
        &format!("{call_id}-list"),
        "ripr_list_gaps",
        json!({}),
        PREVIEW_TIMEOUT,
    )?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    listed["items"][0]["canonical_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("the changed predicate must yield an item: {listed}"))
}

/// The gap and limitation reads serve the item, and the gap document carries
/// `currentness`.
fn require_preview_reads_served(
    session: &mut SequentialStdio,
    call_id: &str,
    id: &str,
    currentness: &str,
) -> Result<(), String> {
    let arguments = json!({ "canonical_id": id });
    let reply = session.call_tool(
        &format!("{call_id}-gap"),
        "ripr_get_gap",
        arguments.clone(),
        PREVIEW_TIMEOUT,
    )?;
    let gap = structured_tool_success(&reply, call_id)?;
    if gap
        .pointer("/item/source_currentness")
        .and_then(Value::as_str)
        != Some(currentness)
    {
        return Err(format!("{call_id}: expected {currentness}: {gap}"));
    }
    let reply = session.call_tool(
        &format!("{call_id}-limitation"),
        "ripr_get_top_limitation",
        arguments,
        PREVIEW_TIMEOUT,
    )?;
    structured_tool_success(&reply, call_id)?;
    Ok(())
}

fn require_preview_reads_refused(
    session: &mut SequentialStdio,
    call_id: &str,
    id: &str,
) -> Result<(), String> {
    for (tool, suffix) in [
        ("ripr_get_gap", "gap"),
        ("ripr_get_top_limitation", "limitation"),
        ("ripr_prepare_repair", "prepare"),
    ] {
        let reply = session.call_tool(
            &format!("{call_id}-{suffix}"),
            tool,
            json!({ "canonical_id": id }),
            PREVIEW_TIMEOUT,
        )?;
        let result = reply.get("result").ok_or("reply lost its result")?;
        if result.pointer("/isError") != Some(&json!(true))
            || result.pointer("/structuredContent/failure/code") != Some(&json!("stale_snapshot"))
            || !result.to_string().contains("changed on disk")
            || !result.to_string().contains("run ripr_refresh")
        {
            return Err(format!(
                "{call_id}: {tool} must refuse as stale_snapshot: {reply}"
            ));
        }
    }
    Ok(())
}

#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
fn preview_reads_refuse_changed_source(repo: &PreviewRepo, label: &str) -> Result<(), String> {
    let root = repo.install(label)?;
    let _cleanup = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), PREVIEW_TIMEOUT)?;
    let write = |file: &str, text: &str| {
        std::fs::write(root.join(file), text).map_err(|error| error.to_string())
    };

    for source in ["committed", "worktree"] {
        // A worktree refresh needs a saved tracked edit to analyze.
        if source == "worktree" {
            write("notes.txt", "saved edit\n")?;
        }
        let id = preview_refresh(&mut session, &format!("{label}-{source}"), source)?;
        require_preview_reads_served(
            &mut session,
            &format!("{source}-untouched"),
            &id,
            "candidate_current",
        )?;
        write("notes.txt", "another unrelated edit\n")?;
        require_preview_reads_served(
            &mut session,
            &format!("{source}-unrelated"),
            &id,
            "candidate_current",
        )?;
        // The changed source file, then the related test, then the change
        // gone altogether (the branch switch from the report).
        for (case, file, text) in [
            ("source", repo.source, repo.before.to_string()),
            ("related-test", repo.test.0, format!("{}\n", repo.test.1)),
        ] {
            let path = root.join(file);
            let original = std::fs::read(&path).map_err(|error| error.to_string())?;
            write(file, &text)?;
            require_preview_reads_refused(&mut session, &format!("{source}-{case}"), &id)?;
            std::fs::write(&path, original).map_err(|error| error.to_string())?;
            require_preview_reads_served(
                &mut session,
                &format!("{source}-{case}-restored"),
                &id,
                "candidate_current",
            )?;
        }
        write("notes.txt", "unrelated\n")?;
    }

    // A committed refresh over an already-edited file analyzes `HEAD`, not the
    // file on disk: nothing compares it, so the read does not claim it.
    write(repo.source, &format!("{}\n", repo.after))?;
    let id = preview_refresh(&mut session, &format!("{label}-dirty"), "committed")?;
    require_preview_reads_served(&mut session, "committed-dirty", &id, "not_checked")?;
    Ok(())
}

/// Plain JavaScript goes through the TypeScript adapter.
#[cfg(feature = "lang-typescript")]
const JAVASCRIPT_PREVIEW_REPO: PreviewRepo = PreviewRepo {
    source: "src/label.js",
    before: "export function label(n) {\n  if (n > 10) return \"big\";\n  return \"small\";\n}\n",
    after: "export function label(n) {\n  if (n >= 10) return \"big\";\n  return \"small\";\n}\n",
    test: (
        "test/label.test.js",
        "import { expect, test } from \"vitest\";\nimport { label } from \"../src/label\";\n\ntest(\"label\", () => {\n  expect(label(50)).toBe(\"big\");\n});\n",
    ),
    manifest: &[
        ("package.json", "{\"name\":\"mini\",\"type\":\"module\"}\n"),
        ("ripr.toml", "[languages]\nenabled = [\"javascript\"]\n"),
    ],
};

const RUST_CUSTODY_REPO: PreviewRepo = PreviewRepo {
    source: "src/lib.rs",
    before: "pub fn label(n: u32) -> &'static str {\n    if n > 10 {\n        return \"big\";\n    }\n    \"small\"\n}\n",
    after: "pub fn label(n: u32) -> &'static str {\n    if n >= 10 {\n        return \"big\";\n    }\n    \"small\"\n}\n",
    test: (
        "tests/label.rs",
        "use mini::label;\n\n#[test]\nfn labels() {\n    assert_eq!(label(50), \"big\");\n}\n",
    ),
    manifest: &[(
        "Cargo.toml",
        "[package]\nname = \"mini\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )],
};

/// Every read of the item says its source was not compared, and prepare names
/// a step that compares it.
fn require_not_checked(
    session: &mut SequentialStdio,
    call_id: &str,
    id: &str,
    path: &str,
) -> Result<(), String> {
    require_preview_reads_served(session, call_id, id, "not_checked")?;
    let arguments = json!({ "canonical_id": id });
    let reply = session.call_tool(
        &format!("{call_id}-marked-limitation"),
        "ripr_get_top_limitation",
        arguments.clone(),
        PREVIEW_TIMEOUT,
    )?;
    let limitation = structured_tool_success(&reply, call_id)?;
    // The limitation schema is closed: the disclosure is a `limitations`
    // line and no property the schema does not declare.
    let disclosed = limitation["limitations"].as_array().is_some_and(|all| {
        all.iter()
            .filter_map(Value::as_str)
            .any(|text| text.contains(&format!("source custody is not checked for `{path}`")))
    });
    if !disclosed || limitation.get("source_currentness").is_some() {
        return Err(format!(
            "{call_id}: limitation lacks the custody line: {limitation}"
        ));
    }
    let reply = session.call_tool(
        &format!("{call_id}-prepare"),
        "ripr_prepare_repair",
        arguments,
        PREVIEW_TIMEOUT,
    )?;
    // An ineligible prepare document is served with `isError`.
    let packet = reply
        .pointer("/result/structuredContent")
        .ok_or_else(|| format!("{call_id}: prepare reply has no document: {reply}"))?;
    let note = format!("source custody is not checked for `{path}`");
    let noted = packet["limitations"].as_array().is_some_and(|all| {
        all.iter().filter_map(Value::as_str).any(|text| {
            text.contains(&note) && text.contains("source: \"worktree\"") && text.contains("commit")
        })
    });
    if !noted {
        return Err(format!(
            "{call_id}: prepare lacks the note for {path}: {packet}"
        ));
    }
    Ok(())
}

/// A committed refresh over an edited `dirty` file compares nothing for it:
/// the item is never served as current, and the worktree refresh the note
/// names compares it.
fn committed_over_dirty_file_reads_not_checked(
    repo: &PreviewRepo,
    label: &str,
    dirty: &str,
    later_edit: &str,
) -> Result<(), String> {
    let root = repo.install(label)?;
    let _cleanup = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), PREVIEW_TIMEOUT)?;
    let path = root.join(dirty);
    let mut edited = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    edited.push('\n');
    std::fs::write(&path, edited).map_err(|error| error.to_string())?;

    let id = preview_refresh(&mut session, &format!("{label}-dirty"), "committed")?;
    require_not_checked(&mut session, "dirty", &id, dirty)?;
    std::fs::write(&path, later_edit).map_err(|error| error.to_string())?;
    require_not_checked(&mut session, "edited-again", &id, dirty)?;

    let id = preview_refresh(&mut session, &format!("{label}-worktree"), "worktree")?;
    require_preview_reads_served(&mut session, "worktree", &id, "candidate_current")
}

#[test]
fn rust_reads_without_card_custody_are_not_checked() -> Result<(), String> {
    let repo = &RUST_CUSTODY_REPO;
    let edited = repo.after.replace("\"small\"", "\"tiny\"");
    committed_over_dirty_file_reads_not_checked(repo, "rust-source", repo.source, &edited)?;

    // Control: a clean committed refresh and a worktree refresh both compare.
    let root = repo.install("rust-control")?;
    let _cleanup = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), PREVIEW_TIMEOUT)?;
    let id = preview_refresh(&mut session, "rust-clean", "committed")?;
    require_preview_reads_served(&mut session, "rust-clean", &id, "candidate_current")
}

/// #21582: a Rust item's related test file edited after the refresh refuses
/// the three reads and serves again once restored, for an item bound to a
/// seam and for one that binds none (the case the fix is for).
#[test]
fn rust_reads_refuse_a_related_test_changed_after_the_snapshot() -> Result<(), String> {
    let repo = &RUST_CUSTODY_REPO;
    let root = repo.install("rust-related-test")?;
    let _cleanup = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), PREVIEW_TIMEOUT)?;
    for source in ["committed", "worktree"] {
        if source == "worktree" {
            std::fs::write(root.join("notes.txt"), "saved edit\n")
                .map_err(|error| error.to_string())?;
        }
        let id = preview_refresh(&mut session, &format!("rust-related-{source}"), source)?;
        related_test_edit_refuses_then_serves(
            &mut session,
            &root,
            source,
            &id,
            repo.test.0,
            &repo.test.1.replace("label(50)", "label(10)"),
        )?;
        std::fs::write(root.join("notes.txt"), "unrelated\n").map_err(|error| error.to_string())?;
    }

    // A changed `println!` text binds no seam: before #21582 only the item
    // file and the fix site were compared for it. Two related test files, so
    // at least one is not the fix site.
    let repo = &RUST_UNBOUND_REPO;
    let root = repo.install("rust-unbound")?;
    let _guard = FixtureGuard { root: root.clone() };
    let second = (
        "tests/second.rs",
        "use mini::announce;\n\n#[test]\nfn announces_again() {\n    assert_eq!(announce(7), 8);\n}\n",
    );
    std::fs::write(root.join(second.0), second.1).map_err(|error| error.to_string())?;
    commit_fixture(&root, "second related test file")?;
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), PREVIEW_TIMEOUT)?;
    let id = preview_refresh(&mut session, "rust-unbound", "committed")?;
    let reply = session.call_tool(
        "unbound-card",
        "ripr_get_repair_card",
        json!({ "canonical_id": id }),
        PREVIEW_TIMEOUT,
    )?;
    // Fixture construction: the item is bound to no seam.
    if reply.pointer("/result/structuredContent/failure/code") != Some(&json!("seam_not_found")) {
        return Err(format!("the item must bind no seam: {reply}"));
    }
    let reply = session.call_tool(
        "unbound-related",
        "ripr_get_gap",
        json!({ "canonical_id": id }),
        PREVIEW_TIMEOUT,
    )?;
    let gap = structured_tool_success(&reply, "ripr_get_gap")?;
    for (test, text) in [repo.test, second] {
        if !gap["item"]["related_tests"].to_string().contains(test) {
            return Err(format!("{test} must be a listed related test file: {gap}"));
        }
        related_test_edit_refuses_then_serves(
            &mut session,
            &root,
            "unbound",
            &id,
            test,
            &text.replace("7), 8)", "0), 1)"),
        )?;
    }
    Ok(())
}

const RUST_UNBOUND_REPO: PreviewRepo = PreviewRepo {
    source: "src/lib.rs",
    before: "pub fn announce(n: u32) -> u32 {\n    println!(\"n is {n}\");\n    n + 1\n}\n",
    after: "pub fn announce(n: u32) -> u32 {\n    println!(\"the number is {n}\");\n    n + 1\n}\n",
    test: (
        "tests/announce.rs",
        "use mini::announce;\n\n#[test]\nfn announces() {\n    assert_eq!(announce(7), 8);\n}\n",
    ),
    manifest: RUST_CUSTODY_REPO.manifest,
};

/// The reads serve `id` as current, an unrelated edit changes nothing, an
/// edit to the related `test` file refuses all three, and the restored file
/// serves again.
fn related_test_edit_refuses_then_serves(
    session: &mut SequentialStdio,
    root: &Path,
    call_id: &str,
    id: &str,
    test: &str,
    edited: &str,
) -> Result<(), String> {
    let write = |file: &str, text: &[u8]| {
        std::fs::write(root.join(file), text).map_err(|error| error.to_string())
    };
    let original = std::fs::read(root.join(test)).map_err(|error| error.to_string())?;
    require_preview_reads_served(session, call_id, id, "candidate_current")?;
    write("unrelated-notes.txt", b"an edit no item reads\n")?;
    require_preview_reads_served(session, call_id, id, "candidate_current")?;
    std::fs::remove_file(root.join("unrelated-notes.txt")).map_err(|error| error.to_string())?;
    write(test, edited.as_bytes())?;
    require_preview_reads_refused(session, &format!("{call_id}-edited"), id)?;
    write(test, &original)?;
    require_preview_reads_served(session, call_id, id, "candidate_current")
}

#[cfg(feature = "lang-python")]
#[test]
fn python_dirty_related_test_under_committed_is_not_checked() -> Result<(), String> {
    committed_over_dirty_file_reads_not_checked(
        &PYTHON_PREVIEW_REPO,
        "python-dirty-test",
        PYTHON_PREVIEW_REPO.test.0,
        "from pkg.core import label\n\n\ndef test_label():\n    assert label(10) == \"big\"\n",
    )
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_dirty_related_test_under_committed_is_not_checked() -> Result<(), String> {
    let later = TYPESCRIPT_PREVIEW_REPO
        .test
        .1
        .replace("label(50)", "label(10)");
    committed_over_dirty_file_reads_not_checked(
        &TYPESCRIPT_PREVIEW_REPO,
        "typescript-dirty-test",
        TYPESCRIPT_PREVIEW_REPO.test.0,
        &later,
    )
}

#[cfg(feature = "lang-typescript")]
#[test]
fn javascript_gap_reads_refuse_source_changed_after_the_snapshot() -> Result<(), String> {
    preview_reads_refuse_changed_source(&JAVASCRIPT_PREVIEW_REPO, "javascript")
}

#[cfg(feature = "lang-python")]
#[test]
fn python_gap_resources_refuse_and_a_refresh_clears_the_refusal() -> Result<(), String> {
    let repo = &PYTHON_PREVIEW_REPO;
    let root = repo.install("python-resources")?;
    let _cleanup = FixtureGuard { root: root.clone() };
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), PREVIEW_TIMEOUT)?;
    let id = preview_refresh(&mut session, "first", "committed")?;
    let uris = [
        format!("ripr://gap/{id}"),
        format!("ripr://gap/{id}/limitation"),
    ];
    for (index, uri) in uris.iter().enumerate() {
        let reply = session.call(
            &format!("served-{index}"),
            "resources/read",
            json!({ "uri": uri }),
            PREVIEW_TIMEOUT,
        )?;
        if reply.pointer("/result/contents/0/text").is_none() {
            return Err(format!("{uri} must be served: {reply}"));
        }
    }
    std::fs::write(root.join(repo.test.0), format!("{}\n", repo.test.1))
        .map_err(|error| error.to_string())?;
    for (index, uri) in uris.iter().enumerate() {
        let reply = session.call(
            &format!("refused-{index}"),
            "resources/read",
            json!({ "uri": uri }),
            PREVIEW_TIMEOUT,
        )?;
        let error = reply.get("error").map(Value::to_string).unwrap_or_default();
        if !error.contains("stale_snapshot") || !error.contains("changed on disk") {
            return Err(format!("{uri} must refuse as stale_snapshot: {reply}"));
        }
    }
    require_preview_reads_refused(&mut session, "before-refresh", &id)?;
    // The edit stays; the refresh the refusal names clears it.
    let id = preview_refresh(&mut session, "second", "worktree")?;
    require_preview_reads_served(&mut session, "refreshed", &id, "candidate_current")
}

#[cfg(feature = "lang-python")]
#[test]
fn python_gap_reads_refuse_source_changed_after_the_snapshot() -> Result<(), String> {
    preview_reads_refuse_changed_source(&PYTHON_PREVIEW_REPO, "python")
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_gap_reads_refuse_source_changed_after_the_snapshot() -> Result<(), String> {
    preview_reads_refuse_changed_source(&TYPESCRIPT_PREVIEW_REPO, "typescript")
}

/// #20514: a committed snapshot whose findings and seam inventory read
/// different bytes (an untracked Rust file beside a committed change) is
/// refused for that cause. The next step must not call it a saved-worktree
/// snapshot, and it keeps the base the snapshot was analyzed against.
#[cfg(feature = "lang-rust")]
#[test]
fn committed_snapshot_over_untracked_rust_names_the_real_cause() -> Result<(), String> {
    const TIMEOUT: Duration = Duration::from_mins(3);
    let root = install_b4_repair_ready_fixture()?;
    let _cleanup = FixtureGuard { root: root.clone() };
    std::fs::write(root.join("src/extra.rs"), "pub fn extra() {}\n")
        .map_err(|error| error.to_string())?;
    let mut session = SequentialStdio::spawn(&root)?;
    session.call("discover", "server/discover", json!({}), TIMEOUT)?;
    let reply = session.call_tool(
        "refresh",
        "ripr_refresh",
        json!({ "source": "committed", "base": "main" }),
        TIMEOUT,
    )?;
    structured_tool_success(&reply, "ripr_refresh")?;
    let listed = session.call_tool("list", "ripr_list_gaps", json!({}), TIMEOUT)?;
    let listed = structured_tool_success(&listed, "ripr_list_gaps")?;
    let id = listed["items"][0]["canonical_id"]
        .as_str()
        .ok_or_else(|| format!("the fixture lists no item: {listed}"))?
        .to_string();
    let prepare = json!({ "canonical_id": id });
    let reply = session.call_tool("prepare", "ripr_prepare_repair", prepare.clone(), TIMEOUT)?;
    let refusal = reply
        .pointer("/result/structuredContent")
        .ok_or_else(|| format!("prepare returned no document: {reply}"))?;
    let next = &refusal["next"];
    let detail = next["detail"].as_str().unwrap_or_default();
    if refusal.pointer("/ineligibility/reason") != Some(&json!("worktree_source_not_committed"))
        || next["kind"] != json!("commit_then_refresh")
        || detail.contains("saved-worktree snapshot")
        || !detail.contains("untracked ones included")
        || !detail.contains("ineligibility.detail")
        || next["mcp"]["arguments"] != json!({ "source": "committed", "base": "main" })
    {
        return Err(format!(
            "the committed refusal must name its own cause and keep its base: {refusal}"
        ));
    }
    // Following the printed step settles the cause.
    commit_fixture(&root, "extra")?;
    let reply = session.call_tool(
        "refresh-next",
        "ripr_refresh",
        next["mcp"]["arguments"].clone(),
        TIMEOUT,
    )?;
    structured_tool_success(&reply, "ripr_refresh after the step")?;
    let reply = session.call_tool("prepare-next", "ripr_prepare_repair", prepare, TIMEOUT)?;
    if reply.pointer("/result/structuredContent/ineligibility/reason")
        == Some(&json!("worktree_source_not_committed"))
    {
        return Err(format!(
            "the printed step did not settle the cause: {reply}"
        ));
    }
    Ok(())
}
