//! #17514: a FIFO at a file of a repair attempt, or at an agent report, must
//! not block a command in `open()` forever. ripr writes these files, but the
//! directory is ordinary working-tree state.

// `mkfifo` is POSIX-only.
#![cfg(unix)]

mod common;

use common::fixture_git::fixture_git_ok;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Generous for a debug build on a loaded runner; the unfixed read never
/// returns at all.
const DEADLINE: Duration = Duration::from_mins(2);

const FILES: [(&str, &str); 4] = [
    (
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    ),
    (".gitignore", "/target/\n"),
    (
        "src/lib.rs",
        "pub fn fee(n: u32) -> u32 {\n    if n >= 10 { n + 7 } else { n }\n}\n",
    ),
    (
        "tests/t.rs",
        "use fx::fee;\n\n#[test]\nfn low() {\n    assert!(fee(3) > 0);\n}\n",
    ),
];

/// Run `ripr <args>` in `root`, stopping it at [`DEADLINE`].
fn ripr(root: &Path, args: &[&str], what: &str) -> Result<Output, String> {
    let fail = |step: &str, error: &dyn std::fmt::Display| format!("{what}: {step}: {error}");
    // Files, not pipes: a full pipe would also look like a blocked command.
    let log = tempfile::tempdir().map_err(|error| fail("log directory", &error))?;
    let (out, err) = (log.path().join("out"), log.path().join("err"));
    let create = |path: &Path| std::fs::File::create(path).map_err(|error| fail("log", &error));
    let mut child = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(create(&out)?)
        .stderr(create(&err)?)
        .spawn()
        .map_err(|error| fail("spawn", &error))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| fail("wait", &error))? {
            break status;
        }
        if started.elapsed() > DEADLINE {
            child.kill().map_err(|error| fail("kill", &error))?;
            child.wait().map_err(|error| fail("wait", &error))?;
            return Err(format!("{what}: blocked on the planted FIFO"));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let read = |path: &Path| std::fs::read(path).map_err(|error| fail("read log", &error));
    let output = Output {
        status,
        stdout: read(&out)?,
        stderr: read(&err)?,
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("internal error") || stderr.contains("panicked") {
        return Err(format!("{what}: {stderr}"));
    }
    Ok(output)
}

/// A repository with one open repair attempt, and that attempt's id.
fn open_attempt(root: &Path) -> Result<String, String> {
    for (file, text) in FILES {
        let path = root.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("{file}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("{file}: {error}"))?;
    }
    fixture_git_ok(root, &["init"])?;
    fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(root, &["commit", "-m", "fixture"])?;
    ripr(root, &["pilot", "--root", "."], "pilot")?;
    let summary = std::fs::read(root.join("target/ripr/pilot/pilot-summary.json"))
        .map_err(|error| format!("pilot summary: {error}"))?;
    let summary: serde_json::Value =
        serde_json::from_slice(&summary).map_err(|error| format!("pilot summary: {error}"))?;
    let seam = find_text(&summary, "seam_id").ok_or("pilot names a seam")?;
    let args = ["agent", "repair", "--seam-id", &seam, "--phase", "before"];
    let before = ripr(root, &args, "before phase")?;
    let attempts = root.join("target/ripr/repair-attempts");
    std::fs::read_dir(&attempts)
        .map_err(|error| format!("attempts: {error}"))?
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .find(|name| name.starts_with("repair-attempt-"))
        .ok_or_else(|| {
            let stderr = String::from_utf8_lossy(&before.stderr);
            format!("the before phase opened no attempt: {stderr}")
        })
}

fn find_text(value: &serde_json::Value, key: &str) -> Option<String> {
    match value {
        serde_json::Value::Object(fields) => fields
            .get(key)
            .and_then(|found| found.as_str().map(str::to_string))
            .or_else(|| fields.values().find_map(|field| find_text(field, key))),
        serde_json::Value::Array(items) => items.iter().find_map(|item| find_text(item, key)),
        _ => None,
    }
}

/// Put a FIFO at `path` while `check` runs, then the original file again.
fn with_fifo(path: &Path, check: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let name = path.display();
    let original = std::fs::read(path).ok();
    if original.is_some() {
        std::fs::remove_file(path).map_err(|error| format!("remove {name}: {error}"))?;
    }
    let made = Command::new("mkfifo")
        .arg(path)
        .status()
        .map_err(|error| format!("spawn mkfifo: {error}"))?;
    if !made.success() {
        return Err(format!("mkfifo {name} failed: {made}"));
    }
    let checked = check();
    std::fs::remove_file(path).map_err(|error| format!("remove {name}: {error}"))?;
    if let Some(original) = original {
        std::fs::write(path, original).map_err(|error| format!("restore {name}: {error}"))?;
    }
    checked
}

#[test]
fn a_fifo_in_a_repair_attempt_does_not_block_agent_commands() -> Result<(), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = directory.path();
    let attempt = open_attempt(root)?;
    let home = root.join("target/ripr/repair-attempts").join(&attempt);
    let mut files: Vec<PathBuf> = std::fs::read_dir(home.join("artifacts"))
        .map_err(|error| format!("artifacts: {error}"))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    assert!(files.len() > 3, "the attempt keeps its artifacts");
    files.push(home.join("before-commitment.sha256"));
    files.push(home.join("attempt.json"));
    for file in &files {
        with_fifo(file, || {
            let name = file.display();
            ripr(root, &["agent", "status"], &format!("status, {name}"))?;
            let after = ["agent", "repair", "--attempt", &attempt, "--phase", "after"];
            let refused = ripr(root, &after, &format!("after phase, {name}"))?;
            if refused.status.success() {
                return Err(format!("the after phase accepted a FIFO at {name}"));
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn a_fifo_at_an_agent_report_does_not_block_the_review_summary() -> Result<(), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = directory.path();
    open_attempt(root)?;
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports).map_err(|error| format!("reports: {error}"))?;
    for file in [
        reports.join("agent-receipt.json"),
        reports.join("repo-exposure.json"),
        root.join("target/ripr/workflow/workflow.json"),
    ] {
        with_fifo(&file, || {
            let what = format!("review summary, {}", file.display());
            let args = ["agent", "review-summary", "--json"];
            let output = ripr(root, &args, &what)?;
            let summary = String::from_utf8_lossy(&output.stdout);
            if !summary.contains("could not be read: it is not a regular file") {
                return Err(format!("{what}: does not name the pipe: {summary}"));
            }
            Ok(())
        })?;
    }
    Ok(())
}
