//! Real child/pipe controls for the listing owner; no Cargo build is started.

use super::*;
use std::collections::BTreeMap;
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
    Ok(())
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
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let (_, fields) = stat
                .rsplit_once(')')
                .ok_or("malformed control process stat")?;
            Ok(!matches!(fields.split_whitespace().next(), Some("Z" | "X")))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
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
             while [ ! -s \"$3/children\" ]; do sleep 0.01; done",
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
    let command = shell(
        "trap '' TERM INT; sleep 30 & printf '%s %s\\n' \"$$\" \"$!\" > \"$1\"; wait",
        &[path],
    );
    let timeout = if role == "deadline" {
        Duration::from_secs(1)
    } else {
        Duration::from_secs(5)
    };
    let result = capture(command, timeout, STREAM_LIMIT, || owner.reason())?;
    let expected = match role {
        "deadline" => "listing_deadline",
        "int" => "interrupted",
        "term" => "terminated",
        "orphan" => "parent_exited",
        _ => return Err("unknown cancellation control".to_string()),
    };
    assert_eq!(result.reason.as_deref(), Some(expected));
    assert!(result.tree_settled);
    for field in wait_file(&marker)?.split_whitespace() {
        let pid = field.parse::<u32>().map_err(|error| error.to_string())?;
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
        for role in ["deadline", "int", "term", "parent"] {
            let root = crate::tests::temp_dir(&format!("listing-{role}-control"));
            let marker_root = root.clone();
            let signal = matches!(role, "int" | "term").then(|| {
                thread::spawn(move || -> Result<(), String> {
                    let owner = wait_file(&marker_root.join("owner"))?
                        .parse::<i32>()
                        .map_err(|error| error.to_string())?;
                    wait_file(&marker_root.join("children"))?;
                    let pid = rustix::process::Pid::from_raw(owner).ok_or("invalid owner PID")?;
                    let handle =
                        rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
                            .map_err(|error| error.to_string())?;
                    let signal = if role == "int" {
                        rustix::process::Signal::INT
                    } else {
                        rustix::process::Signal::TERM
                    };
                    rustix::process::pidfd_send_signal(&handle, signal)
                        .map_err(|error| error.to_string())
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
            assert!(
                result.output.status.is_some_and(|status| status.success()),
                "{}",
                result.output.stderr
            );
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
    let error = capture(
        shell("exit 0", &[]),
        Duration::from_secs(1),
        STREAM_LIMIT,
        || cancellation.reason(),
    )
    .err()
    .ok_or("changed parent identity was accepted")?;
    assert_eq!(error, "parent_exited");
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
    fs::remove_dir_all(root).map_err(|error| error.to_string())
}
