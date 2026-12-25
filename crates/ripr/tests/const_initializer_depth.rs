//! CLI witness for #20360: a changed constant whose initializer is deeply
//! nested or a long operator chain overflowed the analysis stack in the
//! const value-flow reader and aborted `ripr check`.
//!
//! The reader now refuses a tree past its depth bound, so each shape below
//! finishes with a parsed report. The unit tests beside the reader pin the
//! bound itself and that a long argument list (wide, not deep) still reads.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

/// Past the depth that overflowed a debug build (about 2,900 frames).
const DEPTH: usize = 20_000;

fn source(initializer: &str) -> String {
    format!(
        "pub const fn f(x: i64) -> i64 {{ x }}\n\
pub const K: i64 = {initializer};\n\
pub fn read() -> i64 {{ K }}\n\
#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        \
assert_eq!(read(), 1);\n    }}\n}}\n"
    )
}

fn diff(initializer: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
--- a/src/lib.rs\n\
+++ b/src/lib.rs\n\
@@ -1,3 +1,3 @@\n \
pub const fn f(x: i64) -> i64 {{ x }}\n\
-pub const K: i64 = 7;\n\
+pub const K: i64 = {initializer};\n \
pub fn read() -> i64 {{ K }}\n"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(initializer: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-const-initializer-depth-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"const-initializer-depth\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), source(initializer))
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff(initializer))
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
fn completed_report(shape: &str, initializer: &str) -> Result<Value, String> {
    let repo = TempRepo::create(initializer)?;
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

#[test]
fn deep_constant_initializers_do_not_abort_the_run() -> Result<(), String> {
    let shapes = [
        ("not", format!("{}true", "!".repeat(DEPTH))),
        ("negation", format!("{}1", "-".repeat(DEPTH))),
        (
            "parentheses",
            format!("{}1{}", "(".repeat(DEPTH), ")".repeat(DEPTH)),
        ),
        ("sum chain", format!("1{}", " + 1".repeat(DEPTH))),
        ("and chain", format!("true{}", " && true".repeat(DEPTH))),
        (
            "nested calls",
            format!("{}1{}", "f(".repeat(DEPTH), ")".repeat(DEPTH)),
        ),
        (
            "signed product chain",
            format!("1{}", " * -1".repeat(DEPTH)),
        ),
    ];
    for (shape, initializer) in shapes {
        completed_report(shape, &initializer)?;
    }
    Ok(())
}

/// A chain well inside the bound still completes and reports the constant.
#[test]
fn moderate_constant_initializer_is_still_analyzed() -> Result<(), String> {
    let report = completed_report("moderate sum", &format!("1{}", " + 1".repeat(100)))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings array: {report}"))?;
    if findings.is_empty() {
        return Err(format!("the changed constant seeds no finding: {report}"));
    }
    Ok(())
}
