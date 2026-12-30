//! #22889: a test that requires a message only the changed line can produce is
//! credited, however it reaches that line.
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const LIBRARY: &str = r#"use thiserror::Error;

#[derive(Debug, Error)]
pub enum PathError {
    #[error("path exceeds the maximum length of 9 bytes: {0}")]
    TooLong(String),
    #[error("path is empty")]
    Empty,
}

fn check_length(path: &str) -> Result<(), PathError> {
    if path.len() > 9 {
        return Err(PathError::TooLong(path.into()));
    }
    Ok(())
}

pub fn open(path: &str) -> Result<usize, PathError> {
    if path.is_empty() {
        return Err(PathError::Empty);
    }
    check_length(path)?;
    Ok(path.len())
}
"#;

const NEW_LINE: &str = "        return Err(PathError::TooLong(path.into()));\n";

const TEXT_LIBRARY: &str = r#"fn check_length(path: &str) -> Result<(), String> {
    if path.len() > 9 {
        return Err("path exceeds the maximum length".into());
    }
    Ok(())
}

pub fn open(path: &str) -> Result<usize, String> {
    check_length(path)?;
    Ok(path.len())
}
"#;

const NEW_TEXT: &str = "        return Err(\"path exceeds the maximum length\".into());\n";

/// The findings on `added`, the one line the diff adds to `library`. The diff
/// removes `removed` from the same place.
fn check(
    name: &str,
    library: &str,
    added: &str,
    removed: &str,
    test: &str,
) -> Result<Vec<Finding>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("sole_error_message")
        .join(name);
    let before = library.split(added).next().ok_or("no added line")?;
    let new_at = before.matches('\n').count() + 1;
    let (old_at, old_count) = if removed.is_empty() {
        (new_at - 1, 0)
    } else {
        (new_at, removed.matches('\n').count())
    };
    let sign = |sign: char, text: &str| -> String {
        text.lines().map(|line| format!("{sign}{line}\n")).collect()
    };
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{old_at},{old_count} +{new_at},{} @@\n{}{}",
        added.matches('\n').count(),
        sign('-', removed),
        sign('+', added),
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
        .filter(|finding| finding.probe.expression.contains("return Err("))
        .collect();
    if findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(findings)
}

fn classes(findings: &[Finding]) -> Vec<&'static str> {
    findings
        .iter()
        .map(|finding| finding.class.as_str())
        .collect()
}

fn test_of(body: &str) -> String {
    format!("use subject::*;\n\n#[test]\nfn long_path() {{\n{body}}}\n")
}

const LONG: &str = "    let long = \"a\".repeat(10);\n";
const EXPECTED: &str = "format!(\"path exceeds the maximum length of 9 bytes: {long}\")";

#[test]
fn a_test_that_requires_the_new_message_is_credited() -> Result<(), String> {
    for (name, library, added, body) in [
        (
            "closure",
            LIBRARY,
            NEW_LINE,
            format!(
                "    let process = |path: &str| match open(path) {{\n        Ok(_) => \"ok\".to_string(),\n        Err(error) => error.to_string(),\n    }};\n{LONG}    let error = \"path is empty\";\n    assert_eq!(process(\"\"), error);\n    let error = {EXPECTED};\n    assert_eq!(process(&long), error);\n"
            ),
        ),
        (
            "contains",
            LIBRARY,
            NEW_LINE,
            "    let error = open(\"aaaaaaaaaa\").unwrap_err().to_string();\n    assert!(error.contains(\"path exceeds the maximum length of 9 bytes: aaaaaaaaaa\"));\n"
                .to_string(),
        ),
        (
            "snapshot",
            LIBRARY,
            NEW_LINE,
            "    let error = open(\"aaaaaaaaaa\").unwrap_err();\n    insta::assert_snapshot!(error, @\"path exceeds the maximum length of 9 bytes: aaaaaaaaaa\");\n"
                .to_string(),
        ),
        (
            "text",
            TEXT_LIBRARY,
            NEW_TEXT,
            "    assert_eq!(open(\"aaaaaaaaaa\"), Err(\"path exceeds the maximum length\".to_string()));\n"
                .to_string(),
        ),
    ] {
        let findings = check(name, library, added, "", &test_of(&body))?;
        assert!(
            findings.iter().all(|finding| finding.class.as_str() == "exposed"
                && finding.recommended_next_step.is_none()
                && finding.missing.is_empty()),
            "{name}: {findings:?}"
        );
        assert!(
            findings.iter().any(|finding| finding
                .evidence
                .iter()
                .any(|line| line.contains("only this line produces it"))),
            "{name}: {findings:?}"
        );
    }
    Ok(())
}

/// Each library also has a second way to the message, or an old one.
#[test]
fn a_message_with_another_source_is_not_credited() -> Result<(), String> {
    let run = test_of(&format!(
        "{LONG}    let error = open(&long).unwrap_err().to_string();\n    assert_eq!(error, {EXPECTED});\n"
    ));
    let text_run = test_of(
        "    let error = open(\"aaaaaaaaaa\").unwrap_err();\n    assert_eq!(error, \"path exceeds the maximum length\");\n",
    );
    let end = "    Ok(path.len())\n";
    for (name, library, added, removed, test) in [
        (
            "second_line",
            LIBRARY.replace(
                end,
                "    if path.len() > 8 {\n        return Err(PathError::TooLong(path.into()));\n    }\n    Ok(path.len())\n",
            ),
            NEW_LINE,
            "",
            &run,
        ),
        (
            "second_text",
            TEXT_LIBRARY.replace(
                end,
                "    let found = \"path exceeds the maximum length\";\n    if path.len() > 8 { Err(found.into()) } else { Ok(path.len()) }\n",
            ),
            NEW_TEXT,
            "",
            &text_run,
        ),
        (
            "other_enum",
            format!(
                "{LIBRARY}\n#[derive(Debug, Error)]\npub enum Old {{\n    #[error(\"path exceeds the maximum length of 9 bytes: {{0}}\")]\n    Long(String),\n}}\n"
            ),
            NEW_LINE,
            "",
            &run,
        ),
        (
            "converted",
            LIBRARY.replace("    TooLong(String),", "    TooLong(#[from] String),"),
            NEW_LINE,
            "",
            &run,
        ),
        (
            "read_from_a_file",
            LIBRARY.replace("derive(Debug, Error)", "derive(Debug, Error, Deserialize)"),
            NEW_LINE,
            "",
            &run,
        ),
        (
            "hidden_value",
            LIBRARY
                .replace("    TooLong(String),", "    TooLong(String, usize),")
                .replace("TooLong(path.into())", "TooLong(path.into(), 9)"),
            "        return Err(PathError::TooLong(path.into(), 9));\n",
            "",
            &run,
        ),
        (
            "same_variant_before",
            LIBRARY.to_string(),
            NEW_LINE,
            "        return Err(PathError::TooLong(path.to_string()));\n",
            &run,
        ),
        (
            "same_text_before",
            TEXT_LIBRARY.to_string(),
            NEW_TEXT,
            "        return Err(String::from(\"path exceeds the maximum length\"));\n",
            &text_run,
        ),
    ] {
        let findings = check(name, &library, added, removed, test)?;
        assert!(
            !classes(&findings).contains(&"exposed"),
            "{name}: {findings:?}"
        );
    }
    Ok(())
}

/// A variant renamed under its old text printed the message before.
#[test]
fn a_renamed_variant_is_not_a_new_message() -> Result<(), String> {
    let added = "    TooLong(String),\n    #[error(\"path is empty\")]\n    Empty,\n}\n\nfn check_length(path: &str) -> Result<(), PathError> {\n    if path.len() > 9 {\n        return Err(PathError::TooLong(path.into()));\n";
    let removed = added.replace("TooLong", "Length");
    let test = test_of(&format!(
        "{LONG}    let error = open(&long).unwrap_err().to_string();\n    assert_eq!(error, {EXPECTED});\n"
    ));
    let findings = check("renamed", LIBRARY, added, &removed, &test)?;
    assert!(!classes(&findings).contains(&"exposed"), "{findings:?}");
    Ok(())
}

/// Each of these passes, or may pass, when the changed line never runs.
#[test]
fn a_test_that_may_pass_without_the_message_is_not_credited() -> Result<(), String> {
    let compare = "    let error = open(\"aaaaaaaaaa\").unwrap_err().to_string();\n    assert_eq!(error, \"path exceeds the maximum length of 9 bytes: aaaaaaaaaa\");\n";
    for (name, test) in [
        (
            "own_error",
            test_of(
                "    assert!(open(\"a\").is_ok());\n    assert_eq!(PathError::TooLong(\"b\".into()).to_string(), \"path exceeds the maximum length of 9 bytes: b\");\n",
            ),
        ),
        (
            "if_let",
            test_of(
                "    if let Err(error) = open(\"aaaaaaaaaa\") {\n        assert_eq!(error.to_string(), \"path exceeds the maximum length of 9 bytes: aaaaaaaaaa\");\n    }\n",
            ),
        ),
        (
            "own_text",
            test_of(
                "    let error = \"path exceeds the maximum length of 9 bytes: b\";\n    let shown = open(\"aaaaaaaaaa\").map(|_| error).unwrap_or(error);\n    assert_eq!(shown, error);\n",
            ),
        ),
        (
            "own_text_shown",
            test_of(
                "    let error = \"path exceeds the maximum length of 9 bytes: b\";\n    let shown = open(\"aaaaaaaaaa\").map_err(|_| format!(\"{error}\")).unwrap_err();\n    assert_eq!(shown, error);\n",
            ),
        ),
        (
            "own_text_renamed",
            test_of(
                "    let error = \"path exceeds the maximum length of 9 bytes: b\";\n    let shown = open(\"a\").map(|_| 1);\n    assert!(shown.is_ok());\n    let error = error.to_string();\n    assert_eq!(error.clone(), \"path exceeds the maximum length of 9 bytes: b\");\n",
            ),
        ),
        (
            "either",
            test_of(
                "    let shown = open(\"aaaaaaaaaa\").map_err(|e| e.to_string()).err().unwrap_or_default();\n    assert!(shown.is_empty() || shown.contains(\"path exceeds the maximum length of 9 bytes: a\"));\n",
            ),
        ),
        (
            "no_value",
            test_of(
                "    let error = open(\"aaaaaaaaaa\").unwrap_err().to_string();\n    assert!(error.contains(\"path exceeds the maximum length of 9 bytes: \"));\n",
            ),
        ),
        (
            "source_text",
            test_of(
                "    assert!(open(\"a\").is_ok());\n    let source = std::fs::read_to_string(\"src/lib.rs\").unwrap();\n    assert!(source.contains(\"path exceeds the maximum length of 9 bytes: {0}\"));\n",
            ),
        ),
        (
            "leaves_early",
            test_of(&format!(
                "    if std::env::var(\"SLOW\").is_err() {{\n        return;\n    }}\n{compare}"
            )),
        ),
        (
            "skipping_macro",
            test_of(&format!("    skip_without_network!();\n{compare}")),
        ),
        (
            "other_platform",
            test_of(compare).replace("#[test]", "#[test]\n#[cfg(windows)]"),
        ),
        (
            "platform_module",
            format!("#[cfg(windows)]\nmod long {{\n{}}}\n", test_of(compare)),
        ),
        (
            "helper_text",
            format!(
                "{}\nfn shown(path: &str) -> String {{\n    open(path).map(|_| String::new()).unwrap_or(\"path exceeds the maximum length of 9 bytes: a\".into())\n}}\n",
                test_of(compare)
            ),
        ),
    ] {
        let findings = check(name, LIBRARY, NEW_LINE, "", &test)?;
        assert!(
            !classes(&findings).contains(&"exposed"),
            "{name}: {findings:?}"
        );
    }
    Ok(())
}
