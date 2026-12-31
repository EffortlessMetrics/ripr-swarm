//! #16609: `ripr explain` must not print "No assertion found on related
//! tests" beside related-test rows that carry strong exact-value assertions.
//!
//! The case is the `rust_crate_qualified_same_named_type` fixture: the test's
//! receiver is another module's same-named `Rng`, so the test is
//! linked by name only and none of its assertions is established as
//! observing the change. The discriminate summary says that instead. The
//! control replaces both assertions with bare calls, and the original
//! no-assertion sentence stays.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str = "[package]\nname = \"rg\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
const LIB: &str = "mod a;\nmod b;\npub use b::Rng;\n";
const A: &str = "pub struct Rng(u32);\nimpl Rng {\n    pub fn digit(&mut self, base: u32) -> u32 {\n        if base >= 10 { 2 } else { 1 }\n    }\n}\n";
const B: &str = "pub struct Rng(u32);\nimpl Rng {\n    pub fn new() -> Rng {\n        Rng(0)\n    }\n    pub fn digit(&mut self, base: u32) -> u32 {\n        if base >= 10 { 2 } else { 1 }\n    }\n}\n";
const ASSERTING_TEST: &str = "#[test]\nfn rng_digit() {\n    let mut rng = rg::Rng::new();\n    assert_eq!(rng.digit(10), 2);\n    assert_eq!(rng.digit(9), 1);\n}\n";
/// The receiver comes from a helper, so which `Rng` it is stays unread and the
/// strong rows are kept by name.
const HELPER_BUILT_TEST: &str = "fn built() -> rg::Rng {\n    rg::Rng::new()\n}\n#[test]\nfn rng_digit() {\n    let mut rng = built();\n    assert_eq!(rng.digit(10), 2);\n    assert_eq!(rng.digit(9), 1);\n}\n";
const BARE_CALL_TEST: &str = "#[test]\nfn rng_digit() {\n    let mut rng = rg::Rng::new();\n    let _ = rng.digit(10);\n    let _ = rng.digit(9);\n}\n";
const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,6 +1,6 @@
 pub struct Rng(u32);
 impl Rng {
     pub fn digit(&mut self, base: u32) -> u32 {
-        if base > 9 { 2 } else { 1 }
+        if base >= 10 { 2 } else { 1 }
     }
 }
";

const NO_ASSERTION: &str = "discriminator no: No assertion found on related tests";
const NOT_OBSERVING: &str = "discriminator no: Related tests contain assertions, but none is established as observing the changed behavior";
const OBSERVATION_NO: &str = "observation no:";

struct Repo(PathBuf);

impl Repo {
    fn create(test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-explain-not-observing-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        for (name, text) in [
            ("Cargo.toml", CARGO_TOML),
            ("src/lib.rs", LIB),
            ("src/a.rs", A),
            ("src/b.rs", B),
            ("tests/t.rs", test),
            ("diff.patch", DIFF),
        ] {
            let path = repo.0.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, text).map_err(|e| e.to_string())?;
        }
        Ok(repo)
    }

    /// The `ripr explain` human report for the changed predicate.
    fn explain(&self) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .arg("explain")
            .arg("--root")
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("diff.patch"))
            .arg("src/a.rs:4")
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.status.success() {
            return Err(format!(
                "explain failed:\n{text}\n{}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(text)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn name_only_strong_assertions_are_not_reported_as_no_assertion() -> Result<(), String> {
    let report = Repo::create(HELPER_BUILT_TEST)?.explain()?;
    // Premises: the same finding, both strong exact-value rows retained, and
    // still no observation (the wording change grants no credit).
    for premise in [
        "id: probe:src_a.rs:predicate:",
        "uses strong exact value oracle: assert_eq!(rng.digit(10), 2);",
        "uses strong exact value oracle: assert_eq!(rng.digit(9), 1);",
        OBSERVATION_NO,
    ] {
        if !report.contains(premise) {
            return Err(format!("premise `{premise}` missing:\n{report}"));
        }
    }
    if !report.contains(NOT_OBSERVING) {
        return Err(format!("the truthful summary is missing:\n{report}"));
    }
    if report.contains("No assertion found on related tests") {
        return Err(format!(
            "the contradictory no-assertion sentence is printed:\n{report}"
        ));
    }
    Ok(())
}

/// With the constructor in the test, the assertions are read as those of
/// `b::Rng` (#23219). They are still assertions.
#[test]
fn assertions_on_the_other_type_are_not_reported_as_no_assertion() -> Result<(), String> {
    let report = Repo::create(ASSERTING_TEST)?.explain()?;
    for part in [
        "id: probe:src_a.rs:predicate:",
        "misses: asserts, but not on the changed value; checked `assert_eq!(rng.digit(10), 2)`",
        OBSERVATION_NO,
        NOT_OBSERVING,
    ] {
        if !report.contains(part) {
            return Err(format!("`{part}` missing:\n{report}"));
        }
    }
    if report.contains(NO_ASSERTION) {
        return Err(format!("no assertion is claimed:\n{report}"));
    }
    Ok(())
}

#[test]
fn bare_call_tests_keep_the_no_assertion_summary() -> Result<(), String> {
    let report = Repo::create(BARE_CALL_TEST)?.explain()?;
    if !report.contains("id: probe:src_a.rs:predicate:") || !report.contains(OBSERVATION_NO) {
        return Err(format!("premise: same finding, no observation:\n{report}"));
    }
    if !report.contains(NO_ASSERTION) || report.contains(NOT_OBSERVING) {
        return Err(format!(
            "a test with no assertion keeps the no-assertion summary:\n{report}"
        ));
    }
    Ok(())
}
