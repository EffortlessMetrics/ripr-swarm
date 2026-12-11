//! Public-API controls for a same-file test whose assertion names a crate
//! constant the changed return expression also uses (#18943).
//!
//! `Size::is_at_least_mib` returns `self.0 >= MIB`. The only test that calls
//! it asserts nothing; `mib_constant` shares the file, calls nothing indexed
//! in the crate, and asserts on `MIB`. The constant is the same entity, but
//! that assertion never observes the owner's result, so the finding must not
//! read `exposed`. A test that calls the owner and asserts on its result
//! keeps its credit, and so does a changed owner whose own test compares its
//! result with the constant. Every case writes a small crate and reads the
//! finding through `check_workspace`.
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
            "ripr-proximity-constant-token-{}-{}",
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

/// The `return_value` finding for `diff` over a one-file crate whose
/// `src/lib.rs` is `lib`.
fn return_value_finding_in(lib: &str, diff: &str) -> Result<Value, String> {
    finding_in("return_value", lib, diff)
}

/// The finding of `family` for `diff` over a one-file crate whose
/// `src/lib.rs` is `lib`.
fn finding_in(family: &str, lib: &str, diff: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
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
        .find(|finding| finding["probe"]["family"] == family)
        .cloned()
        .ok_or_else(|| format!("no {family} finding: {json}"))
}

fn classification(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("")
}

/// The related row for the one test, with the assertion ripr selected.
fn related_oracle(finding: &Value) -> String {
    finding["related_tests"]
        .as_array()
        .and_then(|rows| rows.first())
        .map(|row| {
            format!(
                "{} via {}",
                row["oracle"].as_str().unwrap_or(""),
                row["relation_reason"].as_str().unwrap_or("")
            )
        })
        .unwrap_or_default()
}

/// A crate whose owner `is_at_least_mib` returns `self.0 >= MIB`, with the
/// two test bodies spliced in. The diff adds the owner (lines 8-10).
fn is_at_least_finding(smoke: &str) -> Result<Value, String> {
    is_at_least_family_finding("return_value", smoke)
}

fn is_at_least_family_finding(family: &str, smoke: &str) -> Result<Value, String> {
    is_at_least_expr_finding(family, "self.0 >= MIB", smoke)
}

fn is_at_least_expr_finding(family: &str, expr: &str, smoke: &str) -> Result<Value, String> {
    let lib = format!(
        "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl Size {{\n    pub const fn mib(n: u64) -> Size {{\n        Size(n * MIB)\n    }}\n\n    pub const fn is_at_least_mib(&self) -> bool {{\n        {expr}\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn mib_constant() {{\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }}\n\n    #[test]\n    fn is_at_least_mib_smoke() {{\n        {smoke}\n    }}\n}}\n"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -9,0 +10,3 @@\n+    pub const fn is_at_least_mib(&self) -> bool {\n+        {expr}\n+    }\n";
    let diff = diff.replace("{expr}", expr);
    finding_in(family, &lib, &diff)
}

#[test]
fn a_same_file_assertion_naming_a_shared_constant_is_not_exposed() -> Result<(), String> {
    let cases = [
        // The issue's row: the only caller asserts nothing.
        "let _ = Size::mib(2).is_at_least_mib();",
        // A caller that drops the value and reads the receiver's field.
        "let s = Size::mib(2);\n        let _ = s.is_at_least_mib();\n        assert_eq!(s.0, 2 * MIB);",
    ];
    for body in cases {
        let finding = is_at_least_finding(body)?;
        let class = classification(&finding);
        if class == "exposed" {
            return Err(format!(
                "a proximity-only constant assertion read exposed ({}): {body}",
                related_oracle(&finding)
            ));
        }
        if !matches!(class, "weakly_exposed" | "reachable_unrevealed") {
            return Err(format!("unexpected {class} for {body}: {finding}"));
        }
    }
    Ok(())
}

#[test]
fn a_caller_that_asserts_the_owner_result_stays_exposed() -> Result<(), String> {
    let finding = is_at_least_finding(
        "assert!(Size::mib(2).is_at_least_mib());\n        assert!(!Size(1).is_at_least_mib());",
    )?;
    match classification(&finding) {
        "exposed" => Ok(()),
        other => Err(format!("expected exposed, found {other}: {finding}")),
    }
}

/// Control: the changed owner `mib` is called by a test that compares its
/// result with the constant, beside the same proximity-only `mib_constant`.
/// Only the proximity-only confirmation is withheld; the direct caller keeps
/// its credit.
#[test]
fn a_direct_caller_comparing_with_the_constant_keeps_its_credit() -> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl Size {\n    pub const fn mib(n: u64) -> Size {\n        Size(n * MIB)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn mib_constant() {\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }\n\n    #[test]\n    fn mib_scales() {\n        assert_eq!(Size::mib(2).0, 2 * MIB);\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,1 +7,1 @@\n-        Size(n * 1024)\n+        Size(n * MIB)\n";
    let finding = return_value_finding_in(lib, diff)?;
    match classification(&finding) {
        "exposed" => Ok(()),
        other => Err(format!("expected exposed, found {other}: {finding}")),
    }
}

/// The predicate probe on `self.0 >= MIB` reaches the same confirmation gate
/// but cannot read `exposed` here: its infection stage needs a test input that
/// matches the changed boundary, and a constant boundary is never matched
/// (the stage stays `weak`, "no detected value matches changed boundary"), with
/// or without boundary inputs or assertions. The withholding therefore stays on
/// `return_value` (#18943); this pins the predicate below `exposed` for the
/// shapes that would otherwise move it, so a future infection change that
/// matches constant boundaries must revisit the predicate gate.
#[test]
fn a_predicate_probe_with_a_constant_boundary_stays_below_exposed() -> Result<(), String> {
    let cases = [
        // Boundary inputs, no assertion.
        "let _ = Size(MIB).is_at_least_mib();\n        let _ = Size(MIB - 1).is_at_least_mib();",
        // Literal boundary inputs, no assertion.
        "let _ = Size(1048576).is_at_least_mib();\n        let _ = Size(1048575).is_at_least_mib();",
        // The boundary asserted by the caller.
        "assert!(Size(MIB).is_at_least_mib());\n        assert!(!Size(MIB - 1).is_at_least_mib());",
    ];
    for body in cases {
        let finding = is_at_least_family_finding("predicate", body)?;
        let class = classification(&finding);
        if class == "exposed" || finding["ripr"]["infect"]["state"] != "weak" {
            return Err(format!(
                "expected the predicate below exposed with weak infection for {body}: {finding}"
            ));
        }
    }
    Ok(())
}

/// Control: the `return_value` finding on the same boundary assertions stays
/// `exposed`.
#[test]
fn a_return_value_probe_with_an_asserted_boundary_stays_exposed() -> Result<(), String> {
    let body =
        "assert!(Size(MIB).is_at_least_mib());\n        assert!(!Size(MIB - 1).is_at_least_mib());";
    let finding = is_at_least_family_finding("return_value", body)?;
    match classification(&finding) {
        "exposed" => Ok(()),
        other => Err(format!("expected exposed, found {other}: {finding}")),
    }
}
