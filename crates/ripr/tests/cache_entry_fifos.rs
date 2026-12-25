//! #20526: a FIFO at a cache entry or derived report under ripr's own output
//! directory must not block a command in `open()` forever. ripr writes these
//! files, but the directory is ordinary working-tree state, so an entry that
//! is not a regular file reads as unusable and is recomputed.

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

/// A one-crate project with nothing planted yet.
fn materialize() -> Result<(TempDirGuard, PathBuf), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-cache-entry-fifo-{}-{}",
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
        "pub fn total(a: u32) -> u32 { a + 2 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {\n        assert_eq!(super::total(1), 3);\n    }\n}\n",
    )?;
    Ok((guard, root))
}

fn mkfifo(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let made = Command::new("mkfifo")
        .arg(path)
        .status()
        .map_err(|error| format!("spawn mkfifo: {error}"))?;
    if !made.success() {
        return Err(format!("mkfifo {} failed: {made}", path.display()));
    }
    Ok(())
}

/// Every regular file under `dir`, recursively.
fn regular_files(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|error| format!("list {}: {error}", dir.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("list {}: {error}", dir.display()))?
            .path();
        let kind = std::fs::symlink_metadata(&path)
            .map_err(|error| format!("inspect {}: {error}", path.display()))?
            .file_type();
        if kind.is_dir() {
            regular_files(&path, found)?;
        } else if kind.is_file() {
            found.push(path);
        }
    }
    Ok(())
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
fn fifo_cache_entries_do_not_block_pilot() -> Result<(), String> {
    let (_guard, root) = materialize()?;
    run_within_deadline(&root, &["pilot", "--root", "."], "cold pilot")?;
    let mut entries = Vec::new();
    regular_files(&root.join("ripr-cache"), &mut entries)?;
    let entries: Vec<PathBuf> = entries
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    if entries.is_empty() {
        return Err("the cold run stored no cache entry to replace".to_owned());
    }
    for entry in &entries {
        std::fs::remove_file(entry)
            .map_err(|error| format!("remove {}: {error}", entry.display()))?;
        mkfifo(entry)?;
    }
    run_within_deadline(
        &root,
        &["pilot", "--root", "."],
        &format!(
            "pilot with {} cache entries replaced by FIFOs",
            entries.len()
        ),
    )
}

#[test]
fn fifo_canonical_delta_does_not_block_pilot() -> Result<(), String> {
    let (_guard, root) = materialize()?;
    mkfifo(&root.join("target/ripr/pr/canonical-delta.json"))?;
    run_within_deadline(
        &root,
        &["pilot", "--root", "."],
        "pilot with a FIFO at target/ripr/pr/canonical-delta.json",
    )
}
