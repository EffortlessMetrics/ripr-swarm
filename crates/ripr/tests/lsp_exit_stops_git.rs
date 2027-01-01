//! A server that ends during an analysis stops the Git child that analysis is
//! waiting on (#20780).
//!
//! Each case runs the real `ripr lsp --stdio` with a `git` on `PATH` whose
//! `diff` never finishes, waits until the analysis has started it, ends the
//! session, and expects both the server and that Git process to be gone.

#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const BUDGET: Duration = Duration::from_secs(30);

/// How the session ends.
#[derive(Clone, Copy)]
enum End {
    ShutdownThenExit,
    LauncherDies,
}

struct Workspace(PathBuf);

impl Workspace {
    fn create() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ripr-lsp-exit-git-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(dir.join("repo/src")).map_err(|err| err.to_string())?;
        let workspace = Self(dir);
        workspace.write(
            "repo/Cargo.toml",
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        let source = "pub fn over(total: u32) -> bool {\n    total > 10\n}\n";
        workspace.write("repo/src/lib.rs", source)?;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-qm", "base"],
        ] {
            let status = Command::new("git")
                .arg("-C")
                .arg(workspace.repo())
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .status()
                .map_err(|err| format!("run git {args:?}: {err}"))?;
            if !status.success() {
                return Err(format!("git {args:?} ended with {status}"));
            }
        }
        workspace.write("repo/src/lib.rs", &source.replace("> 10", ">= 10"))?;
        Ok(workspace)
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(path), text).map_err(|err| format!("write {path}: {err}"))
    }

    /// A `git` whose `diff` records its process id and then sleeps. Every
    /// other command goes to the real one. Returns the `PATH` that finds it.
    fn stall_git_diff(&self) -> Result<String, String> {
        let path = std::env::var("PATH").map_err(|err| err.to_string())?;
        let real = path
            .split(':')
            .map(|dir| Path::new(dir).join("git"))
            .find(|candidate| candidate.is_file())
            .ok_or("no git on PATH")?;
        let bin = self.0.join("bin");
        std::fs::create_dir_all(&bin).map_err(|err| err.to_string())?;
        self.write(
            "bin/git",
            &format!(
                "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = diff ]; then\n    echo $$ > '{pid}.new' && mv '{pid}.new' '{pid}'\n    exec sleep 120\n  fi\ndone\nexec '{real}' \"$@\"\n",
                pid = self.git_pid_file().display(),
                real = real.display(),
            ),
        )?;
        std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755))
            .map_err(|err| err.to_string())?;
        Ok(format!("{}:{path}", bin.display()))
    }

    fn git_pid_file(&self) -> PathBuf {
        self.0.join("git.pid")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Stops whatever a failed case left behind.
struct Processes {
    launcher: Child,
    others: Vec<u32>,
}

impl Drop for Processes {
    fn drop(&mut self) {
        for pid in self.others.iter().filter(|pid| running(**pid)) {
            stop(*pid);
        }
        let _ = self.launcher.kill();
        let _ = self.launcher.wait();
    }
}

fn stop(pid: u32) {
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
}

/// A process that has ended but is not reaped yet no longer runs.
fn running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| !stat.rsplit(')').next().unwrap_or("").starts_with(" Z"))
}

fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> Result<T, String> {
    let deadline = Instant::now() + BUDGET;
    loop {
        if let Some(value) = ready() {
            return Ok(value);
        }
        if Instant::now() >= deadline {
            return Err(format!("timed out waiting for {what}"));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn read_pid(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn send(stdin: &mut impl Write, message: &serde_json::Value) -> Result<(), String> {
    let body = message.to_string();
    write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len())
        .and_then(|()| stdin.flush())
        .map_err(|err| format!("send {body}: {err}"))
}

fn git_child_is_stopped(end: End) -> Result<(), String> {
    let workspace = Workspace::create()?;
    let path = workspace.stall_git_diff()?;
    // The subshell keeps the launcher as the server's parent, so the launcher
    // can end while the server's own input stays open.
    let mut launcher = Command::new("sh")
        .args(["-c", "(exec \"$0\" lsp --stdio); :"])
        .arg(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(workspace.repo())
        .env("PATH", path)
        .env("RIPR_LSP_PARENT_DEATH_PROBE_MS", "50")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("start the launcher: {err}"))?;
    let mut stdin = launcher.stdin.take().ok_or("no stdin")?;
    let mut stdout = launcher.stdout.take().ok_or("no stdout")?;
    // The server refuses requests until it has answered `initialize`. After
    // that the pipe only has to stay drained.
    let (answered, initialized) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut seen = Vec::new();
        let mut chunk = [0u8; 4096];
        while let Ok(read @ 1..) = stdout.read(&mut chunk) {
            seen.extend_from_slice(&chunk[..read]);
            if seen.windows(8).any(|window| window == b"\"result\"") {
                let _ = answered.send(());
                break;
            }
        }
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
    });
    let launcher_pid = launcher.id();
    let mut processes = Processes {
        launcher,
        others: Vec::new(),
    };
    let children = PathBuf::from(format!("/proc/{launcher_pid}/task/{launcher_pid}/children"));
    let server = wait_for("the server to start", || read_pid(&children))?;
    processes.others.push(server);

    send(
        &mut stdin,
        &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "processId": null,
            "rootUri": format!("file://{}", workspace.repo().display()),
            "capabilities": {}
        }}),
    )?;
    initialized
        .recv_timeout(BUDGET)
        .map_err(|err| format!("no answer to initialize: {err}"))?;
    send(
        &mut stdin,
        &serde_json::json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
    )?;
    send(
        &mut stdin,
        &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"workspace/executeCommand",
            "params":{"command":"ripr.refresh","arguments":[]}}),
    )?;
    let git = wait_for("the analysis to start git diff", || {
        read_pid(&workspace.git_pid_file())
    })?;
    processes.others.push(git);
    if !running(git) || !running(server) {
        return Err("git and the server must both run before the session ends".to_string());
    }

    match end {
        End::ShutdownThenExit => {
            send(
                &mut stdin,
                &serde_json::json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
            )?;
            send(
                &mut stdin,
                &serde_json::json!({"jsonrpc":"2.0","method":"exit"}),
            )?;
        }
        End::LauncherDies => stop(launcher_pid),
    }
    wait_for("the server to end", || (!running(server)).then_some(()))?;
    if running(git) {
        return Err(format!("git process {git} outlived the server"));
    }
    Ok(())
}

#[test]
fn shutdown_then_exit_stops_the_running_git_child() -> Result<(), String> {
    git_child_is_stopped(End::ShutdownThenExit)
}

#[test]
fn a_dead_launcher_stops_the_running_git_child() -> Result<(), String> {
    git_child_is_stopped(End::LauncherDies)
}
