//! #22620: advice names the test that already expects the message of the
//! changed error. No test is credited and no class changes.
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const ERRORS: &str = r#"use thiserror::Error;

#[derive(Debug, Error)]
pub enum PathError {
    #[error("path exceeds the maximum length of {max} bytes: {0}", max = 9)]
    TooLong(String),
    #[error("path component exceeds the maximum length of 5 bytes: {0}")]
    PartTooLong(String),
    #[error("path is empty")]
    Empty,
    #[error("path is empty")]
    Blank,
    #[error("{0}")]
    Other(String),
}

fn check_length(path: &str) -> Result<(), PathError> {
    if path.len() > 9 {
        return Err(PathError::TooLong(path.into()));
    }
    if path == "." {
        return Err(PathError::Empty);
    }
    Ok(())
}

pub fn open(path: &str) -> Result<usize, PathError> {
    check_length(path)?;
    Ok(path.len())
}

pub fn rename(path: &str) -> Result<(), PathError> {
    Err(PathError::TooLong(path.into()))
}
"#;

const FRAME: &str = r#"pub enum Error {
    Other(String),
}

impl From<&str> for Error {
    fn from(text: &str) -> Self {
        Error::Other(text.to_string())
    }
}

pub fn check(line: &str) -> Result<(), Error> {
    if line != "-1" {
        return Err("invalid frame format".into());
    }
    Ok(())
}
"#;

/// The findings on the line of `library` that holds `changed`, new in the diff.
fn check(name: &str, library: &str, changed: &str, test: &str) -> Result<Vec<Finding>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("printed_error_message")
        .join(name);
    let at = library
        .lines()
        .position(|line| line.contains(changed))
        .ok_or("no changed line")?;
    let new = library.lines().nth(at).ok_or("no changed line")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-        return Ok(());\n+{new}\n",
        at = at + 1,
    );
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", library),
        ("tests/errors.rs", test),
        ("diff.patch", diff.as_str()),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let findings: Vec<_> = report
        .findings
        .into_iter()
        .filter(|finding| finding.probe.expression.contains(changed.trim()))
        .collect();
    if findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    assert!(
        findings
            .iter()
            .all(|finding| finding.class.as_str() != "exposed"),
        "{name}: {findings:?}"
    );
    Ok(findings)
}

/// How many findings name a test that expects the message, and the first step.
fn named(findings: &[Finding]) -> (usize, String) {
    let steps: Vec<&str> = findings
        .iter()
        .filter_map(|finding| finding.recommended_next_step.as_deref())
        .collect();
    let count = steps
        .iter()
        .filter(|step| step.contains("expects the error message"))
        .count();
    (count, steps.join("\n"))
}

const TOO_LONG: &str = "Err(PathError::TooLong(path.into()))";

#[test]
fn a_test_that_expects_the_variants_message_is_named_at_its_line() -> Result<(), String> {
    for (name, test, line) in [
        (
            "local",
            "use subject::open;\n\n#[test]\nfn long_path() {\n    let long = \"a\".repeat(10);\n    let expected = format!(\"path exceeds the maximum length of 9 bytes: {long}\");\n    let error = open(&long).unwrap_err().to_string();\n    assert_eq!(error, expected);\n}\n",
            6,
        ),
        (
            "snapshot",
            "use subject::open;\n\n#[test]\nfn long_path() {\n    let error = open(\"aaaaaaaaaa\").unwrap_err();\n    insta::assert_snapshot!(error, @\"path exceeds the maximum length of 9 bytes: aaaaaaaaaa\");\n}\n",
            6,
        ),
    ] {
        let findings = check(name, ERRORS, TOO_LONG, test)?;
        let (count, steps) = named(&findings);
        assert!(count > 0, "{name}: {findings:?}");
        assert!(
            steps.contains(&format!(
                "The related test `long_path` (tests/errors.rs:{line}) expects the error message \"path exceeds the maximum length of .. bytes: ..\""
            )),
            "{name}: {steps}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_expects_the_literal_of_the_returned_error_is_named() -> Result<(), String> {
    let test = "use subject::{Error, check};\n\n#[test]\nfn bad_frame() {\n    match check(\"-2\").unwrap_err() {\n        Error::Other(text) => assert_eq!(text, \"invalid frame format\"),\n    }\n}\n";
    let findings = check("literal", FRAME, "invalid frame format", test)?;
    let (count, steps) = named(&findings);
    assert!(count > 0, "{findings:?}");
    assert!(
        steps.contains(
            "`bad_frame` (tests/errors.rs:6) expects the error message \"invalid frame format\""
        ),
        "{steps}"
    );
    Ok(())
}

/// The plainest test of a text error. Its advice asked for an input that runs
/// the changed line, which the expected text shows it has. A second function
/// returns the text, so the test is named and not credited (#22889).
#[test]
fn a_test_that_compares_the_whole_text_error_is_named() -> Result<(), String> {
    let library = "pub fn load(path: &str) -> Result<usize, String> {\n    if path.is_empty() {\n        return Err(\"path is empty\".to_string());\n    }\n    Ok(path.len())\n}\n\npub fn store(path: &str) -> Result<(), String> {\n    if path.is_empty() {\n        return Err(\"path is empty\".to_string());\n    }\n    Ok(())\n}\n";
    let test = |text: &str| {
        format!(
            "use subject::load;\n\n#[test]\nfn empty_path() {{\n    assert_eq!(load(\"\").unwrap_err(), \"{text}\");\n}}\n"
        )
    };
    let findings = check(
        "whole_text",
        library,
        "path is empty",
        &test("path is empty"),
    )?;
    let (count, steps) = named(&findings);
    assert!(count > 0, "{findings:?}");
    assert!(
        steps.contains(
            "`empty_path` (tests/errors.rs:5) expects the error message \"path is empty\""
        ),
        "{steps}"
    );
    let findings = check(
        "other_text",
        library,
        "path is empty",
        &test("no such path"),
    )?;
    let (count, steps) = named(&findings);
    assert_eq!(count, 0, "{steps}");
    Ok(())
}

#[test]
fn another_message_or_no_expectation_keeps_the_advice() -> Result<(), String> {
    let test = |body: &str| {
        format!(
            "use subject::open;\n\n#[test]\nfn long_path() {{\n    let error = open(\"aaaaaaaaaa\").unwrap_err().to_string();\n{body}\n}}\n"
        )
    };
    for (name, changed, body) in [
        (
            "sibling",
            TOO_LONG,
            "    assert_eq!(error, \"path component exceeds the maximum length of 5 bytes: a\");",
        ),
        (
            "part_of_the_text",
            TOO_LONG,
            "    assert!(error.contains(\"path exceeds the maximum length\"));",
        ),
        (
            "failure_message",
            TOO_LONG,
            "    assert!(error.len() > 3, \"path exceeds the maximum length of 9 bytes: a\");",
        ),
        (
            "absent",
            TOO_LONG,
            "    assert!(!error.contains(\"path exceeds the maximum length of 9 bytes: a\"));",
        ),
        (
            "unequal",
            TOO_LONG,
            "    assert_ne!(error, \"path exceeds the maximum length of 9 bytes: a\");",
        ),
        (
            "unused",
            TOO_LONG,
            "    let expected = \"path exceeds the maximum length of 9 bytes: a\";\n    println!(\"{expected}\");\n    assert!(error.len() > 3);",
        ),
        (
            "shared_message",
            "Err(PathError::Empty)",
            "    assert_eq!(error, \"path is empty\");",
        ),
    ] {
        let findings = check(name, ERRORS, changed, &test(body))?;
        let (count, steps) = named(&findings);
        assert_eq!(count, 0, "{name}: {steps}");
    }
    Ok(())
}

#[test]
fn a_literal_that_the_function_returns_twice_names_nothing() -> Result<(), String> {
    let twice = FRAME.replace(
        "    Ok(())\n",
        "    if line.is_empty() {\n        return Err(\"invalid frame format\".into());\n    }\n    Ok(())\n",
    );
    let test = "use subject::{Error, check};\n\n#[test]\nfn bad_frame() {\n    match check(\"-2\").unwrap_err() {\n        Error::Other(text) => assert_eq!(text, \"invalid frame format\"),\n    }\n}\n";
    let findings = check("twice", &twice, "invalid frame format", test)?;
    let (count, steps) = named(&findings);
    assert_eq!(count, 0, "{steps}");
    Ok(())
}
