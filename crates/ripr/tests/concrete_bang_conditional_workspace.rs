//! #20467: end-to-end `check_workspace` must not grade promoted
//! `assert!(score(..) == literal)` above its `assert_eq!` twin in conditional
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

    fn score_return_class(&self) -> Result<ExposureClass, String> {
        let findings = self.findings()?;
        let mut on_line = findings.iter().filter(|finding| {
            finding.probe.family == ProbeFamily::ReturnValue
                && finding.probe.expression.contains("n - 10")
        });
        match (on_line.next(), on_line.next()) {
            (Some(finding), None) => Ok(finding.class.clone()),
            other => Err(format!(
                "premise: one return_value finding on line 3 for `n - 10`, got {other:?} in {findings:?}"
            )),
        }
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

fn score_return_class(assertions: &str) -> Result<ExposureClass, String> {
    TempRepo::create(
        &lib(SCORE_AFTER, assertions),
        &fn_diff(SCORE_BEFORE, SCORE_AFTER),
    )?
    .score_return_class()
}

fn assert_matches_twin(bang: &str, twin: &str, label: &str) -> Result<(), String> {
    let twin_class = score_return_class(twin)?;
    let bang_class = score_return_class(bang)?;
    assert_eq!(
        bang_class, twin_class,
        "{label}: assert!(==) must match assert_eq! twin\nbang: {bang}\ntwin: {twin}"
    );
    Ok(())
}

/// Steven #22335 review: these three shapes must stay at or below their twins.
#[test]
fn concrete_bang_conditional_workspace_matches_assert_eq_twin() -> Result<(), String> {
    let env_if_bang = "if std::env::var(\"NOPE_A\").is_ok() { assert!(score(100) == 90); }";
    let env_if_eq = "if std::env::var(\"NOPE_A\").is_ok() { assert_eq!(score(100), 90); }";
    assert_matches_twin(env_if_bang, env_if_eq, "env_if")?;

    let match_bang = "match 1 { 2 => { assert!(score(100) == 90); } _ => {} }";
    let match_eq = "match 1 { 2 => { assert_eq!(score(100), 90); } _ => {} }";
    assert_matches_twin(match_bang, match_eq, "match_arm")?;

    let if_false_bang = "if false { assert!(score(100) == 90); }";
    let if_false_eq = "if false { assert_eq!(score(100), 90); }";
    assert_matches_twin(if_false_bang, if_false_eq, "if_false")?;

    Ok(())
}

#[test]
fn concrete_bang_conditional_workspace_twin_is_reachable_unrevealed() -> Result<(), String> {
    let twin = "if std::env::var(\"NOPE_A\").is_ok() { assert_eq!(score(100), 90); }";
    assert_eq!(
        score_return_class(twin)?,
        ExposureClass::ReachableUnrevealed,
        "control: assert_eq! twin"
    );
    Ok(())
}
