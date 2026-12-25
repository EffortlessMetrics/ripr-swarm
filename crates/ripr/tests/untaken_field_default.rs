//! A changed `unwrap_or` default is tested only by an input that takes it. A
//! test that sets the field and reads its own value back passes on both
//! versions, so it earns nothing.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const ONE_LINE: &str = "Request { url: self.url, timeout_ms: self.timeout_ms.unwrap_or(DEFAULT) }";

/// The classes of the findings on the changed line for one test body.
fn classes(name: &str, literal: &str, statements: &str) -> Result<Vec<String>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("untaken_field_default")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"default_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let head = "pub struct Request { pub url: String, pub timeout_ms: u64 }
pub struct Builder { pub url: String, pub timeout_ms: Option<u64> }
impl Builder {
    pub fn build(self) -> Request {
";
    let source = |default: &str| {
        format!(
            "{head}        {}\n    }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {statements}\n    }}\n}}\n",
            literal.replace("DEFAULT", default)
        )
    };
    let (old, new) = (source("30_000"), source("3_000"));
    std::fs::write(root.join("src/lib.rs"), &new).map_err(|e| e.to_string())?;
    let (line, (old, new)) = old
        .lines()
        .zip(new.lines())
        .enumerate()
        .find(|(_, (old, new))| old != new)
        .ok_or("the versions differ on one line")?;
    let at = line + 1;
    std::fs::write(
        root.join("diff.patch"),
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-{old}\n+{new}\n"
        ),
    )
    .map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report
        .findings
        .iter()
        .map(|finding| finding.class.as_str().to_string())
        .collect())
}

const SET: &str = "let b = Builder { url: String::new(), timeout_ms: Some(500) };";
/// The input is the old default itself.
const SET_TO_DEFAULT: &str = "let b = Builder { url: String::new(), timeout_ms: Some(30_000) };";
const SET_BY_NAME: &str =
    "const W: u64 = 500; let b = Builder { url: String::new(), timeout_ms: Some(W) };";
const UNSET: &str = "let b = Builder { url: String::new(), timeout_ms: None };";

#[test]
fn a_test_that_sets_the_field_does_not_observe_the_default() -> Result<(), String> {
    let lines = "Request {\n            url: self.url,\n            timeout_ms: self.timeout_ms.unwrap_or(DEFAULT),\n        }";
    for (name, literal, set, read) in [
        ("one_line", ONE_LINE, SET, "assert_eq!(r.timeout_ms, 500);"),
        (
            "reversed",
            ONE_LINE,
            SET,
            "assert_eq!(500_u64, r.timeout_ms);",
        ),
        ("own_line", lines, SET, "assert_eq!(r.timeout_ms, 500);"),
        (
            "set_to_default",
            ONE_LINE,
            SET_TO_DEFAULT,
            "assert_eq!(r.timeout_ms, 30_000);",
        ),
        (
            "set_by_name",
            ONE_LINE,
            SET_BY_NAME,
            "assert_eq!(r.timeout_ms, W);",
        ),
    ] {
        let found = classes(name, literal, &format!("{set} let r = b.build(); {read}"))?;
        assert!(
            !found.iter().any(|class| class == "exposed"),
            "{name}: both versions return the input, found {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_expects_either_default_keeps_its_credit() -> Result<(), String> {
    for (name, statements) in [
        (
            "old_default",
            format!("{UNSET} let r = b.build(); assert_eq!(r.timeout_ms, 30_000);"),
        ),
        (
            "new_default",
            format!("{UNSET} let r = b.build(); assert_eq!(r.timeout_ms, 3000);"),
        ),
        (
            "default_by_name",
            format!(
                "const D: u64 = 30_000; {UNSET} let r = b.build(); assert_eq!(r.timeout_ms, D);"
            ),
        ),
        // The second assertion takes the default.
        (
            "both",
            format!(
                "{SET} let r = b.build(); assert_eq!(r.timeout_ms, 500); {UNSET} let r = b.build(); assert_eq!(r.timeout_ms, 30_000);"
            ),
        ),
    ] {
        let found = classes(name, ONE_LINE, &statements)?;
        assert!(
            found.iter().any(|class| class == "exposed"),
            "{name}: the default is asserted, found {found:?}"
        );
    }
    Ok(())
}
