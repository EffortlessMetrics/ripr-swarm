//! Public-API acceptance for #21251: an assertion that expects the fallback
//! the test itself wrote.
//!
//! The tests of the first group pass with and without the added guard; the
//! tests of the second fail without it. A changed condition whose sides give
//! different values keeps the credit of a test at its boundary.

use ripr::ExposureClass;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-test-fallback-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = root.join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {path} directory failed: {error}"))?;
            }
            std::fs::write(&full, text).map_err(|error| format!("write {path} failed: {error}"))?;
        }
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const SOURCE: &str = "#[derive(Debug, PartialEq)]\npub enum E { Minus, Other }\npub fn parse(s: &str) -> Result<u32, E> {\n    if s.starts_with('-') {\n        return Err(E::Minus);\n    }\n    s.parse().map_err(|_| E::Other)\n}\n";

/// Whether any finding on the added `return Err(E::Minus);` reads `exposed`
/// under a test with the statements `body`.
fn return_reads_exposed(body: &str) -> Result<bool, String> {
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", SOURCE.to_string()),
        (
            "tests/t.rs",
            format!(
                "use app::*;\n#[test]\nfn t() {{\n    {}\n}}\n",
                body.replace('\n', "\n    ")
            ),
        ),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,0 +4,3 @@\n+    if s.starts_with('-') {\n+        return Err(E::Minus);\n+    }\n"
                .to_string(),
        ),
    ])?
    .findings()?;
    let mut added = findings
        .iter()
        .filter(|finding| finding.probe.location.line == 5)
        .peekable();
    if added.peek().is_none() {
        return Err("premise: the added return has a finding".to_string());
    }
    Ok(added.any(|finding| finding.class == ExposureClass::Exposed))
}

#[test]
fn the_tests_own_fallback_does_not_confirm() -> Result<(), String> {
    for body in [
        "assert_eq!(parse(\"1\").err().unwrap_or(E::Minus), E::Minus);",
        "assert_eq!(parse(\"1\").err().unwrap_or_else(|| E::Minus), E::Minus);",
        "let e = parse(\"1\").err().unwrap_or(E::Minus);\nassert_eq!(e, E::Minus);",
    ] {
        assert!(!return_reads_exposed(body)?, "{body}");
    }
    Ok(())
}

#[test]
fn an_error_no_fallback_supplies_keeps_the_credit() -> Result<(), String> {
    for body in [
        "assert_eq!(parse(\"-1\"), Err(E::Minus));",
        "assert_eq!(parse(\"-1\").unwrap_err(), E::Minus);",
        "assert_eq!(parse(\"-1\").err().unwrap_or(E::Other), E::Minus);",
        "assert_eq!(parse(\"1\").err().unwrap_or(E::Minus), E::Minus);\nassert_eq!(parse(\"-1\"), Err(E::Minus));",
    ] {
        assert!(return_reads_exposed(body)?, "{body}");
    }
    Ok(())
}

/// Whether the condition reads `exposed` when `n > 10` replaces `n >= 10` in
/// `source`, under a test with the statements `body`.
fn boundary_reads_exposed(source: &str, body: &str) -> Result<bool, String> {
    let (at, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("n > 10"))
        .ok_or("premise: the source holds the changed line")?;
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source.to_string()),
        (
            "tests/t.rs",
            format!("use app::find;\n#[test]\nfn t() {{\n    {body}\n}}\n"),
        ),
        (
            "diff.patch",
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-{old}\n+{line}\n",
                at = at + 1,
                old = line.replace("n > 10", "n >= 10")
            ),
        ),
    ])?
    .findings()?;
    let mut predicate = findings
        .iter()
        .filter(|finding| finding.probe.family == ripr::ProbeFamily::Predicate)
        .peekable();
    if predicate.peek().is_none() {
        return Err("premise: the condition has a finding".to_string());
    }
    Ok(predicate.any(|finding| finding.class == ExposureClass::Exposed))
}

const FIND: &str = "pub fn find(n: i32) -> Option<i32> {
    if n > 10 {
        return Some(5);
    }
    None
}
";
const CHECK: &str = "pub fn find(n: i32) -> Result<bool, String> {
    if n > 10 {
        return Err(String::new());
    }
    Ok(true)
}
";

/// The old version returns `Some(5)` or `Err` at 10, so each test fails on it.
#[test]
fn a_boundary_that_leaves_the_fallback_keeps_the_credit() -> Result<(), String> {
    for (source, body) in [
        (FIND, "assert_eq!(find(10).unwrap_or(0), 0);"),
        (FIND, "assert_eq!(find(10).unwrap_or_else(|| 0), 0);"),
        (
            FIND,
            "let got = find(10).unwrap_or(0);\n    assert_eq!(got, 0);",
        ),
        (FIND, "assert_eq!(find(10).map(|v| v + 1).unwrap_or(0), 0);"),
    ] {
        assert!(boundary_reads_exposed(source, body)?, "{source}{body}");
    }
    Ok(())
}

/// Both versions compare the same value, or the test's input is no boundary.
#[test]
fn a_boundary_the_fallback_hides_does_not_confirm() -> Result<(), String> {
    let zero = FIND.replace("Some(5)", "Some(0)");
    let errors = CHECK.replace("Ok(true)", "Err(String::from(\"low\"))");
    for (source, body) in [
        (zero.as_str(), "assert_eq!(find(10).unwrap_or(0), 0);"),
        (
            errors.as_str(),
            "assert_eq!(find(10).unwrap_or(false), false);",
        ),
        (FIND, "assert_eq!(find(3).unwrap_or(0), 0);"),
    ] {
        assert!(!boundary_reads_exposed(source, body)?, "{source}{body}");
    }
    Ok(())
}
