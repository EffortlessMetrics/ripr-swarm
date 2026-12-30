#![cfg(feature = "lang-rust")]
//! A changed condition on a value a loop binds reads `infection_unknown`
//! with a reason that names the loop and ends in a test run, not in advice
//! to pass literal inputs the tests may already pass (#20297). A local bound
//! outside a loop keeps the earlier wording. The class does not move.

use ripr::app::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

const LITERAL_ADVICE: &str = "passes literal inputs on each side of the boundary";
const RUN_ADVICE: &str = "run the related tests on the old and the new code";

/// The changed predicate's class and infection summary for `lib`, whose
/// line `line` holds `after` in place of `before`.
fn predicate(
    lib: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<(String, String), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-loop-bound-operand-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let fixture = Fixture(root);
    std::fs::write(
        fixture.0.join("Cargo.toml"),
        "[package]\nname=\"k\"\nversion=\"0.1.0\"\nedition=\"2021\"\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    let lines: Vec<&str> = lib.lines().collect();
    let new_line = lines.get(line - 1).ok_or("line out of range")?;
    if !new_line.contains(after) {
        return Err(format!("line {line} does not hold `{after}`: {new_line}"));
    }
    let old_line = new_line.replace(after, before);
    std::fs::write(fixture.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(
        fixture.0.join("diff.patch"),
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old_line}\n+{new_line}\n"
        ),
    )
    .map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let raw = render_check(&output, &OutputFormat::Json)?;
    let report: serde_json::Value =
        serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    let finding = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .ok_or("missing changed predicate")?;
    if !finding["related_tests"]
        .as_array()
        .is_some_and(|related| related.iter().any(|test| test["name"] == "pins"))
    {
        return Err(format!("the test must be related: {finding}"));
    }
    Ok((
        finding["classification"]
            .as_str()
            .ok_or("missing classification")?
            .to_string(),
        finding["ripr"]["infect"]["summary"]
            .as_str()
            .ok_or("missing infection summary")?
            .to_string(),
    ))
}

const INDENT: &str = "pub fn indent(s: &str, prefix: &str) -> String {\n    let mut result = String::new();\n    for (idx, line) in s.split_terminator('\\n').enumerate() {\n        if idx > 0 {\n            result.push('\\n');\n        }\n        if line.len() > 0 {\n            result.push_str(prefix);\n        }\n        result.push_str(line);\n    }\n    result\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn pins() {\n        assert_eq!(indent(\"a\\nb\", \"  \"), \"  a\\n  b\");\n    }\n}\n";

#[test]
fn a_loop_bound_operand_names_the_loop_and_ends_in_a_test_run() -> Result<(), String> {
    let (class, summary) = predicate(INDENT, 4, "idx >= 0", "idx > 0")?;
    assert_eq!(class, "infection_unknown", "{summary}");
    assert!(
        summary.contains("boundary operand `idx` is bound by a loop in `indent`"),
        "{summary}"
    );
    assert!(summary.contains(RUN_ADVICE), "{summary}");
    assert!(!summary.contains(LITERAL_ADVICE), "{summary}");
    Ok(())
}

#[test]
fn a_method_read_of_a_loop_bound_value_names_the_loop() -> Result<(), String> {
    let (class, summary) = predicate(INDENT, 7, "line.len() >= 0", "line.len() > 0")?;
    assert_eq!(class, "infection_unknown", "{summary}");
    assert!(summary.contains("bound by a loop in `indent`"), "{summary}");
    assert!(summary.contains(RUN_ADVICE), "{summary}");
    assert!(!summary.contains(LITERAL_ADVICE), "{summary}");
    Ok(())
}

const STRAIGHT: &str = "pub fn roomy(s: &str) -> bool {\n    let used = s.chars().filter(|c| c.is_alphabetic()).count();\n    if used > 3 {\n        return false;\n    }\n    true\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn pins() {\n        assert_eq!(roomy(\" abc \"), true);\n    }\n}\n";

const ROOMY_LOOP_NAME_REUSE: &str = "pub fn roomy(s: &str) -> bool {\n    let mut seen = 0;\n    for used in s.split(' ') {\n        seen += used.len();\n    }\n    let used = s.chars().filter(|c| c.is_alphabetic()).count() + seen;\n    if used > 3 {\n        return true;\n    }\n    false\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn pins() {\n        assert_eq!(roomy(\"abcdef\"), true);\n        assert_eq!(roomy(\"ab\"), false);\n    }\n}\n";

#[test]
fn a_local_bound_outside_a_loop_keeps_the_literal_input_advice() -> Result<(), String> {
    let (class, summary) = predicate(STRAIGHT, 3, "used >= 3", "used > 3")?;
    assert_eq!(class, "infection_unknown", "{summary}");
    assert!(
        summary.contains("boundary operand `used` is a local or computed value"),
        "{summary}"
    );
    assert!(summary.contains(LITERAL_ADVICE), "{summary}");
    assert!(!summary.contains("bound by a loop"), "{summary}");
    Ok(())
}

#[test]
fn a_plain_local_after_a_for_loop_keeps_the_literal_input_advice() -> Result<(), String> {
    let (class, summary) = predicate(ROOMY_LOOP_NAME_REUSE, 7, "used >= 3", "used > 3")?;
    assert_eq!(class, "infection_unknown", "{summary}");
    assert!(
        summary.contains("boundary operand `used` is a local or computed value"),
        "{summary}"
    );
    assert!(summary.contains(LITERAL_ADVICE), "{summary}");
    assert!(!summary.contains("bound by a loop"), "{summary}");
    Ok(())
}
