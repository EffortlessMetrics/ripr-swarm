//! A test local bound from the free-function owner's result only counts as the
//! owner's result while nothing else rebinds it (#17998). Each case writes a
//! small crate, changes the owner's returned expression, and reads the
//! `return_value` finding through `check_workspace` (the production path), so
//! the assertion credit is the classified finding, not a scanner helper.
//! Every rebinding or non-owner shape is paired with the plain positive
//! control that still reads `exposed`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-owner-binding-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "[package]\nname = \"owner_binding\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn tax(amount: i32) -> i32 {\n-    amount - 5\n+    amount - 10\n }\n";
const OWNER: &str = "pub fn tax(amount: i32) -> i32 {\n    amount - 10\n}\n";
/// A same-named method on an unrelated type: `other.tax(..)` can never be the
/// free function.
const OTHER: &str = "pub struct Other;\nimpl Other {\n    pub fn tax(&self, amount: i32) -> i32 {\n        amount - 10\n    }\n}\n";

/// The `return_value` finding's classification for a test with `body`.
fn class_of(body: &str) -> Result<String, String> {
    let source = format!(
        "{OWNER}{OTHER}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn subject() {{\n{body}\n    }}\n}}\n"
    );
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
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
    let finding = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "return_value")
        .ok_or_else(|| format!("no return_value finding: {json}"))?;
    Ok(finding["classification"]
        .as_str()
        .ok_or("missing classification")?
        .to_string())
}

fn assert_credited(label: &str, body: &str) -> Result<(), String> {
    assert_eq!(class_of(body)?, "exposed", "{label}: control must credit");
    Ok(())
}

/// A shape that does read the owner's result, but that this composed tree's
/// owner-return pin does not follow: it stays `weakly_exposed` (under-credit
/// tracked in #17712; `exposed` without that pin requirement). Until it is
/// restored, the refusals beside such a row are not isolated by it.
fn assert_under_credited(label: &str, body: &str) -> Result<(), String> {
    assert_eq!(class_of(body)?, "weakly_exposed", "{label}: #17712");
    Ok(())
}

/// The exact expected class, so a finding that disappears or lands elsewhere
/// cannot pass as "not credited".
fn assert_not_credited(label: &str, body: &str, expected: &str) -> Result<(), String> {
    let class = class_of(body)?;
    assert_eq!(class, expected, "{label}: must not be credited");
    Ok(())
}

#[test]
fn plain_owner_binding_is_credited() -> Result<(), String> {
    assert_credited(
        "plain let",
        "        let amount = tax(100);\n        assert_eq!(amount, 90);",
    )?;
    assert_credited(
        "module-path call",
        "        let amount = crate::tax(100);\n        assert_eq!(amount, 90);",
    )?;
    assert_credited(
        "direct call in the assertion",
        "        assert_eq!(tax(100), 90);",
    )
}

#[test]
fn receiver_qualified_same_name_call_is_not_the_free_owner() -> Result<(), String> {
    assert_not_credited(
        "binding from other.tax",
        "        let other = Other;\n        let amount = other.tax(100);\n        assert_eq!(amount, 90);",
        "no_static_path",
    )?;
    assert_not_credited(
        "assertion calls other.tax",
        "        let other = Other;\n        assert_eq!(other.tax(100), 90);",
        "no_static_path",
    )
}

#[test]
fn match_arm_binding_rebinds_the_name() -> Result<(), String> {
    assert_not_credited(
        "match arm",
        "        let amount = tax(100);\n        match Some(90) {\n            Some(amount) => assert_eq!(amount, 90),\n            None => {}\n        }",
        "reachable_unrevealed",
    )?;
    assert_not_credited(
        "match arm with guard",
        "        let amount = tax(100);\n        match Some(90) {\n            Some(amount) if amount > 1 => assert_eq!(amount, 90),\n            _ => {}\n        }",
        "reachable_unrevealed",
    )
}

#[test]
fn tuple_arm_pattern_binding_rebinds_the_name() -> Result<(), String> {
    assert_not_credited(
        "tuple match arm",
        "        let amount = tax(100);\n        match (Some(90), 1) {\n            (Some(amount), other) => assert_eq!(amount, 90),\n            _ => {}\n        }",
        "reachable_unrevealed",
    )
}

/// The first arm head of a nested match sits after an outer arm's `=>`; it is
/// still a pattern binding, not an arm body (#18365 review). End-to-end control
/// only: an assertion inside a match arm is not credited yet for a separate
/// reason, so the discriminating row is the `occurrence_in_arm_body` unit test.
#[test]
fn nested_match_first_arm_binding_rebinds_the_name() -> Result<(), String> {
    assert_not_credited(
        "nested match first arm",
        "        let amount = tax(100);\n        match Some(1) {\n            Some(_) => match Some(90) {\n                Some(amount) => assert_eq!(amount, 90),\n                None => {}\n            },\n            None => {}\n        }",
        "reachable_unrevealed",
    )
}

/// The name only appears in the body of a non-final arm, so the next arm's
/// `=>` must not read as the name being a pattern binding (#18365).
#[test]
fn name_in_a_non_final_arm_body_keeps_owner_result_credit() -> Result<(), String> {
    assert_under_credited(
        "arm body before another arm",
        "        let amount = tax(100);\n        assert_eq!(amount, 90);\n        match Some(1) {\n            Some(_) => drop(amount),\n            None => {}\n        }",
    )?;
    assert_under_credited(
        "block arm body before another arm",
        "        let amount = tax(100);\n        assert_eq!(amount, 90);\n        match Some(1) {\n            Some(_) => {\n                drop(amount);\n            }\n            None => {}\n        }",
    )
}

#[test]
fn closure_parameter_rebinds_the_name() -> Result<(), String> {
    assert_not_credited(
        "closure parameter",
        "        let amount = tax(100);\n        let check = |amount: i32| assert_eq!(amount, 90);\n        check(90);",
        "weakly_exposed",
    )
}

#[test]
fn index_write_rebinds_the_name() -> Result<(), String> {
    // The owner result itself is bound (no array initializer), so a name
    // rewritten through an index is what stops the credit. Positive controls
    // first: the same owner shape, with the indexed read and no rewrite.
    assert_under_credited(
        "indexed read of the owner result",
        "        let amount = tax(100);\n        assert_eq!(amount[0], 90);",
    )?;
    assert_under_credited(
        "indexed read of a mutable owner result",
        "        let mut amount = tax(100);\n        assert_eq!(amount[0], 90);",
    )?;
    // A plain `amount[0] = ..` is also dropped by the destructuring-assignment
    // guard (a `]` then `=`), so it does not isolate the index-write rule.
    assert_not_credited(
        "index write",
        "        let mut amount = tax(100);\n        amount[0] = 90;\n        assert_eq!(amount[0], 90);",
        "weakly_exposed",
    )?;
    // These two reach the `name[..] <op>=` rule alone: with it disabled both
    // read `exposed` (verified by experiment, #17998).
    assert_not_credited(
        "compound index write",
        "        let mut amount = tax(100);\n        amount[0] += 1;\n        assert_eq!(amount[0], 90);",
        "weakly_exposed",
    )?;
    assert_not_credited(
        "index write through an index expression",
        "        let mut amount = tax(100);\n        amount[1 - 1] = 5;\n        assert_eq!(amount[0], 5);",
        "weakly_exposed",
    )
}

#[test]
fn array_initializer_is_not_the_owner_result() -> Result<(), String> {
    assert_not_credited(
        "array initializer",
        "        let amount = [tax(100)];\n        assert_eq!(amount[0], 90);",
        "weakly_exposed",
    )
}

#[test]
fn destructuring_assignment_rebinds_the_name() -> Result<(), String> {
    assert_not_credited(
        "destructuring assignment",
        "        let mut amount = tax(100);\n        let mut other = 0;\n        (amount, other) = (90, 1);\n        assert_eq!(amount, 90);",
        "weakly_exposed",
    )
}

#[test]
fn mutating_method_call_rewrites_the_name() -> Result<(), String> {
    assert_not_credited(
        "mutating method",
        "        let mut amount = tax(100);\n        amount.clear();\n        assert_eq!(amount, 90);",
        "weakly_exposed",
    )
}

#[test]
fn projected_initializers_are_not_the_owner_result() -> Result<(), String> {
    assert_not_credited(
        "tuple index",
        "        let amount = (tax(2), 90).1;\n        assert_eq!(amount, 90);",
        "weakly_exposed",
    )?;
    assert_not_credited(
        "match initializer",
        "        let amount = match tax(2) {\n            _ => 90,\n        };\n        assert_eq!(amount, 90);",
        "weakly_exposed",
    )?;
    assert_not_credited(
        "reassigned tuple index",
        "        let mut amount = tax(100);\n        amount = (tax(2), 90).1;\n        assert_eq!(amount, 90);",
        "weakly_exposed",
    )
}
