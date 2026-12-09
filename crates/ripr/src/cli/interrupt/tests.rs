#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::{
    InterruptFlags, SignalRegistration, check, install_server_interrupts, server_interrupt_flag,
    settle_server_attempt,
};
use crate::cli::CommandError;
use std::io::{Read, Seek};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const CHILD_CASE: &str = "RIPR_SIGINT_TEST_CHILD";
const CHILD_TIMEOUT: Duration = Duration::from_secs(30);
const OUTPUT_LIMIT: u64 = 32 * 1024;

// Drop intentionally retains an armed process-wide handler. A mutex cannot
// protect a later signal from it: register/drop/raise only in fresh children.
fn in_child(case: &str) -> Result<bool, String> {
    match std::env::var_os(CHILD_CASE) {
        None => Ok(false),
        Some(value) if value == case => Ok(true),
        Some(value) => Err(format!(
            "signal child identity mismatch: {value:?} != {case}"
        )),
    }
}

fn mark(case: &str, stage: &str) {
    // Identity comes from the executing scenario, never the requested env.
    println!("\n[interrupt-child] {case} {stage}");
}

struct ChildResult {
    status: ExitStatus,
    timed_out: bool,
    output: String,
}

impl ChildResult {
    fn require(&self, case: &str, stage: &str, signal: Option<i32>) -> Result<(), String> {
        let marker = format!("[interrupt-child] {case} {stage}");
        if self.timed_out
            || !self.output.lines().any(|line| line == marker)
            || self.status.signal() != signal
            || (signal.is_none() && !self.status.success())
        {
            return Err(format!(
                "signal child {case}: status={}, timed_out={}, missing/wrong stage {stage}: {}",
                self.status, self.timed_out, self.output
            ));
        }
        Ok(())
    }
}

fn poll_child(child: &mut Child, timeout: Duration) -> Result<Option<ExitStatus>, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn stop_child(child: &mut Child) -> Result<ExitStatus, String> {
    let kill_error = child.kill().err();
    let status = poll_child(child, Duration::from_secs(5)).map_err(|error| {
        format!(
            "child {} reap poll failed: {error}; kill error: {kill_error:?}",
            child.id()
        )
    })?;
    let Some(status) = status else {
        return Err(format!(
            "child {} not reaped after bounded kill; kill error: {kill_error:?}",
            child.id()
        ));
    };
    if let Some(error) = kill_error {
        // Exit may race kill. Record the error and actual reaping outcome.
        eprintln!(
            "child {} kill returned {error}; reaped {status}",
            child.id()
        );
    }
    Ok(status)
}

fn run_isolated(case: &str, filter: &str, timeout: Duration) -> Result<ChildResult, String> {
    run_isolated_with_launcher(case, filter, timeout, None)
}

fn run_isolated_with_launcher(
    case: &str,
    filter: &str,
    timeout: Duration,
    launcher: Option<&str>,
) -> Result<ChildResult, String> {
    use std::sync::atomic::AtomicU64;
    static NEXT_LOG: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::temp_dir();
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let path = directory.join(format!(
        "ripr-sigint-{}-{epoch}-{}.log",
        std::process::id(),
        NEXT_LOG.fetch_add(1, Ordering::Relaxed)
    ));
    let mut log = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    // Regular-file capture avoids pipe-drain waits, even after an adverse
    // child exit. Reads below have a byte cap. Retain the log for diagnosis.
    let stdout = log.try_clone().map_err(|error| error.to_string())?;
    let stderr = log.try_clone().map_err(|error| error.to_string())?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    // libtest paths omit the crate-name segment of module_path!().
    let module = module_path!();
    let module = module.split_once("::").map_or(module, |(_, rest)| rest);
    let mut command = if let Some(script) = launcher {
        let mut command = std::process::Command::new("sh");
        // The script is a test-authored literal. Pass the executable and
        // libtest arguments separately so paths never become shell source.
        command.args(["-c", script]).arg(executable);
        command
    } else {
        std::process::Command::new(executable)
    };
    let mut child = command
        .arg(format!("{module}::{filter}"))
        .args(["--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_CASE, case)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(|error| error.to_string())?;
    // Once spawned, every return first establishes terminal/reaped state or
    // reports the exact unsettled PID. Neither polling nor cleanup blocks.
    let (status, timed_out) = match poll_child(&mut child, timeout) {
        Ok(Some(status)) => (status, false),
        Ok(None) => (stop_child(&mut child)?, true),
        Err(error) => {
            let cleanup = stop_child(&mut child);
            return Err(format!(
                "child {} poll failed: {error}; cleanup: {cleanup:?}; log {}",
                child.id(),
                path.display()
            ));
        }
    };
    log.rewind().map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    log.take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return Err(format!(
            "signal child output exceeds {OUTPUT_LIMIT} bytes: {}",
            path.display()
        ));
    }
    Ok(ChildResult {
        status,
        timed_out,
        output: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

fn flags() -> (InterruptFlags, Arc<AtomicBool>, Arc<AtomicBool>) {
    let interrupted = Arc::new(AtomicBool::new(false));
    let native = Arc::new(AtomicBool::new(false));
    (
        (Arc::clone(&interrupted), Arc::clone(&native)),
        interrupted,
        native,
    )
}

#[test]
fn check_help_completes_without_interruption() {
    let result = check(&["--help".to_string()]);
    assert_eq!(result, Ok(()));
}

#[test]
fn check_unknown_flag_is_failure_not_interruption() -> Result<(), String> {
    // Positive control: the same entry accepts a valid request.
    assert_eq!(check(&["--help".to_string()]), Ok(()));
    let Err(error) = check(&["--definitely-not-a-flag".to_string()]) else {
        return Err("unknown flag must fail closed".to_string());
    };
    assert!(matches!(error, CommandError::Failure(_)), "{error:?}");
    assert_eq!(error.exit_code(), 2);
    assert!(
        error.message().contains("--definitely-not-a-flag"),
        "{error:?}"
    );
    Ok(())
}

#[test]
fn registration_leaves_flags_clear_until_drop_arms_native_termination() -> Result<(), String> {
    const CASE: &str = "registration_leaves_flags_clear_until_drop_arms_native_termination";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(CASE, "drop-observed", None);
    }
    let (pair, interrupted, native) = flags();
    let registration = SignalRegistration::create(pair)?;
    assert!(!interrupted.load(Ordering::SeqCst));
    assert!(
        !native.load(Ordering::SeqCst),
        "native termination must stay disarmed while analysis settles"
    );
    drop(registration);
    assert!(
        native.load(Ordering::SeqCst),
        "dropping the registration must arm native termination"
    );
    assert!(!interrupted.load(Ordering::SeqCst));
    mark(CASE, "drop-observed");
    Ok(())
}

#[test]
fn first_sigint_requests_cancellation_then_arms_native_termination() -> Result<(), String> {
    const CASE: &str = "first_sigint_requests_cancellation_then_arms_native_termination";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(
            CASE,
            "first-signal-observed",
            None,
        );
    }
    let (pair, interrupted, native) = flags();
    let registration = SignalRegistration::create(pair)?;
    // Construction: nothing is requested or armed before the signal.
    assert!(!interrupted.load(Ordering::SeqCst));
    assert!(!native.load(Ordering::SeqCst));
    signal_hook::low_level::raise(signal_hook::consts::SIGINT)
        .map_err(|error| error.to_string())?;
    assert!(
        interrupted.load(Ordering::SeqCst),
        "first SIGINT must request cooperative cancellation"
    );
    assert!(
        native.load(Ordering::SeqCst),
        "first SIGINT must arm native termination for a repeated signal"
    );
    mark(CASE, "first-signal-observed");
    drop(registration);
    Ok(())
}

#[test]
fn repeated_sigint_after_arm_takes_native_death() -> Result<(), String> {
    const CASE: &str = "repeated_sigint_after_arm_takes_native_death";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(
            CASE,
            "first-signal-observed",
            Some(signal_hook::consts::SIGINT),
        );
    }
    let (pair, interrupted, native) = flags();
    let _registration = SignalRegistration::create(pair)?;
    assert!(!interrupted.load(Ordering::SeqCst));
    assert!(!native.load(Ordering::SeqCst));
    signal_hook::low_level::raise(signal_hook::consts::SIGINT)
        .map_err(|error| error.to_string())?;
    assert!(interrupted.load(Ordering::SeqCst));
    assert!(native.load(Ordering::SeqCst));
    mark(CASE, "first-signal-observed");
    signal_hook::low_level::raise(signal_hook::consts::SIGINT)
        .map_err(|error| error.to_string())?;
    Err("repeated SIGINT unexpectedly returned".to_string())
}

#[test]
fn sigint_after_drop_takes_native_death() -> Result<(), String> {
    const CASE: &str = "sigint_after_drop_takes_native_death";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(
            CASE,
            "drop-observed",
            Some(signal_hook::consts::SIGINT),
        );
    }
    let (pair, interrupted, native) = flags();
    let registration = SignalRegistration::create(pair)?;
    assert!(!interrupted.load(Ordering::SeqCst));
    assert!(!native.load(Ordering::SeqCst));
    drop(registration);
    assert!(!interrupted.load(Ordering::SeqCst));
    assert!(native.load(Ordering::SeqCst));
    mark(CASE, "drop-observed");
    signal_hook::low_level::raise(signal_hook::consts::SIGINT)
        .map_err(|error| error.to_string())?;
    Err("SIGINT after Drop unexpectedly returned".to_string())
}

#[test]
fn isolated_children_reject_wrong_or_empty_selection() -> Result<(), String> {
    const CASE: &str = "first_sigint_requests_cancellation_then_arms_native_termination";
    let empty = run_isolated(CASE, "no_such_signal_test", CHILD_TIMEOUT)?;
    assert!(empty.status.success());
    assert!(empty.require(CASE, "first-signal-observed", None).is_err());
    let wrong = run_isolated(
        CASE,
        "registration_leaves_flags_clear_until_drop_arms_native_termination",
        CHILD_TIMEOUT,
    )?;
    assert!(!wrong.status.success());
    assert!(wrong.output.contains("signal child identity mismatch"));
    assert!(wrong.require(CASE, "first-signal-observed", None).is_err());
    Ok(())
}

#[test]
fn isolated_child_failure_is_reported() -> Result<(), String> {
    const CASE: &str = "isolated_child_failure_is_reported";
    if in_child(CASE)? {
        mark(CASE, "started");
        return Err("controlled child failure".to_string());
    }
    let child = run_isolated(CASE, CASE, CHILD_TIMEOUT)?;
    assert!(!child.status.success());
    assert!(child.output.contains("controlled child failure"));
    assert!(child.require(CASE, "started", None).is_err());
    Ok(())
}

#[test]
fn isolated_child_signal_before_checkpoint_is_rejected() -> Result<(), String> {
    const CASE: &str = "isolated_child_signal_before_checkpoint_is_rejected";
    if in_child(CASE)? {
        mark(CASE, "started");
        // A bare `raise` is a no-op when the test process was started with
        // SIGINT ignored or blocked (`nohup`, a detached background job,
        // some CI and IDE runners), because both are inherited through
        // spawn and exec (#12875). The default-handler emulation restores
        // the default action, unblocks the signal and then raises it, so
        // the child dies by SIGINT whatever it inherited.
        signal_hook::low_level::emulate_default_handler(signal_hook::consts::SIGINT)
            .map_err(|error| error.to_string())?;
        return Err("unregistered SIGINT unexpectedly returned".to_string());
    }
    let child = run_isolated(CASE, CASE, CHILD_TIMEOUT)?;
    assert_eq!(child.status.signal(), Some(signal_hook::consts::SIGINT));
    child.require(CASE, "started", Some(signal_hook::consts::SIGINT))?;
    assert!(
        child
            .require(
                CASE,
                "first-signal-observed",
                Some(signal_hook::consts::SIGINT)
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn isolated_child_inherited_ignored_sigint_takes_native_death() -> Result<(), String> {
    // Reuse the retained child body so reverting its default-handler
    // emulation to a bare raise makes this regression fail (#12887).
    const CASE: &str = "isolated_child_signal_before_checkpoint_is_rejected";
    let child = run_isolated_with_launcher(
        CASE,
        CASE,
        CHILD_TIMEOUT,
        Some(r#"trap "" INT; exec "$0" "$@""#),
    )?;
    child.require(CASE, "started", Some(signal_hook::consts::SIGINT))
}

#[test]
fn isolated_child_timeout_is_killed_and_reaped() -> Result<(), String> {
    const CASE: &str = "isolated_child_timeout_is_killed_and_reaped";
    if in_child(CASE)? {
        mark(CASE, "started");
        loop {
            std::thread::park();
        }
    }
    let child = run_isolated(CASE, CASE, Duration::from_secs(2))?;
    assert!(child.timed_out);
    assert_eq!(child.status.signal(), Some(signal_hook::consts::SIGKILL));
    assert!(
        child
            .output
            .contains(&format!("[interrupt-child] {CASE} started"))
    );
    assert!(child.require(CASE, "started", None).is_err());
    Ok(())
}

#[test]
fn isolated_child_output_is_capped() -> Result<(), String> {
    const CASE: &str = "isolated_child_output_is_capped";
    if in_child(CASE)? {
        println!("{}", "x".repeat(OUTPUT_LIMIT as usize + 1));
        return Ok(());
    }
    let error = match run_isolated(CASE, CASE, CHILD_TIMEOUT) {
        Ok(_) => return Err("oversized child output was accepted".to_string()),
        Err(error) => error,
    };
    assert!(error.contains("signal child output exceeds"), "{error}");
    Ok(())
}

#[test]
fn first_sigterm_requests_cancellation_then_arms_native_termination() -> Result<(), String> {
    const CASE: &str = "first_sigterm_requests_cancellation_then_arms_native_termination";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(
            CASE,
            "first-signal-observed",
            None,
        );
    }
    install_server_interrupts()?;
    let flag = server_interrupt_flag().ok_or_else(|| "server flag missing".to_string())?;
    assert!(!flag.load(Ordering::SeqCst));
    signal_hook::low_level::raise(signal_hook::consts::SIGTERM)
        .map_err(|error| error.to_string())?;
    assert!(flag.load(Ordering::SeqCst));
    mark(CASE, "first-signal-observed");
    Ok(())
}

#[test]
fn sigint_and_sigterm_share_server_interrupt_state() -> Result<(), String> {
    const CASE: &str = "sigint_and_sigterm_share_server_interrupt_state";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(
            CASE,
            "first-signal-observed",
            Some(signal_hook::consts::SIGINT),
        );
    }
    install_server_interrupts()?;
    let flag = server_interrupt_flag().ok_or_else(|| "server flag missing".to_string())?;
    assert!(!flag.load(Ordering::SeqCst));
    signal_hook::low_level::raise(signal_hook::consts::SIGTERM)
        .map_err(|error| error.to_string())?;
    assert!(flag.load(Ordering::SeqCst));
    mark(CASE, "first-signal-observed");
    signal_hook::low_level::raise(signal_hook::consts::SIGINT)
        .map_err(|error| error.to_string())?;
    Err("mixed server signal repeat unexpectedly returned".to_string())
}

#[test]
fn repeated_server_sigterm_takes_native_death() -> Result<(), String> {
    const CASE: &str = "repeated_server_sigterm_takes_native_death";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(
            CASE,
            "first-signal-observed",
            Some(signal_hook::consts::SIGTERM),
        );
    }
    install_server_interrupts()?;
    let flag = server_interrupt_flag().ok_or_else(|| "server flag missing".to_string())?;
    assert!(!flag.load(Ordering::SeqCst));
    signal_hook::low_level::raise(signal_hook::consts::SIGTERM)
        .map_err(|error| error.to_string())?;
    assert!(flag.load(Ordering::SeqCst));
    mark(CASE, "first-signal-observed");
    signal_hook::low_level::raise(signal_hook::consts::SIGTERM)
        .map_err(|error| error.to_string())?;
    Err("server SIGTERM repeat unexpectedly returned".to_string())
}

#[test]
fn server_interrupt_install_is_idempotent_and_exposes_flags() -> Result<(), String> {
    const CASE: &str = "server_interrupt_install_is_idempotent_and_exposes_flags";
    if !in_child(CASE)? {
        return run_isolated(CASE, CASE, CHILD_TIMEOUT)?.require(
            CASE,
            "reset-cycles-observed",
            None,
        );
    }
    let barrier = std::sync::Barrier::new(8);
    let installed = std::thread::scope(|scope| {
        let workers = (0..8)
            .map(|_| {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    install_server_interrupts()?;
                    server_interrupt_flag().ok_or_else(|| "server flag missing".to_string())
                })
            })
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_join| "server installer failed".to_string())?
            })
            .collect::<Result<Vec<_>, String>>()
    })?;
    let flag = server_interrupt_flag().ok_or_else(|| "server flag missing".to_string())?;
    assert!(
        installed
            .iter()
            .all(|observed| Arc::ptr_eq(observed, &flag))
    );
    for signal in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGTERM,
    ] {
        assert!(!flag.load(Ordering::SeqCst));
        signal_hook::low_level::raise(signal).map_err(|error| error.to_string())?;
        assert!(flag.load(Ordering::SeqCst));
        assert_eq!(
            settle_server_attempt(&flag, Ok(7), || "cancelled"),
            Err("cancelled")
        );
        assert!(!flag.load(Ordering::SeqCst));
        assert_eq!(settle_server_attempt(&flag, Ok(7), || "cancelled"), Ok(7));
    }
    mark(CASE, "reset-cycles-observed");
    Ok(())
}

#[test]
fn terminal_signal_exchange_preserves_late_and_next_attempts() {
    let flag = AtomicBool::new(false);
    // The producer already returned success when a late signal arrives.
    let result = Ok(7);
    flag.store(true, Ordering::SeqCst);
    let settled = settle_server_attempt(&flag, result, || {
        // A signal after the exchange belongs to the next attempt. No
        // second reset may erase it while this failure is constructed.
        flag.store(true, Ordering::SeqCst);
        "cancelled"
    });
    assert_eq!(settled, Err("cancelled"));
    assert!(flag.load(Ordering::SeqCst));
    assert_eq!(
        settle_server_attempt(&flag, Ok(9), || "cancelled"),
        Err("cancelled")
    );
    assert!(!flag.load(Ordering::SeqCst));
    assert_eq!(settle_server_attempt(&flag, Ok(11), || "cancelled"), Ok(11));
    flag.store(true, Ordering::SeqCst);
    assert_eq!(
        settle_server_attempt::<(), _>(&flag, Err("config_invalid"), || "cancelled"),
        Err("config_invalid")
    );
    assert!(!flag.load(Ordering::SeqCst));
}
