//! One bounded child at a time, in its own process group, output to files.

use std::fs::File;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub struct Finished {
    pub status: Option<ExitStatus>,
    pub stdout: String,
    pub stderr: String,
    pub elapsed: Duration,
}

impl Finished {
    pub fn success(&self) -> bool {
        self.status.is_some_and(|status| status.success())
    }

    /// Ended by a signal no test sends itself, such as the kernel's when
    /// memory runs out.
    pub fn stopped_by_system(&self) -> bool {
        #[cfg(unix)]
        return self
            .status
            .is_some_and(|s| std::os::unix::process::ExitStatusExt::signal(&s) == Some(9));
        #[cfg(not(unix))]
        false
    }

    /// Whether the limits set here ended it: time, memory, or the system.
    /// Then its failure says nothing about the code.
    pub fn cut_short(&self) -> bool {
        self.timed_out() || self.stopped_by_system() || self.out_of_memory()
    }

    /// Rust's own message before it aborts on a refused allocation.
    pub fn out_of_memory(&self) -> bool {
        !self.success() && self.stderr.contains("memory allocation of ")
    }

    pub fn timed_out(&self) -> bool {
        self.status.is_none()
    }
}

/// Runs `command` until it ends or `limit` passes. On the limit the whole
/// process group is ended and `status` is `None`.
pub fn run(command: &mut Command, scratch: &Path, limit: Duration) -> Result<Finished, String> {
    let (out, err) = (scratch.join("stdout.txt"), scratch.join("stderr.txt"));
    let create = |path: &Path| File::create(path).map_err(|e| format!("{}: {e}", path.display()));
    command
        .stdin(Stdio::null())
        .stdout(create(&out)?)
        .stderr(create(&err)?);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot start {:?}: {e}", command.get_program()))?;
    let mut wait = Duration::from_millis(2);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= limit => {
                end_group(child.id());
                // The direct child may outlive a missing `kill` program.
                let _ = child.kill();
                child.wait().map_err(|e| format!("cannot reap: {e}"))?;
                break None;
            }
            Ok(None) => std::thread::sleep(wait),
            Err(e) => return Err(format!("cannot wait: {e}")),
        }
        wait = (wait * 2).min(Duration::from_millis(50));
    };
    let elapsed = started.elapsed();
    // A test may leave a child behind; it must not touch the next variant.
    end_group(child.id());
    let read = |path: &Path| {
        std::fs::read(path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    Ok(Finished {
        status,
        stdout: read(&out)?,
        stderr: read(&err)?,
        elapsed,
    })
}

#[cfg(unix)]
fn end_group(group: u32) {
    // An empty group is the normal case, so the result carries no news.
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{group}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(unix))]
fn end_group(_: u32) {}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Result<std::path::PathBuf, String> {
        let dir = std::env::temp_dir().join(format!("rust-truth-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(dir)
    }

    #[test]
    fn a_kill_from_outside_is_told_from_an_abort() -> Result<(), String> {
        let dir = scratch("signal")?;
        for (signal, stopped_by_system) in [("KILL", true), ("ABRT", false)] {
            let mut command = Command::new("sh");
            command.args(["-c", &format!("kill -{signal} $$")]);
            let done = run(&mut command, &dir, Duration::from_secs(5))?;
            assert_eq!(
                (done.success(), done.stopped_by_system()),
                (false, stopped_by_system),
                "{signal}"
            );
        }
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
    }

    #[test]
    fn a_child_past_its_limit_ends_with_its_descendants() -> Result<(), String> {
        let dir = scratch("limit")?;
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & echo $!; wait"]);
        let done = run(&mut command, &dir, Duration::from_millis(300))?;
        assert!(done.timed_out() && !done.success());
        let pid = done.stdout.trim().to_string();
        assert!(!pid.is_empty());
        let mut alive = true;
        for _ in 0..50 {
            let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            alive = !state.is_empty() && !state.contains(") Z ");
            if !alive {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive);
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
    }
}
