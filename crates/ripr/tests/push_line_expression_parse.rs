//! CLI witness for the #20299 push-line parse failures.
//!
//! The pushed-payload reader parsed one changed line with
//! `ast::Expr::parse(..).ok()`. A line holding a second statement
//! (`out.push(3); out.len();`) panicked inside that call ("internal error"),
//! and a line nested past the parse budget overflowed the worker stack and
//! aborted the whole run. This drives the public CLI on both.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

const NESTING: usize = 100_000;

fn source(push_line: &str) -> String {
    format!(
        "pub fn owner(out: &mut Vec<u32>) {{\n{push_line}\n}}\n\
#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pin() {{\n        \
let mut out = Vec::new();\n        owner(&mut out);\n        \
assert_eq!(out, Vec::from([3]));\n    }}\n}}\n"
    )
}

fn diff(old_line: &str, new_line: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
--- a/src/lib.rs\n\
+++ b/src/lib.rs\n\
@@ -1,3 +1,3 @@\n \
pub fn owner(out: &mut Vec<u32>) {{\n\
-{old_line}\n\
+{new_line}\n \
}}\n"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(old_line: &str, new_line: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-push-line-expression-parse-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"push-line-expression-parse\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), source(new_line))
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff(old_line, new_line))
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn check(&self) -> Result<Output, String> {
        let root = self.root.display().to_string();
        let diff = self.root.join("diff.patch").display().to_string();
        let cache = self.root.join("cache").display().to_string();
        Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args([
                "check",
                "--root",
                root.as_str(),
                "--diff",
                diff.as_str(),
                "--format",
                "json",
            ])
            .env("RIPR_CACHE_DIR", cache)
            .output()
            .map_err(|error| format!("run ripr check --diff: {error}"))
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The run's findings, after asserting it ended normally: exit 0, no
/// contained panic, no abort.
fn completed_findings(output: &Output) -> Result<Vec<Value>, String> {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "ripr check did not exit 0: {stderr}"
    );
    assert!(
        !stderr.contains("internal error"),
        "ripr check hit a contained panic: {stderr}"
    );
    assert!(
        !stderr.contains("overflowed its stack"),
        "ripr check overflowed a stack: {stderr}"
    );
    let parsed: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("ripr check --diff JSON did not parse ({error}): {stderr}"))?;
    parsed["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("missing findings array: {parsed}"))
}

fn evidence_text(finding: &Value) -> String {
    finding.to_string()
}

#[test]
fn push_line_with_a_second_statement_is_classified_without_internal_error() -> Result<(), String> {
    let repo = TempRepo::create("    out.push(4); out.len();", "    out.push(3); out.len();")?;
    let findings = completed_findings(&repo.check()?)?;
    assert!(
        !findings.is_empty(),
        "the changed push line seeds at least one finding"
    );
    for finding in &findings {
        assert!(
            !evidence_text(finding).contains("classification_incomplete"),
            "a finding stopped on an internal error: {finding}"
        );
    }
    Ok(())
}

#[test]
fn push_line_with_trailing_tokens_is_classified_without_internal_error() -> Result<(), String> {
    let repo = TempRepo::create("    out.push(4) }; {", "    out.push(3) }; {")?;
    let findings = completed_findings(&repo.check()?)?;
    for finding in &findings {
        assert!(
            !evidence_text(finding).contains("classification_incomplete"),
            "a finding stopped on an internal error: {finding}"
        );
    }
    Ok(())
}

#[test]
fn push_line_nested_past_the_parse_budget_does_not_abort_the_run() -> Result<(), String> {
    let open = "(".repeat(NESTING);
    let close = ")".repeat(NESTING);
    let repo = TempRepo::create(
        &format!("    out.push({open}4{close});"),
        &format!("    out.push({open}3{close});"),
    )?;
    completed_findings(&repo.check()?)?;
    Ok(())
}
