//! #18815: a FIFO checked out where a Python project keeps its test
//! configuration (`conftest.py`, `pyproject.toml`, `setup.cfg`, `pytest.ini`,
//! `tox.ini`) or where a project venv keeps `pyvenv.cfg` and `*.pth` files
//! must not block `ripr check` or `ripr doctor` in `open()` forever.
//!
//! Each case plants one FIFO in an otherwise ordinary `src/`-layout project
//! with a weakly exposed boundary change, then requires both commands to
//! finish within a deadline, without a panic, and `check` to still report
//! the Python finding. Before the fix every case here blocked until the
//! deadline stopped it.

// `mkfifo` and the venv layout (`.venv/bin/python`) are POSIX-only.
#![cfg(all(feature = "lang-python", unix))]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

/// Generous for a debug build on a loaded runner; the unfixed reads never
/// return at all.
const DEADLINE: Duration = Duration::from_mins(2);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const PRICE_BASE: &str =
    "def discount(price, qty):\n    if qty >= 10:\n        return price * 0.9\n    return price\n";
const PRICE_HEAD: &str =
    "def discount(price, qty):\n    if qty >= 5:\n        return price * 0.9\n    return price\n";
const TEST: &str =
    "from acme.price import discount\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
/// A test class on a same-file base: the reader then asks whether a pytest
/// configuration beside or above the file collects the base's name.
const TEST_ON_PLAIN_BASE: &str = "from acme.price import discount\n\n\nclass TestCase:\n    pass\n\n\nclass PriceChecks(TestCase):\n    def test_discount(self):\n        assert discount(10, 10) > 0\n\n\ndef test_discount():\n    assert discount(10, 10) > 0\n";
const PYPROJECT: &str = "[project]\nname = \"acme\"\nversion = \"0.0.0\"\n";
const CONFIG: &str = "[languages]\nenabled = [\"python\"]\n";

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A `src/`-layout repository whose head commit moves the `qty` boundary,
/// with a project venv that has pytest, and a FIFO planted at `fifo` after
/// the commits. Git cannot hash a FIFO, so a planted path is never one the
/// commits track: replacing a tracked file would fail the diff instead.
fn materialize(fifo: &str, test: &str) -> Result<(TempDirGuard, PathBuf), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-python-config-fifo-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    write(&root, ".gitignore", ".venv/\n")?;
    write(&root, "ripr.toml", CONFIG)?;
    if fifo != "pyproject.toml" {
        write(&root, "pyproject.toml", PYPROJECT)?;
    }
    write(&root, "src/acme/__init__.py", "")?;
    write(&root, "src/acme/price.py", PRICE_BASE)?;
    write(&root, "tests/test_price.py", test)?;
    write(&root, ".venv/bin/python", "")?;
    write(
        &root,
        ".venv/pyvenv.cfg",
        "home = /usr/bin\nversion = 3.12.0\n",
    )?;
    write(
        &root,
        ".venv/lib/python3.12/site-packages/pytest/__init__.py",
        "",
    )?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, "src/acme/price.py", PRICE_HEAD)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    let path = root.join(fifo);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {fifo}: {error}"))?;
    }
    // `.venv/` is ignored, so its regular `pyvenv.cfg` can be swapped out.
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("remove {fifo}: {error}")),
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

struct Ran {
    stdout: String,
    stderr: String,
}

/// Run the built `ripr` with `args` in `root`, killing it at [`DEADLINE`].
fn ripr_within_deadline(root: &Path, args: &[&str], what: &str) -> Result<Ran, String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let drain = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream
                && let Err(error) = stream.read_to_end(&mut bytes)
            {
                bytes.extend_from_slice(format!("<read error: {error}>").as_bytes());
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|stream| Box::new(stream) as Box<dyn Read + Send>),
    );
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
    let stdout = stdout
        .join()
        .map_err(|_panic| format!("{what}: stdout reader panicked"))?;
    let stderr = stderr
        .join()
        .map_err(|_panic| format!("{what}: stderr reader panicked"))?;
    if stderr.contains("internal error") || stderr.contains("panicked") {
        return Err(format!("{what}: panicked:\n{stderr}"));
    }
    Ok(Ran { stdout, stderr })
}

fn check_and_doctor_finish(fifo: &str) -> Result<(), String> {
    check_and_doctor_finish_with(fifo, TEST)
}

fn check_and_doctor_finish_with(fifo: &str, test: &str) -> Result<(), String> {
    let (_guard, root) = materialize(fifo, test)?;
    let check = ripr_within_deadline(
        &root,
        &["check", "--quiet", "--base", "HEAD~1", "--format", "json"],
        &format!("check with a FIFO at {fifo}"),
    )?;
    let document: serde_json::Value = serde_json::from_str(&check.stdout).map_err(|error| {
        format!(
            "check with a FIFO at {fifo}: JSON: {error}\nstderr:\n{}",
            check.stderr
        )
    })?;
    let reported = document["findings"].as_array().is_some_and(|findings| {
        findings.iter().any(|finding| {
            finding["language"] == "python" && finding["classification"] == "weakly_exposed"
        })
    });
    if !reported {
        return Err(format!(
            "check with a FIFO at {fifo}: the weakly exposed Python boundary finding is missing:\n{}",
            check.stdout
        ));
    }
    ripr_within_deadline(&root, &["doctor"], &format!("doctor with a FIFO at {fifo}"))?;
    Ok(())
}

#[test]
fn fifo_conftest_does_not_block_check_or_doctor() -> Result<(), String> {
    check_and_doctor_finish("tests/conftest.py")?;
    check_and_doctor_finish("conftest.py")
}

#[test]
fn fifo_pytest_config_files_do_not_block_check_or_doctor() -> Result<(), String> {
    for file in ["pyproject.toml", "setup.cfg", "pytest.ini", "tox.ini"] {
        check_and_doctor_finish(file)?;
    }
    Ok(())
}

#[test]
fn fifo_venv_files_do_not_block_check_or_doctor() -> Result<(), String> {
    check_and_doctor_finish(".venv/pyvenv.cfg")?;
    check_and_doctor_finish(".venv/lib/python3.12/site-packages/acme.pth")
}

/// The reader that looks for `python_classes` above a test file opened every
/// configuration name with a plain read.
#[test]
fn fifo_config_beside_a_test_class_does_not_block_check_or_doctor() -> Result<(), String> {
    for file in ["tests/tox.ini", "tests/setup.cfg", "tests/pytest.ini"] {
        check_and_doctor_finish_with(file, TEST_ON_PLAIN_BASE)?;
    }
    Ok(())
}
