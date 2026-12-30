//! #21333: wrapping Python code in a block re-indents its lines. The wrapper
//! is reported, its unchanged body is not. Each case commits the two versions
//! and runs the real CLI on Git's own diff.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const TEST: &str = "from send import send


def test_sends():
    assert send(['abcd'], True) is not None
";

const PLAIN: &str = "def send(items, ready):
    sent = []
    for item in items:
        if len(item) > 3:
            sent.append(item.upper())
        sent.append(item)
    return sent
";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let file = self.0.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {path}: {error}"))?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))
    }
}

/// The trimmed changed text of every finding, old-side ones marked `old:`.
fn findings(old: &str, new: &str) -> Result<Vec<String>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = Repo(std::env::temp_dir().join(format!(
        "ripr-py-reindented-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    repo.write("tests/test_send.py", TEST)?;
    repo.write("send.py", old)?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "core.autocrlf", "false"],
        &["config", "commit.gpgsign", "false"],
        &["config", "user.name", "fixture"],
        &["config", "user.email", "fixture@example.invalid"],
        &["add", "-A"],
        &["commit", "-q", "-m", "base"],
    ] {
        fixture_git_ok(&repo.0, args)?;
    }
    repo.write("send.py", new)?;
    fixture_git_ok(&repo.0, &["commit", "-q", "-am", "change"])?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.0)
        .args(["check", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse json: {error}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    report["findings"]
        .as_array()
        .ok_or("findings is not an array")?
        .iter()
        .map(|finding| {
            let text = finding["probe"]["expression"]
                .as_str()
                .ok_or("finding has no expression")?
                .trim();
            let side = match finding["source_currentness"].as_str() {
                Some("candidate_current") => "",
                _ => "old: ",
            };
            Ok(format!("{side}{text}"))
        })
        .collect()
}

#[test]
fn a_new_condition_is_reported_without_the_body_it_wraps() -> Result<(), String> {
    let wrapped = "def send(items, ready):
    sent = []
    if ready:
        for item in items:
            if len(item) > 3:
                sent.append(item.upper())
            sent.append(item)
    return sent
";
    assert_eq!(findings(PLAIN, wrapped)?, ["if ready:"]);
    // The reverse: removing the condition is one change on the old side.
    assert_eq!(findings(wrapped, PLAIN)?, ["old: if ready:"]);
    Ok(())
}

#[test]
fn an_edited_line_inside_the_wrapped_body_keeps_its_finding() -> Result<(), String> {
    let wrapped = "def send(items, ready):
    sent = []
    if ready:
        for item in items:
            if len(item) > 4:
                sent.append(item.upper())
            sent.append(item)
    return sent
";
    assert_eq!(
        findings(PLAIN, wrapped)?,
        ["if ready:", "if len(item) > 4:"]
    );
    Ok(())
}

#[test]
fn a_line_that_leaves_a_block_that_stays_keeps_its_finding() -> Result<(), String> {
    let dedented = PLAIN.replace("        sent.append(item)\n", "    sent.append(item)\n");
    let reported = findings(PLAIN, &dedented)?;
    assert!(
        reported.iter().any(|line| line == "sent.append(item)"),
        "{reported:?}"
    );
    Ok(())
}

/// #21522 reports a wrapped statement once, on its first line. That line is
/// only indented here, and the change is further down.
#[test]
fn a_wrapped_statement_with_an_edited_line_keeps_its_finding() -> Result<(), String> {
    let old = "def send(items, ready):
    if (
        len(items) > 3
        and ready
        and items[0]
    ):
        return []
    return items
";
    let wrap = |inner: &str| {
        format!(
            "def send(items, ready):
    for _ in range(1):
        if (
            len(items) > 3
{inner}            and items[0]
        ):
            return []
    return items
"
        )
    };
    let kept = findings(old, &wrap("            and ready\n"))?;
    assert_eq!(kept, ["for _ in range(1):"], "control, only indented");
    for inner in [
        "            and not ready\n",
        "            and ready\n            and items[1]\n",
    ] {
        let edited = inner.lines().last().unwrap_or_default().trim();
        let reported = findings(old, &wrap(inner))?;
        assert!(
            reported.iter().any(|text| text.contains(edited)),
            "{edited}: {reported:?}"
        );
    }
    Ok(())
}
