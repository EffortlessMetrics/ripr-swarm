//! #20305: a FIFO checked out at a Cargo configuration path (`.cargo/config`,
//! `.cargo/config.toml`) must not block `ripr pilot` or `ripr repair` in
//! `open()` forever. The repository inventory reads these files to decide
//! whether the workspace names a path outside its root; one that is not a
//! regular file counts as leaving the root and is never opened.

// `mkfifo` is POSIX-only.
#![cfg(unix)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Generous for a debug build on a loaded runner; the unfixed read never
/// returns at all.
const DEADLINE: Duration = Duration::from_mins(2);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A one-crate project with a FIFO planted at `fifo`.
fn materialize(fifo: &str) -> Result<(TempDirGuard, PathBuf), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-cargo-config-fifo-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"hx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write(
        &root,
        "src/lib.rs",
        "pub fn total(a: u32) -> u32 { a + 2 }\n",
    )?;
    let path = root.join(fifo);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {fifo}: {error}"))?;
    }
    let made = Command::new("mkfifo")
        .arg(&path)
        .status()
        .map_err(|error| format!("spawn mkfifo: {error}"))?;
    if !made.success() {
        return Err(format!("mkfifo {fifo} failed: {made}"));
    }
    Ok((guard, root))
}

/// Run `ripr <args>` in `root`, stopping it at [`DEADLINE`].
fn run_within_deadline(root: &Path, args: &[&str], what: &str) -> Result<(), String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .env("RIPR_CACHE_DIR", root.join("ripr-cache"))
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
            Ok(None) if started.elapsed() > DEADLINE => {
                if let Err(error) = child.kill() {
                    return Err(format!(
                        "{what}: still running after {DEADLINE:?}; kill failed: {error}"
                    ));
                }
                if let Err(error) = child.wait() {
                    return Err(format!(
                        "{what}: still running after {DEADLINE:?}; wait failed: {error}"
                    ));
                }
                return Err(format!(
                    "{what}: still running after {DEADLINE:?} (blocked on the planted FIFO)"
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(format!("{what}: wait failed: {error}")),
        }
    }
    let stderr = reader
        .join()
        .map_err(|_panic| format!("{what}: stderr reader panicked"))?;
    if stderr.contains("internal error") || stderr.contains("panicked") {
        return Err(format!("{what}: panicked:\n{stderr}"));
    }
    Ok(())
}

#[test]
fn fifo_cargo_configs_do_not_block_pilot() -> Result<(), String> {
    for config in [".cargo/config", ".cargo/config.toml"] {
        let (_guard, root) = materialize(config)?;
        run_within_deadline(
            &root,
            &["pilot", "--root", "."],
            &format!("pilot with a FIFO at {config}"),
        )?;
    }
    Ok(())
}

#[test]
fn fifo_cargo_configs_do_not_block_repair() -> Result<(), String> {
    for config in [".cargo/config", ".cargo/config.toml"] {
        let (_guard, root) = materialize(config)?;
        run_within_deadline(
            &root,
            &["repair"],
            &format!("repair with a FIFO at {config}"),
        )?;
    }
    Ok(())
}
