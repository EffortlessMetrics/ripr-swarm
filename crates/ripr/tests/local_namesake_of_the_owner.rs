//! #21628: a test that declares its own function of the changed function's
//! name never calls the changed one, and an exact error variant credited it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PAY: &str = "#[derive(Debug, PartialEq)]
pub enum PayError { Limit, Frozen }

pub fn refund(amount: i64) -> Result<i64, PayError> {
    if amount > 10_000 {
        return Err(PayError::Limit);
    }
    Ok(amount)
}
";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,5 +4,5 @@
 pub fn refund(amount: i64) -> Result<i64, PayError> {
     if amount > 10_000 {
-        return Err(PayError::Frozen);
+        return Err(PayError::Limit);
     }
     Ok(amount)
";

/// Whether the changed error reads `exposed` under a test with this body.
fn exposed(body: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-local-namesake-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let library = format!(
        "{PAY}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn refuses() {{\n        {body}\n    }}\n}}\n"
    );
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"pay\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", library.as_str()),
        ("diff.patch", DIFF),
    ] {
        let path = scratch.0.join(path);
        let parent = path.parent().ok_or("no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let findings = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    if findings.is_empty() {
        return Err("no finding".to_string());
    }
    Ok(findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

const LOCAL: &str = "fn refund(_: i64) -> Result<i64, PayError> { Err(PayError::Limit) }";
const CLOSURE: &str = "let refund = |_: i64| -> Result<i64, PayError> { Err(PayError::Limit) };";

#[test]
fn a_call_of_the_tests_own_function_is_no_check_of_the_changed_one() -> Result<(), String> {
    for assertion in [
        "assert!(matches!(refund(20_000), Err(PayError::Limit)));",
        "assert_eq!(refund(20_000), Err(PayError::Limit));",
        "assert_eq!(refund(20_000).unwrap_err(), PayError::Limit);",
        "assert!(matches!(refund(20_000), Err(e) if e == PayError::Limit));",
    ] {
        assert!(exposed(assertion)?, "{assertion}");
        for local in [LOCAL, CLOSURE] {
            let body = format!("{local}\n        {assertion}");
            assert!(!exposed(&body)?, "{body}");
        }
    }
    Ok(())
}

#[test]
fn a_call_that_may_reach_the_changed_function_keeps_its_credit() -> Result<(), String> {
    let assertion = "assert!(matches!(refund(20_000), Err(PayError::Limit)));";
    for body in [
        // The local one is in scope only in the inner block, or later.
        format!("{{ {LOCAL} let _ = refund(1); }}\n        {assertion}"),
        format!("{assertion}\n        {CLOSURE}\n        let _ = refund(1);"),
        // It hands the call on.
        format!("let refund = |amount: i64| super::refund(amount);\n        {assertion}"),
        // The path names the changed one.
        format!(
            "{LOCAL}\n        let _ = refund(1);\n        {}",
            assertion.replace("refund", "super::refund")
        ),
    ] {
        assert!(exposed(&body)?, "{body}");
    }
    Ok(())
}
