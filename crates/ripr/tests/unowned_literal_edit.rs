//! #13843: a copy edit of string-literal text outside every function is not
//! reported as a gap.
//!
//! A help-table row (`summary: "..."` in a `static`) has no owning function,
//! so the only tests ripr relates are the ones in the same file. The finding
//! read `weakly_exposed` beside a test that has nothing to do with the text.
//! It now reads `static_unknown` under `rust_unowned_literal_reader_unresolved`.
//!
//! Each case writes a small crate, changes one line, reads the findings on
//! that line through `check_workspace`, and checks class and limit. The
//! controls change one link at a time: code outside the literal, an added
//! line, a row inserted beside an edited one, a literal inside a function, and
//! a test that quotes the literal.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIMIT: &str = "rust_unowned_literal_reader_unresolved";

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-unowned-literal-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"help_table\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const SUMMARY: &str = "        summary: \"Write a starter config.\",";
const SUMMARY_BEFORE: &str = "        summary: \"Write a config.\",";
const WEIGHT: &str = "        weight: 2,";
const WEIGHT_BEFORE: &str = "        weight: 1,";
const BANNER: &str = "    \"ripr help\"";
const BANNER_BEFORE: &str = "    \"help\"";

/// A same-file test that never touches a summary.
const UNRELATED_ASSERTION: &str = "assert_eq!(ids(), vec![\"init\", \"check\"]);";
/// A same-file test that pins the changed summary whole.
const QUOTING_ASSERTION: &str = "assert_eq!(COMMANDS[0].summary, \"Write a starter config.\");";

fn source(assertion: &str) -> String {
    format!(
        "pub struct Command {{\n    pub id: &'static str,\n    pub summary: &'static str,\n    pub weight: u32,\n}}\n\npub static COMMANDS: &[Command] = &[\n    Command {{\n        id: \"init\",\n{SUMMARY}\n{WEIGHT}\n    }},\n    Command {{\n        id: \"check\",\n        summary: \"Analyze the diff.\",\n        weight: 1,\n    }},\n];\n\npub fn ids() -> Vec<&'static str> {{\n    COMMANDS.iter().map(|command| command.id).collect()\n}}\n\npub fn banner() -> &'static str {{\n{BANNER}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn ids_are_listed_in_order() {{\n        {assertion}\n    }}\n}}\n"
    )
}

/// The JSON report for `source` under a diff of `src/lib.rs` made of `hunk`.
fn report(source: &str, hunk: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let diff =
        format!("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunk}");
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())
}

fn line_of(source: &str, text: &str) -> Result<usize, String> {
    source
        .lines()
        .position(|line| line == text)
        .map(|index| index + 1)
        .ok_or_else(|| format!("line not in source: {text}"))
}

/// Every finding of `json` on `line`.
fn on_line(json: &Value, line: usize) -> Result<Vec<Value>, String> {
    let found: Vec<Value> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .cloned()
        .collect();
    if found.is_empty() {
        return Err(format!("no finding on line {line}: {json}"));
    }
    Ok(found)
}

/// The report and every finding on the line holding `after`, for a diff that
/// replaces `before` with it (or only adds it when `before` is `None`).
fn checked(source: &str, before: Option<&str>, after: &str) -> Result<(Value, Vec<Value>), String> {
    let line = line_of(source, after)?;
    let hunk = match before {
        Some(before) => format!("@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"),
        None => format!("@@ -{},0 +{line},1 @@\n+{after}\n", line - 1),
    };
    let json = report(source, &hunk)?;
    let found = on_line(&json, line)?;
    Ok((json, found))
}

fn findings(source: &str, before: Option<&str>, after: &str) -> Result<Vec<Value>, String> {
    Ok(checked(source, before, after)?.1)
}

fn class(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("")
}

fn limit(finding: &Value) -> Option<&str> {
    finding["static_limit_kind"].as_str()
}

fn relations(finding: &Value) -> Vec<&str> {
    finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|test| test["relation_reason"].as_str())
                .collect()
        })
        .unwrap_or_default()
}

/// A withheld finding links no test and counts the proximity relations it
/// dropped.
fn assert_unlinked(finding: &Value) {
    assert!(
        finding["related_tests"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{finding}"
    );
    let evidence = finding["evidence"].to_string();
    assert!(
        evidence.contains("proximity_tests_unlinked: 1 test(s)"),
        "{evidence}"
    );
}

#[test]
fn a_help_table_copy_edit_is_withheld_not_a_gap() -> Result<(), String> {
    let (json, found) = checked(&source(UNRELATED_ASSERTION), Some(SUMMARY_BEFORE), SUMMARY)?;
    // No finding is left in a gap class. The agent header's `gaps=` counts
    // by the same classes; its rendered line is not pinned here.
    let summary = &json["summary"];
    assert_eq!(summary["weakly_exposed"], 0, "{summary}");
    assert_eq!(summary["reachable_unrevealed"], 0, "{summary}");
    assert_eq!(summary["static_unknown"], found.len(), "{summary}");
    assert_eq!(summary["findings"], found.len(), "{summary}");
    for finding in &found {
        assert_eq!(class(finding), "static_unknown", "{finding}");
        assert_eq!(limit(finding), Some(LIMIT), "{finding}");
        // The rule only withholds: reach is still the weak same-file reading.
        // The neighbour never reaches the text, so it is no longer linked.
        assert_eq!(finding["ripr"]["reach"]["state"], "weak", "{finding}");
        assert_unlinked(finding);
        let next = finding["recommended_next_step"].as_str().unwrap_or("");
        assert!(next.contains("golden file"), "{next}");
        assert!(
            finding["missing_discriminators"]
                .as_array()
                .is_none_or(Vec::is_empty),
            "{finding}"
        );
    }
    Ok(())
}

#[test]
fn each_missing_link_keeps_its_own_reading() -> Result<(), String> {
    let unrelated = source(UNRELATED_ASSERTION);
    // A changed number in the same table is code: the same shape, the same
    // same-file relation, and today's gap reading.
    let number = findings(&unrelated, Some(WEIGHT_BEFORE), WEIGHT)?;
    // An added row has no base side to compare.
    let added = findings(&unrelated, None, SUMMARY)?;
    for finding in number.iter().chain(&added) {
        assert_eq!(class(finding), "weakly_exposed", "{finding}");
        assert_eq!(finding["ripr"]["reach"]["state"], "weak", "{finding}");
        assert_eq!(limit(finding), None, "{finding}");
    }
    // A literal inside a function has an owner a test could call.
    for finding in &findings(&unrelated, Some(BANNER_BEFORE), BANNER)? {
        assert_eq!(class(finding), "no_static_path", "{finding}");
        assert_eq!(limit(finding), None, "{finding}");
    }
    // A test that quotes the changed literal whole reaches it.
    let quoted = findings(&source(QUOTING_ASSERTION), Some(SUMMARY_BEFORE), SUMMARY)?;
    for finding in &quoted {
        assert_eq!(finding["ripr"]["reach"]["state"], "yes", "{finding}");
        assert_eq!(
            relations(finding),
            ["assertion_target_affinity"],
            "{finding}"
        );
        assert_ne!(class(finding), "static_unknown", "{finding}");
        assert_eq!(limit(finding), None, "{finding}");
    }
    // The quoting assertion reaches the literal through
    // assertion_target_affinity alone, which the #12010 identity gate does
    // not take as sink identity, so it reads weak, not refused (#17712).
    assert!(
        quoted
            .iter()
            .any(|finding| class(finding) == "weakly_exposed"
                && finding["ripr"]["discriminate"]["summary"]
                    .as_str()
                    .is_some_and(|summary| summary.contains("(identity_unresolved)"))),
        "{quoted:?}"
    );
    Ok(())
}

/// A row inserted directly under an edited row forms an unequal run: the diff
/// pairs neither line, so neither is read as a copy edit. The probe's display
/// `before` for the new row is the edited row's old text, which is not its
/// counterpart.
#[test]
fn a_row_inserted_beside_an_edited_row_keeps_its_gap() -> Result<(), String> {
    const INSERTED: &str = "        alias: \"Start here.\",";
    let source = source(UNRELATED_ASSERTION)
        .replace(
            "    pub weight: u32,\n",
            "    pub weight: u32,\n    pub alias: &'static str,\n",
        )
        .replacen(
            &format!("{SUMMARY}\n"),
            &format!("{SUMMARY}\n{INSERTED}\n"),
            1,
        )
        .replace(
            "        summary: \"Analyze the diff.\",\n",
            "        summary: \"Analyze the diff.\",\n        alias: \"Then this.\",\n",
        );
    let line = line_of(&source, SUMMARY)?;
    assert_eq!(line_of(&source, INSERTED)?, line + 1);
    let hunk = format!("@@ -{line},1 +{line},2 @@\n-{SUMMARY_BEFORE}\n+{SUMMARY}\n+{INSERTED}\n");
    let json = report(&source, &hunk)?;
    for finding in on_line(&json, line)?
        .iter()
        .chain(&on_line(&json, line + 1)?)
    {
        assert_eq!(class(finding), "weakly_exposed", "{finding}");
        assert_eq!(limit(finding), None, "{finding}");
    }
    assert_eq!(json["summary"]["static_unknown"], 0, "{}", json["summary"]);
    Ok(())
}

/// A help table written one row per line, with a same-file test that only
/// counts the rows.
fn one_line_rows(first: &str, second: &str, assertion: &str) -> String {
    format!(
        "pub struct C {{\n    pub id: &'static str,\n    pub w: u32,\n}}\n\npub static ROWS: &[C] = &[\n{first}\n{second}\n];\n\npub fn ids() -> Vec<&'static str> {{\n    ROWS.iter().map(|row| row.id).collect()\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn rows_are_listed() {{\n        {assertion}\n    }}\n}}\n"
    )
}

const ROW: &str = "    C { id: \"start\", w: 1 },";
const ROW_BEFORE: &str = "    C { id: \"init\", w: 1 },";
const OTHER_ROW: &str = "    C { id: \"check\", w: 1 },";
const COUNTING_ASSERTION: &str = "assert_eq!(ids().len(), 2);";

/// A one-line row yields a probe for each side of the replacement. The
/// removed side carries the old text as its expression; it is read through the
/// same diff pair and withheld with the added side.
#[test]
fn a_one_line_row_copy_edit_is_withheld_on_both_sides() -> Result<(), String> {
    let source = one_line_rows(ROW, OTHER_ROW, COUNTING_ASSERTION);
    let (json, found) = checked(&source, Some(ROW_BEFORE), ROW)?;
    let expressions: Vec<&str> = found
        .iter()
        .filter_map(|finding| finding["probe"]["expression"].as_str())
        .collect();
    assert!(expressions.contains(&ROW.trim()), "{expressions:?}");
    assert!(expressions.contains(&ROW_BEFORE.trim()), "{expressions:?}");
    for finding in &found {
        assert_eq!(class(finding), "static_unknown", "{finding}");
        assert_eq!(limit(finding), Some(LIMIT), "{finding}");
        assert_unlinked(finding);
    }
    assert_eq!(json["summary"]["weakly_exposed"], 0, "{}", json["summary"]);
    Ok(())
}

/// Controls for the removed side: a changed number is code, and two paired
/// removed rows with the same text cannot say which added row replaced which,
/// so neither base-side probe is read as a copy edit.
#[test]
fn a_one_line_row_without_a_unique_literal_pair_keeps_its_gap() -> Result<(), String> {
    let source = one_line_rows(
        "    C { id: \"init\", w: 2 },",
        OTHER_ROW,
        COUNTING_ASSERTION,
    );
    for finding in &findings(&source, Some(ROW_BEFORE), "    C { id: \"init\", w: 2 },")? {
        assert_eq!(class(finding), "weakly_exposed", "{finding}");
        assert_eq!(limit(finding), None, "{finding}");
        assert_eq!(relations(finding), ["same_test_file"], "{finding}");
    }

    const FIRST: &str = "    C { id: \"a\", w: 1 },";
    const SECOND: &str = "    C { id: \"b\", w: 1 },";
    let source = one_line_rows(FIRST, SECOND, COUNTING_ASSERTION);
    let line = line_of(&source, FIRST)?;
    let hunk =
        format!("@@ -{line},2 +{line},2 @@\n-{ROW_BEFORE}\n-{ROW_BEFORE}\n+{FIRST}\n+{SECOND}\n");
    let json = report(&source, &hunk)?;
    let base_side: Vec<Value> = on_line(&json, line)?
        .into_iter()
        .filter(|finding| finding["probe"]["expression"] == ROW_BEFORE.trim())
        .collect();
    assert!(!base_side.is_empty(), "{json}");
    for finding in &base_side {
        assert_eq!(class(finding), "weakly_exposed", "{finding}");
        assert_eq!(limit(finding), None, "{finding}");
    }
    Ok(())
}

/// A test updated to quote the row's new text relates only to the head-side
/// probe; the base-side probe reads the old text. Withholding the base side
/// would say no test reads a row the head side says a test asserts, so
/// neither side is withheld.
#[test]
fn a_one_line_row_whose_new_text_a_test_quotes_is_not_withheld() -> Result<(), String> {
    let source = one_line_rows(
        ROW,
        OTHER_ROW,
        "assert_eq!(ids(), vec![\"start\", \"check\"]);",
    );
    let found = findings(&source, Some(ROW_BEFORE), ROW)?;
    assert!(
        found
            .iter()
            .any(|finding| finding["probe"]["expression"] == ROW_BEFORE.trim()),
        "{found:?}"
    );
    for finding in &found {
        assert_ne!(class(finding), "static_unknown", "{finding}");
        assert_eq!(limit(finding), None, "{finding}");
        assert!(!relations(finding).is_empty(), "{finding}");
    }
    Ok(())
}
