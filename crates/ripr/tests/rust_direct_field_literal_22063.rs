//! #22063: `check_workspace` must withhold `exposed` when a test pins
//! `build(3).retries` to a literal neither diff version computes.

use ripr::{check_workspace, render_check, CheckInput, Mode, OutputFormat};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PRODUCTION: &str = include_str!(
    "../../../fixtures/rust-verdict-corpus/subjects/authored-spec0225-5/src/lib.rs.txt"
);
/// Standalone package manifest (no `[workspace]` table) so scratch dirs under
/// the repo `target/` tree do not pick up draft-mode / nested-workspace behavior.
const MANIFEST: &str = r#"[package]
name = "spec0225-5"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
"#;
const DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index fa2d612..3be2971 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@ pub struct Config {
 
 pub fn build(n: u32) -> Config {
     Config {
-        retries: n,
+        retries: 1 + n,
         name: "x".into(),
     }
 }
"#;

fn production_with_retries_n() -> String {
    PRODUCTION
        .split_once("#[cfg(test)]")
        .map(|(production, _)| production)
        .expect("fixture production source")
        .replace("retries: n + 1,", "retries: n,")
        .to_string()
}

/// Candidate-side source on disk, matching `ripr check --base HEAD` after the patch.
fn post_change_lib_source(lib_source: &str) -> String {
    lib_source.replace("retries: n,", "retries: 1 + n,")
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Keep scratch dirs out of the repo `target/` tree so Cargo does not
        // treat them as nested workspaces in draft mode.
        let root = PathBuf::from("/tmp").join(format!(
            "ripr-direct-field-literal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn lib_with_test(test_body: &str, _multiline_record: bool) -> String {
    format!(
        "{production}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn builds_config() {{\n        {test_body}\n    }}\n}}\n",
        production = production_with_retries_n()
    )
}

fn lib_with_external_test() -> String {
    production_with_retries_n()
}

fn write_workspace(root: &PathBuf, lib_source: &str) -> Result<(), String> {
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    fs::write(root.join("src/lib.rs"), post_change_lib_source(lib_source))
        .map_err(|error| error.to_string())?;
    fs::write(root.join("change.diff"), DIFF).map_err(|error| error.to_string())?;
    Ok(())
}

fn run_diff(root: &PathBuf) -> Result<Value, String> {
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    serde_json::from_str(&render_check(&report, &OutputFormat::Json)?).map_err(|error| error.to_string())
}

fn field_finding(json: &Value) -> Result<&Value, String> {
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    findings
        .iter()
        .find(|finding| finding["probe"]["family"] == "field_construction")
        .ok_or_else(|| format!("no field_construction finding: {json}"))
}

fn classification_is_exposed(json: &Value) -> Result<bool, String> {
    Ok(field_finding(json)?["classification"] == "exposed")
}

#[test]
fn wrong_direct_field_literal_is_not_exposed_in_diff_mode() -> Result<(), String> {
    for (label, source) in [
        (
            "call_first",
            lib_with_test("assert_eq!(build(3).retries, 99);", false),
        ),
        (
            "literal_first",
            lib_with_test("assert_eq!(99, build(3).retries);", false),
        ),
        (
            "let_binding",
            lib_with_test(
                "let cfg = build(3);\n        assert_eq!(cfg.retries, 99);",
                false,
            ),
        ),
        (
            "multiline_record",
            lib_with_test("assert_eq!(build(3).retries, 99);", true),
        ),
    ] {
        let scratch = Scratch::new()?;
        write_workspace(&scratch.0, &source)?;
        let json = run_diff(&scratch.0)?;
        assert!(
            !classification_is_exposed(&json)?,
            "{label}: expected not exposed: {json}"
        );
    }
    Ok(())
}

#[test]
fn matching_direct_field_literal_stays_exposed_in_diff_mode() -> Result<(), String> {
    for literal in ["4", "0x4", "4u32"] {
        let scratch = Scratch::new()?;
        let source = lib_with_test(&format!("assert_eq!(build(3).retries, {literal});"), false);
        write_workspace(&scratch.0, &source)?;
        let json = run_diff(&scratch.0)?;
        assert!(
            classification_is_exposed(&json)?,
            "literal {literal}: expected exposed: {json}"
        );
    }
    Ok(())
}

#[test]
fn external_integration_test_file_same_rule() -> Result<(), String> {
    let scratch = Scratch::new()?;
    write_workspace(&scratch.0, &lib_with_external_test())?;
    fs::create_dir_all(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    fs::write(
        scratch.0.join("tests/t.rs"),
        "use spec0225_5::build;\n#[test]\nfn t() { assert_eq!(build(3).retries, 99); }\n",
    )
    .map_err(|error| error.to_string())?;
    let json = run_diff(&scratch.0)?;
    assert!(!classification_is_exposed(&json)?, "external test: {json}");
    Ok(())
}