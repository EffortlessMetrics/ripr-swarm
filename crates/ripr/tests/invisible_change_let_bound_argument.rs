//! Public-API controls for the equal-value reading (#8659) when the asserted
//! call's argument is a `let`-bound integer literal (#17956).
//!
//! The owner is `pub fn scale(n: u32) -> u32 { n * 3 }`, changed from
//! `n * 2`. Each case is the whole body of the one test in the crate.
//! `let n = 0; assert_eq!(scale(n), 0)` is the call `scale(0)`: it passes for
//! either version, so the finding must not read `exposed`. A bound input that
//! separates the versions keeps `exposed`, and a name that may hold another
//! value at the call (mutable, rebound, bound by an expression) is not
//! resolved, so its verdict is the one it had before. A name computed through
//! a shadowed `let` chain or a tuple destructure of literals is also read,
//! only to withhold (#23445). Every case writes a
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
            "ripr-invisible-change-let-bound-{}-{}",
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
    return_value_finding_for("n * 2", "n * 3", body)
}

/// The `return_value` finding for `scale` whose one body line changes from
/// `before` to `after`, under the test body `body`.
fn return_value_finding_for(before: &str, after: &str, body: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "pub fn scale(n: u32) -> u32 {{\n    {after}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    {before}\n+    {after}\n"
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
fn a_let_bound_literal_argument_is_folded_like_the_literal() -> Result<(), String> {
    expect_class(
        &[
            // The baseline #8659 row.
            "assert_eq!(scale(0), 0);",
            "let n = 0;\n        assert_eq!(scale(n), 0);",
            "let n: u32 = 0;\n        assert_eq!(scale(n), 0);",
            "let n = 0u32;\n        assert_eq!(scale(n), 0);",
            // A comment naming the binding is prose, not a third occurrence.
            "let n = 0; // n is zero\n        assert_eq!(scale(n), 0);",
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_let_bound_input_that_separates_the_versions_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            "assert_eq!(scale(4), 12);",
            "let n = 4;\n        assert_eq!(scale(n), 12);",
            "let n: u32 = 1;\n        assert_eq!(scale(n), 3);",
        ],
        "exposed",
    )
}

#[test]
fn a_name_that_may_hold_another_value_keeps_its_verdict() -> Result<(), String> {
    // Each body spells the name a third time or binds it to something other
    // than one integer literal, so the name is not resolved and the fold
    // stays unread: the credit these tests earn at `n = 1` is kept.
    expect_class(
        &[
            "let mut n = 0;\n        n += 1;\n        assert_eq!(scale(n), 3);",
            "let n = 0;\n        let n = n + 1;\n        assert_eq!(scale(n), 3);",
            "{\n            let n = 0;\n            let _ = n;\n        }\n        let n = 1;\n        assert_eq!(scale(n), 3);",
            // The inner `let` is out of scope at the call, which reads the const.
            "const n: u32 = 1;\n        {\n            let n = 0;\n        }\n        assert_eq!(scale(n), 3);",
        ],
        "exposed",
    )
}

/// #23445: the value is still spelled by literals when it goes through a
/// shadowed `let` chain or a tuple destructure. `scale(0)` is 0 on both
/// versions, so each of these tests passes before and after the change.
#[test]
fn a_computed_argument_that_hides_the_change_is_not_credited() -> Result<(), String> {
    expect_class(
        &[
            "let n = 3;\n        let n = n - 3;\n        assert_eq!(scale(n), 0);",
            "let n = 5;\n        let n = n * 0;\n        assert_eq!(scale(n), 0);",
            "let a = 4;\n        let b = (a - 2) % 2;\n        let n = b;\n        assert_eq!(scale(n), 0);",
            "let n = 2 - 2;\n        assert_eq!(scale(n), 0);",
            "let (n, _) = (0, 4);\n        assert_eq!(scale(n), 0);",
            "let (m, k) = (4, 0);\n        let (n, m) = (k, m);\n        let _ = m;\n        assert_eq!(scale(n), 0);",
            // Each call is judged at the value the name holds there.
            "let n = 1;\n        let n = n - 1;\n        assert_eq!(scale(n), 0);\n        assert_eq!(scale(n), 0, \"again\");",
        ],
        "weakly_exposed",
    )
}

/// The other side of the reading above: each of these fails on the code
/// before the change, so the credit stays. Several would read as `scale(0)`
/// to a reader that ordered the bindings wrongly.
#[test]
fn a_computed_argument_that_shows_the_change_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            "let n = 0;\n        let n = n + 4;\n        assert_eq!(scale(n), 12);",
            "let (n, _) = (4, 0);\n        assert_eq!(scale(n), 12);",
            // The destructure reads both names before it binds either.
            "let (n, m) = (0, 4);\n        let (n, m) = (m, n);\n        let _ = m;\n        assert_eq!(scale(n), 12);",
            // `r#n` and `n` are one name.
            "let n = 0;\n        let _ = n;\n        let r#n = 4;\n        assert_eq!(scale(n), 12);",
            "let mut n = 0;\n        n += 4;\n        assert_eq!(scale(n), 12);",
            "let n = 4;\n        {\n            let n = 0;\n            let _ = n;\n        }\n        assert_eq!(scale(n), 12);",
            "let n = 0;\n        let _ = n;\n        {\n            let n = 4;\n            assert_eq!(scale(n), 12);\n        }",
            "let n = 4;\n        #[cfg(any())]\n        let n = n - 4;\n        assert_eq!(scale(n), 12);",
            "let n = 4;\n        let n = n.max(0);\n        assert_eq!(scale(n), 12);",
            // Two calls under one spelling hold different values.
            "let n = 4;\n        let n = n - 4;\n        assert_eq!(scale(n), 0);\n        let n = n + 4;\n        assert_eq!(scale(n), 12);",
        ],
        "exposed",
    )
}

/// `scale` as `n - n / 5` changed to `n - n / 6`: both give 10 at 12, and 24
/// against 25 at 30. No reading of a product hides this change, so the cases
/// below rest on the computed-argument reading alone.
fn expect_quotient_class(cases: &[&str], expected: &str) -> Result<(), String> {
    for body in cases {
        let finding = return_value_finding_for("n - n / 5", "n - n / 6", body)?;
        let class = classification(&finding);
        if class != expected {
            return Err(format!(
                "expected {expected} for {body}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

/// #23445: at 12 both versions return 10, so each of these tests passes
/// before and after the change. The first row is the literal the others
/// compute.
#[test]
fn a_computed_argument_at_an_agreeing_quotient_is_not_credited() -> Result<(), String> {
    expect_quotient_class(
        &[
            "assert_eq!(scale(12), 10);",
            "let n = 20;\n        let n = n - 8;\n        assert_eq!(scale(n), 10);",
            "let n = 25;\n        let n = n / 2;\n        assert_eq!(scale(n), 10);",
            "let n = (2 + 2) * 3;\n        assert_eq!(scale(n), 10);",
            "let (n, _) = (12, 30);\n        assert_eq!(scale(n), 10);",
            "let (n, m) = (30, 12);\n        let (n, m) = (m, n);\n        let _ = m;\n        assert_eq!(scale(n), 10);",
        ],
        "weakly_exposed",
    )
}

/// The same shapes at 30, where the versions differ: each test fails on the
/// code before the change, so the credit stays.
#[test]
fn a_computed_argument_at_a_separating_quotient_stays_exposed() -> Result<(), String> {
    expect_quotient_class(
        &[
            "assert_eq!(scale(30), 25);",
            "let n = 20;\n        let n = n + 10;\n        assert_eq!(scale(n), 25);",
            "let n = 62;\n        let n = n % 32;\n        assert_eq!(scale(n), 25);",
            "let (_, n) = (12, 30);\n        assert_eq!(scale(n), 25);",
            "let (n, m) = (12, 30);\n        let (n, m) = (m, n);\n        let _ = m;\n        assert_eq!(scale(n), 25);",
        ],
        "exposed",
    )
}
