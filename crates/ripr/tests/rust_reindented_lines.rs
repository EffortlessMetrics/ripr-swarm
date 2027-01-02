//! #21334: wrapping Rust code in a block re-indents its lines. The wrapper is
//! reported, its unchanged body is not. Each case commits the two versions and
//! runs the real CLI on Git's own diff.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const TEST: &str = "use demo::send;

#[test]
fn sends() {
    assert_eq!(send(&[\"abcd\"], true).len(), 2);
}
";

const PLAIN: &str = "pub fn send(items: &[&str], ready: bool) -> Vec<String> {
    let mut sent = Vec::new();
    for item in items {
        if item.len() > 3 {
            sent.push(item.to_uppercase());
        }
        sent.push(item.to_string());
    }
    sent
}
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
        "ripr-rust-reindented-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    repo.write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    repo.write("tests/send.rs", TEST)?;
    repo.write("src/lib.rs", old)?;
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
    repo.write("src/lib.rs", new)?;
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

const WRAPPED: &str = "pub fn send(items: &[&str], ready: bool) -> Vec<String> {
    let mut sent = Vec::new();
    if ready {
        for item in items {
            if item.len() > 3 {
                sent.push(item.to_uppercase());
            }
            sent.push(item.to_string());
        }
    }
    sent
}
";

fn reports_only_the_wrapper(found: &[String], wrapper: &str) -> bool {
    found.iter().any(|text| text.contains(wrapper))
        && found.iter().all(|text| text.contains(wrapper))
}

#[test]
fn a_new_condition_is_reported_without_the_body_it_wraps() -> Result<(), String> {
    let found = findings(PLAIN, WRAPPED)?;
    assert!(reports_only_the_wrapper(&found, "ready"), "{found:?}");
    let back = findings(WRAPPED, PLAIN)?;
    assert!(reports_only_the_wrapper(&back, "ready"), "{back:?}");
    Ok(())
}

#[test]
fn an_edited_line_inside_the_wrapped_body_keeps_its_finding() -> Result<(), String> {
    let edited = WRAPPED.replace("item.len() > 3", "item.len() >= 3");
    let found = findings(PLAIN, &edited)?;
    assert!(
        found.iter().any(|text| text.contains("item.len() >= 3")),
        "{found:?}"
    );
    assert!(
        !found
            .iter()
            .any(|text| text.contains("sent.push(item.to_string())")),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn a_line_that_moves_into_a_block_without_a_finding_keeps_its_finding() -> Result<(), String> {
    // A bare `{` block has no finding of its own, so nothing else reports
    // the move and the body line keeps its finding.
    let unreported = "pub fn send(items: &[&str], ready: bool) -> Vec<String> {
    let mut sent = Vec::new();
    for item in items {
        if item.len() > 3 {
            sent.push(item.to_uppercase());
        }
        {
            sent.push(item.to_string());
        }
    }
    sent
}
";
    let found = findings(PLAIN, unreported)?;
    assert!(
        found
            .iter()
            .any(|text| text.contains("sent.push(item.to_string())")),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn a_line_that_moves_between_blocks_keeps_its_finding() -> Result<(), String> {
    // `sent.push(item.to_string())` leaves the `for` body and enters the new
    // `if ready` block: a rewrite, not a wrap.
    let moved = "pub fn send(items: &[&str], ready: bool) -> Vec<String> {
    let mut sent = Vec::new();
    for item in items {
        if item.len() > 3 {
            sent.push(item.to_uppercase());
        }
    }
    if ready {
        for item in items {
            sent.push(item.to_string());
        }
    }
    sent
}
";
    let found = findings(PLAIN, moved)?;
    assert!(
        found
            .iter()
            .any(|text| text.contains("sent.push(item.to_string())")),
        "{found:?}"
    );
    Ok(())
}

#[test]
fn reindented_string_text_keeps_its_finding() -> Result<(), String> {
    let old = "pub fn label(ready: bool) -> String {
    let text = \"a
    b\";
    text.to_string()
}
";
    let new = "pub fn label(ready: bool) -> String {
    if ready {
        let text = \"a
        b\";
        return text.to_string();
    }
    String::new()
}
";
    // The changed text of the string is reported. The `let` itself has no
    // finding of its own: only the changed `return` reads it (#21212).
    let found = findings(old, new)?;
    for reported in ["b\";", "return text.to_string()"] {
        assert!(
            found.iter().any(|text| text.contains(reported)),
            "{reported}: {found:?}"
        );
    }
    Ok(())
}

fn body(statements: &str) -> String {
    format!(
        "fn add(total: &mut u32, n: u32) {{
    *total += n;
}}

pub fn send(items: &[&str], ready: bool) -> Result<Vec<u32>, String> {{
    let mut total = 0;
    let n = items.len() as u32;
{statements}    Ok(vec![total, n])
}}
"
    )
}

fn wrapped(statements: &str) -> String {
    let inner: String = statements
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect();
    format!("    if ready {{\n{inner}    }}\n")
}

const CALL: &str = "    add(\n        &mut total,\n        n,\n    );\n";

#[test]
fn a_call_over_several_lines_that_is_only_wrapped_has_no_finding() -> Result<(), String> {
    let (old, new) = (body(CALL), body(&wrapped(CALL)));
    let found = findings(&old, &new)?;
    assert!(reports_only_the_wrapper(&found, "ready"), "{found:?}");
    let back = findings(&new, &old)?;
    assert!(reports_only_the_wrapper(&back, "ready"), "{back:?}");
    Ok(())
}

#[test]
fn a_change_on_a_later_line_of_the_wrapped_code_keeps_the_finding() -> Result<(), String> {
    let error = "    items.first().ok_or(\n        String::from(\"none\"),\n    );\n";
    let limit = "    macro_rules! limit {\n        () => {\n            10\n        };\n    }\n    total += limit!();\n";
    for (old, new, kept) in [
        (CALL, CALL.replace("n,", "n + 1,"), "add("),
        (error, error.replace(");\n", ")?;\n"), "ok_or("),
        (limit, limit.replace("10", "20"), "macro_rules! limit"),
    ] {
        let found = findings(&body(old), &body(&wrapped(&new)))?;
        assert!(
            found.iter().any(|text| text.contains(kept)),
            "{kept}: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_call_that_was_a_comment_keeps_its_finding() -> Result<(), String> {
    let commented = body("    /*\n    note\n    add(&mut total, n);\n    */\n");
    let real = body(&wrapped("    add(&mut total, n);\n"));
    let found = findings(&commented, &real)?;
    assert!(
        found.iter().any(|text| text.contains("add(&mut total, n)")),
        "{found:?}"
    );
    Ok(())
}
