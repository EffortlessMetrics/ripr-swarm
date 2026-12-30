//! Seam-inventory degradation forced through a production refresh (#7147, seam half).
//!
//! RIPR-SPEC-0141 promises that a seam-inventory failure degrades the refresh
//! on the wire: a `seam_inventory`/`failed`/`seam_inventory_failed` component
//! outcome, a `limited` run, exactly one WARNING naming the component and its
//! recovery, and ordinary findings still published. The gap-ledger half of
//! #7147 landed as an in-process framed-duplex test (#7170); the seam half
//! cannot plant its trigger in-process — Rust 2024 made `std::env::set_var`
//! `unsafe`, and this workspace forbids `unsafe` — so this test drives the
//! real `ripr lsp --stdio` binary as a child process instead. `Command::env`
//! on the child is safe and needs no `unsafe`.
//!
//! Forcing chain (all production code, no test hooks):
//! `RIPR_REPO_EXPOSURE_SEAM_LIMIT=not-a-count` makes
//! `repo_exposure_seam_limit()` return `Err` (the #4529 fail-closed parser),
//! `inventory_classified_seams_report_at_with_config` propagates it with `?`
//! before the cache lookup and the index build, and the LSP assembly site
//! converts the `Err` into the `seam_inventory_failed` component outcome.
//!
//! Two sequential spawns share one git fixture: a control without the
//! override (proves the fixture would refresh `full` with a `complete` seam
//! inventory, and captures the finding set the degraded run must keep) and
//! the forced run (asserts the SPEC-0141 wire outcomes). The control removes
//! the variable from the child env, so ambient pollution can fake neither a
//! pass nor a fail. A third session saves an edit between full refreshes,
//! checking fresh component identities and retirement of obsolete findings.
//! Every spawned server is terminated and reaped by
//! `SpawnSession::drop`, so a failing test cannot orphan a process that
//! would hold a file lock on the binary and break later builds.

use std::fs;
use std::io::Read;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

/// Per-read budget so a hung server fails fast instead of blocking CI.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);
/// Budget for `ripr.refresh`, which runs workspace analysis.
const ANALYSIS_TIMEOUT: Duration = Duration::from_secs(90);
/// Budget for the process to terminate after `exit`.
const EXIT_TIMEOUT: Duration = Duration::from_secs(15);

/// The production seam-limit override
/// (`analysis/seam_inventory.rs::REPO_EXPOSURE_SEAM_LIMIT_ENV`).
const SEAM_LIMIT_ENV: &str = "RIPR_REPO_EXPOSURE_SEAM_LIMIT";
/// Not a seam count, not the `0` opt-out: the fail-closed parser rejects it.
const INVALID_SEAM_LIMIT: &str = "not-a-count";

/// The verbatim `ExposureClass` labels the server emits as finding
/// diagnostic codes (`domain/classification.rs` via
/// `lsp/diagnostic_catalog.rs::finding_code`). Seam and gap diagnostics
/// carry `ripr-`-prefixed codes, so membership in this set pins a diff
/// finding without reaching into crate internals.
const FINDING_CODES: [&str; 7] = [
    "exposed",
    "weakly_exposed",
    "reachable_unrevealed",
    "no_static_path",
    "infection_unknown",
    "propagation_unknown",
    "static_unknown",
];

/// The seeded boundary edit lands on `src/lib.rs` line 2 (1-based), so its
/// diff finding diagnostic starts at 0-based LSP line 1 (mirrors #7170).
const SEEDED_LINE: u64 = 1;

/// Synthetic URIs for the oracle-integrity controls: the fixture URI and a
/// different workspace's same-named lib that a suffix match would confuse.
const CONTROL_URI: &str = "file:///fixture/src/lib.rs";
const FOREIGN_URI: &str = "file:///elsewhere/src/lib.rs";

/// Events forwarded by the stdout reader thread.
enum WireEvent {
    Message(serde_json::Value),
    Failed(String),
}

/// Incremental `Content-Length` frame decoder for the server's stdout.
struct FrameReader<R> {
    inner: R,
    buffer: Vec<u8>,
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_content_length(headers: &str) -> Result<usize, String> {
    const NAME: &str = "Content-Length:";
    for line in headers.split("\r\n") {
        if let Some(value) = line
            .get(..NAME.len())
            .filter(|name| name.eq_ignore_ascii_case(NAME))
            .and_then(|_| line.get(NAME.len()..))
        {
            return value
                .trim()
                .parse::<usize>()
                .map_err(|err| format!("invalid Content-Length in {headers:?}: {err}"));
        }
    }
    Err(format!("missing Content-Length header in {headers:?}"))
}

impl<R: Read> FrameReader<R> {
    fn read_message(&mut self) -> Result<Option<serde_json::Value>, String> {
        loop {
            if let Some(header_end) = find_subslice(&self.buffer, b"\r\n\r\n") {
                let headers = std::str::from_utf8(&self.buffer[..header_end])
                    .map_err(|err| format!("frame headers are not UTF-8: {err}"))?;
                let content_length = parse_content_length(headers)?;
                let frame_len = header_end + 4 + content_length;
                if self.buffer.len() >= frame_len {
                    let body = self.buffer[header_end + 4..frame_len].to_vec();
                    self.buffer.drain(..frame_len);
                    let text = String::from_utf8(body)
                        .map_err(|err| format!("frame body is not UTF-8: {err}"))?;
                    let value = serde_json::from_str(&text)
                        .map_err(|err| format!("frame body is not JSON: {err}; body: {text}"))?;
                    return Ok(Some(value));
                }
            }
            let mut chunk = [0_u8; 4096];
            let read = self
                .inner
                .read(&mut chunk)
                .map_err(|err| format!("reading server stdout: {err}"))?;
            if read == 0 {
                if self.buffer.is_empty() {
                    return Ok(None);
                }
                return Err(format!(
                    "server stdout hit EOF mid-frame with {} buffered byte(s)",
                    self.buffer.len()
                ));
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }
}

/// A live `ripr lsp --stdio` process plus its framed stdout stream.
struct SpawnSession {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<WireEvent>,
    next_id: u64,
}

impl SpawnSession {
    /// Spawn the real server. `Some(value)` plants the seam-limit override
    /// in the CHILD env only; `None` spawns the control with the variable
    /// removed, so an ambient export can fake neither a pass nor a fail.
    fn spawn(seam_limit_override: Option<&str>) -> Result<Self, String> {
        let binary = env!("CARGO_BIN_EXE_ripr");
        let mut command = Command::new(binary);
        command.args(["lsp", "--stdio"]);
        match seam_limit_override {
            Some(value) => {
                command.env(SEAM_LIMIT_ENV, value);
            }
            None => {
                command.env_remove(SEAM_LIMIT_ENV);
            }
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("failed to spawn `{binary} lsp --stdio`: {err}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "spawned server is missing a stdin pipe".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "spawned server is missing a stdout pipe".to_string())?;
        let (sender, events) = sync_channel(64);
        std::thread::spawn(move || {
            let mut reader = FrameReader {
                inner: stdout,
                buffer: Vec::new(),
            };
            loop {
                match reader.read_message() {
                    Ok(Some(value)) => {
                        if sender.send(WireEvent::Message(value)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        let _ = sender.send(WireEvent::Failed(err));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin: Some(stdin),
            events,
            next_id: 1,
        })
    }

    fn send_frame(&mut self, body: &[u8]) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "stdin is already closed".to_string())?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        stdin
            .write_all(header.as_bytes())
            .and_then(|()| stdin.write_all(body))
            .and_then(|()| stdin.flush())
            .map_err(|err| format!("writing frame to server stdin: {err}"))
    }

    fn request(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let message = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_frame(message.to_string().as_bytes())?;
        self.await_response(id, RESPONSE_TIMEOUT)
    }

    fn notify(&mut self, method: &str, params: Option<serde_json::Value>) -> Result<(), String> {
        let mut message = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
        });
        if let Some(params) = params {
            message["params"] = params;
        }
        self.send_frame(message.to_string().as_bytes())
    }

    /// Returns the response correlated to `id`, skipping server-to-client
    /// notifications. Any other response id is a protocol violation.
    fn await_response(&mut self, id: u64, timeout: Duration) -> Result<serde_json::Value, String> {
        let deadline = Instant::now() + timeout;
        loop {
            let message = self.await_message(deadline, &format!("response id {id}"))?;
            let is_response = message.get("result").is_some() || message.get("error").is_some();
            if !is_response {
                continue;
            }
            if message.get("id").and_then(serde_json::Value::as_u64) == Some(id) {
                return Ok(message);
            }
            return Err(format!(
                "protocol violation: received response with id {:?} while awaiting id {id}: {message}",
                message.get("id")
            ));
        }
    }

    /// Returns the next message of any kind before `deadline`.
    fn await_message(
        &mut self,
        deadline: Instant,
        waiting_for: &str,
    ) -> Result<serde_json::Value, String> {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| format!("timed out waiting for {waiting_for}"))?;
        match self.events.recv_timeout(remaining) {
            Ok(WireEvent::Message(message)) => Ok(message),
            Ok(WireEvent::Failed(err)) => Err(format!(
                "stdout framing failed while awaiting {waiting_for}: {err}"
            )),
            Err(RecvTimeoutError::Timeout) => Err(format!("timed out waiting for {waiting_for}")),
            Err(RecvTimeoutError::Disconnected) => Err(format!(
                "server closed stdout (EOF or exit) while awaiting {waiting_for}"
            )),
        }
    }

    fn wait_exit(&mut self, timeout: Duration) -> Result<ExitStatus, String> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        return Err(format!(
                            "ripr lsp did not exit within {timeout:?} (terminated by Drop)"
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(err) => return Err(format!("try_wait on server process failed: {err}")),
            }
        }
    }
}

impl Drop for SpawnSession {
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
    }
}

/// A unique temp fixture root, removed on drop.
struct FixtureRoot {
    path: PathBuf,
}

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn unique_fixture_root(name: &str) -> Result<FixtureRoot, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("ripr-lsp-{name}-{}-{stamp}", std::process::id()));
    // Install the removal guard before any directory exists, so a partial
    // `create_dir_all` failure or any later `?` in fixture setup cannot leak
    // the temp tree (#7189 review).
    let fixture = FixtureRoot { path: path.clone() };
    fs::create_dir_all(&path).map_err(|err| format!("create fixture root failed: {err}"))?;
    Ok(fixture)
}

/// Minimal `file://` URI for an absolute fixture path.
fn file_uri_for_fixture(path: &Path) -> Result<String, String> {
    if !path.is_absolute() {
        return Err(format!("fixture root must be absolute: {}", path.display()));
    }
    let text = path
        .to_str()
        .ok_or_else(|| format!("fixture root is not UTF-8: {}", path.display()))?;
    let text = text.replace('\\', "/");
    let absolute = if text.starts_with('/') {
        text
    } else {
        format!("/{text}")
    };
    let encoded = absolute
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    Ok(format!("file://{encoded}"))
}

fn copy_fixture_tree(source: &Path, target: &Path) -> Result<(), String> {
    fs::create_dir_all(target)
        .map_err(|err| format!("create {} failed: {err}", target.display()))?;
    let entries =
        fs::read_dir(source).map_err(|err| format!("read {} failed: {err}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("read dir entry failed: {err}"))?;
        let file_type = entry
            .file_type()
            .map_err(|err| format!("read entry type failed: {err}"))?;
        let target_path = target.join(entry.file_name());
        if file_type.is_dir() {
            copy_fixture_tree(&entry.path(), &target_path)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target_path)
                .map_err(|err| format!("copy fixture file failed: {err}"))?;
        }
    }
    Ok(())
}

/// The #7170 fixture recipe: a committed copy of the tracked boundary-gap
/// input plus one uncommitted boundary edit, so the degraded refresh must
/// still publish that seeded diff finding's diagnostics. Fixture git runs
/// through the shared deadline-bounded `common::fixture_git` helper
/// (deadline + one idempotent retry + commit reconcile, #7189 review), the
/// same hardened contract every other integration harness uses.
fn seeded_git_fixture_root(name: &str) -> Result<FixtureRoot, String> {
    let fixture = unique_fixture_root(name)?;
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/boundary_gap/input");
    copy_fixture_tree(&source, &fixture.path)?;
    fixture_git_ok(&fixture.path, &["init", "-q"])?;
    fixture_git_ok(&fixture.path, &["add", "-A"])?;
    fixture_git_ok(
        &fixture.path,
        &[
            "-c",
            "user.email=ripr-test@example.com",
            "-c",
            "user.name=ripr-test",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fixture baseline",
        ],
    )?;
    fixture_git_ok(&fixture.path, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let seed_path = fixture.path.join("src/lib.rs");
    let seed_source =
        fs::read_to_string(&seed_path).map_err(|err| format!("read seeded lib failed: {err}"))?;
    let seed_changed = seed_source.replace(
        "amount >= discount_threshold",
        "amount > discount_threshold",
    );
    if seed_changed == seed_source {
        return Err("seeded boundary text not found in the fixture lib".to_string());
    }
    fs::write(&seed_path, seed_changed).map_err(|err| format!("write seeded lib failed: {err}"))?;
    Ok(fixture)
}

fn expect_result<'a>(
    response: &'a serde_json::Value,
    method: &str,
) -> Result<&'a serde_json::Value, String> {
    response
        .get("result")
        .ok_or_else(|| format!("expected a result for `{method}`, got: {response}"))
}

/// `initialize` against `root_uri` with the #7170 options, then `initialized`.
fn handshake(session: &mut SpawnSession, root_uri: &str) -> Result<(), String> {
    handshake_with_capabilities(session, root_uri, serde_json::json!({}))
}

fn handshake_with_capabilities(
    session: &mut SpawnSession,
    root_uri: &str,
    capabilities: serde_json::Value,
) -> Result<(), String> {
    handshake_with_profile(session, root_uri, capabilities, "full")
}

fn handshake_with_profile(
    session: &mut SpawnSession,
    root_uri: &str,
    capabilities: serde_json::Value,
    diagnostic_profile: &str,
) -> Result<(), String> {
    handshake_with_profile_and_mode(
        session,
        root_uri,
        capabilities,
        diagnostic_profile,
        "instant",
    )
}

fn handshake_with_profile_and_mode(
    session: &mut SpawnSession,
    root_uri: &str,
    capabilities: serde_json::Value,
    diagnostic_profile: &str,
    check_mode: &str,
) -> Result<(), String> {
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD",
                "checkMode": check_mode,
                "diagnosticProfile": diagnostic_profile
            },
            "capabilities": capabilities,
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))
}

/// Runs one production refresh, collecting every server notification until
/// the refresh response. A response with any other id is a protocol
/// violation and fails the collection.
fn collect_refresh(
    session: &mut SpawnSession,
) -> Result<(Vec<serde_json::Value>, serde_json::Value), String> {
    let id = session.next_id;
    session.next_id += 1;
    session.send_frame(
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "workspace/executeCommand",
            "params": {"command": "ripr.refresh", "arguments": []},
        })
        .to_string()
        .as_bytes(),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut notifications = Vec::new();
    loop {
        let message = session.await_message(deadline, "ripr.refresh response")?;
        if message.get("method").is_some() {
            notifications.push(message);
            continue;
        }
        if message.get("id").and_then(serde_json::Value::as_u64) == Some(id) {
            if message.get("error").is_some() {
                return Err(format!("refresh command failed: {message}"));
            }
            return Ok((notifications, message));
        }
        return Err(format!(
            "protocol violation: received response with id {:?} while awaiting refresh id {id}: {message}",
            message.get("id")
        ));
    }
}

fn analysis_status_params(notifications: &[serde_json::Value]) -> Vec<serde_json::Value> {
    notifications
        .iter()
        .filter(|message| {
            message.get("method").and_then(serde_json::Value::as_str) == Some("ripr/analysisStatus")
        })
        .map(|message| message["params"].clone())
        .collect()
}

/// Wait for an open/save-triggered refresh to finish before sending the next
/// explicit refresh. Its publications are deliberately kept out of that
/// explicit refresh's diagnostic oracle.
fn await_notification_refresh(session: &mut SpawnSession, reason: &str) -> Result<(), String> {
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    loop {
        let message = session.await_message(deadline, reason)?;
        if message.get("method").and_then(serde_json::Value::as_str) == Some("ripr/analysisStatus")
            && message["params"]["reason"].as_str() == Some(reason)
            && message["params"]["state"].as_str() == Some("succeeded")
        {
            return Ok(());
        }
    }
}

/// Bind the actual component record to both completed-status identities.
/// Presence alone admits empty, foreign, and retained prior-refresh strings.
fn completed_seam_identity(status: &serde_json::Value) -> Result<&str, String> {
    if status["state"].as_str() != Some("succeeded") {
        return Err(format!("identity requires a completed refresh: {status}"));
    }
    let components = status["components"]
        .as_array()
        .ok_or_else(|| format!("completed status must expose components: {status}"))?;
    let seams: Vec<_> = components
        .iter()
        .filter(|outcome| outcome["component"].as_str() == Some("seam_inventory"))
        .collect();
    if seams.len() != 1 {
        return Err(format!("expected exactly one seam outcome: {status}"));
    }
    let identity = seams[0]["snapshot_identity"]
        .as_str()
        .filter(|identity| !identity.trim().is_empty())
        .ok_or_else(|| format!("seam identity must be a nonempty string: {status}"))?;
    if status["current_input_identity"].as_str() != Some(identity)
        || status["last_success_input_identity"].as_str() != Some(identity)
    {
        return Err(format!(
            "seam identity must equal both completed-status input identities: {status}"
        ));
    }
    Ok(identity)
}

/// Oracle controls alter copies of a captured production status. They do not
/// supply the identities used by the live producer assertions.
fn reject_substituted_seam_identities(status: &serde_json::Value) -> Result<(), String> {
    let actual = completed_seam_identity(status)?;
    for replacement in ["foreign-snapshot-identity", ""] {
        if replacement == actual {
            return Err("identity rejection control must differ from the producer".to_string());
        }
        let mut substituted = status.clone();
        let components = substituted["components"]
            .as_array_mut()
            .ok_or_else(|| "captured status lost its components".to_string())?;
        for component in components {
            if component["component"].as_str() == Some("seam_inventory") {
                component["snapshot_identity"] = serde_json::json!(replacement);
            }
        }
        // Equality alone would accept three empty identities.
        if replacement.is_empty() {
            substituted["current_input_identity"] = serde_json::json!("");
            substituted["last_success_input_identity"] = serde_json::json!("");
        }
        if completed_seam_identity(&substituted).is_ok() {
            return Err(format!(
                "substituted identity must be rejected: {substituted}"
            ));
        }
    }
    Ok(())
}

fn log_messages_of_type(notifications: &[serde_json::Value], message_type: u64) -> Vec<String> {
    notifications
        .iter()
        .filter(|message| {
            message.get("method").and_then(serde_json::Value::as_str) == Some("window/logMessage")
                && message["params"]["type"].as_u64() == Some(message_type)
        })
        .filter_map(|message| message["params"]["message"].as_str().map(str::to_string))
        .collect()
}

fn last_lib_publish<'a>(
    fixture_uri: &str,
    notifications: &'a [serde_json::Value],
) -> Option<&'a serde_json::Value> {
    notifications.iter().rev().find(|message| {
        message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
            && message["params"]["uri"].as_str() == Some(fixture_uri)
    })
}

/// The diff-finding diagnostics (`code`, 0-based start line, message) in
/// the LAST `textDocument/publishDiagnostics` for exactly `fixture_uri`.
/// LSP publishes replace rather than merge: the client displays only the
/// final publish for a URI, so the retention oracle must judge that publish
/// alone — a merged-history oracle credits a finding a later publish
/// cleared, and a URI suffix admits another workspace's `src/lib.rs`
/// (retention-oracle defect confirmed by independent review on #7189).
/// Finding codes are the verbatim `ExposureClass` labels; seam and gap
/// diagnostics carry `ripr-`-prefixed codes and never match, so this pins
/// the seeded finding itself rather than the pre-existing seam diagnostic
/// the clean baseline also publishes (#7170 review).
fn lib_finding_diagnostics(
    fixture_uri: &str,
    notifications: &[serde_json::Value],
) -> Vec<(String, u64, String)> {
    let Some(message) = last_lib_publish(fixture_uri, notifications) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    if let Some(diagnostics) = message["params"]["diagnostics"].as_array() {
        for diagnostic in diagnostics {
            let code = diagnostic
                .get("code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let line = diagnostic["range"]["start"]["line"].as_u64();
            let text = diagnostic
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if FINDING_CODES.contains(&code)
                && let Some(line) = line
            {
                found.push((code.to_string(), line, text.to_string()));
            }
        }
    }
    found.sort();
    found
}

/// Synthetic publish for the oracle-integrity controls below.
fn publish_diagnostics(uri: &str, diagnostics: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {"uri": uri, "diagnostics": diagnostics},
    })
}

/// A publish carrying one seeded finding diagnostic for `uri`.
fn finding_publish(uri: &str) -> serde_json::Value {
    publish_diagnostics(
        uri,
        serde_json::json!([
            {
                "code": "exposed",
                "range": {"start": {"line": SEEDED_LINE}},
                "message": "boundary change exposed",
            }
        ]),
    )
}

/// A publish clearing every diagnostic for `uri`.
fn empty_publish(uri: &str) -> serde_json::Value {
    publish_diagnostics(uri, serde_json::json!([]))
}

/// Missing publications cannot establish retirement. Inspect only the last
/// exact-URI array, rejecting every diff-finding code even without a range.
fn require_retired_lib_findings(
    fixture_uri: &str,
    notifications: &[serde_json::Value],
) -> Result<(), String> {
    let message = last_lib_publish(fixture_uri, notifications)
        .ok_or_else(|| format!("final refresh must publish diagnostics for {fixture_uri}"))?;
    let diagnostics = message["params"]["diagnostics"]
        .as_array()
        .ok_or_else(|| format!("final diagnostics must be an array: {message}"))?;
    if diagnostics.iter().any(|diagnostic| {
        diagnostic["code"]
            .as_str()
            .is_some_and(|code| FINDING_CODES.contains(&code))
    }) {
        return Err(format!(
            "final refresh retained obsolete findings: {message}"
        ));
    }
    Ok(())
}

#[test]
fn retirement_oracle_requires_the_final_publish_for_the_exact_uri() -> Result<(), String> {
    require_retired_lib_findings(
        CONTROL_URI,
        &[finding_publish(CONTROL_URI), empty_publish(CONTROL_URI)],
    )?;
    for notifications in [
        vec![empty_publish(CONTROL_URI), finding_publish(CONTROL_URI)],
        vec![empty_publish(FOREIGN_URI)],
        Vec::new(),
    ] {
        if require_retired_lib_findings(CONTROL_URI, &notifications).is_ok() {
            return Err(format!(
                "invalid retirement evidence was accepted: {notifications:?}"
            ));
        }
    }
    Ok(())
}

/// The oracle must fail retention when the final publish for the fixture URI
/// clears the finding: the merged-history oracle returned the earlier
/// finding and let an editor whose final state is empty pass (#7189 review).
#[test]
fn retention_oracle_fails_when_a_later_publish_clears_the_finding() -> Result<(), String> {
    let findings = lib_finding_diagnostics(
        CONTROL_URI,
        &[finding_publish(CONTROL_URI), empty_publish(CONTROL_URI)],
    );
    if !findings.is_empty() {
        return Err(format!(
            "a later empty publish for the fixture URI must fail retention: {findings:?}"
        ));
    }
    Ok(())
}

/// The oracle must pass retention when the final publish keeps the finding.
#[test]
fn retention_oracle_passes_when_the_final_publish_keeps_the_finding() -> Result<(), String> {
    let findings = lib_finding_diagnostics(CONTROL_URI, &[finding_publish(CONTROL_URI)]);
    let expected = vec![(
        "exposed".to_string(),
        SEEDED_LINE,
        "boundary change exposed".to_string(),
    )];
    if findings != expected {
        return Err(format!(
            "the kept finding must pass retention: {findings:?}"
        ));
    }
    Ok(())
}

/// A publish for another workspace's `src/lib.rs` must never satisfy the
/// fixture URI's retention, while that foreign URI's own oracle still
/// selects its final publish (#7189 review).
#[test]
fn retention_oracle_ignores_a_foreign_uri_publish() -> Result<(), String> {
    let findings = lib_finding_diagnostics(
        CONTROL_URI,
        &[finding_publish(FOREIGN_URI), empty_publish(CONTROL_URI)],
    );
    if !findings.is_empty() {
        return Err(format!(
            "a foreign-URI finding must not pass the fixture URI's retention: {findings:?}"
        ));
    }
    let kept = lib_finding_diagnostics(FOREIGN_URI, &[finding_publish(FOREIGN_URI)]);
    let expected = vec![(
        "exposed".to_string(),
        SEEDED_LINE,
        "boundary change exposed".to_string(),
    )];
    if kept != expected {
        return Err(format!(
            "the foreign URI's own oracle must still work: {kept:?}"
        ));
    }
    Ok(())
}

fn shutdown_exit_and_wait(session: &mut SpawnSession) -> Result<(), String> {
    let _ = session.request("shutdown", serde_json::Value::Null)?;
    session.notify("exit", None)?;
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "expected exit code 0 after `shutdown` then `exit`, got: {status}"
    ))
}

/// An invalid `RIPR_REPO_EXPOSURE_SEAM_LIMIT` in the spawned server's env
/// degrades the production refresh on the wire (#7147, RIPR-SPEC-0141):
/// the `seam_inventory` outcome is `failed`/`seam_inventory_failed`, the
/// run leaves `full`, the client sees exactly one WARNING naming the
/// component and its recovery, and the seeded diff finding still publishes.
/// The control spawn without the override must report none of this, proving
/// the test observes the forcing rather than a fixture artifact.
#[test]
fn spawned_server_with_invalid_seam_limit_degrades_seam_inventory_through_production_refresh()
-> Result<(), String> {
    let fixture = seeded_git_fixture_root("seam-degradation-spawn")?;
    let root_uri = file_uri_for_fixture(&fixture.path)?;
    // The exact URI the server must publish the seeded lib finding under;
    // the retention oracle matches it exactly (#7189 review).
    let fixture_lib_uri = file_uri_for_fixture(&fixture.path.join("src").join("lib.rs"))?;

    // Control: without the override the same fixture must refresh `full`
    // with a `complete` seam inventory and no degradation warning.
    let control_findings = {
        let mut session = SpawnSession::spawn(None)?;
        handshake(&mut session, &root_uri)?;
        let (notifications, refresh) = collect_refresh(&mut session)?;
        expect_result(&refresh, "ripr.refresh")?;
        let statuses = analysis_status_params(&notifications);
        let Some(status) = statuses.last() else {
            return Err("control refresh published no analysis status".to_string());
        };
        if status["run_status"].as_str() != Some("full") {
            return Err(format!("control run must be full, got: {status}"));
        }
        let components = status["components"]
            .as_array()
            .ok_or_else(|| format!("control status must expose typed components: {status}"))?;
        let seam_outcomes: Vec<_> = components
            .iter()
            .filter(|outcome| outcome["component"].as_str() == Some("seam_inventory"))
            .collect();
        if seam_outcomes.len() != 1 {
            return Err(format!(
                "control components must include exactly one seam_inventory outcome: {components:?}"
            ));
        }
        if seam_outcomes[0]["state"].as_str() != Some("complete") {
            return Err(format!(
                "control seam inventory must be complete: {}",
                seam_outcomes[0]
            ));
        }
        completed_seam_identity(status)?;
        let control_warnings = log_messages_of_type(&notifications, 2);
        if control_warnings
            .iter()
            .any(|message| message.contains("seam_inventory failed"))
        {
            return Err(format!(
                "control run must not warn about seam degradation: {control_warnings:?}"
            ));
        }
        let findings = lib_finding_diagnostics(&fixture_lib_uri, &notifications);
        if !findings.iter().any(|(_, line, _)| *line == SEEDED_LINE) {
            return Err(format!(
                "control run must publish the seeded finding diagnostic at line {SEEDED_LINE} for {fixture_lib_uri}: {findings:?}"
            ));
        }
        shutdown_exit_and_wait(&mut session)?;
        findings
    };

    // Forced run: the invalid child-env override fails the seam inventory
    // through the production refresh path.
    let mut session = SpawnSession::spawn(Some(INVALID_SEAM_LIMIT))?;
    handshake(&mut session, &root_uri)?;
    let (notifications, refresh) = collect_refresh(&mut session)?;
    expect_result(&refresh, "ripr.refresh")?;
    let statuses = analysis_status_params(&notifications);
    let Some(status) = statuses.last() else {
        return Err("degraded refresh published no analysis status".to_string());
    };
    if status["run_status"].as_str() != Some("limited") {
        return Err(format!(
            "an invalid seam limit must limit the run, got: {status}"
        ));
    }
    let components = status["components"]
        .as_array()
        .ok_or_else(|| format!("status must expose typed components: {status}"))?;
    let seam_outcomes: Vec<_> = components
        .iter()
        .filter(|outcome| outcome["component"].as_str() == Some("seam_inventory"))
        .collect();
    // The single shared inventory call records exactly one outcome: a wiring
    // change that appends it twice must fail, not pass on `find`.
    if seam_outcomes.len() != 1 {
        return Err(format!(
            "components must include exactly one seam_inventory outcome: {components:?}"
        ));
    }
    let seam = seam_outcomes[0];
    if seam["state"].as_str() != Some("failed")
        || seam["kind"].as_str() != Some("seam_inventory_failed")
        || seam["findings_trustworthy"].as_bool() != Some(true)
    {
        return Err(format!("unexpected seam_inventory outcome: {seam}"));
    }
    completed_seam_identity(status)?;
    let recovery = seam["recovery"].as_str().unwrap_or("");
    // #9895: this session advertises no `riprEditor` block, so the recovery
    // is the server-executed route and never the VS Code-only palette command.
    if !recovery.contains("ripr.refresh (workspace/executeCommand)")
        || recovery.contains("refreshDiagnostics")
    {
        return Err(format!(
            "the degraded outcome must name a client-appropriate recovery route: {seam}"
        ));
    }
    // The outcome message must name the forcing variable and value: a
    // different inventory failure (a cache-limit parse error, a walk error)
    // must fail here, not pass as the forced degradation.
    let detail = seam["message"].as_str().unwrap_or("");
    if !detail.contains("repo-wide spot diagnostics skipped")
        || !detail.contains(SEAM_LIMIT_ENV)
        || !detail.contains(INVALID_SEAM_LIMIT)
    {
        return Err(format!(
            "the degraded outcome must name the invalid seam-limit override: {seam}"
        ));
    }
    let diff = components
        .iter()
        .find(|outcome| outcome["component"].as_str() == Some("diff"));
    if diff.and_then(|outcome| outcome["state"].as_str()) != Some("complete") {
        return Err(format!(
            "ordinary diff findings must stay complete and disclosed: {components:?}"
        ));
    }
    let warnings = log_messages_of_type(&notifications, 2);
    let degradation_warnings = warnings
        .iter()
        .filter(|message| message.contains("seam_inventory failed"))
        .count();
    if degradation_warnings != 1 {
        return Err(format!(
            "expected exactly one degradation warning, got {degradation_warnings}: {warnings:?}"
        ));
    }
    if !warnings
        .iter()
        .any(|message| message.contains("seam_inventory failed") && message.contains("recovery:"))
    {
        return Err(format!(
            "the degradation warning must name the recovery route: {warnings:?}"
        ));
    }
    let degraded_findings = lib_finding_diagnostics(&fixture_lib_uri, &notifications);
    if !degraded_findings
        .iter()
        .any(|(_, line, _)| *line == SEEDED_LINE)
    {
        return Err(format!(
            "the degraded refresh must still publish the seeded finding diagnostic at line {SEEDED_LINE}: {degraded_findings:?}"
        ));
    }
    // The degraded refresh must have published every finding diagnostic the
    // control run publishes: degradation suppresses nothing, it only limits
    // the run status.
    let suppressed: Vec<_> = control_findings
        .iter()
        .filter(|finding| !degraded_findings.contains(finding))
        .collect();
    if !suppressed.is_empty() {
        return Err(format!(
            "the degraded refresh suppressed finding diagnostics: {suppressed:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

/// A third owned child observes real saved-input revision and publication.
/// Save refreshes defer inventory; the final explicit refresh restores seam
/// diagnostics, so its own publication must retire the old diff findings.
#[test]
fn spawned_server_saved_edit_refresh_changes_identity_and_retires_obsolete_findings()
-> Result<(), String> {
    let fixture = seeded_git_fixture_root("seam-identity-saved-edit")?;
    let root_uri = file_uri_for_fixture(&fixture.path)?;
    let lib_path = fixture.path.join("src/lib.rs");
    let lib_uri = file_uri_for_fixture(&lib_path)?;
    let seeded_source = fs::read_to_string(&lib_path)
        .map_err(|err| format!("read saved-edit seed failed: {err}"))?;
    let mut session = SpawnSession::spawn(None)?;
    handshake(&mut session, &root_uri)?;
    session.notify(
        "textDocument/didOpen",
        Some(serde_json::json!({"textDocument": {
            "uri": lib_uri, "languageId": "rust", "version": 1, "text": seeded_source,
        }})),
    )?;
    await_notification_refresh(&mut session, "did_open")?;
    let (before, refresh) = collect_refresh(&mut session)?;
    expect_result(&refresh, "ripr.refresh")?;
    let statuses = analysis_status_params(&before);
    let status = statuses.last().ok_or("initial refresh emitted no status")?;
    if status["run_status"].as_str() != Some("full") {
        return Err(format!("initial full inventory must complete: {status}"));
    }
    let before_identity = completed_seam_identity(status)?.to_string();
    reject_substituted_seam_identities(status)?;
    if !lib_finding_diagnostics(&lib_uri, &before)
        .iter()
        .any(|(_, line, _)| *line == SEEDED_LINE)
    {
        return Err("initial refresh must publish the obsolete seeded finding".to_string());
    }

    let saved_source = seeded_source.replace(
        "amount > discount_threshold",
        "amount >= discount_threshold",
    );
    if saved_source == seeded_source {
        return Err("saved edit must change the seeded boundary".to_string());
    }
    fs::write(&lib_path, &saved_source)
        .map_err(|err| format!("persist saved edit failed: {err}"))?;
    fixture_git_ok(&fixture.path, &["diff", "--exit-code", "--", "src/lib.rs"])?;
    session.notify(
        "textDocument/didChange",
        Some(serde_json::json!({
            "textDocument": {"uri": lib_uri, "version": 2},
            "contentChanges": [{"text": saved_source}],
        })),
    )?;
    session.notify(
        "textDocument/didSave",
        Some(serde_json::json!({"textDocument": {"uri": lib_uri}, "text": saved_source})),
    )?;
    await_notification_refresh(&mut session, "did_save")?;

    // Neither the initial refresh nor the save's quarantine/interactive
    // publications may satisfy this final explicit refresh's oracle.
    let (after, refresh) = collect_refresh(&mut session)?;
    expect_result(&refresh, "ripr.refresh")?;
    let statuses = analysis_status_params(&after);
    let status = statuses.last().ok_or("final refresh emitted no status")?;
    if status["run_status"].as_str() != Some("full") {
        return Err(format!("final full inventory must complete: {status}"));
    }
    let after_identity = completed_seam_identity(status)?;
    if after_identity == before_identity {
        return Err(format!(
            "saved edit must change the input identity: {status}"
        ));
    }
    reject_substituted_seam_identities(status)?;
    require_retired_lib_findings(&lib_uri, &after)?;
    shutdown_exit_and_wait(&mut session)
}

/// Recovery text must name an actually negotiated client command (#9895).
/// A version-only profile can parse successfully while supporting no command.
#[test]
fn spawned_server_refresh_recovery_requires_negotiated_command() -> Result<(), String> {
    let fixture = seeded_git_fixture_root("refresh-capability-negotiation")?;
    let root_uri = file_uri_for_fixture(&fixture.path)?;
    let server_recovery = "retry ripr.refresh (workspace/executeCommand)";
    let editor_recovery = "retry ripr.refreshDiagnostics";
    let cases = [
        ("absent", serde_json::json!({}), server_recovery),
        (
            "empty",
            serde_json::json!({"experimental":{"riprEditor":{}}}),
            server_recovery,
        ),
        (
            "null",
            serde_json::json!({"experimental":{"riprEditor":null}}),
            server_recovery,
        ),
        (
            "scalar",
            serde_json::json!({"experimental":{"riprEditor":"yes"}}),
            server_recovery,
        ),
        (
            "version_only",
            serde_json::json!({"experimental":{"riprEditor":{"version":"0.11.0"}}}),
            server_recovery,
        ),
        (
            "empty_commands",
            serde_json::json!({"experimental":{"riprEditor":{"version":"0.11.0","commands":[]}}}),
            server_recovery,
        ),
        (
            "unrelated_command",
            serde_json::json!({"experimental":{"riprEditor":{"version":"0.11.0","commands":["ripr.copyContext"]}}}),
            server_recovery,
        ),
        (
            "malformed_commands",
            serde_json::json!({"experimental":{"riprEditor":{"version":"0.11.0","commands":"yes"}}}),
            server_recovery,
        ),
        (
            "malformed_member",
            serde_json::json!({"experimental":{"riprEditor":{"version":"0.11.0","commands":[42]}}}),
            server_recovery,
        ),
        (
            "explicit_refresh",
            serde_json::json!({"experimental":{"riprEditor":{"version":"0.11.0","commands":["ripr.refreshDiagnostics"]}}}),
            editor_recovery,
        ),
    ];
    let mut mismatches = Vec::new();
    for (label, capabilities, expected) in cases {
        let mut session = SpawnSession::spawn(Some(INVALID_SEAM_LIMIT))?;
        let initialize = session.request("initialize", serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {"baseRef":"HEAD","checkMode":"instant","diagnosticProfile":"full"},
            "capabilities": capabilities,
        }))?;
        let initialized = expect_result(&initialize, "initialize")?;
        let commands = initialized["capabilities"]["executeCommandProvider"]["commands"]
            .as_array()
            .ok_or_else(|| format!("{label}: missing command registration"))?;
        if !commands.contains(&serde_json::json!("ripr.refresh"))
            || commands.contains(&serde_json::json!("ripr.refreshDiagnostics"))
        {
            return Err(format!(
                "{label}: server/client command boundary changed: {commands:?}"
            ));
        }
        session.notify("initialized", Some(serde_json::json!({})))?;
        let (notifications, refresh) = collect_refresh(&mut session)?;
        expect_result(&refresh, "ripr.refresh")?;
        let statuses = analysis_status_params(&notifications);
        let status = statuses
            .last()
            .ok_or_else(|| format!("{label}: no status"))?;
        completed_seam_identity(status)?;
        let seam = status["components"]
            .as_array()
            .and_then(|components| {
                components
                    .iter()
                    .find(|outcome| outcome["component"] == "seam_inventory")
            })
            .ok_or_else(|| format!("{label}: no seam outcome"))?;
        if status["run_status"] != "limited"
            || seam["state"] != "failed"
            || seam["kind"] != "seam_inventory_failed"
        {
            return Err(format!(
                "{label}: forcing did not reach the production outcome: {seam}"
            ));
        }
        let workspace = session.request(
            "workspace/executeCommand",
            serde_json::json!({
                "command":"ripr.collectWorkspaceStatus", "arguments":[]
            }),
        )?;
        let workspace = expect_result(&workspace, "ripr.collectWorkspaceStatus")?;
        if workspace["analysis_status"]["components"] != status["components"] {
            return Err(format!(
                "{label}: embedded and pushed component status differ"
            ));
        }
        let warnings = log_messages_of_type(&notifications, 2)
            .into_iter()
            .filter(|message| message.contains("seam_inventory failed"))
            .collect::<Vec<_>>();
        if seam["recovery"] != expected || warnings.len() != 1 || !warnings[0].contains(expected) {
            mismatches.push(format!(
                "{label}: expected {expected}; got {seam}; warnings {warnings:?}"
            ));
        }
        let palette = session.request(
            "workspace/executeCommand",
            serde_json::json!({
                "command":"ripr.refreshDiagnostics", "arguments":[]
            }),
        )?;
        if palette["error"]["code"] != -32602 {
            return Err(format!(
                "{label}: client palette command became a server command: {palette}"
            ));
        }
        let (_, retry) = collect_refresh(&mut session)?;
        expect_result(&retry, "ripr.refresh after unsupported palette command")?;
        shutdown_exit_and_wait(&mut session)?;
    }
    if !mismatches.is_empty() {
        return Err(mismatches.join("\n"));
    }
    Ok(())
}

#[test]
fn spawned_server_negotiates_related_information_on_ordinary_pushes() -> Result<(), String> {
    let fixture = seeded_git_fixture_root("push-related-information")?;
    let root = file_uri_for_fixture(&fixture.path)?;
    let uri = file_uri_for_fixture(&fixture.path.join("src/lib.rs"))?;
    let mut projections = Vec::new();
    for supported in [false, true] {
        let capabilities = if supported {
            serde_json::json!({"textDocument": {"publishDiagnostics": {"relatedInformation": true}}})
        } else {
            serde_json::json!({})
        };
        let mut session = SpawnSession::spawn(None)?;
        handshake_with_capabilities(&mut session, &root, capabilities)?;
        let (messages, refresh) = collect_refresh(&mut session)?;
        expect_result(&refresh, "ripr.refresh")?;
        let diagnostics = last_lib_publish(&uri, &messages)
            .and_then(|publish| publish["params"]["diagnostics"].as_array())
            .ok_or("missing ordinary diagnostic publication")?;
        let mut portable = Vec::new();
        let mut saw_related = false;
        for diagnostic in diagnostics {
            if let Some(rows) = diagnostic.get("relatedInformation") {
                assert!(supported);
                assert!(rows.as_array().is_some_and(|rows| !rows.is_empty()));
                saw_related = true;
            }
            portable.push(serde_json::json!([
                diagnostic["code"],
                diagnostic["severity"],
                diagnostic["range"],
                diagnostic["message"]
            ]));
        }
        assert_eq!(saw_related, supported);
        let seam = diagnostics
            .iter()
            .find(|row| row["code"] == "ripr-seam-weakly-gripped")
            .ok_or("missing seeded seam diagnostic")?;
        let hover = session.request(
            "textDocument/hover",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "position": seam["range"]["start"]
            }),
        )?;
        let text = expect_result(&hover, "textDocument/hover")?["contents"]["value"]
            .as_str()
            .ok_or("missing seam hover content")?;
        assert!(text.contains("tests/pricing.rs:4"));
        assert!(text.contains("tests/pricing.rs:9"));
        projections.push(portable);
        shutdown_exit_and_wait(&mut session)?;
    }
    assert_eq!(projections[0], projections[1]);
    Ok(())
}

/// A committed crate whose only change is a boundary on a computed local
/// (`scaled > 30` to `>=`) that a test reaches with a literal on one side
/// only: `ripr check` leads with an `infection_unknown` finding (the strsim
/// shape from #17414).
fn unknown_boundary_fixture_root(name: &str) -> Result<FixtureRoot, String> {
    let fixture = unique_fixture_root(name)?;
    fs::create_dir_all(fixture.path.join("src")).map_err(|err| format!("create src: {err}"))?;
    fs::create_dir_all(fixture.path.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    fs::write(
        fixture.path.join("Cargo.toml"),
        "[package]\nname = \"scaled\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|err| format!("write Cargo.toml: {err}"))?;
    let lib = "pub fn bonus(points: u32) -> u32 {\n    let scaled = points * 3;\n    if scaled > 30 {\n        return scaled + 5;\n    }\n    scaled\n}\n";
    fs::write(fixture.path.join("src/lib.rs"), lib).map_err(|err| format!("write lib: {err}"))?;
    fs::write(
        fixture.path.join("tests/bonus.rs"),
        "#[test]\nfn bonus_is_positive() {\n    assert!(scaled::bonus(4) > 0);\n}\n",
    )
    .map_err(|err| format!("write test: {err}"))?;
    fixture_git_ok(&fixture.path, &["init", "-q"])?;
    fixture_git_ok(&fixture.path, &["add", "-A"])?;
    fixture_git_ok(
        &fixture.path,
        &[
            "-c",
            "user.email=ripr-test@example.com",
            "-c",
            "user.name=ripr-test",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fixture baseline",
        ],
    )?;
    let changed = lib.replace("scaled > 30", "scaled >= 30");
    fs::write(fixture.path.join("src/lib.rs"), changed)
        .map_err(|err| format!("write changed lib: {err}"))?;
    Ok(fixture)
}

/// Refresh the unknown-boundary fixture under `profile` and return the last
/// status plus the last `src/lib.rs` diagnostics array.
fn refresh_unknown_boundary(
    fixture: &FixtureRoot,
    profile: &str,
) -> Result<(serde_json::Value, Vec<serde_json::Value>), String> {
    refresh_lib_in_mode(fixture, profile, "instant")
}

fn refresh_lib_in_mode(
    fixture: &FixtureRoot,
    profile: &str,
    check_mode: &str,
) -> Result<(serde_json::Value, Vec<serde_json::Value>), String> {
    let root_uri = file_uri_for_fixture(&fixture.path)?;
    let lib_uri = file_uri_for_fixture(&fixture.path.join("src").join("lib.rs"))?;
    let mut session = SpawnSession::spawn(None)?;
    handshake_with_profile_and_mode(
        &mut session,
        &root_uri,
        serde_json::json!({}),
        profile,
        check_mode,
    )?;
    let (notifications, refresh) = collect_refresh(&mut session)?;
    expect_result(&refresh, "ripr.refresh")?;
    let status = analysis_status_params(&notifications)
        .last()
        .cloned()
        .ok_or_else(|| format!("{profile} refresh published no analysis status"))?;
    let diagnostics = last_lib_publish(&lib_uri, &notifications)
        .and_then(|message| message["params"]["diagnostics"].as_array().cloned())
        .unwrap_or_default();
    shutdown_exit_and_wait(&mut session)?;
    Ok((status, diagnostics))
}

/// #17414: a file whose only changed behavior is a withheld `*_unknown`
/// finding must not read clean under the default actionable profile. The
/// production refresh publishes one passive withheld marker naming the
/// unknown share (no finding code, no finding identity), the status still
/// counts it, and the full profile publishes the finding itself with no
/// marker.
#[test]
fn withheld_unknown_finding_gets_a_passive_file_marker_under_the_actionable_profile()
-> Result<(), String> {
    const MARKER: &str = "ripr-diagnostic-preview-withheld";
    let fixture = unknown_boundary_fixture_root("withheld-unknown-marker")?;

    let (status, diagnostics) = refresh_unknown_boundary(&fixture, "actionable")?;
    let withheld = &status["withheld_findings"];
    let unknown_classes = withheld["classes"]
        .as_array()
        .map(|classes| {
            classes
                .iter()
                .filter_map(serde_json::Value::as_str)
                .filter(|class| class.ends_with("_unknown"))
                .count()
        })
        .unwrap_or(0);
    if withheld["count"].as_u64() != Some(1) || unknown_classes != 1 {
        return Err(format!(
            "the fixture must withhold exactly one *_unknown finding: {withheld}"
        ));
    }
    if diagnostics
        .iter()
        .any(|diagnostic| FINDING_CODES.contains(&diagnostic["code"].as_str().unwrap_or_default()))
    {
        return Err(format!(
            "the actionable profile must not publish the unknown finding itself: {diagnostics:?}"
        ));
    }
    let markers: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic["code"].as_str() == Some(MARKER))
        .collect();
    let [marker] = markers.as_slice() else {
        return Err(format!(
            "expected exactly one withheld marker on src/lib.rs: {diagnostics:?}"
        ));
    };
    if marker["severity"].as_u64() != Some(4)
        || marker["data"]["kind"].as_str() != Some("unknown_findings_withheld")
        || marker["data"].get("finding_id").is_some()
    {
        return Err(format!(
            "the marker must be a passive unknown Hint: {marker}"
        ));
    }
    let message = marker["message"].as_str().unwrap_or_default();
    if !message.contains("could not tell from reading the code")
        || message.contains("no static test path")
    {
        return Err(format!(
            "the marker must describe the unknown share: {message}"
        ));
    }

    // Control: the full profile publishes the finding and no marker.
    let (_, full) = refresh_unknown_boundary(&fixture, "full")?;
    if full
        .iter()
        .any(|diagnostic| diagnostic["code"].as_str() == Some(MARKER))
    {
        return Err(format!(
            "the full profile must not carry the marker: {full:?}"
        ));
    }
    if !full.iter().any(|diagnostic| {
        diagnostic["code"]
            .as_str()
            .is_some_and(|code| code.ends_with("_unknown"))
    }) {
        return Err(format!(
            "the full profile must publish the unknown finding: {full:?}"
        ));
    }
    Ok(())
}

/// A committed crate whose edit adds a `let mut` line ripr cannot classify
/// above a changed comparison, and deletes a guard from another function. The
/// topmost row is neither the finding to look at first nor, for the deleted
/// guard, one that asks for a change (a real merged change has this shape, #21212).
fn lead_below_topmost_fixture_root(name: &str) -> Result<FixtureRoot, String> {
    let fixture = unknown_boundary_fixture_root(name)?;
    let lib = "pub fn fee(points: u32) -> u32 {\n    if points > 7 {\n        return 1;\n    }\n    0\n}\n\npub fn bonus(points: u32) -> u32 {\n    points * 3\n}\n";
    fs::write(fixture.path.join("src/lib.rs"), lib).map_err(|err| format!("write lib: {err}"))?;
    fixture_git_ok(
        &fixture.path,
        &[
            "-c",
            "user.email=ripr-test@example.com",
            "-c",
            "user.name=ripr-test",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "--amend",
            "-qam",
            "lead baseline",
        ],
    )?;
    let changed = lib
        .replace("    if points > 7 {\n        return 1;\n    }\n", "")
        .replace(
            "    points * 3\n",
            "    let mut scaled = points * 3;\n    if scaled > 30 {\n        scaled -= 5;\n    }\n    scaled\n",
        );
    fs::write(fixture.path.join("src/lib.rs"), changed)
        .map_err(|err| format!("write changed lib: {err}"))?;
    Ok(fixture)
}

/// #21967: a visible `exposed` field construction shadows a withheld prefix
/// `static_unknown`, so the withheld marker must not default to the earliest
/// hidden line.
fn exposed_field_shadows_prefix_let_fixture_root(name: &str) -> Result<FixtureRoot, String> {
    let fixture = unique_fixture_root(name)?;
    fs::create_dir_all(fixture.path.join("src")).map_err(|err| format!("create src: {err}"))?;
    fs::create_dir_all(fixture.path.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    fs::write(
        fixture.path.join("Cargo.toml"),
        "[package]\nname = \"pairlead\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|err| format!("write Cargo.toml: {err}"))?;
    let lib = "pub struct Pair {\n    pub k: u32,\n}\n\npub fn version(a: u32) -> Pair {\n    let k = a + 1;\n    Pair {\n        k: k,\n    }\n}\n\npub fn other(a: u32) -> u32 {\n    let mut b = a + 1;\n    b\n}\n";
    fs::write(fixture.path.join("src/lib.rs"), lib).map_err(|err| format!("write lib: {err}"))?;
    fs::write(
        fixture.path.join("tests/pair.rs"),
        "use pairlead::{other, version};\n\n#[test]\nfn version_k_observed() {\n    let p = version(3);\n    assert_eq!(p.k, 4);\n}\n\n#[test]\nfn other_observed() {\n    assert_eq!(other(3), 5);\n}\n",
    )
    .map_err(|err| format!("write test: {err}"))?;
    fixture_git_ok(&fixture.path, &["init", "-q"])?;
    fixture_git_ok(&fixture.path, &["add", "-A"])?;
    fixture_git_ok(
        &fixture.path,
        &[
            "-c",
            "user.email=ripr-test@example.com",
            "-c",
            "user.name=ripr-test",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fixture baseline",
        ],
    )?;
    let changed = "pub struct Pair {\n    pub k: u32,\n}\n\npub fn version(a: u32) -> Pair {\n    let k = a + 2;\n    Pair {\n        k: k + 1,\n    }\n}\n\npub fn other(a: u32) -> u32 {\n    let mut b = a + 2;\n    b\n}\n";
    fs::write(fixture.path.join("src/lib.rs"), changed)
        .map_err(|err| format!("write changed lib: {err}"))?;
    Ok(fixture)
}

/// #21967: when an `exposed` finding stays visible under the actionable profile
/// and decides a withheld prefix `let` unknown, the withheld marker leads with
/// the same line as `ripr check` / `start_here` — not the earlier hidden line.
#[test]
fn withheld_marker_lead_matches_check_when_exposed_decides_prefix_let() -> Result<(), String> {
    const EXPECTED_LEAD: u64 = 13;

    let fixture = exposed_field_shadows_prefix_let_fixture_root("withheld-lead-21967")?;
    let check = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--base", "HEAD"])
        .current_dir(&fixture.path)
        .output()
        .map_err(|err| format!("run ripr check: {err}"))?;
    let human = String::from_utf8_lossy(&check.stdout).into_owned();
    let lead = human
        .split_once("Start here:")
        .and_then(|(_, rest)| {
            rest.lines()
                .find_map(|line| line.trim().strip_prefix("File: "))
        })
        .and_then(|place| place.rsplit_once(':'))
        .and_then(|(_, line)| line.trim().parse::<u64>().ok())
        .ok_or_else(|| format!("ripr check named no first finding: {human}"))?;
    if lead != EXPECTED_LEAD {
        return Err(format!(
            "ripr check must lead on line {EXPECTED_LEAD} once other() is observed; got {lead}: {human}"
        ));
    }

    let (status, diagnostics) = refresh_lib_in_mode(&fixture, "actionable", "draft")?;
    let (_, full) = refresh_lib_in_mode(&fixture, "full", "draft")?;
    let line_of = |diagnostic: &serde_json::Value| {
        diagnostic["range"]["start"]["line"]
            .as_u64()
            .map(|line| line + 1)
    };
    if !full.iter().any(|row| {
        line_of(row) == Some(EXPECTED_LEAD) && row["code"].as_str() == Some("static_unknown")
    }) {
        return Err(format!(
            "fixture needs a static_unknown on the lead line {EXPECTED_LEAD}: {full:?}"
        ));
    }
    if !full
        .iter()
        .any(|row| row["code"].as_str() == Some("exposed"))
    {
        return Err(format!(
            "fixture must publish a visible exposed finding under full: {full:?}"
        ));
    }
    if !full.iter().any(|row| {
        line_of(row).is_some_and(|line| line < lead)
            && row["code"].as_str() == Some("static_unknown")
    }) {
        return Err(format!(
            "fixture needs a prefix static_unknown above the lead line {lead}: {full:?}"
        ));
    }
    let markers: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic["code"]
                .as_str()
                .is_some_and(|code| code.contains("withheld"))
        })
        .collect();
    let [marker] = markers.as_slice() else {
        return Err(format!(
            "expected exactly one withheld marker on src/lib.rs: {diagnostics:?}"
        ));
    };
    if line_of(marker) != Some(lead)
        || !marker["message"]
            .as_str()
            .is_some_and(|message| message.ends_with("Of these, look at this line first"))
    {
        return Err(format!(
            "the marker must sit on line {lead}, not the shadowed prefix let: {marker}"
        ));
    }
    let place = &status["start_here"];
    if place["file"].as_str() != Some("src/lib.rs") || place["line"].as_u64() != Some(lead) {
        return Err(format!("the status must name line {lead}: {place}"));
    }
    Ok(())
}

/// #21212: the editor points at the finding `ripr check` leads with. Under the
/// actionable profile the withheld marker sits on that line and says so, in
/// both profiles the status names its place, and under the full profile the
/// rows about removed code are Hints, so none stands above a live finding.
#[test]
fn editor_points_at_the_finding_ripr_check_leads_with() -> Result<(), String> {
    let fixture = lead_below_topmost_fixture_root("lead-line")?;
    let check = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--base", "HEAD"])
        .current_dir(&fixture.path)
        .output()
        .map_err(|err| format!("run ripr check: {err}"))?;
    let human = String::from_utf8_lossy(&check.stdout).into_owned();
    let lead = human
        .split_once("Start here:")
        .and_then(|(_, rest)| {
            rest.lines()
                .find_map(|line| line.trim().strip_prefix("File: "))
        })
        .and_then(|place| place.rsplit_once(':'))
        .and_then(|(_, line)| line.trim().parse::<u64>().ok())
        .ok_or_else(|| format!("ripr check named no first finding: {human}"))?;

    let (status, diagnostics) = refresh_lib_in_mode(&fixture, "actionable", "draft")?;
    let (full_status, full) = refresh_lib_in_mode(&fixture, "full", "draft")?;
    let line_of = |diagnostic: &serde_json::Value| {
        diagnostic["range"]["start"]["line"]
            .as_u64()
            .map(|line| line + 1)
    };
    let severity_of = |diagnostic: &serde_json::Value| diagnostic["severity"].as_u64();
    let removed = |diagnostic: &&serde_json::Value| {
        diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("Not a candidate edit target"))
    };

    // The fixture must discriminate: a live row above the lead, and a row
    // about removed code.
    if !full
        .iter()
        .any(|row| !removed(&row) && line_of(row).is_some_and(|line| line < lead))
        || !full.iter().any(|row| removed(&row))
    {
        return Err(format!(
            "the fixture needs a live row above line {lead} and a removed-code row: {full:?}"
        ));
    }

    let [marker] = diagnostics.as_slice() else {
        return Err(format!(
            "expected only the withheld marker: {diagnostics:?}"
        ));
    };
    if line_of(marker) != Some(lead)
        || !marker["message"]
            .as_str()
            .is_some_and(|message| message.ends_with("Of these, look at this line first"))
    {
        return Err(format!("the marker must sit on line {lead}: {marker}"));
    }
    for status in [&status, &full_status] {
        let place = &status["start_here"];
        if place["file"].as_str() != Some("src/lib.rs") || place["line"].as_u64() != Some(lead) {
            return Err(format!("the status must name line {lead}: {place}"));
        }
    }
    for row in &full {
        if removed(&row) != (severity_of(row) == Some(4)) {
            return Err(format!(
                "only rows about removed code are Hints in the full profile: {row}"
            ));
        }
    }
    Ok(())
}

/// A committed Python package whose only change is `total < base` to `<=`,
/// reached by a pytest loop with an exact-value assertion: a preview
/// `weakly_exposed` finding with related tests but no resolved missing
/// discriminator and no named static limit (the humanize shape, #17414).
#[cfg(feature = "lang-python")]
fn python_weak_boundary_fixture_root(name: &str) -> Result<FixtureRoot, String> {
    let fixture = unique_fixture_root(name)?;
    let package = fixture.path.join("src").join("sizes");
    fs::create_dir_all(&package).map_err(|err| format!("create package: {err}"))?;
    fs::create_dir_all(fixture.path.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    fs::write(
        fixture.path.join("pyproject.toml"),
        "[project]\nname = \"sizes\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write pyproject: {err}"))?;
    fs::write(package.join("__init__.py"), "").map_err(|err| format!("write init: {err}"))?;
    let core = "def label(value, base):\n    total = value * 2\n    if total < base:\n        return \"small\"\n    return \"large\"\n";
    fs::write(package.join("core.py"), core).map_err(|err| format!("write core: {err}"))?;
    fs::write(
        fixture.path.join("tests").join("test_core.py"),
        "from sizes.core import label\n\n\ndef test_label():\n    for value, base, expected in [(1, 10, \"small\"), (9, 10, \"large\")]:\n        assert label(value, base) == expected\n",
    )
    .map_err(|err| format!("write test: {err}"))?;
    fixture_git_ok(&fixture.path, &["init", "-q"])?;
    fixture_git_ok(&fixture.path, &["add", "-A"])?;
    fixture_git_ok(
        &fixture.path,
        &[
            "-c",
            "user.email=ripr-test@example.com",
            "-c",
            "user.name=ripr-test",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-qm",
            "fixture baseline",
        ],
    )?;
    fs::write(
        package.join("core.py"),
        core.replace("total < base", "total <= base"),
    )
    .map_err(|err| format!("write changed core: {err}"))?;
    Ok(fixture)
}

/// #17414: a finding whose fix instruction is withheld only because ripr did
/// not resolve the exact missing check must not be labelled a "static
/// limitation" in hover while the same hover lists its related tests. The
/// hover goes through the real `ripr lsp --stdio` refresh and hover path.
#[cfg(feature = "lang-python")]
#[test]
fn hover_does_not_call_an_unresolved_discriminator_a_static_limitation() -> Result<(), String> {
    let fixture = python_weak_boundary_fixture_root("hover-fix-instruction")?;
    let root_uri = file_uri_for_fixture(&fixture.path)?;
    let core_uri = file_uri_for_fixture(&fixture.path.join("src").join("sizes").join("core.py"))?;
    let mut session = SpawnSession::spawn(None)?;
    handshake(&mut session, &root_uri)?;
    let (notifications, refresh) = collect_refresh(&mut session)?;
    expect_result(&refresh, "ripr.refresh")?;
    let diagnostics = last_lib_publish(&core_uri, &notifications)
        .and_then(|message| message["params"]["diagnostics"].as_array().cloned())
        .unwrap_or_default();
    let Some(finding) = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"].as_str() == Some("weakly_exposed"))
    else {
        return Err(format!(
            "the fixture must publish a weakly_exposed finding on core.py: {diagnostics:?}"
        ));
    };
    if finding["data"]
        .get("static_limit_kind")
        .is_some_and(|kind| !kind.is_null())
    {
        return Err(format!(
            "the fixture must not name a static limit: {finding}"
        ));
    }
    let hover = session.request(
        "textDocument/hover",
        serde_json::json!({
            "textDocument": {"uri": core_uri},
            "position": finding["range"]["start"].clone(),
        }),
    )?;
    let markdown = expect_result(&hover, "textDocument/hover")?["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    shutdown_exit_and_wait(&mut session)?;
    if !markdown.contains("## Related Tests") {
        return Err(format!("the hover must list the related test: {markdown}"));
    }
    if markdown.contains("limit of static analysis") {
        return Err(format!(
            "an unresolved discriminator is not a static limitation: {markdown}"
        ));
    }
    if !markdown.contains(
        "**Fix instruction:** none — ripr could not work out exactly which check is missing; compare the related tests below",
    ) {
        return Err(format!("the hover must name the unresolved check: {markdown}"));
    }
    Ok(())
}
