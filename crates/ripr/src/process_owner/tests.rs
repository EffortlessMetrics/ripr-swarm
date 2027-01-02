#![cfg(not(ripr_lib_test_skip = "process_owner"))]
use super::*;

#[cfg(target_os = "linux")]
fn refusal_diagnostic<T, E: std::fmt::Display>(result: Result<T, E>) -> Result<String, String> {
    result
        .err()
        .map(|error| error.to_string())
        .ok_or_else(|| "expected a diagnostic refusal, but the operation succeeded".to_string())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_group_observer_requires_terminal_single_thread_members() -> Result<(), String> {
    let stat = |state: &str, group: u32, threads: u32| {
        format!("42 (name with ) spaces) {state} 1 {group} 0 0 0 0 0 0 0 0 0 0 0 0 0 0 {threads}")
    };
    for state in ["R", "S", "D", "T", "I"] {
        assert!(!linux_stat_group_is_quiescent(stat(state, 42, 1), 42).map_err(|e| e.to_string())?);
    }
    assert!(linux_stat_group_is_quiescent(stat("Z", 42, 1), 42).map_err(|e| e.to_string())?);
    assert!(linux_stat_group_is_quiescent(stat("X", 42, 1), 42).map_err(|e| e.to_string())?);
    assert!(!linux_stat_group_is_quiescent(stat("Z", 42, 2), 42).map_err(|e| e.to_string())?);
    assert!(linux_stat_group_is_quiescent(stat("R", 43, 1), 42).map_err(|e| e.to_string())?);
    assert!(!refusal_diagnostic(linux_stat_group_is_quiescent("malformed", 42))?.is_empty());
    assert!(
        !refusal_diagnostic(linux_stat_group_is_quiescent("42 (sleep) Z 1 42", 42))?.is_empty()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_stat_unavailable_group_is_pending_even_for_terminal_state() -> Result<(), String> {
    // The kernel initializes pgid=-1/num_threads=0 before attempting
    // lock_task_sighand; state is sampled independently of that lock.
    for state in ["R", "X", "Z"] {
        let stat = format!("42 (name with ) spaces) {state} 1 -1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0");
        let settled = linux_stat_group_is_quiescent(stat, 42).map_err(|error| {
            format!("valid unavailable pgrp must remain pending, not error: {error}")
        })?;
        assert!(!settled, "unknown group membership must remain pending");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_stat_unknown_group_does_not_accept_other_malformed_groups() -> Result<(), String> {
    for group in ["-2", "invalid", "4294967296"] {
        let stat = format!("42 (worker) X 1 {group} 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0");
        assert!(!refusal_diagnostic(linux_stat_group_is_quiescent(stat, 42))?.is_empty());
    }
    let unrelated = "43 (worker) R 1 43 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1";
    assert!(
        linux_stat_group_is_quiescent(unrelated, 42).map_err(|error| error.to_string())?,
        "known unrelated positive group remains outside the owned group"
    );
    Ok(())
}

use std::io::Read;
use std::process::Stdio;

/// #9375: the console-free spawn keeps Job Object ownership and adds the
/// no-window hook. Dropping either registration fails here; the console
/// state of a real child is not observed by this test.
#[cfg(windows)]
#[test]
fn spawn_without_console_registers_job_object_and_no_window_hook() {
    let wrapped = no_console_wrap(Command::new("git"));
    assert!(
        wrapped.has_wrap::<JobObject>(),
        "Job Object ownership must stay"
    );
    assert!(
        wrapped.has_wrap::<NoConsoleWindow>(),
        "the CREATE_NO_WINDOW hook must be registered"
    );
}

/// #9375: the hook replaces `JobObject`'s flags, so it must keep
/// `CREATE_SUSPENDED` (0x4) for assign-before-resume, not only add
/// `CREATE_NO_WINDOW` (0x0800_0000).
#[cfg(windows)]
#[test]
fn no_console_creation_flags_keep_the_suspended_spawn() {
    let flags = NO_CONSOLE_SUSPENDED_CREATION_FLAGS;
    assert_eq!(flags & 0x0800_0000, 0x0800_0000, "CREATE_NO_WINDOW");
    assert_eq!(flags & 0x0000_0004, 0x0000_0004, "CREATE_SUSPENDED");
}

fn platform_sleep_command(seconds: u32) -> Command {
    #[cfg(windows)]
    {
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-Command",
            &format!("Start-Sleep -Seconds {seconds}"),
        ]);
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("sleep");
        command.arg(seconds.to_string());
        command
    }
}

/// Force-stop test-owned processes by PID. An already-exited PID is a
/// silent no-op (`-ErrorAction SilentlyContinue`), so one gone survivor
/// does not keep the others running.
#[cfg(windows)]
fn stop_processes_on_windows(pids: &[u32]) {
    if pids.is_empty() {
        return;
    }
    let ids = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let _ = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("Stop-Process -Id {ids} -Force -ErrorAction SilentlyContinue"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
fn alive_on_windows(pid: u32) -> bool {
    #[cfg(windows)]
    {
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ exit 0 }} else {{ exit 1 }}"
                ),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// #9564: the bind runs its action once per slot and every caller sees
/// that first outcome, so a failed assignment is neither retried nor
/// replaced by a second job. Negative experiment: calling `bind` on every
/// invocation (no `OnceLock`) makes the counter 2 and fails the assertion.
#[test]
fn bind_once_runs_the_action_once_and_replays_its_outcome() {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = AtomicUsize::new(0);
    let slot: OnceLock<Result<(), String>> = OnceLock::new();
    let first = bind_once(&slot, || {
        calls.fetch_add(1, Ordering::SeqCst);
        Err("nested job refused".to_string())
    });
    let second = bind_once(&slot, || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    assert_eq!(first, Err("nested job refused".to_string()));
    assert_eq!(second, first, "a later call must replay the first outcome");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// Off Windows there is nothing to bind: the call is an `Ok` no-op, and
/// repeated calls stay `Ok` (Unix containment is configured per spawn).
#[cfg(not(windows))]
#[test]
fn bind_process_lifetime_is_an_idempotent_no_op_off_windows() {
    assert_eq!(bind_process_lifetime(), Ok(()));
    assert_eq!(bind_process_lifetime(), Ok(()));
}

/// Environment names of the re-exec'd hard-kill helper (#9564).
#[cfg(windows)]
const KILL_HELPER_MODE_ENV: &str = "RIPR_OWNER_KILL_HELPER_MODE";
#[cfg(windows)]
const KILL_HELPER_MARKER_ENV: &str = "RIPR_OWNER_KILL_HELPER_MARKER";

/// Helper entry, executed only in a process re-exec'd by
/// `force_terminated_owner_ends_descendants_only_when_bound`; a plain test run
/// returns immediately. It plays the owner: optionally binds its lifetime,
/// spawns an `OwnedProcess` whose primary starts a long-lived descendant
/// and records the descendant PID, then idles until the test hard-kills it.
#[cfg(windows)]
#[test]
fn hard_kill_helper_owner_entry() -> Result<(), String> {
    let Ok(mode) = std::env::var(KILL_HELPER_MODE_ENV) else {
        return Ok(());
    };
    let marker = std::env::var(KILL_HELPER_MARKER_ENV)
        .map_err(|err| format!("helper marker path: {err}"))?;
    if mode == "bind" {
        bind_process_lifetime()?;
    }
    let marker = marker.replace('\'', "''");
    let mut command = Command::new("powershell");
    // The primary records its own PID first (`{marker}.primary`) so the
    // unbound control can end it too; the descendant marker is the
    // readiness signal and is written last.
    command.args([
        "-NoProfile",
        "-Command",
        &format!(
            "Set-Content -LiteralPath '{marker}.primary' -Value $PID; \
                 $p = Start-Process -FilePath powershell -ArgumentList @('-NoProfile','-Command','Start-Sleep -Seconds 40') -NoNewWindow -PassThru; \
                 Set-Content -LiteralPath '{marker}' -Value $p.Id; Start-Sleep -Seconds 40"
        ),
    ]);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    let _owned = OwnedProcess::spawn(command).map_err(|err| format!("helper spawn: {err}"))?;
    std::thread::sleep(Duration::from_mins(2));
    Ok(())
}

/// Re-exec this test binary as the helper owner in `mode`, wait until its
/// descendant is demonstrably alive, then hard-kill the helper with
/// `TerminateProcess` (std `Child::kill`), so no `Drop` can run.
/// Returns the descendant PID and the owned primary's PID, so the unbound
/// control can end both survivors.
#[cfg(windows)]
fn hard_kill_helper_owner(mode: &str) -> Result<(u32, u32), String> {
    /// End the helper and any survivor PIDs already learned, so a setup
    /// failure leaves nothing holding the harness's inherited pipe (#12223).
    fn abandon(helper: &mut std::process::Child, survivors: &[u32]) {
        let _ = helper.kill();
        let _ = helper.wait();
        stop_processes_on_windows(survivors);
    }
    let marker_path = std::env::temp_dir().join(format!(
        "ripr-owner-hardkill-{mode}-{}.pid",
        std::process::id()
    ));
    let primary_path = std::path::PathBuf::from(format!("{}.primary", marker_path.display()));
    let _ = std::fs::remove_file(&marker_path);
    let _ = std::fs::remove_file(&primary_path);
    let exe = std::env::current_exe().map_err(|err| format!("current_exe: {err}"))?;
    let mut helper = Command::new(exe)
        .args([
            "--exact",
            "process_owner::tests::hard_kill_helper_owner_entry",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(KILL_HELPER_MODE_ENV, mode)
        .env(KILL_HELPER_MARKER_ENV, &marker_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("spawn helper owner: {err}"))?;
    let descendant_pid = match wait_for_descendant_marker(&marker_path) {
        Ok(pid) => pid,
        Err(err) => {
            // No descendant PID was learned; the primary marker is written
            // first, so it may still name a survivor.
            let primary = std::fs::read_to_string(&primary_path)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok());
            abandon(&mut helper, primary.as_slice());
            let _ = std::fs::remove_file(&primary_path);
            return Err(err);
        }
    };
    let _ = std::fs::remove_file(&marker_path);
    let primary_pid = std::fs::read_to_string(&primary_path)
        .map_err(|err| format!("read primary PID marker: {err}"))
        .and_then(|text| {
            text.trim()
                .parse::<u32>()
                .map_err(|err| format!("primary PID marker {:?}: {err}", text.trim()))
        });
    let _ = std::fs::remove_file(&primary_path);
    let primary_pid = match primary_pid {
        Ok(pid) => pid,
        Err(err) => {
            abandon(&mut helper, &[descendant_pid]);
            return Err(err);
        }
    };
    if !alive_on_windows(descendant_pid) {
        abandon(&mut helper, &[descendant_pid, primary_pid]);
        return Err(format!(
            "setup failure: descendant {descendant_pid} was not alive before the owner was terminated"
        ));
    }
    if let Err(err) = helper.kill() {
        abandon(&mut helper, &[descendant_pid, primary_pid]);
        return Err(format!("hard-kill helper owner: {err}"));
    }
    if let Err(err) = helper.wait() {
        stop_processes_on_windows(&[descendant_pid, primary_pid]);
        return Err(format!("reap helper owner: {err}"));
    }
    Ok((descendant_pid, primary_pid))
}

/// #9564 / #9323 F2: a force-terminated owner must not leak descendants once it
/// has called `bind_process_lifetime`, and the same owner without the bind
/// does leak, which proves the helper really bypasses `Drop` and the
/// assertion can fail. Native Windows only; proved by the advisory lane's
/// `process_owner::tests::force_terminated_owner_ends_descendants_only_when_bound`.
#[cfg(windows)]
#[test]
fn force_terminated_owner_ends_descendants_only_when_bound() -> Result<(), String> {
    // Control: an unbound owner's descendant survives the hard kill.
    let (leaked_pid, leaked_primary_pid) = hard_kill_helper_owner("nobind")?;
    std::thread::sleep(Duration::from_secs(3));
    let leaked = alive_on_windows(leaked_pid);
    // Clean both of the control's survivors before asserting so a failure
    // leaks nothing. The unbound owned primary outlives the hard kill too,
    // and left running it holds the harness's inherited output pipe for
    // its remaining 40 s, which nextest reports as LEAK.
    stop_processes_on_windows(&[leaked_pid, leaked_primary_pid]);
    if !leaked {
        return Err(format!(
            "control invalid: descendant {leaked_pid} of an unbound force-terminated owner did not survive, so the bound cell proves nothing"
        ));
    }
    // Subject: a bound owner's descendant ends with it.
    let (bound_pid, _bound_primary_pid) = hard_kill_helper_owner("bind")?;
    assert_descendant_terminated(bound_pid, "hard kill of a kill-on-close-bound owner")
}

/// #5348: the child-exit poll starts at 1 ms and doubles to the 50 ms
/// ceiling. Negative experiment: a constant 50 ms schedule (the
/// pre-#5348 `WAIT_POLL_INTERVAL`) fails the first-delay assertion.
#[test]
fn poll_backoff_starts_at_one_millisecond_and_caps_at_the_ceiling() {
    let mut backoff = PollBackoff::new();
    let delays: Vec<Duration> = (0..10).map(|_| backoff.next_delay()).collect();
    assert_eq!(delays[0], Duration::from_millis(1));
    assert_eq!(
        &delays[..6],
        &[1, 2, 4, 8, 16, 32].map(Duration::from_millis),
        "schedule must double from 1 ms"
    );
    assert!(
        delays[6..]
            .iter()
            .all(|delay| *delay == POLL_BACKOFF_CEILING)
    );
}

/// Deadline clamping is asserted on the computed delay, not wall-clock sleep
/// (see #10592).
#[test]
fn poll_backoff_clamped_delay_respects_deadline() {
    let now = Instant::now();

    let mut past_deadline = PollBackoff::new();
    for _ in 0..8 {
        let _ = past_deadline.next_delay();
    }
    assert_eq!(
        past_deadline.clamped_delay(Some(now), now),
        Duration::ZERO,
        "a deadline already in the past must clamp to zero"
    );

    let mut no_deadline = PollBackoff::new();
    assert_eq!(
        no_deadline.clamped_delay(None, now),
        POLL_BACKOFF_FIRST,
        "without a deadline the scheduled delay is returned"
    );

    let mut near_deadline = PollBackoff::new();
    for _ in 0..8 {
        let _ = near_deadline.next_delay();
    }
    let remaining = Duration::from_millis(10);
    assert_eq!(
        near_deadline.clamped_delay(Some(now + remaining), now),
        remaining,
        "a near deadline must clamp the scheduled ceiling delay"
    );
}

/// Mutant guard: returning the scheduled delay while ignoring the deadline
/// would fail the past-deadline case above.
#[test]
fn poll_backoff_clamped_delay_deadline_clamp_is_load_bearing() {
    let now = Instant::now();
    let mut backoff = PollBackoff::new();
    for _ in 0..8 {
        let _ = backoff.next_delay();
    }
    let clamped = backoff.clamped_delay(Some(now), now);
    assert_eq!(clamped, Duration::ZERO);
    assert_eq!(POLL_BACKOFF_CEILING, Duration::from_millis(50));
    assert_ne!(
        POLL_BACKOFF_CEILING, clamped,
        "ignoring the deadline would return the ceiling delay"
    );
}

/// Normal completion, captured output and pipe teardown through the
/// owner (native control 1: normal exit and complete output).
#[test]
fn owned_process_completes_and_captures_output() -> Result<(), String> {
    let mut command = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    if cfg!(windows) {
        command.args(["/C", "echo ripr-owned-ok"]);
    } else {
        command.args(["-c", "echo ripr-owned-ok"]);
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let mut owned = OwnedProcess::spawn(command).map_err(|err| format!("spawn: {err}"))?;
    let mut stdout = owned
        .stdout_pipe()
        .take()
        .ok_or_else(|| "stdout pipe missing".to_string())?;
    let status = owned.wait().map_err(|err| format!("wait: {err}"))?;
    let mut captured = String::new();
    stdout
        .read_to_string(&mut captured)
        .map_err(|err| format!("read: {err}"))?;
    drop(owned);
    if !status.success() {
        return Err(format!("child should exit successfully, got {status}"));
    }
    if !captured.contains("ripr-owned-ok") {
        return Err(format!(
            "captured stdout should carry the marker: {captured}"
        ));
    }
    Ok(())
}

/// Environment and working-directory configuration survive the owned
/// spawn (native control 11: arguments/environment fidelity).
#[test]
fn owned_process_preserves_environment_and_directory() -> Result<(), String> {
    let mut command = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    if cfg!(windows) {
        command.args(["/C", "echo %RIPR_OWNER_TEST_MARKER%"]);
    } else {
        command.args(["-c", "echo $RIPR_OWNER_TEST_MARKER"]);
    }
    command
        .env("RIPR_OWNER_TEST_MARKER", "env-fidelity-ok")
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let mut owned = OwnedProcess::spawn(command).map_err(|err| format!("spawn: {err}"))?;
    let mut stdout = owned
        .stdout_pipe()
        .take()
        .ok_or_else(|| "stdout pipe missing".to_string())?;
    let status = owned.wait().map_err(|err| format!("wait: {err}"))?;
    let mut captured = String::new();
    stdout
        .read_to_string(&mut captured)
        .map_err(|err| format!("read: {err}"))?;
    drop(owned);
    if !status.success() || !captured.contains("env-fidelity-ok") {
        return Err(format!(
            "owned spawn should preserve child environment (status {status}): {captured}"
        ));
    }
    Ok(())
}

/// A still-running owned child is terminated and reaped when the owner
/// is dropped without an explicit wait — the kill-on-close owner
/// boundary (Windows host-verified containment).
#[cfg(windows)]
#[test]
fn owner_drop_terminates_a_still_running_child() -> Result<(), String> {
    let command = platform_sleep_command(60);
    let pid;
    {
        let owned = OwnedProcess::spawn(command).map_err(|err| format!("spawn: {err}"))?;
        pid = owned.id();
        // Give the child one poll window to reach Start-Sleep so the
        // later liveness check observes the terminated process, not a
        // process that had not fully started.
        std::thread::sleep(Duration::from_millis(500));
        drop(owned);
    }
    if alive_on_windows(pid) {
        return Err(format!("owned child {pid} persisted past owner drop"));
    }
    Ok(())
}

/// A descendant created by the owned child is terminated by
/// `terminate_tree` even when it holds inherited pipe handles, and the
/// call returns after the direct child is reaped (native controls 3-5).
#[cfg(windows)]
#[test]
fn terminate_tree_kills_pipe_inheriting_descendants() -> Result<(), String> {
    let marker_path =
        std::env::temp_dir().join(format!("ripr-owner-descendant-{}.pid", std::process::id()));
    let _ = std::fs::remove_file(&marker_path);
    let marker_path_text = marker_path.display().to_string().replace('\'', "''");
    let mut command = Command::new("powershell");
    command.args([
        "-NoProfile",
        "-Command",
        &format!(
            "$p = Start-Process -FilePath powershell -ArgumentList @('-NoProfile','-Command','Start-Sleep -Seconds 60') -NoNewWindow -PassThru; Set-Content -LiteralPath '{marker_path_text}' -Value $p.Id; Wait-Process -Id $p.Id"
        ),
    ]);
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let mut owned = OwnedProcess::spawn(command).map_err(|err| format!("spawn: {err}"))?;
    // Wait for the marker so the descendant demonstrably exists before
    // termination; a missing marker after a generous window is a setup
    // failure, not a containment success.
    let descendant_pid = wait_for_descendant_marker(&marker_path)?;
    let termination = owned.terminate_tree();
    let _ = std::fs::remove_file(&marker_path);
    termination?;
    if alive_on_windows(descendant_pid) {
        return Err(format!(
            "descendant {descendant_pid} persisted past terminate_tree; tree containment not established"
        ));
    }
    Ok(())
}

/// Termination of an owned tree leaves unrelated same-name processes
/// alone (native control 10).
#[cfg(windows)]
#[test]
fn terminate_tree_leaves_unrelated_processes_alive() -> Result<(), String> {
    // The unrelated process must outlive the whole observation window,
    // not merely start alive: under full-suite parallelism the cold
    // PowerShell starts, the bounded termination and the PowerShell
    // alive-check itself can legitimately exceed a short sleep, and an
    // expired unrelated process misreads as "terminated" (#7937). The
    // window matches the sibling containment tests; the test kills the
    // unrelated process itself on every exit path, so nothing leaks.
    let mut unrelated_command = platform_sleep_command(60);
    let mut unrelated = unrelated_command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("spawn unrelated: {err}"))?;
    let unrelated_pid = unrelated.id();

    let owned_result = OwnedProcess::spawn(platform_sleep_command(60));
    let mut owned = match owned_result {
        Ok(owned) => owned,
        Err(err) => {
            let _ = unrelated.kill();
            let _ = unrelated.wait();
            return Err(format!("spawn owned: {err}"));
        }
    };
    std::thread::sleep(Duration::from_millis(500));
    let termination = owned.terminate_tree();

    let unrelated_alive = alive_on_windows(unrelated_pid);
    let _ = unrelated.kill();
    let _ = unrelated.wait();
    termination?;
    if !unrelated_alive {
        return Err("terminate_tree terminated an unrelated same-name process".to_string());
    }
    Ok(())
}

/// A program that cannot start surfaces as the typed spawn error from
/// `OwnedProcess::spawn` itself, before any ownership exists (#3803
/// native control 7, spawn arm; the assign/resume arms need an injection
/// seam and stay tracked on #9323).
#[test]
fn spawning_a_missing_program_returns_a_typed_not_found_error() -> Result<(), String> {
    let mut command = Command::new("ripr-owner-no-such-program-9323");
    command.stdin(Stdio::null());
    match OwnedProcess::spawn(command) {
        Ok(_) => Err("a missing program must not produce an owned process".to_string()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("expected NotFound, got {:?}: {err}", err.kind())),
    }
}

/// Arguments containing spaces, embedded quotes, a trailing backslash and
/// non-ASCII text reach the child unchanged through the suspended-create
/// path (#3803 native control 11). The child is this test binary running
/// [`argument_recorder_child`], which records its own `env::args` as UTF-8
/// to a file, so only the Rust command-line round trip is observed, with
/// no shell parser or console code page in between.
#[test]
fn arguments_round_trip_through_owned_spawn() -> Result<(), String> {
    let out = std::env::temp_dir().join(format!("ripr-owner-args-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let expected = [
        "two words",
        "say \"hi\"",
        "naïve ✓ ключ",
        "trailing slash\\",
    ];
    let exe = std::env::current_exe().map_err(|err| format!("current_exe: {err}"))?;
    let mut command = Command::new(exe);
    command
        .args([
            "--exact",
            "--nocapture",
            "process_owner::tests::argument_recorder_child",
            "--",
        ])
        .args(expected)
        .env("RIPR_OWNER_ARGV_OUT", &out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut owned = OwnedProcess::spawn(command).map_err(|err| format!("spawn: {err}"))?;
    let status = owned.wait().map_err(|err| format!("wait: {err}"))?;
    let observed = std::fs::read_to_string(&out);
    let _ = std::fs::remove_file(&out);
    if !status.success() {
        return Err(format!("recorder child failed: {status}"));
    }
    let observed = observed.map_err(|err| format!("read recorded args: {err}"))?;
    let lines: Vec<&str> = observed.lines().collect();
    let tail = lines
        .iter()
        .position(|line| *line == "--")
        .map(|at| lines.get(at + 1..).unwrap_or_default().to_vec())
        .ok_or_else(|| format!("no argument separator recorded: {lines:?}"))?;
    if tail != expected {
        return Err(format!("arguments changed in transit: {tail:?}"));
    }
    Ok(())
}

/// Child half of [`arguments_round_trip_through_owned_spawn`]: a no-op
/// unless the parent set the output variable.
#[test]
fn argument_recorder_child() -> Result<(), String> {
    let Some(path) = std::env::var_os("RIPR_OWNER_ARGV_OUT") else {
        return Ok(());
    };
    let mut text = String::new();
    for arg in std::env::args() {
        text.push_str(&arg);
        text.push('\n');
    }
    std::fs::write(path, text).map_err(|err| format!("record args: {err}"))
}

/// A failed tree-termination request never reads as a clean end: the
/// owner reports the incomplete cleanup as a typed error, still reaps the
/// direct child through the bounded fallback, and leaves nothing running
/// (#3803 native control 9, via the test-only injection).
#[test]
fn injected_termination_failure_surfaces_as_incomplete_tree_cleanup() -> Result<(), String> {
    let mut owned =
        OwnedProcess::spawn(platform_sleep_command(60)).map_err(|err| format!("spawn: {err}"))?;
    owned.injected_kill_failure = Some(std::io::ErrorKind::PermissionDenied);
    let error = match owned.terminate_tree() {
        Ok(()) => return Err("an injected failure must not report a clean end".to_string()),
        Err(error) => error,
    };
    if !error.contains("incomplete tree cleanup") {
        return Err(format!("cleanup failure lost its typed marker: {error}"));
    }
    // The fallback ended the direct child, so ownership is not leaked.
    match owned.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => {
            Err("the direct child remained running after the failed-cleanup fallback".to_string())
        }
        Err(err) => Err(format!("probe after fallback: {err}")),
    }
}

/// Cancellation lands at each stage of the child's life without error:
/// while running, again after it was already ended, and after it exited
/// on its own (#3803 native control 8).
#[test]
fn terminate_tree_is_safe_at_every_stage() -> Result<(), String> {
    let mut running = OwnedProcess::spawn(platform_sleep_command(60))
        .map_err(|err| format!("spawn running: {err}"))?;
    running.terminate_tree()?;
    if !matches!(running.try_wait(), Ok(Some(_))) {
        return Err("running child was not reaped by terminate_tree".to_string());
    }
    // Idempotent: a second request after the end is still a clean end.
    running.terminate_tree()?;

    let mut finished = OwnedProcess::spawn(platform_sleep_command(0))
        .map_err(|err| format!("spawn finished: {err}"))?;
    finished.wait().map_err(|err| format!("wait: {err}"))?;
    finished.terminate_tree()
}

/// Poll until the marker holds a whole PID. `Set-Content` creates the
/// file before writing it, so an early read can see it empty or partial;
/// that is not yet a marker, and stopping on it failed the setup rather
/// than the containment under test. The window covers two cold
/// PowerShell starts on a loaded runner; the last observation is kept so
/// a setup failure still says what was seen.
#[cfg(windows)]
fn wait_for_descendant_marker(marker_path: &std::path::Path) -> Result<u32, String> {
    let mut last = "marker not written".to_string();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        match std::fs::read_to_string(marker_path) {
            Ok(text) => match text.trim().parse::<u32>() {
                Ok(pid) => return Ok(pid),
                Err(err) => last = format!("marker {:?} not a PID yet: {err}", text.trim()),
            },
            Err(err) => last = format!("marker not written: {err}"),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("descendant PID marker after 30s: {last}"))
}

/// Spawn an owned primary that starts a long-lived descendant, records
/// the descendant PID, and exits immediately on its own. The returned
/// descendant is demonstrably alive while the owned primary has already
/// exited — the early-exit containment setup under review.
#[cfg(windows)]
fn spawn_exited_primary_with_descendant(
    marker_path: &std::path::Path,
) -> Result<(OwnedProcess, u32), String> {
    let marker_path_text = marker_path.display().to_string().replace('\'', "''");
    let mut command = Command::new("powershell");
    command.args([
        "-NoProfile",
        "-Command",
        &format!(
            "$p = Start-Process -FilePath powershell -ArgumentList @('-NoProfile','-Command','Start-Sleep -Seconds 60') -NoNewWindow -PassThru; \
                 Set-Content -LiteralPath '{marker_path_text}' -Value $p.Id; exit 0"
        ),
    ]);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    let mut owned = OwnedProcess::spawn(command).map_err(|err| format!("spawn: {err}"))?;
    let descendant_pid = wait_for_descendant_marker(marker_path)?;
    // Observe the primary's own exit before the containment claim: the
    // descendant must outlive a primary that already exited.
    let mut primary_exited = false;
    for _ in 0..100 {
        if matches!(owned.try_wait(), Ok(Some(_))) {
            primary_exited = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !primary_exited {
        return Err("primary did not exit after writing the descendant marker".to_string());
    }
    if !alive_on_windows(descendant_pid) {
        return Err(format!(
            "setup failure: descendant {descendant_pid} was not alive after the primary exited"
        ));
    }
    Ok((owned, descendant_pid))
}

/// Bounded liveness confirmation: the descendant must disappear within
/// the window after ownership release; a survivor past it is the
/// containment failure under review, not an observation lag.
#[cfg(windows)]
fn assert_descendant_terminated(descendant_pid: u32, boundary: &str) -> Result<(), String> {
    for _ in 0..30 {
        if !alive_on_windows(descendant_pid) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "descendant {descendant_pid} persisted past {boundary}; early-exit tree containment not established"
    ))
}

/// The primary exits successfully on its own while a descendant keeps
/// running: ending ownership must still terminate the descendant even
/// though no explicit termination was requested — the early-exit
/// `Drop` arm (the per-child job is not kill-on-close; an owner that
/// stays alive must end the tree itself).
#[cfg(windows)]
#[test]
fn owner_drop_kills_descendants_after_the_primary_exits() -> Result<(), String> {
    let marker_path =
        std::env::temp_dir().join(format!("ripr-owner-exited-drop-{}.pid", std::process::id()));
    let _ = std::fs::remove_file(&marker_path);
    let (owned, descendant_pid) = spawn_exited_primary_with_descendant(&marker_path)?;
    let _ = std::fs::remove_file(&marker_path);
    drop(owned);
    assert_descendant_terminated(descendant_pid, "owner drop after the primary exited")
}

/// `terminate_tree` on a tree whose primary already exited still
/// terminates the surviving descendant and reports success — the
/// early-exit `terminate_tree` arm.
#[cfg(windows)]
#[test]
fn terminate_tree_after_primary_exit_kills_descendants() -> Result<(), String> {
    let marker_path =
        std::env::temp_dir().join(format!("ripr-owner-exited-term-{}.pid", std::process::id()));
    let _ = std::fs::remove_file(&marker_path);
    let (mut owned, descendant_pid) = spawn_exited_primary_with_descendant(&marker_path)?;
    let _ = std::fs::remove_file(&marker_path);
    owned.terminate_tree()?;
    assert_descendant_terminated(descendant_pid, "terminate_tree after the primary exited")
}

#[cfg(unix)]
fn contained_command(command: Command) -> Result<OwnedProcess, String> {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let token =
        crate::analysis::cancellation::AnalysisCancellationToken::with_server_interrupt(flag);
    crate::analysis::cancellation::with_token(&token, || OwnedProcess::spawn(command))
        .map_err(|error| error.to_string())
}

#[cfg(unix)]
fn successful_group_command() -> Result<OwnedProcess, String> {
    let mut command = Command::new("sh");
    command
        .args(["-c", "printf owned-output; exit 7"])
        .stdout(Stdio::piped());
    contained_command(command)
}

#[cfg(target_os = "linux")]
#[test]
fn linux_group_observer_accepts_non_utf8_comm_and_refuses_missing_leader() -> Result<(), String> {
    let mut stat = b"42 (arbitrary\xff ) name) Z 1 42 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1".to_vec();
    assert!(linux_stat_group_is_quiescent(&stat, 42).map_err(|e| e.to_string())?);
    stat.extend_from_slice(b"\xff");
    assert!(
        linux_stat_group_is_quiescent(&stat, 42).is_err(),
        "invalid tail is not a non-member"
    );
    assert!(
        !refusal_diagnostic(wait_for_linux_group_quiescence(
            u32::MAX,
            Instant::now() + Duration::from_secs(1)
        ))?
        .is_empty()
    );
    Ok(())
}

/// Keep a real, exited, unreaped leader while a test-only observation
/// models the nonterminal member. No kernel D-state or descendant escape
/// is manufactured; deadline and reap decisions use the public owner.
#[cfg(target_os = "linux")]
fn pending_linux_group() -> Result<OwnedProcess, String> {
    let mut owned = successful_group_command()?;
    let setup_deadline = Instant::now() + Duration::from_secs(5);
    let mut backoff = PollBackoff::new();
    while !owned
        .observe_owned_exit()
        .map_err(|error| error.to_string())?
    {
        if Instant::now() >= setup_deadline {
            return Err("setup: primary did not exit within budget".to_string());
        }
        backoff.sleep(Some(setup_deadline));
    }
    owned.injected_group_nonterminal = true;
    assert_eq!(owned.try_wait().map_err(|error| error.to_string())?, None);
    assert!(
        owned
            .observe_owned_exit()
            .map_err(|error| error.to_string())?
    );
    assert_eq!(owned.test_group_kills, 1);
    Ok(owned)
}

#[cfg(target_os = "linux")]
#[test]
fn linux_settlement_deadline_survives_polls_and_explicit_cleanup() -> Result<(), String> {
    let mut owned = pending_linux_group()?;
    let original = owned
        .group_settlement_deadline
        .ok_or("missing signal deadline")?;
    assert_eq!(owned.try_wait().map_err(|error| error.to_string())?, None);
    owned.request_kill().map_err(|error| error.to_string())?;
    assert_eq!(owned.group_settlement_deadline, Some(original));
    assert_eq!(owned.test_group_kills, 1);

    // Advance only this owner's deadline, not the OS clock. An explicit
    // cleanup may not grant a fresh window after earlier pending polls.
    let expired = Instant::now();
    owned.group_settlement_deadline = Some(expired);
    let error = owned
        .terminate_tree()
        .err()
        .ok_or("expired cleanup succeeded")?;
    assert!(error.contains("settlement exceeded its deadline after SIGKILL"));
    assert!(error.contains("primary reaped within budget: true"));
    assert_eq!(owned.group_settlement_deadline, Some(expired));
    assert!(!refusal_diagnostic(owned.try_wait())?.is_empty());
    assert!(!refusal_diagnostic(owned.wait())?.is_empty());
    assert!(!refusal_diagnostic(owned.terminate_tree())?.is_empty());
    assert_eq!(
        owned.test_group_kills, 1,
        "no group signal after fallback reap"
    );
    assert!(!refusal_diagnostic(observe_unreaped_exit(&owned.child))?.is_empty());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_try_wait_refuses_expired_nonterminal_settlement() -> Result<(), String> {
    let mut owned = pending_linux_group()?;
    let expired = Instant::now();
    owned.group_settlement_deadline = Some(expired);
    // Keep the snapshot nonterminal: a false result must not bypass the
    // deadline or give the public wait loop another unbounded iteration.
    assert!(owned.injected_group_nonterminal);
    let error = owned
        .try_wait()
        .err()
        .ok_or("expired nonterminal poll remained pending")?;
    assert_eq!(
        error.to_string(),
        "owned group settlement exceeded its deadline after SIGKILL"
    );
    assert_eq!(owned.group_settlement_deadline, Some(expired));
    assert!(
        owned
            .observe_owned_exit()
            .map_err(|error| error.to_string())?
    );
    assert!(!owned.group_quiescent);
    assert!(
        !refusal_diagnostic(owned.try_wait())?.is_empty(),
        "failure stays sticky"
    );
    assert!(
        !refusal_diagnostic(owned.wait())?.is_empty(),
        "wait cannot resume polling"
    );
    let cleanup = owned
        .terminate_tree()
        .err()
        .ok_or("fallback erased the nonterminal settlement failure")?;
    assert!(cleanup.contains("incomplete tree cleanup"));
    assert!(cleanup.contains("settlement exceeded its deadline after SIGKILL"));
    assert!(cleanup.contains("primary reaped within budget: true"));
    assert!(!refusal_diagnostic(observe_unreaped_exit(&owned.child))?.is_empty());
    assert_eq!(owned.test_group_kills, 1, "no renewed or post-reap signal");
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_wait_refuses_expired_settlement_before_reaping() -> Result<(), String> {
    let mut owned = pending_linux_group()?;
    owned.group_settlement_deadline = Some(Instant::now());
    // Even a now-quiescent real snapshot must not renew an expired
    // lifetime window. A reset-to-now+budget mutant would return exit 7.
    owned.injected_group_nonterminal = false;
    let error = owned
        .wait()
        .err()
        .ok_or("expired wait accepted late settlement")?;
    assert!(
        error
            .to_string()
            .contains("settlement exceeded its deadline after SIGKILL")
    );
    assert!(
        owned
            .observe_owned_exit()
            .map_err(|error| error.to_string())?
    );
    assert!(
        !refusal_diagnostic(owned.try_wait())?.is_empty(),
        "the failure must persist"
    );
    let cleanup = owned
        .terminate_tree()
        .err()
        .ok_or("cleanup erased the failure")?;
    assert!(cleanup.contains("primary reaped within budget: true"));
    assert_eq!(owned.test_group_kills, 1);
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_pending_settlement_can_complete_within_original_deadline() -> Result<(), String> {
    let mut owned = pending_linux_group()?;
    let original = owned
        .group_settlement_deadline
        .ok_or("missing signal deadline")?;
    owned.injected_group_nonterminal = false;
    let status = owned.wait().map_err(|error| error.to_string())?;
    assert_eq!(status.code(), Some(7));
    assert_eq!(owned.group_settlement_deadline, Some(original));
    assert!(owned.group_quiescent);
    assert!(owned.group_cleanup_error.is_none());
    assert!(
        !refusal_diagnostic(observe_unreaped_exit(&owned.child))?.is_empty(),
        "successful wait reaps"
    );
    owned.terminate_tree()?;
    assert_eq!(owned.test_group_kills, 1);
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_group_cleanup_failure_cannot_become_success_on_retry() -> Result<(), String> {
    let mut owned = successful_group_command()?;
    owned.terminate_tree()?;
    owned.group_cleanup_error = Some("injected unproved group cleanup".to_string());
    assert!(!refusal_diagnostic(owned.try_wait())?.is_empty());
    assert!(owned.terminate_tree().is_err());
    assert_eq!(owned.test_group_kills, 1, "no signal after leader reap");
    Ok(())
}

/// The kernel premise behind `ZOMBIE_ONLY_GROUP_SIGNAL_IS_EPERM`, read
/// from the real kernel rather than the classifier table (#16104): a
/// group whose only member is our exited, unreaped leader answers
/// `SIGKILL` with `EPERM` on Darwin and with success on Linux.
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[test]
fn kernel_answers_a_zombie_only_group_signal_as_the_constant_says() -> Result<(), String> {
    use std::os::unix::process::CommandExt as _;
    let mut command = Command::new("sh");
    command.args(["-c", "exit 0"]).process_group(0);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !observe_unreaped_exit(&child).map_err(|error| error.to_string())? {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("fixture leader did not exit".to_string());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let pid = checked_child_pid(&child).map_err(|error| error.to_string())?;
    // The leader is unreaped, so the pgid cannot have been recycled.
    let answer = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    child.wait().map_err(|error| error.to_string())?;
    if ZOMBIE_ONLY_GROUP_SIGNAL_IS_EPERM {
        assert_eq!(answer, Err(rustix::io::Errno::PERM));
    } else {
        assert_eq!(answer, Ok(()));
    }
    Ok(())
}

/// On the Darwin settle-without-signal path the owner records that no
/// signal was delivered; everywhere else a settled exited group was
/// signalled (#16104).
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[test]
fn exited_childless_group_records_whether_a_signal_was_delivered() -> Result<(), String> {
    let mut owned = successful_group_command()?;
    let status = owned.wait().map_err(|error| error.to_string())?;
    assert_eq!(status.code(), Some(7));
    assert!(owned.group_settled);
    assert_eq!(
        owned.group_settled_without_signal,
        ZOMBIE_ONLY_GROUP_SIGNAL_IS_EPERM
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn group_signal_outcome_reads_eperm_as_settled_only_for_an_exited_darwin_leader() {
    use rustix::io::Errno;
    // ESRCH is settled on every kernel, whatever the leader observation.
    for (leader_exited, darwin) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_eq!(
            group_signal_outcome(Errno::SRCH, leader_exited, darwin),
            Ok(())
        );
    }
    // Darwin answers a zombie-only group with EPERM (#16104).
    assert_eq!(group_signal_outcome(Errno::PERM, true, true), Ok(()));
    // A live leader is always signallable by its owner: EPERM is real.
    assert_eq!(
        group_signal_outcome(Errno::PERM, false, true),
        Err(Errno::PERM)
    );
    // Linux reports a zombie-only group as ESRCH, so EPERM is real there.
    assert_eq!(
        group_signal_outcome(Errno::PERM, true, false),
        Err(Errno::PERM)
    );
    assert_eq!(
        group_signal_outcome(Errno::INVAL, true, true),
        Err(Errno::INVAL)
    );
}

#[cfg(unix)]
#[test]
fn unix_wait_settles_before_reap_preserving_output_and_status() -> Result<(), String> {
    let mut owned = successful_group_command()?;
    let status = owned.wait().map_err(|error| error.to_string())?;
    assert_eq!(status.code(), Some(7));
    let mut output = String::new();
    owned
        .stdout_pipe()
        .take()
        .ok_or("missing stdout")?
        .read_to_string(&mut output)
        .map_err(|error| error.to_string())?;
    assert_eq!(output, "owned-output");
    assert_eq!(owned.test_group_kills, 1);
    assert!(
        observe_unreaped_exit(&owned.child).is_err(),
        "wait must actually reap"
    );
    owned.terminate_tree()?;
    owned.terminate_tree()?;
    assert_eq!(owned.test_group_kills, 1, "later releases stay disarmed");
    Ok(())
}

#[cfg(unix)]
#[test]
fn unix_try_wait_settles_before_reap_without_descendants() -> Result<(), String> {
    let mut owned = successful_group_command()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = owned.try_wait().map_err(|error| error.to_string())? {
            assert_eq!(status.code(), Some(7));
            break;
        }
        if Instant::now() >= deadline {
            return Err("owned fixture did not exit".to_string());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(owned.test_group_kills, 1);
    owned.terminate_tree()?;
    assert_eq!(owned.test_group_kills, 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn unix_reap_before_signal_is_refused_without_signalling() -> Result<(), String> {
    let mut owned = successful_group_command()?;
    // Deliberate wrong ordering, but the production signal boundary must
    // refuse it before killpg. No PID reuse or unrelated process is needed.
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = owned.child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if Instant::now() >= deadline {
            return Err("owned fixture did not exit before deliberate reap".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(status.code(), Some(7));
    assert!(owned.request_kill().is_err());
    assert_eq!(owned.test_group_kills, 0);
    assert!(owned.group_settled);
    Ok(())
}

#[cfg(all(
    unix,
    not(any(
        target_os = "cygwin",
        target_os = "horizon",
        target_os = "openbsd",
        target_os = "redox"
    ))
))]
#[test]
fn unix_external_reap_disarms_direct_fallback_and_drop() -> Result<(), String> {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    let mut owned = successful_group_command()?;
    let pid = checked_child_pid(&owned.child).map_err(|error| error.to_string())?;
    // An OS reap deliberately bypasses std Child's cached exit status.
    // This is a disposable child; no PID reuse is attempted or required.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
        )
        .map_err(|error| error.to_string())?
        .is_some()
        {
            break;
        }
        if Instant::now() >= deadline {
            return Err("owned fixture did not exit before external reap".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let direct = owned.test_direct_kills.clone();
    assert!(owned.terminate_tree().is_err());
    assert!(owned.kill().is_err());
    // The refusal must name the lost custody, not an arbitrary wait error.
    let Err(refusal) = owned.try_wait() else {
        return Err("try_wait after external reap unexpectedly succeeded".into());
    };
    assert!(
        refusal.to_string().contains("custody was lost"),
        "{refusal}"
    );
    assert!(owned.custody_lost);
    assert_eq!(owned.test_group_kills, 0);
    drop(owned);
    assert_eq!(direct.load(std::sync::atomic::Ordering::SeqCst), 0);
    Ok(())
}

#[cfg(unix)]
#[test]
fn unix_repeated_terminate_tree_stays_disarmed() -> Result<(), String> {
    let mut command = Command::new("sleep");
    command.arg("60");
    let mut owned = contained_command(command)?;
    owned.terminate_tree()?;
    owned.terminate_tree()?;
    assert_eq!(owned.test_group_kills, 1);
    assert!(
        owned
            .child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn unix_public_spawn_preserves_the_callers_group() -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let group = rustix::process::getpgrp();
    let mut command = Command::new("sleep");
    command.arg("60").process_group(group.as_raw_pid());
    let mut owned = OwnedProcess::spawn(command).map_err(|error| error.to_string())?;
    let pid = checked_child_pid(&owned.child).map_err(|error| error.to_string())?;
    let observed = rustix::process::getpgid(Some(pid)).map_err(|error| error.to_string())?;
    assert_eq!(observed, group);
    assert!(!owned.group_owned);
    owned.terminate_tree()?;
    assert_eq!(owned.test_group_kills, 0);
    Ok(())
}

#[cfg(unix)]
#[test]
fn ps_listing_rows_parse_to_parent_links_and_skip_malformed_rows() {
    // macOS right-aligns both columns; procps pads differently. Rows that are
    // not exactly two decimal numbers (a header, a third column, a negative
    // or oversized value) must not become a link.
    let listing = b"    1     0\n  412     1\n 8131   412\n\nPID PPID\n 77 1 extra\n -4 1\n 99999999999 1\n 12\n";
    assert_eq!(
        parse_ps_parent_links(listing),
        vec![(1, 0), (412, 1), (8131, 412)]
    );
    assert_eq!(parse_ps_parent_links(b""), Vec::new());
}

#[cfg(unix)]
#[test]
fn sweep_rounds_target_only_children_of_already_stopped_parents() {
    use std::collections::BTreeSet;
    // 10 -> 11 -> 12 -> 13 is the tree; 20 -> 21 is a sibling tree; 30 and
    // 31 form a cycle away from the root; 40 names itself; 1 is the root's
    // own parent and 5 is this owner.
    let links = [
        (13, 12),
        (12, 11),
        (11, 10),
        (10, 5),
        (5, 1),
        (21, 20),
        (20, 1),
        (30, 31),
        (31, 30),
        (40, 40),
    ];
    // Round one: only the root's direct child. 12's parent was still running
    // when this snapshot was taken, so 12 could be reaped and its PID
    // recycled before a signal arrived; it must wait.
    let mut stopped = BTreeSet::new();
    assert_eq!(
        sweep_targets(10, 5, &stopped, &links),
        Some(BTreeSet::from([11]))
    );
    stopped.insert(11);
    assert_eq!(
        sweep_targets(10, 5, &stopped, &links),
        Some(BTreeSet::from([12]))
    );
    stopped.insert(12);
    assert_eq!(
        sweep_targets(10, 5, &stopped, &links),
        Some(BTreeSet::from([13]))
    );
    stopped.insert(13);
    assert_eq!(
        sweep_targets(10, 5, &stopped, &links),
        Some(BTreeSet::new())
    );
    assert_eq!(
        sweep_targets(13, 5, &BTreeSet::new(), &links),
        Some(BTreeSet::new())
    );
    assert_eq!(
        sweep_targets(10, 5, &BTreeSet::new(), &[]),
        Some(BTreeSet::new())
    );
    // A row naming the root as its own child is not a target.
    assert_eq!(
        sweep_targets(10, 5, &BTreeSet::new(), &[(10, 10), (11, 10)]),
        Some(BTreeSet::from([11]))
    );
}

#[cfg(unix)]
#[test]
fn sweep_refuses_a_snapshot_that_places_its_own_owner_under_the_root() {
    use std::collections::BTreeSet;
    // Reversed columns turn "children of the child" into "parent of the
    // child": this process, then its launcher and init. Such a snapshot must
    // yield no signal targets at all, not a filtered subset.
    let owner = 500;
    let none = BTreeSet::new();
    let reversed = [(500, 600), (601, 600), (400, 500), (1, 400), (0, 1)];
    assert_eq!(sweep_targets(600, owner, &none, &reversed), None);
    assert_eq!(sweep_targets(600, owner, &none, &[(1, 600)]), None);
    assert_eq!(sweep_targets(600, owner, &none, &[(0, 600)]), None);
    // The same refusal applies below a stopped level.
    assert_eq!(
        sweep_targets(600, owner, &BTreeSet::from([601]), &[(601, 600), (1, 601)]),
        None
    );
    let ordinary = [(600, 500), (601, 600), (500, 400), (400, 1)];
    assert_eq!(
        sweep_targets(600, owner, &none, &ordinary),
        Some(BTreeSet::from([601]))
    );
}

#[cfg(unix)]
#[test]
fn ps_route_sweep_reaches_a_grandchild_level_by_level() -> Result<(), String> {
    // sh -> sh -> sleep: the `sleep` is two levels below the owned primary,
    // so it is found only in the round after its parent was stopped.
    let (mut owned, grandchild) = wrapper_chain_with_descendant(1)?;
    let mut rounds = 0_usize;
    stop_and_kill_descendants(owned.id(), || {
        rounds += 1;
        ps_parent_links()
    });
    let terminated = owned.terminate_tree();
    let stopped = descendant_stops_running(grandchild);
    if !matches!(stopped, Ok(true)) {
        end_descendant(grandchild);
    }
    terminated?;
    assert!(
        stopped?,
        "grandchild {grandchild} kept running after the ps-route sweep"
    );
    // One round per level, then the round that finds nothing new.
    assert!(rounds >= 3, "two levels were swept in {rounds} rounds");
    Ok(())
}

/// A wrapper-style child: `sh` starts a `sleep` that would outlive a kill of
/// `sh` alone, prints the `sleep`'s PID, then waits on it. Returns the owner
/// and that descendant PID.
#[cfg(unix)]
fn wrapper_with_descendant() -> Result<(OwnedProcess, u32), String> {
    wrapper_chain_with_descendant(0)
}

/// The same wrapper behind `extra_shells` more nested `sh` levels, each
/// waiting on the next: the `sleep` sits `extra_shells + 1` levels below the
/// owned primary.
#[cfg(unix)]
fn wrapper_chain_with_descendant(extra_shells: u32) -> Result<(OwnedProcess, u32), String> {
    use std::io::BufRead as _;
    let script = r#"if [ "$D" -gt 0 ]; then D=$((D-1)) sh -c "$S" & wait; else sleep 60 & echo $!; wait; fi"#;
    let mut command = Command::new("sh");
    command
        .args(["-c", script])
        .env("S", script)
        .env("D", extra_shells.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut owned = OwnedProcess::spawn(command).map_err(|error| error.to_string())?;
    let stdout = owned
        .stdout_pipe()
        .take()
        .ok_or_else(|| "wrapper stdout was not captured".to_string())?;
    let mut line = String::new();
    std::io::BufReader::new(stdout)
        .read_line(&mut line)
        .map_err(|error| format!("read the wrapper's descendant PID: {error}"))?;
    let descendant = line
        .trim()
        .parse::<u32>()
        .map_err(|error| format!("invalid descendant PID `{}`: {error}", line.trim()))?;
    Ok((owned, descendant))
}

#[cfg(unix)]
#[test]
fn sweep_reaches_a_descendant_twenty_levels_down() -> Result<(), String> {
    // One level per round: a fixed 16-round limit left the deepest levels of
    // such a chain running. Discovery now continues while a round finds a
    // new process, inside a time budget.
    let (mut owned, deepest) = wrapper_chain_with_descendant(19)?;
    let mut rounds = 0_usize;
    stop_and_kill_descendants(owned.id(), || {
        rounds += 1;
        platform_parent_links()
    });
    let terminated = owned.terminate_tree();
    let stopped = descendant_stops_running(deepest);
    if !matches!(stopped, Ok(true)) {
        end_descendant(deepest);
    }
    terminated?;
    assert!(
        stopped?,
        "descendant {deepest}, twenty levels down, kept running after {rounds} rounds"
    );
    assert!(rounds >= 21, "twenty levels were swept in {rounds} rounds");
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_descendant_running(pid: u32, stat: std::io::Result<Vec<u8>>) -> Result<bool, String> {
    match stat {
        Ok(stat) => {
            let state = linux_stat_tail(&stat)
                .map_err(|error| error.to_string())?
                .split_whitespace()
                .next()
                .ok_or_else(|| format!("malformed /proc/{pid}/stat"))?;
            Ok(!matches!(state, "Z" | "X"))
        }
        // A reap before open yields ENOENT, and a reap between open and
        // read can yield ESRCH. Both mean this descendant is gone.
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) =>
        {
            Ok(false)
        }
        Err(error) => Err(format!("observe descendant {pid}: {error}")),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn descendant_observer_distinguishes_a_reaped_task_from_a_read_failure() -> Result<(), String> {
    use rustix::io::Errno;
    let failure = |errno: Errno| std::io::Error::from_raw_os_error(errno.raw_os_error());
    let observe = |errno| linux_descendant_running(42, Err(failure(errno)));
    assert_eq!(observe(Errno::SRCH), Ok(false));
    assert_eq!(observe(Errno::NOENT), Ok(false));
    assert_eq!(
        linux_descendant_running(42, Err(std::io::ErrorKind::NotFound.into())),
        Ok(false)
    );
    for errno in [Errno::ACCESS, Errno::PERM, Errno::IO, Errno::INTR] {
        let message = refusal_diagnostic(observe(errno))?;
        assert!(message.contains("descendant 42"), "{message}");
        assert!(message.contains(&failure(errno).to_string()), "{message}");
    }
    assert_eq!(
        linux_descendant_running(42, Ok(b"malformed".to_vec())),
        Err("malformed process stat".to_string())
    );
    assert_eq!(
        linux_descendant_running(42, Ok(b"42 (sleep)".to_vec())),
        Err("malformed /proc/42/stat".to_string())
    );
    for (state, live) in [
        ("R", true),
        ("S", true),
        ("T", true),
        ("Z", false),
        ("X", false),
    ] {
        let stat = format!("42 (s)eep) {state} 1 42").into_bytes();
        assert_eq!(linux_descendant_running(42, Ok(stat)), Ok(live));
    }
    Ok(())
}

/// Whether `pid` is still running. Gone and zombie both read `false`: an
/// orphan terminated in a container may stay a zombie until init reaps it.
#[cfg(unix)]
fn descendant_running(pid: u32) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    {
        linux_descendant_running(pid, std::fs::read(format!("/proc/{pid}/stat")))
    }
    #[cfg(not(target_os = "linux"))]
    {
        // No `/proc`: the orphan is re-parented to launchd/init, which reaps
        // it, so a terminated descendant stops answering the null signal.
        let pid = i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
            .ok_or_else(|| format!("descendant PID {pid} is out of range"))?;
        match rustix::process::test_kill_process(pid) {
            Ok(()) => Ok(true),
            Err(rustix::io::Errno::SRCH) => Ok(false),
            Err(error) => Err(format!("observe descendant {pid:?}: {error}")),
        }
    }
}

/// Wait up to five seconds for `pid` to stop running.
#[cfg(unix)]
fn descendant_stops_running(pid: u32) -> Result<bool, String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while descendant_running(pid)? {
        if Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(true)
}

/// End a test descendant the code under test left running.
#[cfg(unix)]
fn end_descendant(pid: u32) {
    if let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

#[cfg(unix)]
#[test]
fn ps_listing_reports_this_process_as_the_parent_of_its_child() -> Result<(), String> {
    // The real `ps` on this platform (macOS, the BSDs, and procps on Linux)
    // must answer the exact invocation the non-Linux sweep relies on.
    let mut owned =
        OwnedProcess::spawn(platform_sleep_command(60)).map_err(|error| error.to_string())?;
    let links = ps_parent_links();
    owned.terminate_tree()?;
    let child = (owned.id(), std::process::id());
    assert!(
        links.contains(&child),
        "`ps -A -o pid=,ppid=` did not list {child:?} among {} rows",
        links.len()
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn ps_route_sweep_terminates_a_wrappers_descendant() -> Result<(), String> {
    // #19417: the non-Linux production route (`ps` snapshot plus the shared
    // freeze-walk), driven directly so Linux runners prove it too.
    let (mut owned, descendant) = wrapper_with_descendant()?;
    stop_and_kill_descendants(owned.id(), ps_parent_links);
    // End the wrapper first: off Linux a terminated descendant is observable
    // only once its stopped parent is gone and init has reaped it.
    let terminated = owned.terminate_tree();
    let stopped = descendant_stops_running(descendant);
    if !matches!(stopped, Ok(true)) {
        end_descendant(descendant);
    }
    terminated?;
    assert!(
        stopped?,
        "descendant {descendant} kept running after the ps-route sweep"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn sweep_without_a_process_snapshot_leaves_the_descendant_running() -> Result<(), String> {
    // Control for the test above: with no parent links the sweep finds
    // nothing, so the descendant's end there comes from the `ps` snapshot.
    let (mut owned, descendant) = wrapper_with_descendant()?;
    stop_and_kill_descendants(owned.id(), Vec::new);
    let terminated = owned.terminate_tree();
    let running = descendant_running(descendant);
    end_descendant(descendant);
    terminated?;
    assert!(
        running?,
        "descendant {descendant} ended without a process snapshot"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn dropping_an_opted_in_owner_ends_a_wrappers_descendant() -> Result<(), String> {
    // #23708: an error return that drops the owner without `terminate_tree`
    // must not leave the program behind a wrapper `git` running.
    let (owned, descendant) = wrapper_with_descendant()?;
    drop(owned.sweep_descendants_on_terminate());
    let stopped = descendant_stops_running(descendant);
    if !matches!(stopped, Ok(true)) {
        end_descendant(descendant);
    }
    assert!(
        stopped?,
        "descendant {descendant} outlived an opted-in owner's drop"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn terminate_tree_sweeps_descendants_only_for_an_opted_in_owner() -> Result<(), String> {
    // The production dispatch: `/proc` on Linux, `ps` on macOS and the other
    // Unix platforms (#19412, #19417).
    let (owned, descendant) = wrapper_with_descendant()?;
    let mut owned = owned.sweep_descendants_on_terminate();
    let terminated = owned.terminate_tree();
    let stopped = descendant_stops_running(descendant);
    if !matches!(stopped, Ok(true)) {
        end_descendant(descendant);
    }
    terminated?;
    assert!(
        stopped?,
        "descendant {descendant} outlived an opted-in owner's termination"
    );

    // Without the opt-in the direct kill reaches only the primary.
    let (mut owned, descendant) = wrapper_with_descendant()?;
    let terminated = owned.terminate_tree();
    let running = descendant_running(descendant);
    end_descendant(descendant);
    terminated?;
    assert!(
        running?,
        "descendant {descendant} ended although the owner had not opted in"
    );
    Ok(())
}
