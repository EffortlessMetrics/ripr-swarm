//! #21878: a `let`-bound radix integer literal is an owner-call input and
//! matches the changed boundary literal by numeric value.
//!
//! The owner is `pub fn size(n: u64) -> u8` with `if n <= 0xff` changed from
//! `if n < 1 << 8`. Each case is the test body only; classification is read
//! through `check_workspace` on the predicate finding.
//!
//! Static evidence only: no runtime mutation claim.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-let-bound-radix-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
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

fn predicate_class(body: &str, old_cond: &str, new_cond: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "pub fn size(n: u64) -> u8 {{\n    if {new_cond} {{\n        1\n    }} else {{\n        2\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn size_boundary_test() {{\n        {body}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if {old_cond} {{\n+    if {new_cond} {{\n"
    );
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
        .find(|finding| finding["probe"]["family"] == "predicate")
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

fn expect_exposed(cases: &[(&str, &str)]) -> Result<(), String> {
    const OLD: &str = "n < 1 << 8";
    const NEW: &str = "n <= 0xff";
    for (body, label) in cases {
        let class = predicate_class(body, OLD, NEW)?;
        if class != "exposed" {
            return Err(format!("expected exposed for {label}, found {class}"));
        }
    }
    Ok(())
}

fn expect_weak(cases: &[(&str, &str)]) -> Result<(), String> {
    const OLD: &str = "n < 1 << 8";
    const NEW: &str = "n <= 0xff";
    for (body, label) in cases {
        let class = predicate_class(body, OLD, NEW)?;
        if class != "weakly_exposed" {
            return Err(format!(
                "expected weakly_exposed for {label}, found {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn radix_let_bindings_at_the_boundary_read_exposed() -> Result<(), String> {
    expect_exposed(&[
        (
            "let n: u64 = 0xff;\n        assert_eq!(size(n), 1);",
            "hex let 0xff",
        ),
        (
            "let n: u64 = 255;\n        assert_eq!(size(n), 1);",
            "decimal let 255",
        ),
        (
            "let n: u64 = 0o377;\n        assert_eq!(size(n), 1);",
            "octal let",
        ),
        (
            "let n: u64 = 0b1111_1111;\n        assert_eq!(size(n), 1);",
            "binary let",
        ),
        (
            "let n: u64 = 0xff_u64;\n        assert_eq!(size(n), 1);",
            "suffixed let",
        ),
        (
            "let n: u64 = 0XFF;\n        assert_eq!(size(n), 1);",
            "uppercase hex prefix",
        ),
    ])
}

#[test]
fn mixed_radix_boundary_and_let_bindings_read_exposed() -> Result<(), String> {
    let body = "let n: u64 = 0xff;\n        assert_eq!(size(n), 1);";
    let class = predicate_class(body, "n < 1 << 8", "n <= 255")?;
    if class != "exposed" {
        return Err(format!(
            "expected exposed for hex let against decimal boundary, found {class}"
        ));
    }
    Ok(())
}

#[test]
fn unread_or_wrong_let_bindings_stay_weakly_exposed() -> Result<(), String> {
    expect_weak(&[
        (
            "let n: u64 = 0xfe;\n        assert_eq!(size(n), 1);",
            "wrong numeric value",
        ),
        ("assert_eq!(size(0), 0xff);", "hex only in expected value"),
        (
            "let mut n = 0xff;\n        n = 0;\n        assert_eq!(size(n), 1);",
            "mut reassigned",
        ),
        (
            "let n = 1 << 8;\n        assert_eq!(size(n), 1);",
            "computed initializer",
        ),
    ])
}
