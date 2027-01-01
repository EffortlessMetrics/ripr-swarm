//! #19534 residual: a changed early `return <float literal>;` behind
//! `if a == b` in strsim's `sorensen_dice`, where both `&str` parameters are
//! first rebuilt by the identical whitespace-stripping `let`, is credited
//! only when the pinned call's string-literal arguments provably make the
//! rebuilt values equal (so the guard is taken in both versions) and the
//! pin tells the two returned literals apart. Every other shape keeps the
//! reading it had before the rule.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MACRO: &str = r#"macro_rules! assert_delta {
        ($x:expr, $y:expr) => {
            assert_delta!($x, $y, 1e-5);
        };
        ($x:expr, $y:expr, $d:expr) => {
            if ($x - $y).abs() > $d {
                panic!("assertion failed");
            }
        };
    }"#;

fn lib(owner: &str, prelude: &str, assertions: &str) -> String {
    format!(
        "{owner}
#[cfg(test)]
mod tests {{
    use super::*;
    {prelude}

    #[test]
    fn it_works() {{
        {assertions}
    }}
}}
"
    )
}

fn fn_diff(before_fn: &str, after_fn: &str) -> String {
    let before_lines: Vec<&str> = before_fn.lines().collect();
    let after_lines: Vec<&str> = after_fn.lines().collect();
    assert_eq!(before_lines.len(), after_lines.len());
    let count = before_lines.len();
    let mut hunk = String::new();
    for (before, after) in before_lines.iter().zip(&after_lines) {
        if before == after {
            hunk.push_str(&format!(" {before}\n"));
        } else {
            hunk.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-early-return-param-eq-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"param-eq-guard\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        Ok(check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The real strsim shape, with the early return's literal as a parameter.
fn sorensen(early: &str) -> String {
    format!(
        "pub fn sorensen_dice(a: &str, b: &str) -> f64 {{
    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();
    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();
    if a == b {{
        return {early};
    }}
    if a.len() < 2 || b.len() < 2 {{
        return 0.0;
    }}
    0.5
}}"
    )
}

struct Row {
    name: &'static str,
    before: String,
    after: String,
    prelude: &'static str,
    asserts: &'static str,
}

fn row(name: &'static str, asserts: &'static str) -> Row {
    Row {
        name,
        before: sorensen("1.0"),
        after: sorensen("0.99"),
        prelude: "",
        asserts,
    }
}

fn class_of(row: &Row) -> Result<Option<ExposureClass>, String> {
    let source = lib(&row.after, row.prelude, row.asserts);
    let repo = TempRepo::create(&source, &fn_diff(&row.before, &row.after))?;
    let findings = repo.findings()?;
    let line = row
        .after
        .lines()
        .zip(row.before.lines())
        .position(|(after, before)| after != before && after.trim_start().starts_with("return "))
        .map(|at| at + 1)
        .ok_or_else(|| format!("{}: no return line", row.name))?;
    let mut on = findings
        .iter()
        .filter(|f| f.probe.family == ProbeFamily::ReturnValue && f.probe.location.line == line);
    match (on.next(), on.next()) {
        (Some(f), None) => Ok(Some(f.class.clone())),
        (None, None) if findings.is_empty() => Ok(None),
        other => Err(format!(
            "{}: premise: one return_value finding on line {line}: {other:?} in {findings:?}",
            row.name
        )),
    }
}

#[test]
fn identical_literal_arguments_credit_the_equality_guard() -> Result<(), String> {
    for row in [
        row(
            "assert_eq_identical",
            "assert_eq!(sorensen_dice(\"a\", \"a\"), 1.0);",
        ),
        row(
            "assert_eq_empty_identical",
            "assert_eq!(sorensen_dice(\"\", \"\"), 1.0);",
        ),
        row(
            "assert_eq_new_value_pin",
            "assert_eq!(sorensen_dice(\"france\", \"france\"), 0.99);",
        ),
    ] {
        assert_eq!(
            class_of(&row)?,
            Some(ExposureClass::Exposed),
            "{}",
            row.name
        );
    }
    Ok(())
}

#[test]
fn tolerance_macro_credits_the_equality_guard() -> Result<(), String> {
    let mut identical = row(
        "delta_identical",
        "assert_delta!(1.0, sorensen_dice(\"a\", \"a\"));",
    );
    identical.prelude = MACRO;
    let mut whitespace_equal = row(
        "delta_whitespace_equal",
        "assert_delta!(1.0, sorensen_dice(\"apple event\", \"apple    event\"));",
    );
    whitespace_equal.prelude = MACRO;
    for row in [identical, whitespace_equal] {
        assert_eq!(
            class_of(&row)?,
            Some(ExposureClass::Exposed),
            "{}",
            row.name
        );
    }
    Ok(())
}

#[test]
fn shapes_outside_the_rule_stay_below_exposed() -> Result<(), String> {
    let mut wide_delta = row(
        "delta_too_wide_to_separate",
        "assert_delta!(1.0, sorensen_dice(\"a\", \"a\"), 0.5);",
    );
    wide_delta.prelude = MACRO;
    let mut rows = vec![
        row(
            "distinct_literals_take_live_route",
            "assert_eq!(sorensen_dice(\"a\", \"b\"), 1.0);",
        ),
        row(
            "distinct_after_strip",
            "assert_eq!(sorensen_dice(\"ab\", \"a c\"), 1.0);",
        ),
        row(
            "non_literal_arguments",
            "let x = \"a\";\n        assert_eq!(sorensen_dice(x, x), 1.0);",
        ),
        wide_delta,
    ];
    // The second parameter is rebuilt by a different transform: identical
    // inputs no longer provably rebuild to equal values.
    let mut other_transform = row(
        "second_param_other_transform",
        "assert_eq!(sorensen_dice(\"a\", \"a\"), 1.0);",
    );
    other_transform.after = other_transform.after.replacen(
        "let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();",
        "let b: String = b.chars().filter(|&x| char::is_whitespace(x)).collect();",
        1,
    );
    other_transform.before = other_transform.before.replacen(
        "let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();",
        "let b: String = b.chars().filter(|&x| char::is_whitespace(x)).collect();",
        1,
    );
    rows.push(other_transform);
    // A statement before the rebuilds is outside the closed shape.
    let mut statement_first = row(
        "statement_before_rebuilds",
        "assert_eq!(sorensen_dice(\"a\", \"a\"), 1.0);",
    );
    statement_first.after = statement_first.after.replacen(
        "    let a: String",
        "    let _pad = 1;\n    let a: String",
        1,
    );
    statement_first.before = statement_first.before.replacen(
        "    let a: String",
        "    let _pad = 1;\n    let a: String",
        1,
    );
    rows.push(statement_first);
    // A file that binds `String` or declares a `char` module keeps the
    // reading uncredited: the rebuild could mean something else there.
    for (name, item) in [
        (
            "string_name_bound",
            "pub type String = std::string::String;\n",
        ),
        ("char_module_declared", "mod char {}\n"),
    ] {
        let mut bound = row(name, "assert_eq!(sorensen_dice(\"a\", \"a\"), 1.0);");
        bound.after = format!("{item}{}", bound.after);
        bound.before = format!("{item}{}", bound.before);
        rows.push(bound);
    }
    for row in &rows {
        let class = class_of(row)?;
        assert!(
            class != Some(ExposureClass::Exposed),
            "{} read {class:?}",
            row.name
        );
        assert!(
            matches!(
                class,
                Some(ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed)
            ),
            "{} read {class:?}",
            row.name
        );
    }
    Ok(())
}
