//! A moved comparison threshold names one value on `ripr check` and on the
//! `ripr review-comments` card of the same changed line (#20561).
//!
//! For `total >= 100` -> `total >= 200` the two lines differ on the inputs
//! from 100 to 199. `ripr check` asks for `total == 100` (#19067). The review
//! card used to read the head source alone and ask for `200`, an input both
//! lines treat alike: a test there removed the card while `check` stayed
//! `weakly_exposed`, and a test at 100 made `check` `exposed` while the card
//! stayed. Every case here runs both commands of the built binary on one
//! two-commit repository and compares what they say about line 2.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const COMMENTS_JSON: &str = "target/ripr/review/comments.json";
const BASE_TEST: &str =
    "use lab::*;\n#[test]\nfn discount_big() { assert_eq!(discount(500), 490); }\n";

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
/// `new`. Both commits hold the test `discount(500) == 490` and, when given,
/// one more test body.
fn changed_repo(
    label: &str,
    old: &str,
    new: &str,
    extra_test: Option<&str>,
) -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-review-moved-threshold-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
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
    let mut tests = BASE_TEST.to_string();
    if let Some(body) = extra_test {
        tests.push_str(&format!("#[test]\nfn extra() {{ {body} }}\n"));
    }
    write(root, "tests/t.rs", &tests)?;
    fixture_git_ok(root, &["init"]).map_err(|error| format!("git init: {error}"))?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])
        .map_err(|error| format!("git config: {error}"))?;
    commit(root, "base")?;
    write(root, "src/lib.rs", &owner(new))?;
    commit(root, "change the condition")?;
    Ok(fixture)
}

fn run_ok(root: &Path, args: &[&str]) -> Result<Output, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(format!(
            "ripr {args:?} exited {:?}\nstdout:\n{}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// What both commands say about the changed condition on line 2.
struct Surfaces {
    /// `ripr check`: the class of the predicate finding.
    check_class: String,
    /// `ripr check`: the missing values of that finding.
    check_missing: Vec<String>,
    /// `ripr review-comments`: the line's `predicate_boundary` card, if any.
    card: Option<Value>,
    /// The whole `comments.json` text.
    comments_text: String,
}

fn surfaces(root: &Path) -> Result<Surfaces, String> {
    let check = run_ok(
        root,
        &["check", "--root", ".", "--base", "HEAD~1", "--json"],
    )?;
    let check: Value = serde_json::from_slice(&check.stdout)
        .map_err(|error| format!("parse check output: {error}"))?;
    let findings: Vec<&Value> = check
        .pointer("/findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|finding| {
            finding.pointer("/probe/family").and_then(Value::as_str) == Some("predicate")
        })
        .collect();
    let [finding] = findings.as_slice() else {
        return Err(format!(
            "expected one predicate finding, found {}: {check}",
            findings.len()
        ));
    };
    let check_class = finding
        .pointer("/classification")
        .and_then(Value::as_str)
        .ok_or("the finding has no classification")?
        .to_string();
    let check_missing = finding
        .pointer("/missing_discriminators")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|missing| missing.pointer("/value").and_then(Value::as_str))
        .map(str::to_string)
        .collect();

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
    let comments_path = root.join(COMMENTS_JSON);
    let comments_text = std::fs::read_to_string(&comments_path)
        .map_err(|error| format!("read {}: {error}", comments_path.display()))?;
    let comments: Value = serde_json::from_str(&comments_text)
        .map_err(|error| format!("parse {}: {error}", comments_path.display()))?;
    let mut cards = Vec::new();
    for list in ["/comments", "/summary_only", "/suppressed"] {
        let listed = comments
            .pointer(list)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("comments.json has no {list} list"))?;
        cards.extend(
            listed
                .iter()
                .filter(|card| {
                    card.pointer("/kind").and_then(Value::as_str) == Some("predicate_boundary")
                        && card.pointer("/seam/line").and_then(Value::as_u64) == Some(2)
                })
                .cloned(),
        );
    }
    if cards.len() > 1 {
        return Err(format!("more than one card for line 2: {comments_text}"));
    }
    Ok(Surfaces {
        check_class,
        check_missing,
        card: cards.pop(),
        comments_text,
    })
}

fn card_text<'a>(card: &'a Value, pointer: &str) -> Result<&'a str, String> {
    card.pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the card has no {pointer}: {card}"))
}

/// Both surfaces ask for a test at `value`: `check` is `weakly_exposed` with
/// `total == value` missing, and the card is actionable and names
/// `value (equality boundary)` in every place it names a value.
fn assert_both_ask_for(surfaces: &Surfaces, value: &str) -> Result<Value, String> {
    if surfaces.check_class != "weakly_exposed"
        || surfaces.check_missing != [format!("total == {value}")]
    {
        return Err(format!(
            "check should be weakly_exposed and miss total == {value}, got {} missing {:?}",
            surfaces.check_class, surfaces.check_missing
        ));
    }
    let card = surfaces.card.clone().ok_or_else(|| {
        format!(
            "review-comments has no card for line 2: {}",
            surfaces.comments_text
        )
    })?;
    let named = format!("{value} (equality boundary)");
    if card_text(&card, "/gap_state")? != "actionable" {
        return Err(format!("the card is not actionable: {card}"));
    }
    if card_text(&card, "/missing_discriminator")? != named {
        return Err(format!("the card should miss `{named}`: {card}"));
    }
    for pointer in ["/reason", "/llm_guidance/prompt"] {
        if !card_text(&card, pointer)?.contains(&named) {
            return Err(format!("{pointer} should name `{named}`: {card}"));
        }
    }
    // `boundary input where total >= 100` for `>=`, `.. total == 200` for `>`.
    let shape = card_text(&card, "/suggested_test/assertion_shape")?;
    if !shape.contains(&format!(" {value} */")) {
        return Err(format!(
            "the assertion shape should compare total with {value}: {card}"
        ));
    }
    let candidates = card
        .pointer("/suggested_test/candidate_values")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("the card has no candidate values: {card}"))?;
    if !candidates
        .iter()
        .any(|candidate| candidate == named.as_str())
    {
        return Err(format!("candidate values should hold `{named}`: {card}"));
    }
    Ok(card)
}

/// Both surfaces are closed: `check` is `exposed` with nothing missing and
/// no card is left for the line.
fn assert_both_closed(surfaces: &Surfaces) -> Result<(), String> {
    if surfaces.check_class != "exposed" || !surfaces.check_missing.is_empty() {
        return Err(format!(
            "check should be exposed with nothing missing, got {} missing {:?}",
            surfaces.check_class, surfaces.check_missing
        ));
    }
    match &surfaces.card {
        None => Ok(()),
        Some(card) => Err(format!("a card is left for line 2: {card}")),
    }
}

/// The card with its `seam` object (the changed line's own text) removed, as
/// text: the rest is what the card asks the reader to do.
fn asked_text(card: &Value) -> String {
    let mut asked = card.clone();
    if let Some(object) = asked.as_object_mut() {
        object.remove("seam");
    }
    asked.to_string()
}

/// The card's commands name the card's own value: both are the check against
/// the reviewed base, which prints `total == 100` when run, and none of the
/// commands that read the seam from the head source alone is offered.
fn assert_commands_read_the_diff(root: &Path, card: &Value) -> Result<(), String> {
    let expected = "ripr check --root . --base 'HEAD~1'";
    if card_text(card, "/boundary_read_from")? != "diff" {
        return Err(format!("the card does not say it read the diff: {card}"));
    }
    for pointer in ["/llm_guidance/command", "/llm_guidance/verify_command"] {
        if card_text(card, pointer)? != expected {
            return Err(format!("{pointer} should be `{expected}`: {card}"));
        }
    }
    let comments_md = std::fs::read_to_string(root.join("target/ripr/review/comments.md"))
        .map_err(|error| format!("read comments.md: {error}"))?;
    if card.get("receipt_command").is_some()
        || card.to_string().contains("ripr agent")
        || comments_md.contains("ripr agent")
    {
        return Err(format!(
            "a head-only command is left on the card: {card}\n{comments_md}"
        ));
    }
    if !card_text(card, "/llm_guidance/prompt")?.ends_with(&format!("Verify with `{expected}`.")) {
        return Err(format!(
            "the prompt should verify with `{expected}`: {card}"
        ));
    }
    let checked = run_ok(root, &["check", "--root", ".", "--base", "HEAD~1"])?;
    let printed = String::from_utf8_lossy(&checked.stdout).into_owned();
    if !printed.contains("total == 100") {
        return Err(format!("`{expected}` should name total == 100: {printed}"));
    }
    Ok(())
}

#[test]
fn a_raised_threshold_asks_for_the_separating_value_on_both_surfaces() -> Result<(), String> {
    // With no test near the threshold, and with a test at the new threshold:
    // `discount(200) == 190` holds on the old line and on the new one, so it
    // closes neither surface.
    for (label, extra) in [
        ("none", None),
        ("at-new", Some("assert_eq!(discount(200), 190);")),
    ] {
        let fixture = changed_repo(label, "total >= 100", "total >= 200", extra)?;
        let surfaces = surfaces(&fixture.0)?;
        let card = assert_both_ask_for(&surfaces, "100")
            .map_err(|error| format!("extra test {extra:?}: {error}"))?;
        // Outside the changed line's own text, the card names no 200. With
        // the test at 200 it lists 200 once, as an input the tests already
        // pass, after the value it asks for.
        let asked = asked_text(&card);
        let listed = usize::from(extra.is_some());
        if asked.matches("200").count() != listed {
            return Err(format!("the card still asks for 200: {asked}"));
        }
        // The repair transaction reads the head source alone and would name
        // 200, so the card does not offer its start.
        if card.pointer("/llm_guidance/repair_command").is_some() {
            return Err(format!("the card offers the head-only repair: {card}"));
        }
        assert_commands_read_the_diff(&fixture.0, &card)?;
    }
    Ok(())
}

#[test]
fn a_test_at_a_separating_value_closes_both_surfaces() -> Result<(), String> {
    for (label, extra) in [
        ("at-old", "assert_eq!(discount(100), 100);"),
        ("below-new", "assert_eq!(discount(199), 199);"),
    ] {
        let fixture = changed_repo(label, "total >= 100", "total >= 200", Some(extra))?;
        assert_both_closed(&surfaces(&fixture.0)?)
            .map_err(|error| format!("extra test {extra}: {error}"))?;
    }
    Ok(())
}

#[test]
fn a_raised_strict_threshold_asks_for_the_new_value_on_both_surfaces() -> Result<(), String> {
    // `total > 100` -> `total > 200` differ from 101 to 200, so 200 is the
    // value both name, and a test there closes both.
    let fixture = changed_repo("strict", "total > 100", "total > 200", None)?;
    assert_both_ask_for(&surfaces(&fixture.0)?, "200")?;
    let fixture = changed_repo(
        "strict-at-new",
        "total > 100",
        "total > 200",
        Some("assert_eq!(discount(200), 200);"),
    )?;
    assert_both_closed(&surfaces(&fixture.0)?)
}

#[test]
fn an_edit_that_moves_no_threshold_keeps_the_head_boundary_and_the_repair_start()
-> Result<(), String> {
    // An operator-only edit, and a rewrite that agrees on every integer: the
    // head boundary is the value to test, as before, and the card still
    // offers the repair start. The second half is the control for the
    // withheld start above.
    for (label, old, new, value) in [
        ("operator", "total > 100", "total >= 100", "100"),
        ("same-set", "total >= 100", "total > 99", "99"),
    ] {
        let fixture = changed_repo(label, old, new, None)?;
        let card = assert_both_ask_for(&surfaces(&fixture.0)?, value)
            .map_err(|error| format!("{old} -> {new}: {error}"))?;
        if !card_text(&card, "/llm_guidance/repair_command")?.contains("agent repair") {
            return Err(format!("{old} -> {new}: no repair start on {card}"));
        }
        if card.get("boundary_read_from").is_some()
            || !card_text(&card, "/llm_guidance/command")?.contains("agent brief")
            || !card_text(&card, "/llm_guidance/verify_command")?.contains("agent verify")
            || !card_text(&card, "/receipt_command")?.contains("agent receipt")
        {
            return Err(format!("{old} -> {new}: the card lost a command: {card}"));
        }
    }
    // A test at the head boundary closes the operator-only edit on both.
    let fixture = changed_repo(
        "operator-at-boundary",
        "total > 100",
        "total >= 100",
        Some("assert_eq!(discount(100), 90);"),
    )?;
    assert_both_closed(&surfaces(&fixture.0)?)
}
