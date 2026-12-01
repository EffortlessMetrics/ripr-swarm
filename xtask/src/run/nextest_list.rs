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
    mut command: Command,
    timeout: Duration,
    stream_limit: usize,
    cancelled: impl Fn() -> Option<&'static str>,
) -> Result<Captured, String> {
    let started = Instant::now();
    if let Some(reason) = cancelled() {
        return Err(reason.to_string());
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    // Preserve Nextest's original cwd, stdin and inherited child environment.
    let mut child = OwnedProcess::spawn_isolated(command)
        .map_err(|error| format!("spawn native listing: {error}"))?;
    let stdout = child.stdout_pipe().take().ok_or("missing listing stdout")?;
    let stderr = child.stderr_pipe().take().ok_or("missing listing stderr")?;
    let (_stdout_thread, stdout_rx) =
        super::spawn_byte_reader_channel(stdout, Some(("stdout", stream_limit)));
    let (_stderr_thread, stderr_rx) =
        super::spawn_byte_reader_channel(stderr, Some(("stderr", stream_limit)));
    let mut stdout = None;
    let mut stderr = None;
    let mut status = None;
    let mut reason = None;
    let mut tree_settled = false;
    loop {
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
) -> Receiver<Result<(), String>> {
    let (tx, rx) = mpsc::channel();
    let _worker = thread::spawn(move || {
        let result = output
            .write_all(&bytes)
            .and_then(|()| {
                #[cfg(test)]
                tests::after_write_control(&bytes)?;
                output.flush()
            })
            .map_err(|error| format!("forward listing output: {error}"));
        let _ = tx.send(result);
    });
    rx
}

/// The parent reader can itself stop draining its pipes. Keep that relay inside
/// a bound too; returning an error never authorizes an empty/partial inventory.
fn relay<A: Write + Send + 'static, B: Write + Send + 'static>(
    outputs: (A, B),
    streams: (Vec<u8>, Vec<u8>),
    timeout: Duration,
    cancelled: impl Fn() -> Option<&'static str>,
) -> Result<(), String> {
    relay_writers(
        &[writer(outputs.0, streams.0), writer(outputs.1, streams.1)],
        timeout,
        cancelled,
    )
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
    if file.metadata().map_err(|error| error.to_string())?.len()
        + u64::try_from(bytes.len()).map_err(|error| error.to_string())?
        > REPORT_LIMIT
    {
        return Err("listing evidence exceeds its bound".to_string());
    }
    file.write_all(&bytes).map_err(|error| error.to_string())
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
        Err(_) => return 125,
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
            terminal["stdout_bytes"] = json!(captured.stdout.as_ref().ok().map(Vec::len));
            terminal["stderr_bytes"] = json!(captured.stderr.as_ref().ok().map(Vec::len));
            let mut reason = captured.reason;
            let mut forwarded = false;
            if let (Ok(stdout), Ok(stderr)) = (captured.stdout, captured.stderr) {
                match relay(
                    (output, std::io::stderr()),
                    (stdout, stderr),
                    RELAY_LIMIT,
                    || cancellation.reason(),
                ) {
                    Ok(()) => forwarded = true,
                    Err(error) => reason = Some(error),
                }
            }
            terminal["output_complete"] = json!(forwarded);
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
