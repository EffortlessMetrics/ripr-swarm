//! Public-API controls for the equal-value reading (#8659) when a `let`-bound
//! integer literal is passed to the asserted call more than once, or through
//! a copy (#20188).
//!
//! The owner is `pub fn price(q: u32, r: u32) -> u32 { q + r + 1 }`, changed
//! from `q * r + 1`. Each case is the whole body of the one test in the
//! crate. `let a = 2; assert_eq!(price(a, a), 5)` is the call `price(2, 2)`:
//! it gives 5 for either version, so the finding must not read `exposed`. A
//! bound input that separates the versions keeps `exposed`, and a name that
//! is written anywhere else (a pattern, an operand, a later `let`, a mutable
//! copy) is not resolved, so its verdict is the one it had before. Every case
//! writes a small crate and reads the finding through `check_workspace`.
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
            "ripr-invisible-change-repeated-local-{}-{}",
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
        "pub fn price(q: u32, r: u32) -> u32 {{\n    q + r + 1\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[allow(non_upper_case_globals)]\n    const k: u32 = 3;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    q * r + 1\n+    q + r + 1\n";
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

fn expect_class(cases: &[&str], expected: &str) -> Result<(), String> {
    for body in cases {
        let finding = return_value_finding(body)?;
        let class = classification(&finding);
        if class != expected {
            return Err(format!(
                "expected {expected} for {body}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_repeated_or_copied_local_is_folded_like_the_literal() -> Result<(), String> {
    expect_class(
        &[
            // The baseline #8659 and #17956 rows.
            "assert_eq!(price(2, 2), 5);",
            "let a = 2;\n        assert_eq!(price(a, 2), 5);",
            // #20188: the one local passed twice.
            "let a = 2;\n        assert_eq!(price(a, a), 5);",
            "let a: u32 = 2;\n        assert_eq!(price(a, a), 5);",
            "let a = 2u32;\n        assert_eq!(price(a, a), 5);",
            // An attribute that cannot compile the `let` out.
            "#[allow(unexpected_cfgs)]\n        let a = 2;\n        assert_eq!(price(a, a), 5);",
            // #20188: a local copied from another local.
            "let a = 2;\n        let b = a;\n        assert_eq!(price(a, b), 5);",
            "let a = 2;\n        let b: u32 = a;\n        assert_eq!(price(b, b), 5);",
            "let a = 2;\n        let b: std::primitive::u32 = a;\n        assert_eq!(price(a, b), 5);",
            "let a = 2;\n        let b = a;\n        let c = b;\n        assert_eq!(price(c, a), 5);",
            // Four copies is the last length the one-`let` reading follows.
            "let a = 2;\n        let b = a;\n        let c = b;\n        let d = c;\n        let e = d;\n        assert_eq!(price(e, a), 5);",
            // #23445: a longer chain is read statement by statement. It gives 5
            // on both versions too.
            "let a = 2;\n        let b = a;\n        let c = b;\n        let d = c;\n        let e = d;\n        let f = e;\n        assert_eq!(price(f, f), 5);",
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_repeated_or_copied_input_that_separates_the_versions_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            "assert_eq!(price(3, 3), 7);",
            "let a = 3;\n        assert_eq!(price(a, a), 7);",
            "let a = 3;\n        let b = a;\n        assert_eq!(price(a, b), 7);",
        ],
        "exposed",
    )
}

#[test]
fn a_local_written_anywhere_else_keeps_its_verdict() -> Result<(), String> {
    // Each body spells the name outside the one argument list and the plain
    // copies, so the name is not resolved and the fold stays unread: the
    // credit these tests earn at 3 is kept.
    expect_class(
        &[
            // A loop pattern rebinds the name for the call.
            "let a = 2;\n        for a in [3] {\n            assert_eq!(price(a, a), 7);\n        }",
            // The copy is mutable and written before the call.
            "let a = 2;\n        let mut b = a;\n        b += 1;\n        assert_eq!(price(b, b), 7);",
            // The copy is taken from a later binding of the name.
            "let a = 2;\n        let a = a + 1;\n        assert_eq!(price(a, a), 7);",
            // The inner copy is out of scope at the call, which reads the outer.
            "let b = 3;\n        {\n            let a = 2;\n            let b = a;\n            let _ = b;\n        }\n        assert_eq!(price(b, b), 7);",
            // A later `let` of the name is the one the call reads.
            "let a = 2;\n        let a = 3;\n        assert_eq!(price(a, a), 7);",
            // The `let` is compiled out, so the call reads the module const.
            "#[cfg(any())]\n        let k = 2;\n        assert_eq!(price(k, k), 7);",
            // The same with the attribute spelled raw, spaced after another, or before one
            // that holds braces.
            "#[r#cfg(any())]\n        let k = 2;\n        assert_eq!(price(k, k), 7);",
            "#[allow(unused)]\n        # [cfg(any())]\n        let k = 2;\n        assert_eq!(price(k, k), 7);",
            "#[cfg(any())]\n        #[doc = stringify!({})]\n        let k = 2;\n        assert_eq!(price(k, k), 7);",
            // The `let` is only the input of a macro, so the call reads the const.
            "let _ = stringify!(let k = 2;);\n        assert_eq!(price(k, k), 7);",
            "let _ = stringify!(let k = 2;);\n        let b = k;\n        assert_eq!(price(b, b), 7);",
        ],
        "exposed",
    )
}
