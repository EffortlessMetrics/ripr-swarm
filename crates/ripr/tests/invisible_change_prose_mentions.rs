//! Public-API controls for the equal-value reading (#8659) when the test
//! also names the owner in prose (#17956).
//!
//! The owner is `pub fn scale(n: u32) -> u32 { n * 3 }`, changed from
//! `n * 2`. Each case is the whole body of the one test in the crate. A body
//! whose only call is `scale(0)` passes for either version, so the finding
//! must not read `exposed`, and a comment, an assertion message or a
//! `println!` string that names `scale` is not a second call. A body whose
//! asserted input separates the versions keeps `exposed`. Every case writes a
//! small crate and reads the finding through `check_workspace`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-invisible-change-prose-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn return_value_finding(body: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "pub fn scale(n: u32) -> u32 {{\n    n * 3\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    n * 2\n+    n * 3\n";
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "return_value")
        .cloned()
        .ok_or_else(|| format!("no return_value finding: {json}"))
}

fn classification(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("")
}

#[test]
fn an_owner_named_in_prose_does_not_switch_the_equal_value_reading_off() -> Result<(), String> {
    let cases = [
        // The baseline #8659 row: one call, both versions return 0.
        "assert_eq!(scale(0), 0);",
        // A line comment names the owner.
        "// scale must keep zero\n        assert_eq!(scale(0), 0);",
        // A block comment names the owner.
        "/* scale(4) would differ */\n        assert_eq!(scale(0), 0);",
        // The assertion message names the owner.
        "assert_eq!(scale(0), 0, \"scale of zero\");",
        // A printed string names the owner.
        "println!(\"checking scale\");\n        assert_eq!(scale(0), 0);",
        // A string local names the owner and is never a call.
        "let label = \"scale(4)\";\n        assert_eq!(scale(0), 0, \"{label}\");",
    ];
    for body in cases {
        let finding = return_value_finding(body)?;
        let class = classification(&finding);
        if class != "weakly_exposed" {
            return Err(format!(
                "expected weakly_exposed for {body}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn an_input_that_separates_the_versions_stays_exposed_beside_prose() -> Result<(), String> {
    let cases = [
        "assert_eq!(scale(4), 12);",
        "// scale must triple its input\n        assert_eq!(scale(4), 12, \"scale of four\");",
        "println!(\"checking scale\");\n        assert_eq!(scale(4), 12);",
    ];
    for body in cases {
        let finding = return_value_finding(body)?;
        let class = classification(&finding);
        if class != "exposed" {
            return Err(format!(
                "expected exposed for {body}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_second_real_call_whose_value_is_used_keeps_its_verdict() -> Result<(), String> {
    // A call outside the assertion is code, not prose: the fold never saw its
    // input, so the equal-value reading still declines and the credit stays.
    let body = "println!(\"{}\", scale(4));\n        assert_eq!(scale(0), 0);";
    let finding = return_value_finding(body)?;
    let class = classification(&finding);
    if class != "exposed" {
        return Err(format!(
            "expected the unchanged exposed reading for {body}, found {class}: {finding}"
        ));
    }
    Ok(())
}

#[test]
fn a_second_real_call_whose_value_is_discarded_adds_no_credit() -> Result<(), String> {
    // Nothing reads `scale(4)`, and `scale(0)` is 0 on both versions, so the
    // test passes before and after the edit (#19069).
    let body = "let _ = scale(4);\n        assert_eq!(scale(0), 0);";
    let finding = return_value_finding(body)?;
    let class = classification(&finding);
    if class != "weakly_exposed" {
        return Err(format!(
            "expected weakly_exposed for {body}, found {class}: {finding}"
        ));
    }
    Ok(())
}
