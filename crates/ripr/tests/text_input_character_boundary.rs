//! End-to-end witness for #5305: a changed comparison with a character
//! (`digit > b'9'` to `digit >= b'9'`) whose related test passes that
//! character inside a text. ripr does not follow which characters reach the
//! comparison, so the finding stays unknown and never asks for a boundary
//! input the test already passes. Inputs without the character keep the gap.

use ripr::domain::{ExposureClass, StageState};
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const ABSENT_INPUT: &str = "No detected boundary input for the changed predicate";
const HELD: &str = "a related test passes text that holds the changed boundary";

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The finding on the condition `new`, written over `old` in `owner`, with
/// `tests` in the crate's own test module.
fn finding(owner: &str, old: &str, new: &str, tests: &str) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-text-character-boundary-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let write = |path: &str, text: &str| {
        std::fs::write(repo.0.join(path), text)
            .map_err(|error| format!("write {path} failed: {error}"))
    };
    std::fs::create_dir_all(repo.0.join("src"))
        .map_err(|error| format!("create src failed: {error}"))?;
    let source = format!(
        "{owner}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn reads() {{\n{tests}\n    }}\n}}\n"
    );
    let line = source
        .lines()
        .position(|line| line.contains(new))
        .ok_or_else(|| format!("no line holds {new:?}"))?;
    let after = source.lines().nth(line).unwrap_or_default();
    write(
        "Cargo.toml",
        "[package]\nname = \"scan\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &source)?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{0},1 +{0},1 @@\n-{1}\n+{after}\n",
            line + 1,
            after.replace(new, old),
        ),
    )?;
    check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings
    .into_iter()
    .find(|finding| {
        finding.probe.location.line == line + 1 && finding.probe.family.as_str() == "predicate"
    })
    .ok_or_else(|| format!("no predicate finding for {new:?}"))
}

/// Whether the finding asks for an input at the changed boundary.
fn asks_for_boundary(finding: &Finding) -> bool {
    finding
        .missing
        .iter()
        .any(|line| line == ABSENT_INPUT || line.contains(" == "))
}

const DIGITS: &str = "pub fn digits(input: &str) -> usize {\n    let mut count = 0;\n    for digit in input.bytes() {\n        if digit < b'0' || digit >= b'9' {\n            break;\n        }\n        count += 1;\n    }\n    count\n}\n";

const CURSOR: &str = "pub fn lead(s: &str) -> usize {\n    let buffer = s.as_bytes();\n    let mut i = 0;\n    while let Some(c) = buffer.get(i).copied() {\n        if c >= b'9' {\n            break;\n        }\n        i += 1;\n    }\n    i\n}\n";

#[test]
fn a_text_holding_the_changed_character_is_not_a_missing_input() -> Result<(), String> {
    let year = "pub fn has_year(s: &str) -> bool {\n    let b = s.as_bytes();\n    if b[4] == b'-' {\n        return true;\n    }\n    false\n}\n";
    for (owner, old, new, tests, quoted) in [
        (
            DIGITS,
            "digit > b'9'",
            "digit >= b'9'",
            "        assert_eq!(digits(\"192a\"), 3);",
            "`\"192a\"`",
        ),
        (
            year,
            "b[4] != b'-'",
            "b[4] == b'-'",
            "        assert!(has_year(\"1970-01\"));",
            "`\"1970-01\"`",
        ),
        // A cursor over the text, and an iterator the body advances itself.
        (
            CURSOR,
            "c > b'9'",
            "c >= b'9'",
            "        assert_eq!(lead(\"192a\"), 3);",
            "`\"192a\"`",
        ),
        (
            "pub fn quoted(s: &str) -> bool {\n    let mut chars = s.chars();\n    loop {\n        let Some(c) = chars.next() else { return false };\n        if c == '\"' {\n            return true;\n        }\n    }\n}\n",
            "c != '\"'",
            "c == '\"'",
            "        assert!(quoted(\"a\\\"b\"));",
            "`\"a\\\"b\"`",
        ),
    ] {
        let finding = finding(owner, old, new, tests)?;
        let infect = &finding.ripr.infect;
        assert_eq!(infect.state, StageState::Unknown, "{finding:?}");
        assert!(
            infect.summary.contains(HELD) && infect.summary.contains(quoted),
            "{}",
            infect.summary
        );
        assert!(!asks_for_boundary(&finding), "{:?}", finding.missing);
        // The operand is a character of the text, so it is not called unknown.
        assert!(
            !infect.summary.contains("boundary operand"),
            "{}",
            infect.summary
        );
        // The text shows no more than that: the loop may stop before it.
        assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    }
    Ok(())
}

/// The character reaches no text argument, or the comparison reads another
/// value: the boundary input is still missing or unread, as before.
#[test]
fn other_inputs_keep_their_reading() -> Result<(), String> {
    let labelled = "pub fn level(label: &str, code: char) -> usize {\n    if code >= '9' {\n        return 0;\n    }\n    label.len()\n}\n";
    let table = "pub fn spell(count: usize) -> String {\n    let mut out = String::new();\n    for digit in count.to_string().chars() {\n        if digit >= '9' {\n            break;\n        }\n        out.push(digit);\n    }\n    out\n}\n";
    for (owner, old, new, tests) in [
        (
            DIGITS,
            "digit > b'9'",
            "digit >= b'9'",
            "        assert_eq!(digits(\"128a\"), 3);",
        ),
        // The character is only in the message.
        (
            DIGITS,
            "digit > b'9'",
            "digit >= b'9'",
            "        assert_eq!(digits(\"12a\"), 2, \"stops before 9\");",
        ),
        // The call changes the text first.
        (
            DIGITS,
            "digit > b'9'",
            "digit >= b'9'",
            "        assert_eq!(digits(&\"192a\".replace('9', \"8\")), 3);",
        ),
        // `code` is compared, not a character of `label`.
        (
            labelled,
            "code > '9'",
            "code >= '9'",
            "        assert_eq!(level(\"top9\", '3'), 4);",
        ),
        // The rows' texts are expected results.
        (
            table,
            "digit > '9'",
            "digit >= '9'",
            "        for (count, text) in [\n            (190, \"190\"),\n            (12, \"12\"),\n        ] {\n            assert_eq!(spell(count), text);\n        }",
        ),
        // The text holds the character, but not where the comparison reads.
        (
            "pub fn first(s: &str) -> usize {\n    let b = s.as_bytes();\n    if b[0] >= b'9' {\n        return 0;\n    }\n    s.len()\n}\n",
            "b[0] > b'9'",
            "b[0] >= b'9'",
            "        assert_eq!(first(\"a9\"), 0);",
        ),
        // The character stands only in a comment beside the argument.
        (
            DIGITS,
            "digit > b'9'",
            "digit >= b'9'",
            "        assert_eq!(digits(\"12a\" /* was \"192a\" */), 2);",
        ),
    ] {
        let finding = finding(owner, old, new, tests)?;
        assert!(
            !finding.ripr.infect.summary.contains(HELD),
            "{tests}: {}",
            finding.ripr.infect.summary
        );
        assert!(
            asks_for_boundary(&finding),
            "{tests}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A call that nothing checks needs an assertion first, so the finding keeps
/// saying what it said. The same call in an assertion is read.
#[test]
fn a_call_that_nothing_checks_keeps_its_own_gap() -> Result<(), String> {
    for (tests, held) in [
        ("        digits(\"192a\");", false),
        (
            "        let _ = digits(\"192a\");\n        assert_eq!(digits(\"1\"), 1);",
            false,
        ),
        (
            "        let count = digits(\"192a\");\n        assert_eq!(count, 3);",
            true,
        ),
        (
            "        assert_eq!(\n            digits(\"192a\"),\n            3\n        );",
            true,
        ),
        // The assertion reads something else of the same name.
        (
            "        let len = digits(\"192a\");\n        assert_eq!(\"ab\".len(), 2);",
            false,
        ),
        (
            "        let n = digits(\"192a\");\n        assert_eq!(1 + 1, 2, \"{}\", n);",
            false,
        ),
        (
            "        let n = digits(\"192a\");\n        let n = n * 0;\n        assert_eq!(n, 0);",
            false,
        ),
        (
            "        let _ = digits(\"192a\");\n        assert_eq!(stringify!(digits(\"192a\")).len(), 14);",
            false,
        ),
        ("        assert!(matches!(digits(\"192a\"), 3));", true),
        // A raw string has no escapes: this one holds no `9`.
        ("        assert_eq!(digits(r\"1\\x39\"), 1);", false),
        (
            "    }\n    #[test]\n    #[ignore]\n    fn skipped() {\n        assert_eq!(digits(\"192a\"), 3);",
            false,
        ),
    ] {
        let finding = finding(DIGITS, "digit > b'9'", "digit >= b'9'", tests)?;
        assert_eq!(
            finding.ripr.infect.summary.contains(HELD),
            held,
            "{tests}: {}",
            finding.ripr.infect.summary
        );
    }
    Ok(())
}

/// The asserted call must pass the text to the parameter the comparison
/// reads, not to another one.
#[test]
fn the_checked_call_passes_the_text_to_the_compared_parameter() -> Result<(), String> {
    let labelled = DIGITS.replace("input: &str", "input: &str, _label: &str");
    for (tests, held) in [
        ("        assert_eq!(digits(\"192a\", \"\"), 3);", true),
        (
            "        let _ = digits(\"192a\", \"\");\n        assert_eq!(digits(\"1\", \"192a\"), 1);",
            false,
        ),
    ] {
        let finding = finding(&labelled, "digit > b'9'", "digit >= b'9'", tests)?;
        assert_eq!(
            finding.ripr.infect.summary.contains(HELD),
            held,
            "{tests}: {}",
            finding.ripr.infect.summary
        );
    }
    Ok(())
}
