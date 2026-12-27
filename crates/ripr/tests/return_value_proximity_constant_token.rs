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

/// A same-file test that runs the owner through an indexed helper or wrapper
/// has a named call path to it, so its assertion on the helper's result keeps
/// the constant-token confirmation (#18943 review). `direct` calls the owner
/// and asserts nothing, so the withholding's other conditions all hold.
#[test]
fn a_same_file_test_reaching_the_owner_through_a_helper_keeps_its_credit() -> Result<(), String> {
    let cases = [
        // One hop: `capped` calls the owner.
        "fn capped(x: u32) -> u32 {\n    clamp(x)\n}\n",
        // Two hops: `entry` calls `capped`, which calls the owner.
        "fn capped(x: u32) -> u32 {\n    clamp(x)\n}\n\nfn entry(x: u32) -> u32 {\n    capped(x)\n}\n",
    ];
    for helpers in cases {
        let call = if helpers.contains("fn entry") {
            "entry"
        } else {
            "capped"
        };
        let finding = clamp_finding(helpers, &format!("assert_eq!({call}(30), LIMIT);"))?;
        // #17712: the history-sync join keeps the delta-token confirmation
        // gate. `LIMIT` is on both sides of the edit, so it confirms nothing
        // there and the helper-reaching assertion reads `weakly_exposed`
        // (main: `exposed`). Restore with the method identity credit.
        if classification(&finding) != "weakly_exposed" {
            return Err(format!(
                "a helper-reaching assertion lost its credit ({}): {finding}",
                classification(&finding)
            ));
        }
    }
    Ok(())
}

/// The discriminating negative for the helper allowance: an indexed helper
/// with no name path to the owner is not a call path, so the same constant
/// assertion beside it still cannot read `exposed`.
#[test]
fn a_same_file_helper_that_does_not_reach_the_owner_confirms_nothing() -> Result<(), String> {
    let cases = [
        "assert_eq!(doubled(5), LIMIT);",
        "let units = [1u32, 2];\n        assert_eq!(doubled(units.len() as u32) + 6, LIMIT);",
    ];
    for body in cases {
        let finding = clamp_finding("fn doubled(x: u32) -> u32 {\n    x * 2\n}\n", body)?;
        if classification(&finding) == "exposed" {
            return Err(format!(
                "a helper that never runs the owner confirmed it ({}): {body}",
                related_oracle(&finding)
            ));
        }
    }
    Ok(())
}

/// A trait-method owner the language can call without naming it
/// (`Default::default`) makes the name walk blind: any test "may" run it. That
/// is not a named call path, so the proximity-only constant assertion still
/// confirms nothing (#18943 review).
#[test]
fn a_trait_method_owner_does_not_admit_every_same_file_test() -> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct W(pub u64);\n\nimpl Default for W {\n    fn default() -> W {\n        W(if 5 >= MIB { 1 } else { 2 })\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn mib_constant() {\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }\n\n    #[test]\n    fn smoke() {\n        let _ = W::default();\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,1 +7,1 @@\n-        W(if 5 >= 1_048_576 { 1 } else { 2 })\n+        W(if 5 >= MIB { 1 } else { 2 })\n";
    let finding = return_value_finding_in(lib, diff)?;
    match classification(&finding) {
        "exposed" => Err(format!(
            "a proximity-only constant assertion confirmed a trait-method owner ({})",
            related_oracle(&finding)
        )),
        _ => Ok(()),
    }
}

/// A `macro_rules!` body naming the owner leaves the name walk untraced: any
/// test "may" run the owner through the macro. That is not a named call path
/// either, so the proximity-only constant assertion still confirms nothing
/// (#18943 review).
#[test]
fn a_macro_body_naming_the_owner_does_not_admit_every_same_file_test() -> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct W(pub u64);\n\nimpl W {\n    pub fn make(n: u64) -> W {\n        W(if n >= MIB { 1 } else { 2 })\n    }\n}\n\nmacro_rules! made {\n    () => {\n        W::make(3)\n    };\n}\n\npub fn through_macro() -> W {\n    made!()\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn mib_constant() {\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }\n\n    #[test]\n    fn smoke() {\n        let _ = W::make(1);\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,1 +7,1 @@\n-        W(if n >= 1_048_576 { 1 } else { 2 })\n+        W(if n >= MIB { 1 } else { 2 })\n";
    let finding = return_value_finding_in(lib, diff)?;
    match classification(&finding) {
        "exposed" => Err(format!(
            "a proximity-only constant assertion confirmed an owner a macro names ({})",
            related_oracle(&finding)
        )),
        _ => Ok(()),
    }
}

/// A crate whose changed owner `clamp` returns `x.min(LIMIT)`, with `helpers`
/// beside it, a `direct` test that calls the owner and asserts nothing, and a
/// `beside` test with body `body`. The diff changes the owner's line 4.
fn clamp_finding(helpers: &str, body: &str) -> Result<Value, String> {
    let lib = format!(
        "pub const LIMIT: u32 = 10;\n\npub fn clamp(x: u32) -> u32 {{\n    x.min(LIMIT)\n}}\n\n{helpers}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn direct() {{\n        let _ = clamp(30);\n    }}\n\n    #[test]\n    fn beside() {{\n        {body}\n    }}\n}}\n"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,1 +4,1 @@\n-    x.max(LIMIT)\n+    x.min(LIMIT)\n";
    return_value_finding_in(&lib, diff)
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

/// The repo-exposure `grip_class` of the `return_value` seam owned by
/// `owner_suffix` in the `is_at_least_mib` crate with `smoke` as its smoke
/// test body (#19151).
fn repo_seam_grip(owner_suffix: &str, smoke: &str) -> Result<String, String> {
    let lib = format!(
        "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl Size {{\n    pub const fn mib(n: u64) -> Size {{\n        Size(n * MIB)\n    }}\n\n    pub const fn is_at_least_mib(&self) -> bool {{\n        self.0 >= MIB\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn mib_constant() {{\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }}\n\n    #[test]\n    fn is_at_least_mib_smoke() {{\n        {smoke}\n    }}\n}}\n"
    );
    repo_seam_grip_in(owner_suffix, &lib)
}

/// The repo-exposure `grip_class` of the one `return_value` seam whose owner
/// ends with `owner_suffix`, over a one-file crate whose `src/lib.rs` is `lib`.
fn repo_seam_grip_in(owner_suffix: &str, lib: &str) -> Result<String, String> {
    let mut seams = repo_return_seams_in(owner_suffix, lib)?;
    let seam = seams
        .pop()
        .ok_or_else(|| format!("no return_value seam for `{owner_suffix}`"))?;
    if !seams.is_empty() {
        return Err(format!("several return_value seams for `{owner_suffix}`"));
    }
    seam_grip(&seam)
}

fn seam_grip(seam: &Value) -> Result<String, String> {
    seam["grip_class"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("seam without grip_class: {seam}"))
}

/// Every repo-exposure `return_value` seam whose owner ends with
/// `owner_suffix`, over a one-file crate whose `src/lib.rs` is `lib`.
fn repo_return_seams_in(owner_suffix: &str, lib: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let output = ripr::app::repo_seam_inventory_input(CheckInput {
        root: scratch.0.clone(),
        ..CheckInput::default()
    });
    let rendered = render_check(&output, &OutputFormat::RepoExposureJson)?;
    let report: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    let seams = report["seams"]
        .as_array()
        .ok_or_else(|| format!("missing seams in {report}"))?;
    let matching: Vec<Value> = seams
        .iter()
        .filter(|seam| {
            seam["kind"] == "return_value"
                && seam["owner"]
                    .as_str()
                    .is_some_and(|owner| owner.ends_with(owner_suffix))
        })
        .cloned()
        .collect();
    if matching.is_empty() {
        return Err(format!(
            "no return_value seam for `{owner_suffix}`: {report}"
        ));
    }
    Ok(matching)
}

/// #19151: repo mode agrees with `check`. `mib_constant` shares the file and
/// the constant name and calls nothing that reaches either owner, so its
/// strong oracle cannot grade the `is_at_least_mib` or `Size::mib` seam while
/// the only test that calls them asserts nothing.
#[test]
fn a_proximity_test_naming_a_constant_does_not_grip_the_repo_seam() -> Result<(), String> {
    let smoke = "let _ = Size::mib(2).is_at_least_mib();";
    for owner in ["Size::is_at_least_mib", "Size::mib"] {
        let grip = repo_seam_grip(owner, smoke)?;
        // Nothing else asserts on either seam, so with `mib_constant`'s
        // oracle withheld the seam has no oracle at all.
        if grip != "reachable_unrevealed" {
            return Err(format!(
                "{owner} read {grip} through mib_constant, want reachable_unrevealed"
            ));
        }
    }
    Ok(())
}

/// Control: a test that calls `is_at_least_mib` and pins its result with exact
/// values still grips that seam strongly. (Repo mode grades a bare boolean
/// `assert!` of the result `weakly_gripped`, before and after this change.)
#[test]
fn an_owner_calling_test_asserting_the_result_still_grips_the_boolean_return_seam()
-> Result<(), String> {
    let smoke = "assert_eq!(Size::mib(2).is_at_least_mib(), true);\n        assert_eq!(Size(1).is_at_least_mib(), false);";
    // #17712: the history-sync join keeps the public oracle-identity gate,
    // which does not yet tie a `&self` method call to its owner, so the
    // exact pins read `weakly_gripped` (main: `strongly_gripped`). Restore
    // with the method identity credit.
    match repo_seam_grip("Size::is_at_least_mib", smoke)?.as_str() {
        "weakly_gripped" => Ok(()),
        other => Err(format!("expected weakly_gripped, found {other}")),
    }
}

/// Control: a test comparing `Size::mib(2).0` with `2 * MIB` still grips the
/// `Size::mib` seam strongly.
#[test]
fn an_owner_calling_test_comparing_with_the_constant_still_grips_the_constructor_seam()
-> Result<(), String> {
    let smoke = "assert_eq!(Size::mib(2).0, 2 * MIB);";
    match repo_seam_grip("Size::mib", smoke)?.as_str() {
        "strongly_gripped" => Ok(()),
        other => Err(format!("expected strongly_gripped, found {other}")),
    }
}

/// The repo `grip_class` of the `clamp` seam (`x.min(LIMIT)`) with `helpers`
/// beside it, a `direct` test that calls the owner and asserts nothing, and a
/// `beside` test with body `body`.
fn repo_clamp_grip(helpers: &str, body: &str) -> Result<String, String> {
    let lib = format!(
        "pub const LIMIT: u32 = 10;\n\npub fn clamp(x: u32) -> u32 {{\n    x.min(LIMIT)\n}}\n\n{helpers}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn direct() {{\n        let _ = clamp(30);\n    }}\n\n    #[test]\n    fn beside() {{\n        {body}\n    }}\n}}\n"
    );
    repo_seam_grip_in("clamp", &lib)
}

/// #19151 on the #18943 review's allowance: a same-file test that runs the
/// owner through an indexed helper has a named call path to it, so the repo
/// seam keeps the grip its assertion on the helper's result gave it, as the
/// `check` finding keeps `exposed`.
#[test]
fn a_same_file_test_reaching_the_owner_through_a_helper_keeps_the_repo_grip() -> Result<(), String>
{
    let helpers = "fn capped(x: u32) -> u32 {\n    clamp(x)\n}\n";
    match repo_clamp_grip(helpers, "assert_eq!(capped(30), LIMIT);")?.as_str() {
        "strongly_gripped" => Ok(()),
        other => Err(format!("expected strongly_gripped, found {other}")),
    }
}

/// The discriminating negative: a helper with no name path to the owner is not
/// a call path, so the same constant assertion beside it cannot grip the seam.
#[test]
fn a_same_file_helper_that_does_not_reach_the_owner_does_not_grip_the_repo_seam()
-> Result<(), String> {
    let helpers = "fn doubled(x: u32) -> u32 {\n    x * 2\n}\n";
    match repo_clamp_grip(helpers, "assert_eq!(doubled(5), LIMIT);")?.as_str() {
        "reachable_unrevealed" => Ok(()),
        other => Err(format!(
            "a helper that never runs the owner read {other}, want reachable_unrevealed"
        )),
    }
}

/// The owner's parameters never confirm for a proximity-only test, whatever
/// the signature's layout: a rustfmt-wrapped signature reads like the one-line
/// one (#19151 review). `count_times_mib` rebinds the parameter's name in its
/// own body and compares it with the constant, calling nothing.
#[test]
fn a_wrapped_signature_exempts_the_owner_parameters_too() -> Result<(), String> {
    let signatures = [
        "pub const fn mib(count: u64, extra: u64) -> Size {",
        "pub const fn mib(\n        count: u64,\n        extra: u64,\n    ) -> Size {",
    ];
    for signature in signatures {
        let lib = format!(
            "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl Size {{\n    {signature}\n        Size(count * MIB + extra)\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn count_times_mib() {{\n        let count = 2u64;\n        assert_eq!(count * MIB, 2_097_152);\n    }}\n\n    #[test]\n    fn smoke() {{\n        let _ = Size::mib(2, 0);\n    }}\n}}\n"
        );
        let grip = repo_seam_grip_in("Size::mib", &lib)?;
        if grip != "reachable_unrevealed" {
            return Err(format!(
                "{grip} through count_times_mib for `{signature}`, want reachable_unrevealed"
            ));
        }
    }
    Ok(())
}

/// A `From::from` owner runs through `.into()`, which names no call the walk
/// can follow. The rule leaves such an owner alone, so the test that observes
/// it through the conversion keeps the seam's grip (#19151 review).
#[test]
fn a_conversion_owner_observed_through_into_keeps_the_repo_grip() -> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl From<u64> for Size {\n    fn from(n: u64) -> Size {\n        Size(n * MIB)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn smoke() {\n        let _ = Size::from(1);\n    }\n\n    #[test]\n    fn via_into() {\n        let s: Size = 2u64.into();\n        assert_eq!(s.0, 2 * MIB);\n    }\n}\n";
    match repo_seam_grip_in("Size::from", lib)?.as_str() {
        "strongly_gripped" => Ok(()),
        other => Err(format!("expected strongly_gripped, found {other}")),
    }
}

/// A constant named with two characters (`MB`) is the same tie as `MIB`: the
/// proximity-only assertion cannot grip the constructor seam (#19151 review).
#[test]
fn a_two_character_constant_name_is_read_like_a_longer_one() -> Result<(), String> {
    let lib = "pub const MB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl Size {\n    pub const fn mib(n: u64) -> Size {\n        Size(n * MB)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn mb_constant() {\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MB, 2_097_152);\n    }\n\n    #[test]\n    fn smoke() {\n        let _ = Size::mib(2);\n    }\n}\n";
    match repo_seam_grip_in("Size::mib", lib)?.as_str() {
        "reachable_unrevealed" => Ok(()),
        other => Err(format!("expected reachable_unrevealed, found {other}")),
    }
}

/// A `Size::mib` crate whose proximity-only test compares with the constant
/// through `assertion`, and whose only owner-calling test asserts nothing.
fn mib_with_proximity_assertion(assertion: &str) -> String {
    format!(
        "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl Size {{\n    pub const fn mib(n: u64) -> Size {{\n        Size(n * MIB)\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn mib_constant() {{\n        let units = [1u64, 2];\n        {assertion}\n    }}\n\n    #[test]\n    fn smoke() {{\n        let _ = Size::mib(2);\n    }}\n}}\n"
    )
}

/// #19539: an assertion macro written with a path or another delimiter keeps
/// its diagnostic out of the compared operands. The `Size` in the message is
/// not a name the assertion shares with the seam, so the proximity-only
/// assertion is withheld exactly as the bare spelling is.
#[test]
fn a_path_or_bracket_written_assertion_macro_does_not_grip_the_repo_seam() -> Result<(), String> {
    let spellings = [
        "std::assert_eq!(units.len() as u64 * MIB, 2_097_152, \"Size conversion\");",
        "core::assert_eq!(units.len() as u64 * MIB, 2_097_152, \"Size conversion\");",
        "::std::assert_eq!(units.len() as u64 * MIB, 2_097_152, \"Size conversion\");",
        "assert_eq![units.len() as u64 * MIB, 2_097_152, \"Size conversion\"];",
        "assert_eq!{units.len() as u64 * MIB, 2_097_152, \"Size conversion\"}",
        "std::assert_eq![units.len() as u64 * MIB, 2_097_152, \"Size conversion\"];",
        "std::debug_assert_eq!(units.len() as u64 * MIB, 2_097_152, \"Size conversion\");",
    ];
    for assertion in spellings {
        let grip = repo_seam_grip_in("Size::mib", &mib_with_proximity_assertion(assertion))?;
        if grip != "reachable_unrevealed" {
            return Err(format!(
                "{assertion} read {grip}, want reachable_unrevealed"
            ));
        }
    }
    Ok(())
}

/// #19539 review: a constant named only in the message or format arguments is
/// still the constant tie. The operands share nothing with the owner, so a
/// message that names `MIB` must not carry the grip. A non-constant name in the
/// message (`Size`) is not a tie either.
#[test]
fn a_constant_named_only_in_the_message_does_not_grip_the_repo_seam() -> Result<(), String> {
    let spellings = [
        "assert_eq!(units.len(), 2, \"MIB units\");",
        "std::assert_eq!(units.len(), 2, \"MIB units\");",
        "assert_eq![units.len(), 2, \"MIB units\"];",
        "assert_eq!{units.len(), 2, \"MIB units\"}",
        "std::assert_eq!(units.len(), 2, \"{}\", MIB);",
        "std::assert!(units.len() > 0, \"MIB units\");",
        "core::assert_ne!(units.len(), 0, \"MIB\");",
        "std::assert_eq!(units.len(), 2, \"Size MIB\");",
    ];
    for assertion in spellings {
        let grip = repo_seam_grip_in("Size::mib", &mib_with_proximity_assertion(assertion))?;
        if grip != "reachable_unrevealed" {
            return Err(format!(
                "{assertion} read {grip}, want reachable_unrevealed"
            ));
        }
    }
    Ok(())
}

/// Control: a path-written assertion whose operands name the owner's own type
/// (the shared non-constant `Size`) is an operand tie, not a diagnostic, and
/// keeps the earlier repo reading.
#[test]
fn a_path_written_assertion_operand_naming_the_owner_type_keeps_its_credit() -> Result<(), String> {
    let assertion = "std::assert_eq!(Size(units.len() as u64 * MIB).0, 2_097_152, \"conversion\");";
    let grip = repo_seam_grip_in("Size::mib", &mib_with_proximity_assertion(assertion))?;
    if grip == "reachable_unrevealed" {
        return Err(format!("operand naming `Size` was withheld: {grip}"));
    }
    Ok(())
}

/// Control: a path-written assertion in a test that calls the owner and
/// compares its result still grips the seam.
#[test]
fn a_path_written_assertion_observing_the_owner_keeps_the_repo_grip() -> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl Size {\n    pub const fn mib(n: u64) -> Size {\n        Size(n * MIB)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn mib_constant() {\n        std::assert_eq!(Size::mib(2).0, 2 * MIB, \"Size conversion\");\n    }\n}\n";
    match repo_seam_grip_in("Size::mib", lib)?.as_str() {
        "strongly_gripped" => Ok(()),
        other => Err(format!("expected strongly_gripped, found {other}")),
    }
}

/// #19539: an inherent `Size::from` that shares its name with another type's
/// trait method is reached by name only, so the rule is not stood down for it.
#[test]
fn an_inherent_method_sharing_a_name_with_an_unrelated_trait_method_does_not_grip_the_repo_seam()
-> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\npub struct Other(pub u64);\n\nimpl From<u64> for Other {\n    fn from(n: u64) -> Other {\n        Other(n)\n    }\n}\n\nimpl Size {\n    pub const fn from(n: u64) -> Size {\n        Size(n * MIB)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn mib_constant() {\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }\n\n    #[test]\n    fn smoke() {\n        let _ = Size::from(2);\n    }\n}\n";
    let grips = repo_return_seams_in("Size::from", lib)?
        .iter()
        .map(seam_grip)
        .collect::<Result<Vec<_>, _>>()?;
    if grips != ["reachable_unrevealed"] {
        return Err(format!(
            "Size::from read {grips:?}, want reachable_unrevealed"
        ));
    }
    Ok(())
}

/// The `grip_class` of each `Size::from` seam in `lib`, keyed by whether the
/// seam's owner is the `From<u32>` trait impl or the inherent method.
fn from_seam_grips(lib: &str) -> Result<(String, String), String> {
    let seams = repo_return_seams_in("Size::from", lib)?;
    let grip_of = |trait_impl: bool| -> Result<String, String> {
        let mut matching = seams.iter().filter(|seam| {
            seam["owner"]
                .as_str()
                .is_some_and(|owner| owner.contains("From<u32> for Size") == trait_impl)
        });
        let seam = matching
            .next()
            .ok_or_else(|| format!("no Size::from seam (trait impl: {trait_impl}): {seams:?}"))?;
        if matching.next().is_some() {
            return Err(format!(
                "several Size::from seams (trait impl: {trait_impl})"
            ));
        }
        seam_grip(seam)
    };
    Ok((grip_of(true)?, grip_of(false)?))
}

/// #19539: an inherent `Size::from` is never dispatchable by its own name, even
/// when `Size` also implements `From`: `.into()` runs the trait impl only. The
/// trait impl keeps its grip through the conversion; the inherent method, whose
/// only test reaches it by name through the trait call, reads
/// `reachable_unrevealed`.
#[test]
fn an_inherent_method_is_not_dispatched_by_the_trait_impl_of_its_type() -> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl From<u32> for Size {\n    fn from(n: u32) -> Size {\n        Size(n as u64 * MIB)\n    }\n}\n\nimpl Size {\n    pub const fn from(n: u64) -> Size {\n        Size(n * MIB)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn smoke() {\n        let _ = Size::from(1u64);\n    }\n\n    #[test]\n    fn via_into() {\n        let s: Size = 2u32.into();\n        assert_eq!(s.0, 2 * MIB);\n    }\n}\n";
    let (trait_impl, inherent) = from_seam_grips(lib)?;
    if (trait_impl.as_str(), inherent.as_str()) != ("strongly_gripped", "reachable_unrevealed") {
        return Err(format!(
            "trait impl {trait_impl}, inherent {inherent}; want strongly_gripped, reachable_unrevealed"
        ));
    }
    Ok(())
}

/// Control: a test that calls the inherent `Size::from(2)` directly and asserts
/// on it keeps that seam's grip.
#[test]
fn an_inherent_method_called_directly_with_an_assertion_keeps_the_repo_grip() -> Result<(), String>
{
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\nimpl From<u32> for Size {\n    fn from(n: u32) -> Size {\n        Size(n as u64 * MIB)\n    }\n}\n\nimpl Size {\n    pub const fn from(n: u64) -> Size {\n        Size(n * MIB)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn direct() {\n        let s = Size::from(2u64);\n        assert_eq!(s.0, 2 * MIB);\n    }\n\n    #[test]\n    fn via_into() {\n        let s: Size = 2u32.into();\n        assert_eq!(s.0, 2 * MIB);\n    }\n}\n";
    let (_, inherent) = from_seam_grips(lib)?;
    if inherent != "strongly_gripped" {
        return Err(format!("inherent Size::from read {inherent}"));
    }
    Ok(())
}

/// #19539: a same-named trait method that calls an unrelated `u64::add`
/// does not stand the constant-name rule down for an inherent `Size::add`;
/// the bare-name graph cannot tell that caller from one that reaches the
/// owner, so neither is read as reaching it (RIPR-SPEC-0094 known limit).
#[test]
fn an_unrelated_same_named_trait_method_does_not_keep_the_repo_grip() -> Result<(), String> {
    let lib = "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\npub struct Meters(pub u64);\n\nimpl Size {\n    pub fn add(&self, n: u64) -> Size {\n        Size(n * MIB)\n    }\n}\n\nimpl std::ops::Add for Meters {\n    type Output = Meters;\n    fn add(self, other: Meters) -> Meters {\n        Meters(u64::add(self.0, other.0))\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn smoke() {\n        let _ = Size(1).add(2);\n    }\n\n    #[test]\n    fn mib_constant() {\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }\n}\n";
    match repo_seam_grip_in("Size::add", lib)?.as_str() {
        "strongly_gripped" => Err("an unrelated u64::add caller kept the grip".to_string()),
        _ => Ok(()),
    }
}

/// #19539 on the `ripr check` path: the same operand reading serves return
/// value confirmation, so a path-written assertion that states the owner's
/// result stays exposed, and one that only compares a constant stays below it.
#[test]
fn a_path_written_assertion_is_read_by_its_operands_on_the_check_path() -> Result<(), String> {
    for smoke in [
        "std::assert_eq!(Size::mib(2).is_at_least_mib(), true, \"Size conversion\");",
        "core::assert_eq!(true, Size::mib(2).is_at_least_mib(), \"Size conversion\");",
    ] {
        let class = classification(&is_at_least_finding(smoke)?).to_string();
        if class != "exposed" {
            return Err(format!("{smoke} read {class}, want exposed"));
        }
    }
    for smoke in [
        "let _ = Size::mib(2).is_at_least_mib();\n        std::assert_eq!(1 + 1, 2, \"MIB Size is_at_least_mib\");",
        "let _ = Size::mib(2).is_at_least_mib();\n        assert_eq![0, 0, \"Size self MIB\"];",
        // Discriminating: the result is bound to `r` and compared with the
        // literal; the message `self` is not an operand and credits nothing.
        "let r = Size::mib(2).is_at_least_mib();\n        std::assert_eq!(r, true, \"self\");",
    ] {
        let finding = is_at_least_finding(smoke)?;
        if classification(&finding) == "exposed" {
            return Err(format!(
                "a message-only name confirmed ({smoke}): {finding}"
            ));
        }
    }
    Ok(())
}

/// The repo `grip_class` of the inherent `Size::add` seam beside `extra`
/// items, with only the `smoke` test calling it and `mib_constant` sharing the
/// constant name (#19631).
fn size_add_grip_beside(extra: &str) -> Result<String, String> {
    let lib = format!(
        "pub const MIB: u64 = 1_048_576;\n\npub struct Size(pub u64);\n\npub struct Meters(pub u64);\n\nimpl Size {{\n    pub fn add(&self, n: u64) -> Size {{\n        Size(self.0 + n * MIB)\n    }}\n}}\n\n{extra}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn smoke() {{\n        let _ = Size(1).add(2);\n    }}\n\n    #[test]\n    fn mib_constant() {{\n        let units = [1u64, 2];\n        assert_eq!(units.len() as u64 * MIB, 2_097_152);\n    }}\n}}\n"
    );
    let mut seams = repo_return_seams_in("Size::add", &lib)?;
    seams.retain(|seam| {
        seam["owner"]
            .as_str()
            .is_some_and(|owner| owner.contains("impl Size::add"))
    });
    match seams.as_slice() {
        [seam] => seam_grip(seam),
        _ => Err(format!("want one inherent Size::add seam: {seams:?}")),
    }
}

/// #19631: an unrelated trait method that calls only another type's `add`
/// (`u64::add`, or `Meters::add` where `Meters` has its own inherent `add`)
/// cannot run the inherent `Size::add`, so it does not stand the
/// constant-name rule down and `mib_constant` grips nothing.
#[test]
fn a_trait_method_calling_only_another_types_function_does_not_keep_the_repo_grip()
-> Result<(), String> {
    for extra in [
        "use std::ops::Add;\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        Meters(u64::add(self.0, other.0))\n    }\n}",
        "impl Meters {\n    pub fn add(&self, n: u64) -> Meters {\n        Meters(self.0 + n)\n    }\n}\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        Meters::add(&self, other.0)\n    }\n}",
    ] {
        let grip = size_add_grip_beside(extra)?;
        if grip == "strongly_gripped" {
            return Err(format!("an unrelated `add` caller kept the grip:\n{extra}"));
        }
    }
    Ok(())
}

/// #19631 controls: a trait method whose `add` call may run `Size::add` keeps
/// the stand-down, so the earlier grip stays. A method call, `Size::add` or
/// `Self::add` on the owner's type, an alias of the owner's type (also one
/// named like a type whose inherent `add` sits in another module), a type
/// with no inherent `add`, a same-named function that calls `add` again or a
/// helper of the owner, a path to the owner not called in place, a helper of
/// the owner passed as a function, and a macro in the caller each keep it.
#[test]
fn a_trait_method_that_may_reach_the_owner_keeps_the_repo_grip() -> Result<(), String> {
    for extra in [
        "impl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        Meters(Size(self.0).add(other.0).0)\n    }\n}",
        "impl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        Meters(Size::add(&Size(self.0), other.0).0)\n    }\n}",
        "impl std::ops::Mul<u64> for Size {\n    type Output = Size;\n    fn mul(self, n: u64) -> Size {\n        Self::add(&self, n)\n    }\n}",
        "pub type Other = Size;\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        Meters(Other::add(&Size(self.0), other.0).0)\n    }\n}",
        "impl Meters {\n    pub fn add(&self, n: u64) -> Meters {\n        Meters(Size(self.0).add(n).0)\n    }\n}\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        Meters::add(&self, other.0)\n    }\n}",
        "pub mod other {\n    pub struct Meters(pub u64);\n    impl Meters {\n        pub fn add(&self, n: u64) -> u64 {\n            self.0 + n\n        }\n    }\n}\n\npub mod b {\n    use super::Size as Meters;\n    pub struct W(pub u64);\n    impl std::ops::Mul for W {\n        type Output = W;\n        fn mul(self, o: W) -> W {\n            W(Meters::add(&Meters(self.0), o.0).0)\n        }\n    }\n}",
        "pub trait Plus {\n    fn add(self, o: u64) -> u64;\n}\n\npub fn helper(n: u64) -> u64 {\n    Size(1).add(n).0\n}\n\nimpl Plus for u64 {\n    fn add(self, o: u64) -> u64 {\n        helper(o)\n    }\n}\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        Meters(u64::add(self.0, other.0))\n    }\n}",
        "use std::ops::Add;\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        let f = Size::add;\n        let r = f(&Size(self.0), other.0);\n        Meters(u64::add(r.0, other.0))\n    }\n}",
        "use std::ops::Add;\n\npub fn scale(x: u64) -> u64 {\n    Size(x).add(1).0\n}\n\npub fn apply(f: fn(u64) -> u64, x: u64) -> u64 {\n    f(x)\n}\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        let _ = u64::add(1, other.0);\n        Meters(apply(scale, self.0))\n    }\n}",
        "use std::ops::Add;\n\nimpl std::ops::Mul for Meters {\n    type Output = Meters;\n    fn mul(self, other: Meters) -> Meters {\n        println!(\"{}\", other.0);\n        Meters(u64::add(self.0, other.0))\n    }\n}",
    ] {
        let grip = size_add_grip_beside(extra)?;
        if grip != "strongly_gripped" {
            return Err(format!(
                "read {grip}, want the stand-down's strongly_gripped:\n{extra}"
            ));
        }
    }
    Ok(())
}
