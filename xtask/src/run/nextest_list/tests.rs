//! Real child/pipe controls for the listing owner; no Cargo build is started.

use super::*;
use std::collections::BTreeMap;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;

fn native_args() -> Result<Vec<String>, String> {
    Ok(vec![
        "--".to_string(),
        std::env::current_exe()
            .map_err(|error| error.to_string())?
            .to_str()
            .ok_or("test executable path is not UTF-8")?
            .to_string(),
        "--list".to_string(),
        "--format".to_string(),
        "terse".to_string(),
    ])
}

fn context_env() -> BTreeMap<String, String> {
    [
        ("NEXTEST", "1"),
        ("NEXTEST_PROFILE", "ci"),
        ("NEXTEST_TEST_PHASE", "list"),
        ("NEXTEST_RUN_ID", "13be26b1-13e0-4c5d-a981-102030405060"),
        ("NEXTEST_BINARY_ID", "xtask::bin/xtask"),
        ("NEXTEST_WORKSPACE_ROOT", "/workspace/ripr"),
    ]
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .into_iter()
    .collect()
}

#[test]
fn context_accepts_only_the_two_native_listing_variants() -> Result<(), String> {
    let env = context_env();
    let normal = native_args()?;
    for ignored in [false, true] {
        let mut args = normal.clone();
        if ignored {
            args.push("--ignored".to_string());
        }
        let context = Context::parse(&args, |name| env.get(name).cloned())?;
        assert_eq!(context.argv, args[1..]);
    }
    for key in env.keys() {
        let mut missing = env.clone();
        missing.remove(key);
        let error = Context::parse(&normal, |name| missing.get(name).cloned())
            .err()
            .ok_or("missing native context was accepted")?;
        assert!(!error.is_empty());
    }
    for (key, value) in [
        ("NEXTEST_PROFILE", "default"),
        ("NEXTEST_TEST_PHASE", "run"),
        ("NEXTEST_RUN_ID", "../../other"),
        ("NEXTEST_WORKSPACE_ROOT", "relative"),
        ("NEXTEST_BINARY_ID", "bad\nidentity"),
    ] {
        let mut changed = env.clone();
        changed.insert(key.to_string(), value.to_string());
        let error = Context::parse(&normal, |name| changed.get(name).cloned())
            .err()
            .ok_or("invalid native context was accepted")?;
        assert!(!error.is_empty());
    }
    for changed in [
        normal[..normal.len() - 1].to_vec(),
        normal
            .iter()
            .map(|arg| arg.replace("--list", "--test"))
            .collect(),
        normal
            .iter()
            .map(|arg| arg.replace("terse", "pretty"))
            .collect(),
        {
            let mut args = normal.clone();
            args.push("--ignored".to_string());
            args.push("filter".to_string());
            args
        },
    ] {
        let error = Context::parse(&changed, |name| env.get(name).cloned())
            .err()
            .ok_or("changed native listing argv was accepted")?;
        assert!(error.contains("listing arguments"));
    }
    production_path_control("invalid-context")?;
    production_path_control("descriptor-refused")?;
    production_path_control("cancellation-refused")?;
    production_path_control("diagnostic-stdout-refused")?;
    production_path_control("diagnostic-stderr-refused")?;
    Ok(())
}

fn shell(script: &str, args: &[&str]) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script, "listing-control"]);
    command.args(args);
    command
}

#[test]
fn native_self_listing_preserves_both_byte_streams() -> Result<(), String> {
    let env = context_env();
    for ignored in [false, true] {
        let mut args = native_args()?;
        if ignored {
            args.push("--ignored".to_string());
        }
        let context = Context::parse(&args, |name| env.get(name).cloned())?;
        let baseline = crate::run::capture_bytes_in_dir_with_timeout(
            Path::new(&context.argv[0]),
            &context.argv[1..],
            &std::env::current_dir().map_err(|error| error.to_string())?,
            &[],
            &[],
            Duration::from_secs(30),
            "native listing byte control",
        )?;
        let mut command = Command::new(&context.argv[0]);
        command.args(&context.argv[1..]);
        let observed = capture(command, Duration::from_secs(30), STREAM_LIMIT, || None)?;
        assert!(baseline.status.is_some_and(|status| status.success()));
        assert!(!baseline.timed_out);
        assert_eq!(observed.reason, None);
        assert!(observed.status.is_some_and(|status| status.success()));
        assert!(observed.tree_settled);
        assert_eq!(observed.stdout?, baseline.stdout);
        assert_eq!(observed.stderr?, baseline.stderr);
    }
    let limit = Duration::from_secs(30);
    for (elapsed, cancellation, expected) in [
        (limit - Duration::from_nanos(1), None, 0),
        (limit, None, 124),
        (limit + Duration::from_nanos(1), None, 124),
        (limit, Some("interrupted"), 130),
        (limit, Some("terminated"), 143),
    ] {
        let reaped = AtomicBool::new(false);
        let observed = capture_with_observation(
            shell("exit 0", &[]),
            limit,
            STREAM_LIMIT,
            || {
                if reaped.load(Ordering::Relaxed) {
                    cancellation
                } else {
                    None
                }
            },
            |_| {
                reaped.store(true, Ordering::Relaxed);
                elapsed
            },
        )?;
        assert!(reaped.load(Ordering::Relaxed));
        assert!(observed.status.is_some_and(|status| status.success()));
        assert!(observed.tree_settled);
        assert_eq!(
            exit_code(observed.status, observed.reason.as_deref()),
            expected
        );
        assert_eq!(observed.stdout?, Vec::<u8>::new());
        assert_eq!(observed.stderr?, Vec::<u8>::new());
    }
    for elapsed in [
        Duration::ZERO,
        DRAIN_LIMIT,
        DRAIN_LIMIT + Duration::from_nanos(1),
    ] {
        for earlier_reason in [None, Some("terminated"), Some("incomplete_output")] {
            let ready = |bytes: &[u8]| -> Result<Receiver<StreamResult>, String> {
                let (tx, rx) = mpsc::channel();
                tx.send(Ok(bytes.to_vec()))
                    .map_err(|error| error.to_string())?;
                Ok(rx)
            };
            let mut stdout = None;
            let mut stderr = None;
            let mut reason = earlier_reason.map(str::to_string);
            drain_streams(
                &ready(b"out")?,
                &ready(b"err")?,
                &mut stdout,
                &mut stderr,
                &mut reason,
                || elapsed,
            );
            assert_eq!(stdout, Some(Ok(b"out".to_vec())));
            assert_eq!(stderr, Some(Ok(b"err".to_vec())));
            let expected = earlier_reason
                .map(str::to_string)
                .or_else(|| (elapsed >= DRAIN_LIMIT).then(|| "listing_drain_deadline".to_string()));
            assert_eq!(reason, expected, "late EOF cannot bypass the drain refusal");
        }
    }
    Ok(())
}

#[test]
fn substantial_parallel_streams_and_native_failures_are_preserved() -> Result<(), String> {
    let script = "i=0; while [ \"$i\" -lt 12000 ]; do \
                  printf 'stdout-line\\n'; printf 'stderr-line\\n' >&2; \
                  i=$((i + 1)); done; exit 37";
    let observed = capture(
        shell(script, &[]),
        Duration::from_secs(10),
        STREAM_LIMIT,
        || None,
    )?;
    assert_eq!(observed.reason, None);
    assert_eq!(exit_code(observed.status, None), 37);
    assert!(observed.tree_settled);
    assert_eq!(observed.stdout?, b"stdout-line\n".repeat(12000));
    assert_eq!(observed.stderr?, b"stderr-line\n".repeat(12000));
    let signal = capture(
        shell("kill -TERM $$", &[]),
        Duration::from_secs(3),
        STREAM_LIMIT,
        || None,
    )?;
    assert_eq!(signal.reason, None);
    assert_eq!(signal.status.and_then(|status| status.signal()), Some(15));
    assert_eq!(exit_code(signal.status, None), 143);
    Ok(())
}

#[test]
fn overflow_refuses_complete_output() -> Result<(), String> {
    let observed = capture(
        shell("printf '01234567890123456789'; sleep 10", &[]),
        Duration::from_secs(3),
        8,
        || None,
    )?;
    assert_eq!(observed.reason.as_deref(), Some("incomplete_output"));
    assert!(observed.tree_settled);
    let mut terminal = json!({});
    record_stream(&mut terminal, "stdout", &observed.stdout);
    assert_eq!(terminal["stdout_bytes"], Value::Null);
    assert_eq!(
        terminal["stdout_error"],
        json!(observed.stdout.as_ref().err())
    );
    let stderr = capture(
        shell("printf '01234567890123456789' >&2; sleep 10", &[]),
        Duration::from_secs(3),
        8,
        || None,
    )?;
    assert_eq!(stderr.reason.as_deref(), Some("incomplete_output"));
    assert!(stderr.tree_settled);
    assert_eq!(exit_code(stderr.status, stderr.reason.as_deref()), 125);
    record_stream(&mut terminal, "stderr", &stderr.stderr);
    assert_eq!(terminal["stderr_bytes"], Value::Null);
    assert_eq!(
        terminal["stderr_error"],
        json!(stderr.stderr.as_ref().err())
    );
    let error = observed
        .stdout
        .err()
        .ok_or("overflow was published as complete")?;
    assert!(
        error.contains("budget") || error.contains("limit"),
        "{error}"
    );
    assert_ne!(exit_code(observed.status, observed.reason.as_deref()), 0);
    Ok(())
}

#[derive(Clone)]
struct Bytes(Arc<Mutex<Vec<u8>>>);

impl Write for Bytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .map_err(|error| std::io::Error::other(error.to_string()))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn forwarding_keeps_bytes_and_refuses_a_blocked_reader() -> Result<(), String> {
    if let Some(role) = std::env::var_os(ROLE) {
        return production_control_child(role.to_str().ok_or("invalid control role")?);
    }
    let stdout = Bytes(Arc::new(Mutex::new(Vec::new())));
    let stderr = Bytes(Arc::new(Mutex::new(Vec::new())));
    let out = vec![b'x'; 128 * 1024];
    let err = vec![b'y'; 128 * 1024];
    relay(
        (stdout.clone(), stderr.clone()),
        (out.clone(), err.clone()),
        Duration::from_secs(2),
        || None,
    )?;
    assert_eq!(*stdout.0.lock().map_err(|error| error.to_string())?, out);
    assert_eq!(*stderr.0.lock().map_err(|error| error.to_string())?, err);

    let (writer, reader) = UnixStream::pair().map_err(|error| error.to_string())?;
    let error = relay(
        (writer, std::io::sink()),
        (vec![b'x'; 4 * 1024 * 1024], Vec::new()),
        Duration::from_millis(30),
        || None,
    )
    .err()
    .ok_or("a non-draining output pipe was accepted")?;
    assert_eq!(error, "listing_output_deadline");
    // Closing the reader releases the real blocked writer before the test ends.
    drop(reader);
    let deadline_error = error;
    let (writer, reader) = UnixStream::pair().map_err(|error| error.to_string())?;
    drop(reader);
    let io_error = relay(
        (writer, std::io::sink()),
        (b"closed reader".to_vec(), Vec::new()),
        Duration::from_secs(1),
        || None,
    )
    .err()
    .ok_or("a closed output reader was accepted")?;
    let limit = Duration::from_secs(30);
    for (relay_error, relay_code) in [(&deadline_error, 124), (&io_error, 125)] {
        for (elapsed, cancellation, expected_capture, expected_code) in [
            (limit, None, Some("listing_deadline"), 124),
            (Duration::ZERO, Some("terminated"), Some("terminated"), 143),
            (Duration::ZERO, None, None, relay_code),
        ] {
            let reaped = AtomicBool::new(false);
            let captured = capture_with_observation(
                shell("exit 37", &[]),
                limit,
                STREAM_LIMIT,
                || {
                    reaped
                        .load(Ordering::Relaxed)
                        .then_some(cancellation)
                        .flatten()
                },
                |_| {
                    reaped.store(true, Ordering::Relaxed);
                    elapsed
                },
            )?;
            assert_eq!(captured.reason.as_deref(), expected_capture);
            assert_eq!(captured.status.and_then(|status| status.code()), Some(37));
            assert!(captured.tree_settled);
            let mut terminal = json!({"child_exit": 37});
            let reason = record_relay(&mut terminal, captured.reason, Err(relay_error.to_string()));
            let expected = expected_capture.unwrap_or(relay_error);
            assert_eq!(reason.as_deref(), Some(expected));
            assert_eq!(terminal["relay_error"], bounded_error(relay_error));
            assert_eq!(terminal["output_complete"], false);
            assert_eq!(terminal["child_exit"], 37);
            assert_eq!(exit_code(captured.status, reason.as_deref()), expected_code);
        }
    }
    for (timeout, reason, expected) in [
        (Duration::from_secs(1), Some("terminated"), "terminated"),
        (Duration::ZERO, None, "listing_output_deadline"),
        (Duration::ZERO, Some("interrupted"), "interrupted"),
    ] {
        let ready = || -> Result<Receiver<Result<(), String>>, String> {
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(())).map_err(|error| error.to_string())?;
            Ok(rx)
        };
        let error = relay_writers(&[ready()?, ready()?], timeout, || reason)
            .err()
            .ok_or("completed output bypassed a pending relay refusal")?;
        assert_eq!(error, expected);
    }
    production_path_control("draining")?;
    production_path_control("blocked")?;
    for role in [
        "stdout-reader-refused",
        "stderr-reader-refused",
        "stdout-writer-refused",
        "stderr-writer-refused-blocked",
    ] {
        production_path_control(role)?;
    }
    pending_tail_exit_control()?;
    Ok(())
}

pub(super) fn installation_control(owner: &mut Cancellation) {
    if std::env::var(ROLE).as_deref() == Ok("cancellation-refused") {
        owner.parent = None;
    }
}

pub(super) fn before_relay_control(
    cancelled: impl Fn() -> Option<&'static str>,
) -> Result<(), String> {
    if std::env::var(ROLE).as_deref() != Ok("pending-tail") {
        return Ok(());
    }
    // Both workers have started, but the production relay clock has not.
    // The parent must complete real backpressure and deliver TERM first.
    let setup = Instant::now();
    loop {
        match cancelled() {
            Some("terminated") => return Ok(()),
            Some(other) => return Err(format!("pending-tail setup refused: {other}")),
            None => {}
        }
        if setup.elapsed() >= Duration::from_secs(15) {
            return Err("pending-tail setup did not observe TERM".to_string());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

pub(super) fn spawn_control(
    name: &str,
    start: impl FnOnce() -> std::io::Result<thread::JoinHandle<()>>,
) -> std::io::Result<thread::JoinHandle<()>> {
    let role = std::env::var(ROLE).unwrap_or_default();
    let failed = match role.as_str() {
        "stdout-reader-refused" => "stdout-reader",
        "stderr-reader-refused" => "stderr-reader",
        "stdout-writer-refused" | "diagnostic-stdout-refused" => "stdout-writer",
        "stderr-writer-refused-blocked" | "diagnostic-stderr-refused" => "stderr-writer",
        _ => return start(),
    };
    if name != failed {
        return start();
    }
    let prepare = || -> Result<(), String> {
        let root = PathBuf::from(std::env::var_os(ROOT).ok_or("missing control root")?);
        if name.ends_with("-reader") {
            let started = Instant::now();
            let text = loop {
                let text = wait_file(&root.join("children"))?;
                if text.ends_with('\n') {
                    break text;
                }
                if started.elapsed() >= Duration::from_secs(3) {
                    return Err("worker subjects were not completely published".to_string());
                }
                thread::sleep(Duration::from_millis(1));
            };
            live_children(&text)?;
            fs::write(root.join("spawn-subjects"), text).map_err(|e| e.to_string())?;
        } else if role == "stderr-writer-refused-blocked" {
            assert_eq!(wait_file(&root.join("writer-entered"))?, "writing");
        }
        Ok(())
    };
    prepare().map_err(std::io::Error::other)?;
    // Return the same error type as Builder::spawn without exhausting the OS.
    // Dropping the uncalled closure closes the unacquired worker's descriptor.
    Err(std::io::Error::other("controlled worker creation refusal"))
}

pub(super) fn before_write_control(name: &str) -> std::io::Result<()> {
    if name == "stdout-writer"
        && std::env::var(ROLE).as_deref() == Ok("stderr-writer-refused-blocked")
    {
        let root =
            std::env::var_os(ROOT).ok_or_else(|| std::io::Error::other("missing control root"))?;
        fs::write(PathBuf::from(root).join("writer-entered"), b"writing")?;
    }
    Ok(())
}

const OUTPUT_MARKER: &[u8] = b"--listing-control-output--\n";

fn production_control_child(role: &str) -> Result<(), String> {
    let root = PathBuf::from(std::env::var_os(ROOT).ok_or("missing control root")?);
    let executable = root.join("native-list");
    let mut args = vec!["nextest-list".to_string()];
    let mut native = native_args()?;
    native[1] = executable
        .to_str()
        .ok_or("invalid native control path")?
        .to_string();
    args.extend(native);
    // The parent drains the libtest prelude through this marker before it may
    // withhold output. No harness startup write can become the blocked witness.
    std::io::stdout()
        .flush()
        .map_err(|error| error.to_string())?;
    stdout_file()?
        .write_all(OUTPUT_MARKER)
        .map_err(|error| error.to_string())?;
    if role == "descriptor-refused" {
        let resource = rustix::process::Resource::Nofile;
        let mut limit = rustix::process::getrlimit(resource);
        limit.current = Some(3);
        rustix::process::setrlimit(resource, limit).map_err(|error| error.to_string())?;
    }
    crate::native_libtest::run(&args)?;
    Err("the dedicated listing entry returned instead of exiting".to_string())
}

fn output_after_entry<R: std::io::Read + Send + 'static>(mut stdout: R) -> Result<R, String> {
    let (tx, rx) = mpsc::channel();
    let _reader = thread::spawn(move || {
        let result = (|| {
            let mut prelude = Vec::new();
            loop {
                let mut byte = [0];
                stdout
                    .read_exact(&mut byte)
                    .map_err(|error| format!("read production entry: {error}"))?;
                prelude.push(byte[0]);
                if prelude.ends_with(OUTPUT_MARKER) {
                    return Ok(stdout);
                }
                if prelude.len() >= FRAME_LIMIT {
                    return Err("production entry exceeded the prelude bound".to_string());
                }
            }
        })();
        let _ = tx.send(result);
    });
    rx.recv_timeout(Duration::from_secs(3))
        .map_err(|error| format!("production entry was not observed: {error}"))?
}

fn production_path_control(role: &str) -> Result<(), String> {
    let root = crate::tests::temp_dir(&format!("listing-output-{role}"));
    let executable = root.join("native-list");
    let mut expected = b"stdout-line\n".repeat(256 * 1024);
    expected.extend_from_slice(b"tail-without-newline");
    fs::write(root.join("native-stdout"), &expected).map_err(|error| error.to_string())?;
    fs::write(
        &executable,
        "#!/bin/sh\nprintf started > \"$NEXTEST_WORKSPACE_ROOT/child-ran\"\n\
         /bin/cat \"$NEXTEST_WORKSPACE_ROOT/native-stdout\"\n\
         printf 'stderr-without-newline' >&2\n",
    )
    .map_err(|error| error.to_string())?;
    if role.ends_with("reader-refused") {
        fs::write(
            &executable,
            "#!/bin/sh\ntrap '' TERM INT\nsleep 30 & \
             printf '%s %s\\n' \"$$\" \"$!\" > \"$NEXTEST_WORKSPACE_ROOT/children\"\nwait\n",
        )
        .map_err(|error| error.to_string())?;
    } else if role == "stdout-writer-refused" {
        File::options()
            .append(true)
            .open(&executable)
            .and_then(|mut file| file.write_all(b"exit 37\n"))
            .map_err(|error| error.to_string())?;
    }
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let current = std::env::current_exe().map_err(|error| error.to_string())?;
    let test = concat!(
        module_path!(),
        "::forwarding_keeps_bytes_and_refuses_a_blocked_reader"
    )
    .split_once("::")
    .ok_or("missing test module prefix")?
    .1;
    let mut command = shell(
        "exec \"$@\"",
        &[
            current.to_str().ok_or("invalid test executable path")?,
            test,
            "--exact",
            "--nocapture",
        ],
    );
    command
        .envs(context_env())
        .env(ROLE, role)
        .env(ROOT, &root)
        .env("NEXTEST_WORKSPACE_ROOT", &root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if role == "invalid-context" || role.starts_with("diagnostic-") {
        command.env("NEXTEST_PROFILE", "default");
    }
    let mut child = OwnedProcess::spawn_isolated(command).map_err(|error| error.to_string())?;
    let (_, stderr_rx) = super::super::spawn_byte_reader_channel(
        child.stderr_pipe().take().ok_or("missing control stderr")?,
        Some(("stderr", STREAM_LIMIT)),
    );
    let stdout = output_after_entry(child.stdout_pipe().take().ok_or("missing control stdout")?)?;
    let mut held_stdout = Some(stdout);
    let stdout_rx = if matches!(role, "blocked" | "stderr-writer-refused-blocked") {
        None
    } else {
        Some(
            super::super::spawn_byte_reader_channel(
                held_stdout.take().ok_or("missing control stdout")?,
                Some(("stdout", STREAM_LIMIT)),
            )
            .1,
        )
    };
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() >= Duration::from_secs(12) {
            timed_out = true;
            child.terminate_tree()?;
            break child
                .try_wait()
                .map_err(|error| error.to_string())?
                .ok_or("control primary was not reaped after cleanup")?;
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert!(!timed_out, "production listing exit stalled for {role}");
    let stdout = if let Some(rx) = stdout_rx {
        rx.recv_timeout(Duration::from_secs(3))
            .map_err(|error| error.to_string())??
    } else {
        // Only drain after observing the production wrapper's terminal status.
        // Its owned group is settled, so no descendant can retain this pipe.
        let mut bytes = Vec::new();
        held_stdout
            .take()
            .ok_or("missing held control stdout")?
            .take(u64::try_from(STREAM_LIMIT + 1).map_err(|error| error.to_string())?)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        assert!(bytes.len() <= STREAM_LIMIT);
        bytes
    };
    let stderr = stderr_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|error| error.to_string())??;
    match role {
        "draining" => {
            assert_eq!(status.code(), Some(0));
            assert_eq!(stdout, expected);
            assert_eq!(stderr, b"stderr-without-newline");
        }
        "blocked" => {
            assert_eq!(status.code(), Some(124));
            assert_eq!(
                fs::read_to_string(root.join("child-ran")).map_err(|error| error.to_string())?,
                "started"
            );
            let context = Context::parse(&native_args()?, |name| {
                let mut env = context_env();
                env.insert(
                    "NEXTEST_WORKSPACE_ROOT".to_string(),
                    root.to_string_lossy().into_owned(),
                );
                env.get(name).cloned()
            })?;
            let report =
                fs::read_to_string(context.report_path()).map_err(|error| error.to_string())?;
            let frames: Vec<Value> = report
                .lines()
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()
                .map_err(|error| error.to_string())?;
            let terminal = frames.last().ok_or("missing production terminal frame")?;
            assert_eq!(frames.len(), 2);
            assert_eq!(terminal["event"], "finished");
            assert_eq!(terminal["child_exit"], 0);
            assert_eq!(terminal["tree_settled"], true);
            assert_eq!(terminal["stdout_bytes"], expected.len());
            assert!(expected.starts_with(&stdout));
            assert!(stdout.len() < expected.len());
            assert_eq!(terminal["reason"], "listing_output_deadline");
            assert_eq!(terminal["output_complete"], false);
            assert_eq!(terminal["wrapper_exit"], 124);
        }
        "diagnostic-stdout-refused" | "diagnostic-stderr-refused" => {
            assert_eq!(status.code(), Some(125));
            assert!(stdout.is_empty() && stderr.is_empty());
            assert!(!root.join("child-ran").exists());
            assert!(!root.join("target/nextest/ci/discovery").exists());
        }
        "stdout-reader-refused"
        | "stderr-reader-refused"
        | "stdout-writer-refused"
        | "stderr-writer-refused-blocked" => {
            assert_eq!(status.code(), Some(125));
            assert!(stderr.is_empty());
            let report = root
                .join("target/nextest/ci/discovery")
                .join("13be26b1-13e0-4c5d-a981-102030405060.jsonl");
            let frames: Vec<Value> = fs::read_to_string(report)
                .map_err(|e| e.to_string())?
                .lines()
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?;
            assert_eq!(frames.len(), 2);
            assert_eq!(frames[0]["event"], "started");
            let terminal = &frames[1];
            assert_eq!(terminal["event"], "finished");
            assert_eq!(terminal["wrapper_exit"], 125);
            assert_eq!(terminal["output_complete"], false);
            assert_eq!(terminal["tree_settled"], true);
            let name = role.split("-refused").next().ok_or("missing worker name")?;
            assert_eq!(
                terminal["reason"],
                format!("start listing {name}: controlled worker creation refusal")
            );
            if role.ends_with("reader-refused") {
                assert!(stdout.is_empty());
                assert_eq!(terminal["child_signal"], 9);
                let pids = wait_file(&root.join("spawn-subjects"))?;
                assert_eq!(pids.split_whitespace().count(), 2);
                for pid in pids.split_whitespace() {
                    let pid = pid.parse::<u32>().map_err(|e| e.to_string())?;
                    assert!(!live(pid)?, "worker refusal left a live child {pid}");
                }
                let stream = if role.starts_with("stdout") {
                    "stdout"
                } else {
                    "stderr"
                };
                assert_eq!(terminal[format!("{stream}_error")], terminal["reason"]);
            } else {
                let native_exit = if role == "stdout-writer-refused" {
                    37
                } else {
                    0
                };
                assert_eq!(terminal["child_exit"], native_exit);
                assert!(expected.starts_with(&stdout));
            }
        }
        "invalid-context" | "descriptor-refused" | "cancellation-refused" => {
            assert_eq!(status.code(), Some(125));
            assert!(stdout.is_empty(), "refusal wrote child stdout");
            assert!(!root.join("child-ran").exists());
            let diagnostic = std::str::from_utf8(&stderr).map_err(|error| error.to_string())?;
            let expected = match role {
                "invalid-context" => "listing context requires NEXTEST_PROFILE=ci",
                "descriptor-refused" => "duplicate listing stdout:",
                _ => "listing cancellation: listing wrapper has no live parent identity",
            };
            assert!(diagnostic.contains(expected), "{diagnostic}");
            assert!(stderr.len() < FRAME_LIMIT);
            assert!(!root.join("target/nextest/ci/discovery").exists());
        }
        _ => return Err("unknown production output control".to_string()),
    }
    // All status, output and refusal checks precede fixture deletion.
    fs::remove_dir_all(root).map_err(|error| error.to_string())
}

const PENDING_TAIL: &[u8] = b"pending-tail";

pub(super) fn after_write_control(bytes: &[u8]) -> std::io::Result<()> {
    if std::env::var(ROLE).as_deref() != Ok("pending-tail") || bytes != PENDING_TAIL {
        return Ok(());
    }
    let root =
        std::env::var_os(ROOT).ok_or_else(|| std::io::Error::other("missing control root"))?;
    fs::write(PathBuf::from(root).join("write-complete"), b"ready")?;
    // The relay must refuse without waiting for this worker. For global Stdout,
    // this is the precise unlocked interval in which the tail remains buffered.
    loop {
        thread::park();
    }
}

fn pending_tail_exit_control() -> Result<(), String> {
    let root = crate::tests::temp_dir("listing-pending-tail");
    let executable = root.join("native-list");
    fs::write(&executable, "#!/bin/sh\nprintf pending-tail\n")
        .map_err(|error| error.to_string())?;
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let current = std::env::current_exe().map_err(|error| error.to_string())?;
    let test = concat!(
        module_path!(),
        "::forwarding_keeps_bytes_and_refuses_a_blocked_reader"
    )
    .split_once("::")
    .ok_or("missing test module prefix")?
    .1;
    let (reader, mut filler) = UnixStream::pair().map_err(|error| error.to_string())?;
    let output = std::os::fd::OwnedFd::from(filler.try_clone().map_err(|error| error.to_string())?);
    let mut command = shell(
        "exec \"$@\"",
        &[
            current.to_str().ok_or("invalid test executable path")?,
            test,
            "--exact",
            "--nocapture",
        ],
    );
    command
        .envs(context_env())
        .env(ROLE, "pending-tail")
        .env(ROOT, &root)
        .env("NEXTEST_WORKSPACE_ROOT", &root)
        .stdout(Stdio::from(output))
        .stderr(Stdio::piped());
    let mut child = OwnedProcess::spawn_isolated(command).map_err(|error| error.to_string())?;
    let (_, stderr_rx) = super::super::spawn_byte_reader_channel(
        child.stderr_pipe().take().ok_or("missing control stderr")?,
        Some(("stderr", STREAM_LIMIT)),
    );
    let reader = output_after_entry(reader)?;
    assert_eq!(wait_file(&root.join("write-complete"))?, "ready");
    // The selected worker has returned from write_all and cannot enter flush.
    // Fill the same open socket description, then restore blocking mode before
    // asking the real wrapper to leave through its dedicated process exit.
    filler
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let filled = (|| -> Result<usize, String> {
        let block = [b'f'; 4096];
        let mut count = 0;
        loop {
            match filler.write(&block) {
                Ok(0) => return Err("control filler made no progress".to_string()),
                Ok(written) => count += written,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(count),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.to_string()),
            }
            if count >= STREAM_LIMIT {
                return Err("control output did not reach backpressure".to_string());
            }
        }
    })();
    filler
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    let filled = filled?;
    assert!(filled > 0);
    let pid = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .ok_or("invalid wrapper PID")?;
    let handle = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
        .map_err(|error| error.to_string())?;
    rustix::process::pidfd_send_signal(&handle, rustix::process::Signal::TERM)
        .map_err(|error| error.to_string())?;
    let waiting = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if waiting.elapsed() >= Duration::from_secs(8) {
            timed_out = true;
            child.terminate_tree()?;
            break child
                .try_wait()
                .map_err(|error| error.to_string())?
                .ok_or("pending-tail primary was not reaped")?;
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert!(
        !timed_out,
        "process exit tried to flush a buffered stdout tail"
    );
    assert_eq!(status.code(), Some(143));
    // No flush-blocked worker or writer endpoint may survive the observed exit.
    drop(filler);
    let mut stdout = Vec::new();
    reader
        .take(u64::try_from(STREAM_LIMIT + 1).map_err(|error| error.to_string())?)
        .read_to_end(&mut stdout)
        .map_err(|error| error.to_string())?;
    let mut expected = PENDING_TAIL.to_vec();
    expected.extend(std::iter::repeat_n(b'f', filled));
    assert_eq!(stdout, expected);
    assert_eq!(
        stderr_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|error| error.to_string())??,
        Vec::<u8>::new()
    );
    fs::remove_dir_all(root).map_err(|error| error.to_string())
}

fn wait_file(path: &Path) -> Result<String, String> {
    let start = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && !text.is_empty()
        {
            return Ok(text);
        }
        if start.elapsed() >= Duration::from_secs(3) {
            return Err(format!("control did not acknowledge {}", path.display()));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn live(pid: u32) -> Result<bool, String> {
    stat_reports_live(fs::read_to_string(format!("/proc/{pid}/stat")))
}

/// Read a `/proc/<pid>/stat` answer as liveness. A task reaped between the
/// directory lookup and the read answers `ESRCH`, not `ENOENT`; both mean the
/// process is gone, as `linux_group_is_quiescent` in `process_owner` already
/// reads them. Treating `ESRCH` as an error made the descendant-death check
/// fail at random right after the SIGKILL it was verifying.
fn stat_reports_live(stat: std::io::Result<String>) -> Result<bool, String> {
    match stat {
        Ok(stat) => {
            let (_, fields) = stat
                .rsplit_once(')')
                .ok_or("malformed control process stat")?;
            Ok(!matches!(fields.split_whitespace().next(), Some("Z" | "X")))
        }
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.to_string()),
    }
}

#[test]
fn stat_liveness_reads_a_reaped_task_as_gone() {
    let gone = |code: rustix::io::Errno| {
        stat_reports_live(Err(std::io::Error::from_raw_os_error(code.raw_os_error())))
    };
    assert_eq!(gone(rustix::io::Errno::SRCH), Ok(false));
    assert_eq!(gone(rustix::io::Errno::NOENT), Ok(false));
    assert_eq!(
        gone(rustix::io::Errno::ACCESS),
        Err(
            std::io::Error::from_raw_os_error(rustix::io::Errno::ACCESS.raw_os_error()).to_string()
        )
    );
    assert_eq!(stat_reports_live(Ok("1 (sh) S 0".to_string())), Ok(true));
    assert_eq!(stat_reports_live(Ok("1 (a) b) Z 0".to_string())), Ok(false));
}

fn live_children(text: &str) -> Result<[u32; 2], String> {
    let pids = text
        .split_whitespace()
        .map(|field| field.parse::<u32>().map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let pids: [u32; 2] = pids.try_into().map_err(|pids: Vec<u32>| {
        format!("control needs exactly two child PIDs, found {}", pids.len())
    })?;
    if pids[0] == pids[1] {
        return Err("control primary and descendant must differ".to_string());
    }
    for pid in pids {
        if !live(pid)? {
            return Err(format!(
                "control descendant {pid} was not live before cancellation"
            ));
        }
    }
    Ok(pids)
}

const ROLE: &str = "RIPR_LIST_OWNER_CONTROL";
const ROOT: &str = "RIPR_LIST_OWNER_CONTROL_ROOT";

fn cancellation_child(role: &str, root: &Path) -> Result<(), String> {
    if role == "orphan" {
        // Keep the outer test session as the final cleanup owner, but leave the
        // intermediary's group before it exits. Its normal group settlement
        // must not be mistaken for this wrapper observing parent death.
        rustix::process::setpgid(None, None).map_err(|error| error.to_string())?;
    } else {
        crate::run::test_session::enter_test_session()?;
    }
    if role == "parent" {
        let current = std::env::current_exe().map_err(|error| error.to_string())?;
        let test = concat!(
            module_path!(),
            "::deadline_and_signals_settle_owned_descendants"
        )
        .split_once("::")
        .ok_or("missing test module prefix")?
        .1;
        let mut intermediary = shell(
            "\"$1\" \"$2\" --exact --nocapture & \
             while [ ! -s \"$3/children-live\" ]; do sleep 0.01; done",
            &[
                current.to_str().ok_or("invalid test executable path")?,
                test,
                root.to_str().ok_or("invalid test fixture path")?,
            ],
        );
        intermediary.env(ROLE, "orphan");
        let observed = capture(intermediary, Duration::from_secs(5), STREAM_LIMIT, || None)?;
        assert_eq!(observed.reason, None);
        assert!(observed.status.is_some_and(|status| status.success()));
        assert_eq!(wait_file(&root.join("parent-observed"))?, "parent_exited");
        let owner = wait_file(&root.join("owner"))?
            .parse::<u32>()
            .map_err(|error| error.to_string())?;
        let waiting = Instant::now();
        while live(owner)? && waiting.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!live(owner)?, "orphaned wrapper did not finish");
        return Ok(());
    }
    let owner = Cancellation::install()?;
    fs::write(root.join("owner"), std::process::id().to_string())
        .map_err(|error| error.to_string())?;
    let marker = root.join("children");
    let path = marker.to_str().ok_or("invalid control marker path")?;
    let script = if role == "dead-descendant" {
        // Reap a real child before publishing its PID. Without the live-subject
        // check this fixture would falsely pass the later death assertions.
        "trap '' TERM INT; sleep 0 & descendant=$!; wait \"$descendant\"; \
         printf '%s %s\\n' \"$$\" \"$descendant\" > \"$1\"; \
         while :; do sleep 1; done"
    } else {
        "trap '' TERM INT; sleep 30 & printf '%s %s\\n' \"$$\" \"$!\" > \"$1\"; wait"
    };
    let command = shell(script, &[path]);
    let timeout = if matches!(role, "deadline" | "dead-descendant") {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(5)
    };
    let observed = std::cell::RefCell::new(None);
    let result = capture(command, timeout, STREAM_LIMIT, || {
        let needs_observation = observed.borrow().is_none();
        if needs_observation
            && let Ok(text) = fs::read_to_string(&marker)
            && text.ends_with('\n')
        {
            let checked = live_children(&text).and_then(|pids| {
                fs::write(root.join("children-live"), b"live")
                    .map_err(|error| error.to_string())?;
                Ok(pids)
            });
            *observed.borrow_mut() = Some(checked);
        }
        if observed.borrow().as_ref().is_some_and(Result::is_err) {
            Some("control_child_setup_failed")
        } else {
            owner.reason()
        }
    })?;
    let children = observed
        .into_inner()
        .ok_or("control never observed live children before cancellation")??;
    let expected = match role {
        "deadline" | "dead-descendant" => "listing_deadline",
        "int" => "interrupted",
        "term" => "terminated",
        "orphan" => "parent_exited",
        _ => return Err("unknown cancellation control".to_string()),
    };
    assert_eq!(result.reason.as_deref(), Some(expected));
    assert!(result.tree_settled);
    let primary = result
        .status
        .ok_or("listing primary has no reaped terminal status")?;
    assert!(!primary.success(), "cancelled primary exited successfully");
    for pid in children {
        assert!(!live(pid)?, "owned descendant {pid} remains live");
    }
    if role == "orphan" {
        fs::write(root.join("parent-observed"), "parent_exited")
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn deadline_and_signals_settle_owned_descendants() -> Result<(), String> {
    if let Some(role) = std::env::var_os(ROLE) {
        let root = PathBuf::from(std::env::var_os(ROOT).ok_or("missing control root")?);
        return cancellation_child(role.to_str().ok_or("invalid control role")?, &root);
    }
    let current = std::env::current_exe().map_err(|error| error.to_string())?;
    let test = concat!(
        module_path!(),
        "::deadline_and_signals_settle_owned_descendants"
    )
    .split_once("::")
    .ok_or("missing test module prefix")?
    .1;
    let mut unrelated =
        OwnedProcess::spawn_isolated(shell("sleep 30", &[])).map_err(|error| error.to_string())?;
    let observation: Result<(), String> = (|| {
        for role in ["deadline", "int", "term", "parent", "dead-descendant"] {
            let root = crate::tests::temp_dir(&format!("listing-{role}-control"));
            let marker_root = root.clone();
            let signal = matches!(role, "int" | "term").then(|| {
                thread::spawn(move || -> Result<(), String> {
                    let owner = wait_file(&marker_root.join("owner"))?
                        .parse::<i32>()
                        .map_err(|error| error.to_string())?;
                    let pid = rustix::process::Pid::from_raw(owner).ok_or("invalid owner PID")?;
                    // ESRCH means the owner already exited before the signal
                    // arrived (#17047). That is not this thread's verdict: the
                    // owner's exit status and output, asserted below, report
                    // why it ended, and a successful exit there requires the
                    // expected cancellation reason.
                    let settled = |error: rustix::io::Errno| {
                        if error == rustix::io::Errno::SRCH {
                            Ok(())
                        } else {
                            Err(error.to_string())
                        }
                    };
                    // Pin the owner's identity before waiting, so a reused PID
                    // can never receive the signal.
                    let handle = match rustix::process::pidfd_open(
                        pid,
                        rustix::process::PidfdFlags::empty(),
                    ) {
                        Ok(handle) => handle,
                        Err(error) => return settled(error),
                    };
                    wait_file(&marker_root.join("children-live"))?;
                    live_children(&wait_file(&marker_root.join("children"))?)?;
                    let signal = if role == "int" {
                        rustix::process::Signal::INT
                    } else {
                        rustix::process::Signal::TERM
                    };
                    rustix::process::pidfd_send_signal(&handle, signal).or_else(settled)
                })
            });
            let result = crate::run::capture_isolated_test(
                current.to_str().ok_or("invalid test executable path")?,
                &[
                    test.to_string(),
                    "--exact".to_string(),
                    "--nocapture".to_string(),
                ],
                Some(Path::new(env!("CARGO_MANIFEST_DIR"))),
                &[
                    (ROLE, role),
                    (ROOT, root.to_str().ok_or("invalid fixture path")?),
                ],
                Duration::from_secs(8),
                "native listing cancellation control",
            )?;
            if let Some(signal) = signal {
                signal.join().map_err(|error| {
                    let message = error
                        .downcast_ref::<&str>()
                        .copied()
                        .unwrap_or("non-string");
                    format!("signal control panicked: {message}")
                })??;
            }
            assert!(!result.output.timed_out);
            if role == "dead-descendant" {
                assert!(result.output.status.is_some_and(|status| !status.success()));
                let diagnostic = format!("{}{}", result.output.stdout, result.output.stderr);
                assert!(
                    diagnostic.contains("was not live before cancellation"),
                    "{diagnostic}"
                );
            } else {
                assert!(
                    result.output.status.is_some_and(|status| status.success()),
                    "{}",
                    result.output.stderr
                );
            }
            assert!(
                unrelated
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_none()
            );
            fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
        Ok(())
    })();
    let cleanup = unrelated.terminate_tree();
    observation?;
    cleanup
}

#[test]
fn changed_parent_identity_refuses_before_acquisition() -> Result<(), String> {
    let cancellation = Cancellation {
        parent: None,
        interrupt: Arc::new(AtomicBool::new(false)),
        terminate: Arc::new(AtomicBool::new(false)),
        registrations: Vec::new(),
    };
    assert_eq!(cancellation.reason(), Some("parent_exited"));
    let launches = std::cell::Cell::new(0);
    let acquire = |command: Command| {
        launches.set(launches.get() + 1);
        OwnedProcess::spawn_isolated(command).map_err(|error| error.to_string())
    };
    let error = capture_with_acquisition(
        shell("printf acquired", &[]),
        Duration::from_secs(1),
        STREAM_LIMIT,
        || cancellation.reason(),
        |elapsed| elapsed,
        acquire,
    )
    .err()
    .ok_or("changed parent identity was accepted")?;
    assert_eq!(error, "parent_exited");
    assert_eq!(launches.get(), 0, "changed parent acquired a child");
    let valid = Cancellation::install()?;
    let captured = capture_with_acquisition(
        shell("printf acquired", &[]),
        Duration::from_secs(30),
        STREAM_LIMIT,
        || valid.reason(),
        |elapsed| elapsed,
        acquire,
    )?;
    assert_eq!(
        launches.get(),
        1,
        "valid parent did not acquire exactly once"
    );
    assert_eq!(captured.reason, None);
    assert!(captured.status.is_some_and(|status| status.success()));
    assert!(captured.tree_settled);
    assert_eq!(captured.stdout?, b"acquired");
    assert_eq!(captured.stderr?, Vec::<u8>::new());
    Ok(())
}

fn frame_rollback_controls(root: &Path) -> Result<(), String> {
    let path = root.join("rollback.jsonl");
    let old = json!({"event": "existing"});
    append_frame(&path, &old)?;
    let before = fs::read(&path).map_err(|error| error.to_string())?;
    let attempted = json!({"event": "partial"});
    let error = append_frame_with(
        &path,
        &attempted,
        |file, bytes| {
            file.write_all(&bytes[..7])?;
            Err(std::io::Error::other("controlled partial frame write"))
        },
        |file, length| {
            assert_eq!(
                length,
                u64::try_from(before.len()).map_err(std::io::Error::other)?
            );
            let competing = File::options().write(true).open(&path)?;
            assert!(matches!(
                competing.try_lock(),
                Err(TryLockError::WouldBlock)
            ));
            file.set_len(length)
        },
    )
    .err()
    .ok_or("partial append was accepted")?;
    assert_eq!(error, "controlled partial frame write");
    assert_eq!(fs::read(&path).map_err(|error| error.to_string())?, before);
    let next = json!({"event": "next"});
    append_frame(&path, &next)?;
    let frames = fs::read_to_string(&path)
        .map_err(|error| error.to_string())?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    assert_eq!(frames, [old, next]);
    let before = fs::read(&path).map_err(|error| error.to_string())?;
    let rollback_error = append_frame_with(
        &path,
        &attempted,
        |file, bytes| {
            file.write_all(&bytes[..7])?;
            Err(std::io::Error::other("controlled partial frame write"))
        },
        |_file, _length| Err(std::io::Error::other("controlled rollback refusal")),
    )
    .err()
    .ok_or("failed append and rollback were accepted")?;
    assert!(rollback_error.starts_with("controlled partial frame write; "));
    assert!(rollback_error.contains("controlled rollback refusal"));
    let after = fs::read(&path).map_err(|error| error.to_string())?;
    assert!(after.starts_with(&before));
    assert_eq!(after.len(), before.len() + 7);
    Ok(())
}

#[test]
fn diagnostic_frames_are_bounded_and_not_child_output() -> Result<(), String> {
    let root = crate::tests::temp_dir("native-list-report");
    let path = root.join("report.jsonl");
    let context = Context::parse(&native_args()?, |name| context_env().get(name).cloned())?;
    append_frame(&path, &context.frame("started"))?;
    append_frame(&path, &context.frame("finished"))?;
    let text = fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let frames: Vec<Value> = text
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())?;
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["argv"][0], context.argv[0]);
    assert_eq!(frames[1]["event"], "finished");
    let mut terminal = context.frame("finished");
    for stream in ["stdout", "stderr"] {
        record_stream(&mut terminal, stream, &Ok(b"exact".to_vec()));
        assert_eq!(terminal[format!("{stream}_bytes")], 5);
        assert_eq!(terminal[format!("{stream}_error")], Value::Null);
        record_stream(&mut terminal, stream, &Err("\n\0".repeat(FRAME_LIMIT)));
        let error = terminal[format!("{stream}_error")]
            .as_str()
            .ok_or("bounded stream error was lost")?;
        assert_eq!(error.chars().count(), 524);
        assert!(error.ends_with(" [truncated]"));
    }
    let reason = record_relay(
        &mut terminal,
        Some("terminated".to_string()),
        Err("\n\0".repeat(FRAME_LIMIT)),
    );
    assert_eq!(reason.as_deref(), Some("terminated"));
    let relay_error = terminal["relay_error"].as_str().ok_or("lost relay error")?;
    assert_eq!(relay_error.chars().count(), 524);
    assert!(relay_error.ends_with(" [truncated]"));
    assert_eq!(terminal["output_complete"], false);
    let encoded = serde_json::to_string(&terminal).map_err(|error| error.to_string())?;
    assert!(encoded.len() < FRAME_LIMIT);
    assert_eq!(
        serde_json::from_str::<Value>(&encoded).map_err(|error| error.to_string())?,
        terminal
    );
    let before = fs::read(&path).map_err(|error| error.to_string())?;
    let error = append_frame(&path, &json!({"oversized": "x".repeat(FRAME_LIMIT)}))
        .err()
        .ok_or("oversized frame was published")?;
    assert!(error.contains("frame exceeds"));
    assert_eq!(fs::read(&path).map_err(|error| error.to_string())?, before);
    let blocked = path.join("blocked.jsonl");
    let error = append_frame(&blocked, &context.frame("started"))
        .err()
        .ok_or("evidence below a regular file was published")?;
    let diagnostic = Bytes(Arc::new(Mutex::new(Vec::new())));
    assert_eq!(evidence_failure(&blocked, &error, diagnostic.clone()), 125);
    let bytes = diagnostic.0.lock().map_err(|error| error.to_string())?;
    let text = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
    assert!(text.contains(&blocked.display().to_string()) && text.contains(&error));
    File::options()
        .write(true)
        .open(&path)
        .map_err(|error| error.to_string())?
        .set_len(REPORT_LIMIT)
        .map_err(|error| error.to_string())?;
    let error = append_frame(&path, &context.frame("started"))
        .err()
        .ok_or("oversized report was extended")?;
    assert!(error.contains("evidence exceeds"));
    frame_rollback_controls(&root)?;
    fs::remove_dir_all(root).map_err(|error| error.to_string())
}
