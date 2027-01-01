//! CLI witness for #20412: an assertion operand made of deeply nested
//! statement blocks overflowed the stack in the lexical block-tail reader and
//! aborted `ripr check`; a long run of prefix operators stalled it for
//! minutes first. The file is past the Rust nesting budget, so its facts come
//! from the lexical summary, whose operand readers had no bound.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

/// Nested blocks in the operand. The unfixed reader overflowed a debug
/// build well below this, after tens of seconds of quadratic work.
const DEPTH: usize = 50_000;

fn source(expected: &str) -> String {
    format!(
        "pub fn reason(x: i64) -> i64 {{\n    x + 1\n}}\n\
#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        \
assert_eq!(reason(1), {expected});\n    }}\n}}\n"
    )
}

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn reason(x: i64) -> i64 {
-    x + 2
+    x + 1
 }
";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(expected: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-assertion-block-depth-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"assertion-block-depth\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), source(expected))
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), DIFF)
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

/// The parsed report of a run that ended normally: exit 0, no contained
/// panic, no abort.
fn completed_report(shape: &str, expected: &str) -> Result<Value, String> {
    let repo = TempRepo::create(expected)?;
    let output = repo.check()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() != Some(0) {
        return Err(format!(
            "{shape}: ripr check ended with {:?}: {stderr}",
            output.status
        ));
    }
    if stderr.contains("internal error") || stderr.contains("overflowed its stack") {
        return Err(format!("{shape}: ripr check failed inside: {stderr}"));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{shape}: report did not parse ({error}): {stderr}"))
}

fn changed_line_finding(report: &Value) -> Result<&Value, String> {
    report["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding
                    .pointer("/probe/expression")
                    .and_then(Value::as_str)
                    .is_some_and(|expression| expression.contains("x + 1"))
            })
        })
        .ok_or_else(|| format!("missing the changed-line finding: {report}"))
}

#[test]
fn deeply_nested_assertion_operands_finish_without_abort() -> Result<(), String> {
    let shapes = [
        (
            "nested blocks",
            format!("{}2{}", "{".repeat(DEPTH), "}".repeat(DEPTH)),
        ),
        (
            "nested parentheses",
            format!("{}2{}", "(".repeat(DEPTH), ")".repeat(DEPTH)),
        ),
        ("negation run", format!("{}2", "!".repeat(DEPTH))),
    ];
    for (shape, expected) in shapes {
        let report = completed_report(shape, &expected)?;
        changed_line_finding(&report)?;
    }
    Ok(())
}

/// A block operand inside the bound is still read as its tail value: the
/// test keeps its exact-value reading of the changed line.
#[test]
fn shallow_block_operand_still_reads_as_its_tail() -> Result<(), String> {
    let plain = completed_report("plain operand", "2")?;
    let nested = completed_report("three blocks", "{ { { let want = 2; want } } }")?;
    let class = |report: &Value| -> Result<String, String> {
        Ok(changed_line_finding(report)?["classification"].to_string())
    };
    let (plain, nested) = (class(&plain)?, class(&nested)?);
    if plain != nested {
        return Err(format!(
            "a shallow block operand reads {nested}, the plain operand {plain}"
        ));
    }
    Ok(())
}
