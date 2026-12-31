//! The commands on a `ripr review-comments` card name the card's own value
//! (#20561).
//!
//! For `total >= 100` -> `total >= 200` the card asks for a test at 100, read
//! from both sides of the diff. `ripr agent brief`, `verify` and `receipt`
//! read the head source alone and would name 200, so the card offers
//! `ripr check` against the reviewed base instead. These tests run the built
//! binary on a two-commit repository.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"]).map_err(|error| format!("git add: {error}"))?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-m",
            message,
        ],
    )
    .map_err(|error| format!("fixture commit: {error}"))
}

fn owner(condition: &str) -> String {
    format!(
        "pub fn discount(total: u32) -> u32 {{\n    if {condition} {{\n        total - 10\n    }} else {{\n        total\n    }}\n}}\n"
    )
}

/// A two-commit repository whose head replaces line 2's condition `old` with
/// `new`, with the one test `discount(500) == 490`.
fn changed_repo(label: &str, old: &str, new: &str) -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-moved-card-commands-{label}-{stamp}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {}: {error}", root.display()))?;
    let fixture = Fixture(root);
    let root = &fixture.0;
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"lab\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(root, ".gitignore", "target/\n")?;
    write(root, "src/lib.rs", &owner(old))?;
    write(
        root,
        "tests/t.rs",
        "use lab::*;\n#[test]\nfn discount_big() { assert_eq!(discount(500), 490); }\n",
    )?;
    fixture_git_ok(root, &["init"]).map_err(|error| format!("git init: {error}"))?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])
        .map_err(|error| format!("git config: {error}"))?;
    commit(root, "base")?;
    write(root, "src/lib.rs", &owner(new))?;
    commit(root, "change the condition")?;
    Ok(fixture)
}

fn run_ok(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!(
            "ripr {args:?} exited {:?}\nstdout:\n{stdout}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// The one `predicate_boundary` card of line 2, and the Markdown report.
fn boundary_card(root: &Path) -> Result<(Value, String), String> {
    run_ok(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
        ],
    )?;
    let read = |name: &str| {
        std::fs::read_to_string(root.join("target/ripr/review").join(name))
            .map_err(|error| format!("read {name}: {error}"))
    };
    let report: Value = serde_json::from_str(&read("comments.json")?)
        .map_err(|error| format!("parse comments.json: {error}"))?;
    let mut cards: Vec<Value> = ["comments", "summary_only"]
        .into_iter()
        .filter_map(|bucket| report.get(bucket).and_then(Value::as_array))
        .flatten()
        .filter(|card| {
            card.pointer("/kind").and_then(Value::as_str) == Some("predicate_boundary")
                && card.pointer("/seam/line").and_then(Value::as_u64) == Some(2)
        })
        .cloned()
        .collect();
    match (cards.pop(), cards.is_empty()) {
        (Some(card), true) => Ok((card, read("comments.md")?)),
        _ => Err(format!("expected one boundary card for line 2: {report}")),
    }
}

fn card_text<'a>(card: &'a Value, pointer: &str) -> Result<&'a str, String> {
    card.pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the card has no {pointer}: {card}"))
}

#[test]
fn a_moved_threshold_card_offers_only_the_check_that_reads_its_diff() -> Result<(), String> {
    let fixture = changed_repo("moved", "total >= 100", "total >= 200")?;
    let (card, markdown) = boundary_card(&fixture.0)?;
    let expected = "ripr check --root . --base 'HEAD~1'";
    if card_text(&card, "/missing_discriminator")? != "100 (equality boundary)" {
        return Err(format!("the card should ask for 100: {card}"));
    }
    if card_text(&card, "/boundary_read_from")? != "diff" {
        return Err(format!("the card does not say it read the diff: {card}"));
    }
    for pointer in ["/llm_guidance/command", "/llm_guidance/verify_command"] {
        if card_text(&card, pointer)? != expected {
            return Err(format!("{pointer} should be `{expected}`: {card}"));
        }
    }
    if !card_text(&card, "/llm_guidance/prompt")?.ends_with(&format!("Verify with `{expected}`.")) {
        return Err(format!(
            "the prompt should verify with `{expected}`: {card}"
        ));
    }
    if card.get("receipt_command").is_some()
        || card.to_string().contains("ripr agent")
        || markdown.contains("ripr agent")
    {
        return Err(format!(
            "a head-only command is left on the card: {card}\n{markdown}"
        ));
    }
    // The offered command, run as the shell would pass it, names the value
    // the card asks for.
    let printed = run_ok(&fixture.0, &["check", "--root", ".", "--base", "HEAD~1"])?;
    if !printed.contains("total == 100") {
        return Err(format!("`{expected}` should name total == 100: {printed}"));
    }
    Ok(())
}

#[test]
fn a_card_read_from_the_head_source_keeps_its_agent_commands() -> Result<(), String> {
    // An operator-only edit moves no threshold, so the head reading and the
    // diff agree and the repair workflow stays.
    let fixture = changed_repo("operator", "total > 100", "total >= 100")?;
    let (card, _) = boundary_card(&fixture.0)?;
    if card.get("boundary_read_from").is_some() {
        return Err(format!("the card claims a diff reading: {card}"));
    }
    for (pointer, command) in [
        ("/llm_guidance/command", "agent brief"),
        ("/llm_guidance/verify_command", "agent verify"),
        ("/llm_guidance/repair_command", "agent repair"),
        ("/receipt_command", "agent receipt"),
    ] {
        if !card_text(&card, pointer)?.contains(command) {
            return Err(format!("{pointer} should run `{command}`: {card}"));
        }
    }
    Ok(())
}
