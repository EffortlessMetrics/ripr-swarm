//! Git timeouts: the deadline is honoured (#20785) and the timed-out Git
//! process is gone when ripr returns (#23708).
//!
//! #20785: `ripr doctor` bounds its working-tree change probe by
//! `RIPR_GIT_TIMEOUT`. A FIFO `.gitattributes` makes `git status` block; the
//! probe used a fixed one-minute deadline, so `RIPR_GIT_TIMEOUT=2 ripr doctor`
//! still waited 60 s.
//!
//! #22208: when the index entry is newer than a tracked file's mtime, `git
//! status` trusts `stat` and may skip opening `.gitattributes`, so the FIFO
//! never blocks. The test backdates tracked files before commit and rewrites
//! one after commit so content comparison is required.

// `mkfifo` is POSIX-only.
#![cfg(unix)]

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use rustix::fs::{Mode, OFlags};
#[cfg(target_os = "linux")]
use rustix::process::{Pid, Signal, kill_process};

/// Well under the old one-minute probe deadline, generous over the 2 s one.
const BUDGET: Duration = Duration::from_secs(40);
/// Where the test gives up on a doctor that never returns.
const HARD_STOP: Duration = Duration::from_mins(3);
/// Written beside the repository by the wrapper `git` each time it runs.
const WRAPPER_MARKER: &str = "wrapper-ran";

/// A one-commit repository whose `git status` blocks for ever on a FIFO,
/// beside a wrapper `git`. Dropping it ends whatever still works inside the
/// repository, so a failing test leaks nothing.
struct Fixture {
    scratch: PathBuf,
    root: PathBuf,
    search_path: OsString,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        for (pid, _) in processes_working_in(&self.root, None).unwrap_or_default() {
            if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw)
                && let Ok(()) = kill_process(pid, Signal::KILL)
            {}
        }
        // Opening the FIFO for writing and closing it lets a Git still
        // blocked on it read end of file and finish, on any Unix. With no
        // reader the open fails at once, which is the clean case.
        if let Ok(_writer) = rustix::fs::open(
            self.root.join(".gitattributes"),
            OFlags::WRONLY | OFlags::NONBLOCK,
            Mode::empty(),
        ) {}
        if let Ok(()) = std::fs::remove_dir_all(&self.scratch) {}
    }
}

fn backdate_tracked_file(path: &Path, age: Duration) -> Result<(), String> {
    std::fs::File::options()
        .write(true)
        .open(path)
        .map_err(|error| format!("open {}: {error}", path.display()))?
        .set_modified(SystemTime::now() - age)
        .map_err(|error| format!("set_modified {}: {error}", path.display()))
}

fn run(root: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .current_dir(root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("spawn {program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} {args:?} failed: {status}"))
    }
}

fn fixture(label: &str) -> Result<Fixture, String> {
    let scratch =
        std::env::temp_dir().join(format!("ripr-git-timeout-{label}-{}", std::process::id()));
    // A run that was interrupted can leave this directory behind, and its FIFO
    // would block the `git add` below.
    if let Ok(()) = std::fs::remove_dir_all(&scratch) {}
    let mut fixture = Fixture {
        root: scratch.join("repo"),
        scratch,
        search_path: OsString::new(),
    };
    let bin = fixture.scratch.join("bin");
    std::fs::create_dir_all(fixture.root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&bin).map_err(|error| error.to_string())?;
    // `/proc/<pid>/cwd` is the resolved path.
    fixture.root = std::fs::canonicalize(&fixture.root).map_err(|error| error.to_string())?;
    let root = &fixture.root;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n")
        .map_err(|error| error.to_string())?;
    // Racily-clean index timestamps (#22208): without a post-commit change,
    // `git status` may never open `.gitattributes` when these mtimes predate
    // the index.
    let backdate = Duration::from_secs(10);
    backdate_tracked_file(&root.join("Cargo.toml"), backdate)?;
    backdate_tracked_file(&root.join("src/lib.rs"), backdate)?;
    run(root, "git", &["init", "-q", "-b", "main"])?;
    run(root, "git", &["add", "-A"])?;
    run(
        root,
        "git",
        &[
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@b",
            "commit",
            "-qm",
            "a",
        ],
    )?;
    run(root, "mkfifo", &[".gitattributes"])?;
    std::fs::write(root.join("src/lib.rs"), "pub fn g() {}\n")
        .map_err(|error| error.to_string())?;

    let path = std::env::var_os("PATH").ok_or("PATH is not set")?;
    let real_git = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .ok_or("git is not on PATH")?;
    let wrapper = bin.join("git");
    let marker = fixture.scratch.join(WRAPPER_MARKER);
    // Both paths are written into the script between single quotes.
    if [&marker, &real_git]
        .iter()
        .any(|path| path.to_string_lossy().contains('\''))
    {
        return Err(format!(
            "the wrapper script cannot quote a path with an apostrophe: {} or {}",
            marker.display(),
            real_git.display()
        ));
    }
    // `exit $?` keeps the shell from replacing itself with Git. The marker
    // proves ripr ran this script and not the Git further along PATH.
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\n: > '{}'\n'{}' \"$@\"\nexit $?\n",
            marker.display(),
            real_git.display()
        ),
    )
    .map_err(|error| error.to_string())?;
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| error.to_string())?;
    fixture.search_path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path)))
            .map_err(|error| error.to_string())?;
    Ok(fixture)
}

impl Fixture {
    fn ripr(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
        command
            .current_dir(&self.root)
            .args(args)
            .env("PATH", &self.search_path)
            .env("RIPR_GIT_TIMEOUT", "2");
        command
    }

    /// The fixture is built with the Git on the test's own PATH, so only a
    /// ripr run through the wrapper creates the marker.
    fn assert_wrapper_ran(&self) -> Result<(), String> {
        if self.scratch.join(WRAPPER_MARKER).is_file() {
            Ok(())
        } else {
            Err("ripr did not run the wrapper git, so the run proved nothing about it".to_string())
        }
    }
}

/// `(pid, command line)` of every process whose working directory is inside
/// `root`, other than `keep`.
#[cfg(target_os = "linux")]
fn processes_working_in(root: &Path, keep: Option<u32>) -> Result<Vec<(u32, String)>, String> {
    // An unreadable `/proc` is an error, never an empty list: the survivor
    // assertion must not pass without having looked.
    let entries =
        std::fs::read_dir("/proc").map_err(|error| format!("cannot list /proc: {error}"))?;
    Ok(entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| Some(*pid) != keep)
        .filter(|pid| {
            std::fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|cwd| cwd.starts_with(root))
        })
        .map(|pid| {
            let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            (pid, String::from_utf8_lossy(&line).replace('\0', " "))
        })
        .collect())
}

/// A terminated process stays listed for a moment under load, so this polls.
#[cfg(target_os = "linux")]
fn assert_nothing_left_in(root: &Path, keep: Option<u32>) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let left = processes_working_in(root, keep)?;
        if left.is_empty() {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(5) {
            return Err(format!("processes left running after ripr: {left:#?}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(not(target_os = "linux"))]
fn assert_nothing_left_in(_root: &Path, _keep: Option<u32>) -> Result<(), String> {
    Ok(())
}

/// Run `command` to its end, returning its exit code, how long it took and
/// its stderr.
fn finish(mut command: Command) -> Result<(Option<i32>, Duration, String), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stderr = child.stderr.take();
    // A leaked Git holds this pipe open, so the read is not joined: the
    // survivor assertion must be the thing that reports the leak.
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(stream) = stderr {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        }
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > HARD_STOP => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("ripr still running after {HARD_STOP:?}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(format!("wait failed: {error}")),
        }
    };
    let elapsed = started.elapsed();
    let mut text = String::new();
    // A clean run ends this at end of file at once; the wait only matters
    // when a survivor holds the pipe, and then the reader may be slow.
    while let Ok(line) = receiver.recv_timeout(Duration::from_secs(5)) {
        text.push_str(&line);
        text.push('\n');
    }
    Ok((status.code(), elapsed, text))
}

#[test]
fn doctor_probe_honours_the_configured_git_timeout() -> Result<(), String> {
    let fixture = fixture("doctor")?;
    let (code, elapsed, stderr) = finish(fixture.ripr(&["doctor"]))?;
    // The probe did hit the planted FIFO and was cut off (the test's
    // premise), rather than finishing quickly for another reason.
    assert!(
        stderr.contains("working-tree change probe failed")
            && stderr.contains("git_invocation_timeout"),
        "the working-tree probe should time out on the FIFO; stderr was:\n{stderr}"
    );
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert!(
        elapsed < BUDGET,
        "doctor took {elapsed:?} with RIPR_GIT_TIMEOUT=2 (budget {BUDGET:?}); stderr:\n{stderr}"
    );
    fixture.assert_wrapper_ran()?;
    assert_nothing_left_in(&fixture.root, None)
}

#[test]
fn check_leaves_no_git_process_after_a_git_timeout() -> Result<(), String> {
    let fixture = fixture("check")?;
    let (code, _, stderr) = finish(fixture.ripr(&["check", "--base", "HEAD"]))?;
    assert!(
        stderr.contains("git_invocation_timeout"),
        "check should time out on the FIFO; stderr was:\n{stderr}"
    );
    assert_eq!(code, Some(2), "stderr:\n{stderr}");
    fixture.assert_wrapper_ran()?;
    assert_nothing_left_in(&fixture.root, None)
}

#[test]
fn mcp_refresh_leaves_no_git_process_after_a_git_timeout() -> Result<(), String> {
    let fixture = fixture("mcp")?;
    let mut server = fixture
        .ripr(&["mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("spawn ripr mcp: {error}"))?;
    let outcome = mcp_refresh(&mut server).and_then(|reply| {
        // The server is still running: a long-lived session must not collect
        // one blocked Git per refresh.
        // An `Err`, not an assertion: the server below must still be ended.
        if !reply.contains("git_invocation_timeout") {
            return Err(format!(
                "the refresh should time out on the FIFO; reply was:\n{reply}"
            ));
        }
        fixture.assert_wrapper_ran()?;
        assert_nothing_left_in(&fixture.root, Some(server.id()))
    });
    if let Ok(()) = server.kill() {}
    if let Ok(_status) = server.wait() {}
    outcome
}

/// Initialize, call `ripr_refresh` and return the reply line to it. The
/// server's stdin stays open.
fn mcp_refresh(server: &mut Child) -> Result<String, String> {
    let stdin = server.stdin.as_mut().ok_or("mcp stdin missing")?;
    for message in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"ripr-git-timeout","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ripr_refresh","arguments":{}}}"#,
    ] {
        writeln!(stdin, "{message}").map_err(|error| format!("write to mcp: {error}"))?;
    }
    let stdout = server.stdout.take().ok_or("mcp stdout missing")?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        let line = receiver
            .recv_timeout(HARD_STOP)
            .map_err(|error| format!("no reply to the refresh: {error}"))?;
        if line.contains("\"id\":2") {
            return Ok(line);
        }
    }
}
