//! #21786: a changed `format!(..)` that a function returns after other
//! statements counts like one that is the whole body, unless every text that
//! the test reads is the same on both versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the change from the first to the second line `tail` of
/// `f(n: usize)`, below `head`, under one test with this `check`.
fn class(head: &str, [old, new]: [&str; 2], check: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let source = format!(
        "pub fn f(n: usize) -> String {{\n{head}    {new}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn exact() {{\n        {check}\n    }}\n}}\n"
    );
    let at = 2 + head.lines().count();
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-    {old}\n+    {new}\n"
    );
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-format-after-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source),
        ("diff.patch", diff),
    ] {
        let path = fixture.0.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {relative}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    // A changed field has a finding of its own beside the returned value's.
    let mut classes = output.findings.iter().map(|finding| &finding.class);
    let exposed = classes
        .clone()
        .find(|class| **class == ExposureClass::Exposed);
    exposed
        .or_else(|| classes.next())
        .cloned()
        .ok_or_else(|| format!("no finding for {check}"))
}

const GUARD: &str = "    if n == 0 {\n        return String::new();\n    }\n";
const TWO: [&str; 2] = [r#"format!("{}", n * 2)"#, r#"format!("{}", n * 3)"#];

#[test]
fn a_returned_format_after_a_statement_is_credited() -> Result<(), String> {
    let next = "    let m = n + 1;\n";
    for (head, change, check) in [
        ("", TWO, r#"assert_eq!(f(4), "12");"#),
        (next, TWO, r#"assert_eq!(f(4), "12");"#),
        (GUARD, TWO, r#"assert_eq!(f(4), "12");"#),
        (GUARD, TWO, r#"assert_eq!(f(4), "12".to_string());"#),
        (
            GUARD,
            ["(n * 2).to_string()", "(n * 3).to_string()"],
            r#"assert_eq!(f(4), "12");"#,
        ),
        (
            next,
            [r#"format!("{m}-{}", n * 2)"#, r#"format!("{m}-{}", n * 3)"#],
            r#"assert_eq!(f(4), "5-12");"#,
        ),
        (
            next,
            [r#"format!("{}", m * 2)"#, r#"format!("{}", m * 3)"#],
            r#"assert_eq!(f(3), "12");"#,
        ),
        (
            next,
            [r#"format!("{m}:{n}")"#, r#"format!("{n}:{m}")"#],
            r#"assert_eq!(f(3), "3:4");"#,
        ),
        (
            next,
            [r#"format!("{m:>3}")"#, r#"format!("{m:>2}")"#],
            r#"assert_eq!(f(3), " 4");"#,
        ),
    ] {
        assert_eq!(
            class(head, change, check)?,
            ExposureClass::Exposed,
            "{head}{change:?} {check}"
        );
    }
    Ok(())
}

#[test]
fn a_text_that_agrees_on_both_versions_earns_nothing() -> Result<(), String> {
    let next = "    let m = n + 1;\n";
    for (head, change, check) in [
        (next, TWO, r#"assert_eq!(f(0), "0");"#),
        (GUARD, TWO, r#"assert_eq!(f(0), "");"#),
        // The early exit may be the source of the text.
        (
            "    if n > 3 {\n        return \"12\".to_string();\n    }\n",
            TWO,
            r#"assert_eq!(f(4), "12");"#,
        ),
        (
            "    if n > 3 {\n        return \"too   big\".to_string();\n    }\n",
            TWO,
            r#"assert_eq!(f(4), "too   big");"#,
        ),
        (
            "    if n > 3 {\n        return (n * 3).to_string();\n    }\n",
            TWO,
            r#"assert_eq!(f(4), "12");"#,
        ),
        (
            next,
            [r#"format!("{m}-{}", n * 2)"#, r#"format!("{m}-{}", n * 3)"#],
            r#"assert_eq!(f(0), "1-0");"#,
        ),
        (
            "    let m = n * n;\n",
            [r#"format!("{m}:{n}")"#, r#"format!("{n}:{m}")"#],
            r#"assert_eq!(f(1), "1:1");"#,
        ),
        (
            next,
            [r#"format!("{m:>3}")"#, r#"format!("{m:>2}")"#],
            r#"assert_eq!(f(998), "999");"#,
        ),
        (
            next,
            [r#"format!("{:03}", m)"#, r#"format!("{:02}", m)"#],
            r#"assert_eq!(f(122), "123");"#,
        ),
        (
            "    let s = \"a\".repeat(n);\n",
            [r#"format!("{s:.2}")"#, r#"format!("{s:.3}")"#],
            r#"assert_eq!(f(2), "aa");"#,
        ),
        (
            next,
            [r#"format!("{:?}", m * 2)"#, r#"format!("{:?}", m + 1)"#],
            r#"assert_eq!(f(0), "2");"#,
        ),
        // No check of the text.
        (next, TWO, r#"assert!(!f(4).is_empty());"#),
    ] {
        assert_ne!(
            class(head, change, check)?,
            ExposureClass::Exposed,
            "{head}{change:?} {check}"
        );
    }
    Ok(())
}
