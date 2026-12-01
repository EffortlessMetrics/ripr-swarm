//! Bound only native Nextest listing children (#14906).
//!
//! The required shard tool configuration selects this owner for discovery, never
//! for test execution. A missing or incomplete listing is a nonzero exit; no
//! invented inventory, retry, compiler invocation or test-selection change.

use ripr::process_owner::OwnedProcess;
use serde_json::{Value, json};
use std::fs::{self, File, TryLockError};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const LIST_LIMIT: Duration = Duration::from_mins(8);
const DRAIN_LIMIT: Duration = Duration::from_secs(5);
const RELAY_LIMIT: Duration = Duration::from_secs(5);
const STREAM_LIMIT: usize = 16 * 1024 * 1024;
const FRAME_LIMIT: usize = 16 * 1024;
const REPORT_LIMIT: u64 = 8 * 1024 * 1024;
const MODE: &str = "native-list-v1";

#[derive(Debug)]
struct Context {
    argv: Vec<String>,
    root: PathBuf,
    run_id: String,
    binary_id: String,
}

impl Context {
    fn parse(args: &[String], get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        for (key, expected) in [
            ("NEXTEST", "1"),
            ("NEXTEST_PROFILE", "ci"),
            ("NEXTEST_TEST_PHASE", "list"),
        ] {
            if get(key).as_deref() != Some(expected) {
                return Err(format!("listing context requires {key}={expected}"));
            }
        }
        let Some((separator, argv)) = args.split_first() else {
            return Err("listing wrapper needs -- and the native command".to_string());
        };
        if separator != "--" || !matches!(argv.len(), 4 | 5) {
            return Err("unsupported native listing arguments".to_string());
        }
        let expected = ["--list", "--format", "terse"];
        if !Path::new(&argv[0]).is_absolute()
            || argv[1..4] != expected
            || (argv.len() == 5 && argv[4] != "--ignored")
            || argv
                .iter()
                .any(|arg| arg.len() > 4096 || arg.contains('\0'))
        {
            return Err("unsupported native listing arguments or target runner".to_string());
        }
        let run_id = get("NEXTEST_RUN_ID").ok_or("missing Nextest run identity")?;
        let uuid = run_id.as_bytes();
        if uuid.len() != 36
            || uuid.iter().enumerate().any(|(i, byte)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    *byte != b'-'
                } else {
                    !byte.is_ascii_hexdigit()
                }
            })
        {
            return Err("invalid Nextest run identity".to_string());
        }
        let binary_id = get("NEXTEST_BINARY_ID").ok_or("missing Nextest binary identity")?;
        if binary_id.is_empty() || binary_id.len() > 4096 || binary_id.chars().any(char::is_control)
        {
            return Err("invalid Nextest binary identity".to_string());
        }
        let root = PathBuf::from(get("NEXTEST_WORKSPACE_ROOT").ok_or("missing workspace root")?);
        if !root.is_absolute() {
            return Err("listing workspace root must be absolute".to_string());
        }
        Ok(Self {
            argv: argv.to_vec(),
            root,
            run_id,
            binary_id,
        })
    }

    fn report_path(&self) -> PathBuf {
        self.root
            .join("target/nextest/ci/discovery")
            .join(format!("{}.jsonl", self.run_id))
    }

    fn frame(&self, event: &str) -> Value {
        json!({
            "schema": "ripr_nextest_listing.v1",
            "mode": MODE,
            "event": event,
            "wrapper_pid": std::process::id(),
            "nextest_run_id": self.run_id,
            "binary_id": self.binary_id,
            "argv": self.argv,
        })
    }
}

/// Install before acquiring a child. Parent exit is checked independently of
/// signal delivery: Nextest can abandon a sibling future without signalling it.
struct Cancellation {
    parent: Option<rustix::process::Pid>,
    interrupt: Arc<AtomicBool>,
    terminate: Arc<AtomicBool>,
    registrations: Vec<signal_hook::SigId>,
}

impl Cancellation {
    fn install() -> Result<Self, String> {
        let mut owner = Self {
            parent: rustix::process::getppid(),
            interrupt: Arc::new(AtomicBool::new(false)),
            terminate: Arc::new(AtomicBool::new(false)),
            registrations: Vec::new(),
        };
        #[cfg(test)]
        tests::installation_control(&mut owner);
        if owner
            .parent
            .is_none_or(|parent| parent == rustix::process::Pid::INIT)
        {
            return Err("listing wrapper has no live parent identity".to_string());
        }
        for (signal, flag) in [
            (signal_hook::consts::SIGINT, Arc::clone(&owner.interrupt)),
            (signal_hook::consts::SIGTERM, Arc::clone(&owner.terminate)),
        ] {
            let registration = signal_hook::flag::register(signal, flag)
                .map_err(|error| format!("register listing cancellation: {error}"))?;
            owner.registrations.push(registration);
        }
        Ok(owner)
    }

    fn reason(&self) -> Option<&'static str> {
        if self.interrupt.load(Ordering::Relaxed) {
            Some("interrupted")
        } else if self.terminate.load(Ordering::Relaxed) {
            Some("terminated")
        } else if rustix::process::getppid() != self.parent {
            Some("parent_exited")
        } else {
            None
        }
    }
}

impl Drop for Cancellation {
    fn drop(&mut self) {
        for registration in self.registrations.drain(..) {
            signal_hook::low_level::unregister(registration);
        }
    }
}

type StreamResult = Result<Vec<u8>, String>;

fn spawn_worker(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let start = || thread::Builder::new().name(name.to_string()).spawn(work);
    #[cfg(test)]
    let worker = tests::spawn_control(name, start);
    #[cfg(not(test))]
    let worker = start();
    // Dropping the handle detaches it. Completion stays channel-bound; a worker
    // that cannot start drops its captured pipe or writer before returning.
    worker
        .map(|_handle| ())
        .map_err(|error| format!("start listing {name}: {error}"))
}

fn reader<T: std::io::Read + Send + 'static>(
    stream: T,
    name: &'static str,
    limit: usize,
) -> (Receiver<StreamResult>, Option<String>) {
    let (tx, rx) = mpsc::channel();
    let error = spawn_worker(&format!("{name}-reader"), move || {
        let result = super::read_stream_bytes_limited(stream, name, limit);
        let _ = tx.send(result);
    })
    .err();
    (rx, error)
}

struct Captured {
    status: Option<ExitStatus>,
    stdout: StreamResult,
    stderr: StreamResult,
    reason: Option<String>,
    tree_settled: bool,
    duration: Duration,
}

fn receive(rx: &Receiver<StreamResult>, result: &mut Option<StreamResult>) {
    if result.is_some() {
        return;
    }
    match rx.try_recv() {
        Ok(value) => *result = Some(value),
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            *result = Some(Err("listing stream reader disconnected".to_string()));
        }
    }
}

fn drain_streams(
    stdout_rx: &Receiver<StreamResult>,
    stderr_rx: &Receiver<StreamResult>,
    stdout: &mut Option<StreamResult>,
    stderr: &mut Option<StreamResult>,
    reason: &mut Option<String>,
    elapsed: impl Fn() -> Duration,
) {
    while stdout.is_none() || stderr.is_none() {
        receive(stdout_rx, stdout);
        receive(stderr_rx, stderr);
        // Observation can cross the deadline even when both EOFs are now ready.
        if elapsed() >= DRAIN_LIMIT {
            if reason.is_none() {
                *reason = Some("listing_drain_deadline".to_string());
            }
            break;
        }
        if stdout.is_some() && stderr.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn capture(
    command: Command,
    timeout: Duration,
    stream_limit: usize,
    cancelled: impl Fn() -> Option<&'static str>,
) -> Result<Captured, String> {
    capture_with_observation(
        command,
        timeout,
        stream_limit,
        cancelled,
        |elapsed| elapsed,
    )
}

fn capture_with_observation(
    command: Command,
    timeout: Duration,
    stream_limit: usize,
    cancelled: impl Fn() -> Option<&'static str>,
    terminal_elapsed: impl Fn(Duration) -> Duration,
) -> Result<Captured, String> {
    capture_with_acquisition(
        command,
        timeout,
        stream_limit,
        cancelled,
        terminal_elapsed,
        |command| {
            OwnedProcess::spawn_isolated(command)
                .map_err(|error| format!("spawn native listing: {error}"))
        },
    )
}

fn capture_with_acquisition(
    mut command: Command,
    timeout: Duration,
    stream_limit: usize,
    cancelled: impl Fn() -> Option<&'static str>,
    terminal_elapsed: impl Fn(Duration) -> Duration,
    acquire: impl FnOnce(Command) -> Result<OwnedProcess, String>,
) -> Result<Captured, String> {
    let started = Instant::now();
    if let Some(reason) = cancelled() {
        return Err(reason.to_string());
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    // Preserve Nextest's original cwd, stdin and inherited child environment.
    let mut child = acquire(command)?;
    let stdout = child.stdout_pipe().take().ok_or("missing listing stdout")?;
    let stderr = child.stderr_pipe().take().ok_or("missing listing stderr")?;
    let (stdout_rx, stdout_start) = reader(stdout, "stdout", stream_limit);
    let (stderr_rx, stderr_start) = reader(stderr, "stderr", stream_limit);
    let mut stdout = stdout_start.clone().map(Err);
    let mut stderr = stderr_start.clone().map(Err);
    let mut status = None;
    let mut reason = stdout_start.or(stderr_start);
    let mut tree_settled = false;
    loop {
        if reason.is_some() {
            break;
        }
        receive(&stdout_rx, &mut stdout);
        receive(&stderr_rx, &mut stderr);
        if let Some(why) = cancelled() {
            reason = Some(why.to_string());
        } else if started.elapsed() >= timeout {
            reason = Some("listing_deadline".to_string());
        } else if stdout.as_ref().is_some_and(Result::is_err)
            || stderr.as_ref().is_some_and(Result::is_err)
        {
            reason = Some("incomplete_output".to_string());
        }
        if reason.is_some() {
            break;
        }
        match child.try_wait() {
            Ok(Some(exit)) => {
                status = Some(exit);
                tree_settled = true;
                // The wait/settlement observation itself can cross the bound.
                let elapsed = terminal_elapsed(started.elapsed());
                reason = cancelled().map(str::to_string).or_else(|| {
                    (elapsed >= timeout).then(|| "listing_deadline".to_string())
                });
                break;
            }
            Ok(None) => {}
            Err(error) => {
                reason = Some(format!("listing process custody: {error}"));
                break;
            }
        }
        // The generic long-command owner's 100 ms poll would add material
        // overhead to hundreds of short discovery children.
        thread::sleep(Duration::from_millis(1));
    }
    if !tree_settled {
        match child.terminate_tree() {
            Ok(()) => {
                tree_settled = true;
                status = child.try_wait().map_err(|error| error.to_string())?;
            }
            Err(error) => {
                reason = Some(format!("listing cleanup incomplete: {error}"));
            }
        }
    }
    let draining = Instant::now();
    drain_streams(
        &stdout_rx,
        &stderr_rx,
        &mut stdout,
        &mut stderr,
        &mut reason,
        || draining.elapsed(),
    );
    let stdout = stdout.unwrap_or_else(|| Err("listing stdout did not close".to_string()));
    let stderr = stderr.unwrap_or_else(|| Err("listing stderr did not close".to_string()));
    if reason.is_none() && (stdout.is_err() || stderr.is_err()) {
        reason = Some("incomplete_output".to_string());
    }
    Ok(Captured {
        status,
        stdout,
        stderr,
        reason,
        tree_settled,
        duration: started.elapsed(),
    })
}

/// Never involve the process-global line buffer in the bounded relay. A refused
/// relay may leave a worker blocked; the exit path must not flush its tail.
fn stdout_file() -> Result<File, String> {
    std::io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .map(File::from)
        .map_err(|error| format!("duplicate listing stdout: {error}"))
}

fn writer<W: Write + Send + 'static>(
    mut output: W,
    bytes: Vec<u8>,
    name: &'static str,
) -> Result<Receiver<Result<(), String>>, String> {
    let (tx, rx) = mpsc::channel();
    spawn_worker(name, move || {
        let result = (|| {
            #[cfg(test)]
            tests::before_write_control(name)?;
            output.write_all(&bytes)?;
            #[cfg(test)]
            tests::after_write_control(&bytes)?;
            output.flush()
        })()
        .map_err(|error| format!("forward listing output: {error}"));
        let _ = tx.send(result);
    })?;
    Ok(rx)
}

/// The parent reader can itself stop draining its pipes. Keep that relay inside
/// a bound too; returning an error never authorizes an empty/partial inventory.
fn relay<A: Write + Send + 'static, B: Write + Send + 'static>(
    outputs: (A, B),
    streams: (Vec<u8>, Vec<u8>),
    timeout: Duration,
    cancelled: impl Fn() -> Option<&'static str>,
) -> Result<(), String> {
    let stdout = writer(outputs.0, streams.0, "stdout-writer")?;
    let stderr = writer(outputs.1, streams.1, "stderr-writer")?;
    #[cfg(test)]
    tests::before_relay_control(&cancelled)?;
    // A second-start refusal drops the receiver without joining the first
    // writer, which may already be blocked on a non-draining parent.
    relay_writers(&[stdout, stderr], timeout, cancelled)
}

fn relay_writers(
    writers: &[Receiver<Result<(), String>>; 2],
    timeout: Duration,
    cancelled: impl Fn() -> Option<&'static str>,
) -> Result<(), String> {
    let started = Instant::now();
    let mut done = [false, false];
    loop {
        for (index, rx) in writers.iter().enumerate() {
            if done[index] {
                continue;
            }
            match rx.try_recv() {
                Ok(result) => {
                    result?;
                    done[index] = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    return Err("listing output writer disconnected".to_string());
                }
            }
        }
        if let Some(reason) = cancelled() {
            return Err(reason.to_string());
        }
        if started.elapsed() >= timeout {
            return Err("listing_output_deadline".to_string());
        }
        if done.iter().all(|value| *value) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn append_frame(path: &Path, value: &Value) -> Result<(), String> {
    append_frame_with(
        path,
        value,
        |file, bytes| file.write_all(bytes),
        |file, length| file.set_len(length),
    )
}

fn append_frame_with(
    path: &Path,
    value: &Value,
    write: impl FnOnce(&mut File, &[u8]) -> std::io::Result<()>,
    rollback: impl FnOnce(&File, u64) -> std::io::Result<()>,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    if bytes.len() > FRAME_LIMIT {
        return Err("listing evidence frame exceeds its bound".to_string());
    }
    let parent = path.parent().ok_or("listing evidence has no parent")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut file = File::options()
        .append(true)
        .create(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if started.elapsed() < Duration::from_secs(1) => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(error) => return Err(format!("listing evidence lock: {error}")),
        }
    }
    let original_len = file.metadata().map_err(|error| error.to_string())?.len();
    let frame_len = u64::try_from(bytes.len()).map_err(|error| error.to_string())?;
    if original_len + frame_len > REPORT_LIMIT {
        return Err("listing evidence exceeds its bound".to_string());
    }
    if let Err(error) = write(&mut file, &bytes) {
        let message = error.to_string();
        return match rollback(&file, original_len) {
            Ok(()) => Err(message),
            Err(rollback) => Err(format!(
                "{message}; rollback listing report to {original_len} failed: {rollback}"
            )),
        };
    }
    Ok(())
}

fn bounded_error(error: &str) -> String {
    let mut chars = error.chars();
    let mut bounded: String = chars.by_ref().take(512).collect();
    if chars.next().is_some() {
        bounded.push_str(" [truncated]");
    }
    bounded
}

fn record_stream(terminal: &mut Value, name: &str, result: &StreamResult) {
    terminal[format!("{name}_bytes")] = json!(result.as_ref().ok().map(Vec::len));
    terminal[format!("{name}_error")] =
        json!(result.as_ref().err().map(|error| bounded_error(error)));
}

fn record_relay(
    terminal: &mut Value,
    capture_reason: Option<String>,
    result: Result<(), String>,
) -> Option<String> {
    terminal["output_complete"] = json!(result.is_ok());
    terminal["relay_error"] = json!(result.as_ref().err().map(|error| bounded_error(error)));
    capture_reason.or(result.err())
}

fn diagnostic_failure<W: Write + Send + 'static>(message: String, output: W) -> i32 {
    let _ = relay(
        (std::io::sink(), output),
        (Vec::new(), message.into_bytes()),
        RELAY_LIMIT,
        || None,
    );
    125
}

fn evidence_failure<W: Write + Send + 'static>(report: &Path, error: &str, output: W) -> i32 {
    diagnostic_failure(
        format!("listing evidence {}: {error}\n", report.display()),
        output,
    )
}

fn exit_code(status: Option<ExitStatus>, reason: Option<&str>) -> i32 {
    match reason {
        Some("listing_deadline" | "listing_output_deadline") => 124,
        Some("interrupted") => 130,
        Some("terminated" | "parent_exited") => 143,
        Some(_) => 125,
        None => status.map_or(125, |exit| {
            exit.code()
                .or_else(|| exit.signal().map(|signal| 128 + signal))
                .unwrap_or(125)
        }),
    }
}

/// The dedicated CLI invocation exits immediately after this returns: a blocked
/// relay thread cannot keep it alive or cause main to print into the same pipe.
pub(crate) fn run(args: &[String]) -> i32 {
    let context = match Context::parse(args, |name| std::env::var(name).ok()) {
        Ok(context) => context,
        Err(error) => {
            return diagnostic_failure(format!("listing context: {error}\n"), std::io::stderr());
        }
    };
    let output = match stdout_file() {
        Ok(output) => output,
        Err(error) => return diagnostic_failure(format!("{error}\n"), std::io::stderr()),
    };
    let cancellation = match Cancellation::install() {
        Ok(cancellation) => cancellation,
        Err(error) => {
            return diagnostic_failure(
                format!("listing cancellation: {error}\n"),
                std::io::stderr(),
            );
        }
    };
    let report = context.report_path();
    if let Err(error) = append_frame(&report, &context.frame("started")) {
        return evidence_failure(&report, &error, std::io::stderr());
    }
    let mut command = Command::new(&context.argv[0]);
    command.args(&context.argv[1..]);
    let captured = capture(command, LIST_LIMIT, STREAM_LIMIT, || cancellation.reason());
    let mut terminal = context.frame("finished");
    let code = match captured {
        Ok(captured) => {
            terminal["child_exit"] = json!(captured.status.and_then(|exit| exit.code()));
            terminal["child_signal"] = json!(captured.status.and_then(|exit| exit.signal()));
            terminal["tree_settled"] = json!(captured.tree_settled);
            terminal["capture_ms"] = json!(captured.duration.as_millis());
            record_stream(&mut terminal, "stdout", &captured.stdout);
            record_stream(&mut terminal, "stderr", &captured.stderr);
            let mut reason = captured.reason;
            terminal["output_complete"] = json!(false);
            terminal["relay_error"] = Value::Null;
            if let (Ok(stdout), Ok(stderr)) = (captured.stdout, captured.stderr) {
                let forwarded = relay(
                    (output, std::io::stderr()),
                    (stdout, stderr),
                    RELAY_LIMIT,
                    || cancellation.reason(),
                );
                reason = record_relay(&mut terminal, reason, forwarded);
            }
            terminal["reason"] = json!(reason.as_deref());
            exit_code(captured.status, reason.as_deref())
        }
        Err(error) => {
            terminal["reason"] = json!(error);
            terminal["tree_settled"] = json!(false);
            terminal["output_complete"] = json!(false);
            125
        }
    };
    terminal["wrapper_exit"] = json!(code);
    if let Err(error) = append_frame(&report, &terminal) {
        return evidence_failure(&report, &error, std::io::stderr());
    }
    code
}

#[cfg(test)]
mod tests;
