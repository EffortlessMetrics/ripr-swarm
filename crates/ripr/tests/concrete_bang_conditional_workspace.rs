//! #20467: end-to-end `check_workspace` must not grade promoted
//! `assert!(owner(..) == literal)` above its `assert_eq!` twin in conditional
//! or dead contexts.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SCORE_AFTER: &str = "pub fn score(n: u32) -> u32 {
    if n > 0 { n - 10 } else { 0 }
}";

const SCORE_BEFORE: &str = "pub fn score(n: u32) -> u32 {
    if n > 0 { n - 11 } else { 0 }
}";

const F_AFTER: &str = "pub fn f(n: i32) -> i32 {
    if n >= 100 { n - 10 } else { n }
}";

const F_BEFORE: &str = "pub fn f(n: i32) -> i32 {
    if n >= 101 { n - 10 } else { n }
}";

fn lib(function: &str, assertions: &str) -> String {
    format!(
        "{function}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn gated() {{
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
    for index in 0..count {
        if before_lines[index] == after_lines[index] {
            hunk.push(' ');
            hunk.push_str(before_lines[index]);
            hunk.push('\n');
        } else {
            hunk.push('-');
            hunk.push_str(before_lines[index]);
            hunk.push('\n');
            hunk.push('+');
            hunk.push_str(after_lines[index]);
            hunk.push('\n');
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,{count} +1,{count} @@
{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-concrete-bang-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("Cargo.toml"), CARGO_TOML).map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), patch).map_err(|error| error.to_string())?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
        .map(|output| output.findings)
        .map_err(|error| error.to_string())
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const CARGO_TOML: &str = r#"[package]
name = "fixture"
version = "0.0.0"
edition = "2024"

[lib]
path = "src/lib.rs"
"#;

fn class_for_diff(
    after_fn: &str,
    before_fn: &str,
    assertions: &str,
    family: ProbeFamily,
    expression_needle: &str,
) -> Result<ExposureClass, String> {
    let findings =
        TempRepo::create(&lib(after_fn, assertions), &fn_diff(before_fn, after_fn))?.findings()?;
    let mut on_probe = findings.iter().filter(|finding| {
        finding.probe.family == family && finding.probe.expression.contains(expression_needle)
    });
    match (on_probe.next(), on_probe.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: one {family:?} finding for `{expression_needle}`, got {other:?} in {findings:?}"
        )),
    }
}

fn score_return_class(assertions: &str) -> Result<ExposureClass, String> {
    class_for_diff(
        SCORE_AFTER,
        SCORE_BEFORE,
        assertions,
        ProbeFamily::ReturnValue,
        "n - 10",
    )
}

fn f_predicate_class(assertions: &str) -> Result<ExposureClass, String> {
    class_for_diff(
        F_AFTER,
        F_BEFORE,
        assertions,
        ProbeFamily::Predicate,
        "n >= 100",
    )
}

fn assert_matches_twin(
    bang: &str,
    twin: &str,
    label: &str,
    class: fn(&str) -> Result<ExposureClass, String>,
) -> Result<(), String> {
    assert_eq!(
        class(bang)?,
        class(twin)?,
        "{label}: twins must match\nbang: {bang}\ntwin: {twin}"
    );
    Ok(())
}

/// Branch-value change: already matched twins before #20467; guards regressions.
#[test]
fn concrete_bang_conditional_workspace_branch_value_matches_assert_eq_twin() -> Result<(), String> {
    let env_if_bang = "if std::env::var(\"NOPE_A\").is_ok() { assert!(score(100) == 90); }";
    let env_if_eq = "if std::env::var(\"NOPE_A\").is_ok() { assert_eq!(score(100), 90); }";
    assert_matches_twin(env_if_bang, env_if_eq, "env_if", score_return_class)?;

    let match_bang = "match 1 { 2 => { assert!(score(100) == 90); } _ => {} }";
    let match_eq = "match 1 { 2 => { assert_eq!(score(100), 90); } _ => {} }";
    assert_matches_twin(match_bang, match_eq, "match_arm", score_return_class)?;

    let if_false_bang = "if false { assert!(score(100) == 90); }";
    let if_false_eq = "if false { assert_eq!(score(100), 90); }";
    assert_matches_twin(if_false_bang, if_false_eq, "if_false", score_return_class)?;

    Ok(())
}

/// Condition change (#22335): promoted bang must follow `assert_eq!` skipped-block refusal.
#[test]
fn concrete_bang_skipped_block_condition_change_matches_assert_eq_twin() -> Result<(), String> {
    let env_if_bang = "if std::env::var(\"NOPE_A\").is_ok() { assert!(f(100) == 90); }";
    let env_if_eq = "if std::env::var(\"NOPE_A\").is_ok() { assert_eq!(f(100), 90); }";
    assert_matches_twin(env_if_bang, env_if_eq, "env_if", f_predicate_class)?;

    let match_bang = "match 1 { 2 => { assert!(f(100) == 90); } _ => {} }";
    let match_eq = "match 1 { 2 => { assert_eq!(f(100), 90); } _ => {} }";
    assert_matches_twin(match_bang, match_eq, "match_arm", f_predicate_class)?;

    assert_eq!(
        f_predicate_class(env_if_eq)?,
        ExposureClass::ReachableUnrevealed,
        "control twin on changed condition"
    );
    Ok(())
}
