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

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// Well under the old one-minute probe deadline, generous over the 2 s one.
const BUDGET: Duration = Duration::from_secs(40);
/// Where the test gives up on a doctor that never returns.
const HARD_STOP: Duration = Duration::from_mins(3);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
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

#[test]
fn doctor_probe_honours_the_configured_git_timeout() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-doctor-git-timeout-{}", std::process::id()));
    let _guard = TempDirGuard(root.clone());
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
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
    run(&root, "git", &["init", "-q", "-b", "main"])?;
    run(&root, "git", &["add", "-A"])?;
    run(
        &root,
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
    run(&root, "mkfifo", &[".gitattributes"])?;
    std::fs::write(root.join("src/lib.rs"), "pub fn g() {}\n")
        .map_err(|error| error.to_string())?;

    let mut child = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root)
        .arg("doctor")
        .env("RIPR_GIT_TIMEOUT", "2")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stderr
            && let Err(error) = stream.read_to_end(&mut bytes)
        {
            bytes.extend_from_slice(format!("<read error: {error}>").as_bytes());
        }
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > HARD_STOP => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("doctor still running after {HARD_STOP:?}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(format!("wait failed: {error}")),
        }
    }
    let elapsed = started.elapsed();
    let stderr = reader
        .join()
        .map_err(|_panic| "stderr reader panicked".to_string())?;
    // The probe did hit the planted FIFO and was cut off (the test's
    // premise), rather than finishing quickly for another reason.
    assert!(
        stderr.contains("working-tree change probe failed")
            && stderr.contains("git_invocation_timeout"),
        "the working-tree probe should time out on the FIFO; stderr was:\n{stderr}"
    );
    assert!(
        elapsed < BUDGET,
        "doctor took {elapsed:?} with RIPR_GIT_TIMEOUT=2 (budget {BUDGET:?}); stderr:\n{stderr}"
    );
    Ok(())
}
