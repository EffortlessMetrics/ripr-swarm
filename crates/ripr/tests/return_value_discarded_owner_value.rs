//! Public-API controls for a `return_value` assertion that shares a name with
//! the changed expression but not the owner call's value (#17327).
//!
//! The owner is `pub fn bumped(&self) -> u64 { self.major + 1 }`, changed
//! from `self.major`. The token `major` names the receiver's field, an input
//! of the owner. Each case is the whole body of the one test in the crate and
//! calls the owner directly. A body that drops the call's value and asserts
//! on `v.major`, or on a local it named `major`, passes for either version, so
//! the finding must not read `exposed`; a body whose compared operand carries
//! the call's value keeps `exposed`. Every case writes a small crate and
//! reads the finding through `check_workspace`.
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
            "ripr-return-value-discarded-{}-{}",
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
    let lib = format!(
        "pub struct Version {{\n    pub major: u64,\n    pub minor: u64,\n}}\n\nimpl Version {{\n    pub fn bumped(&self) -> u64 {{\n        self.major + 1\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        let v = Version {{ major: 1, minor: 2 }};\n        {body}\n    }}\n}}\n"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -8,1 +8,1 @@\n-        self.major\n+        self.major + 1\n";
    return_value_finding_in(&lib, diff)
}

/// The `return_value` finding for `diff` over a one-file crate whose
/// `src/lib.rs` is `lib`.
fn return_value_finding_in(lib: &str, diff: &str) -> Result<Value, String> {
    finding_in(lib, diff, "return_value")
}

/// The `family` finding for `diff` over a one-file crate whose
/// `src/lib.rs` is `lib`.
fn finding_in(lib: &str, diff: &str, family: &str) -> Result<Value, String> {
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

#[test]
fn a_shared_name_beside_a_discarded_owner_value_is_not_exposed() -> Result<(), String> {
    let cases = [
        // The audit's row: the value is dropped, the receiver's field is read.
        "let _ = v.bumped();\n        assert_eq!(v.major, 1);",
        // The audit's variant: a local that happens to be called `major`.
        "let _ = v.bumped();\n        let major = 1;\n        assert_eq!(major, 1);",
        // A statement call drops the value the same way.
        "v.bumped();\n        assert_eq!(v.major, 1);",
        // A path call spelled through the type.
        "let _ = Version::bumped(&v);\n        assert_eq!(v.major, 1);",
        // A local named like the owner is not a call of it (review on #17386).
        "let _ = v.bumped();\n        let bumped = 1;\n        assert_eq!(v.major, bumped);",
        // A same-named function of another type is not the owner.
        "struct Other;\n        impl Other {\n            fn bumped(x: u64) -> u64 {\n                x\n            }\n        }\n        let _ = v.bumped();\n        assert_eq!(Other::bumped(v.major), 1);",
        // The value is stored only after the assertion ran.
        "let mut major = Vec::new();\n        assert_eq!(major.len() as u64 + v.major, 1);\n        major.push(v.bumped());",
        // A closure parameter of a closure nothing feeds holds no owner value.
        "let _ = v.bumped();\n        let _check = |major: u64| assert_eq!(major, 2);\n        assert_eq!(v.major, 1);",
    ];
    for body in cases {
        let finding = return_value_finding(body)?;
        let class = classification(&finding);
        if class == "exposed" {
            return Err(format!(
                "a body that drops the owner's value read exposed ({}): {body}",
                related_oracle(&finding)
            ));
        }
        if class != "weakly_exposed" {
            return Err(format!(
                "expected weakly_exposed for {body}, found {class}: {finding}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_shared_name_that_carries_the_owner_value_stays_exposed() -> Result<(), String> {
    let cases = [
        // The owner's value is bound to a local that shares the token.
        "let major = v.bumped();\n        assert_eq!(major, 2);",
        // A macro operand reads the bound value (#5397 wildcard fixtures).
        "let major = v.bumped();\n        assert!(matches!(major, 2));",
        // A loop binding is not followed, so it keeps the token reading.
        "for major in [v.bumped()] {\n            assert_eq!(major, 2);\n        }",
        // A method call stores the value in its receiver (review on #17386).
        "let mut major = Vec::new();\n        major.push(v.bumped());\n        assert_eq!(major, vec![2]);",
        // A `&mut` argument receives the value through a helper.
        "fn record(out: &mut Vec<u64>, x: u64) {\n            out.push(x);\n        }\n        let mut major = Vec::new();\n        record(&mut major, v.bumped());\n        assert_eq!(major, vec![2]);",
        // A field assignment stores the value in the record.
        "let mut r = Version { major: 0, minor: 0 };\n        r.major = v.bumped();\n        assert_eq!(r.major, 2);",
        // A dropped call beside an assertion that carries a later call.
        "let _ = v.bumped();\n        assert_eq!(v.major, 1);\n        let major = v.bumped();\n        assert_eq!(major, 2);",
    ];
    for body in cases {
        let finding = return_value_finding(body)?;
        let class = classification(&finding);
        if class != "exposed" {
            return Err(format!(
                "expected exposed for {body}, found {class} ({}): {finding}",
                related_oracle(&finding)
            ));
        }
    }
    Ok(())
}

#[test]
fn an_unrelated_field_beside_a_discarded_owner_value_keeps_its_verdict() -> Result<(), String> {
    // The audit's control: no shared token, so nothing changes.
    let finding = return_value_finding("let _ = v.bumped();\n        assert_eq!(v.minor, 2);")?;
    match classification(&finding) {
        "weakly_exposed" => Ok(()),
        other => Err(format!("expected weakly_exposed, found {other}: {finding}")),
    }
}

/// The agent-loop rerun's row (#17327, bytesize): the shared name is the
/// **type** the changed tail constructs. The owner is
/// `pub fn kb(n: u64) -> Self { Size(n.wrapping_mul(1000)) }`, changed from
/// `saturating_mul`; `body` is the whole body of the one test.
fn type_name_finding(body: &str) -> Result<Value, String> {
    let lib = format!(
        "pub struct Size(pub u64);\n\nimpl Size {{\n    pub fn kb(n: u64) -> Self {{\n        Size(n.wrapping_mul(1000))\n    }}\n\n    pub fn mb(n: u64) -> Self {{\n        Size(n * 1_000_000)\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,1 +5,1 @@\n-        Size(n.saturating_mul(1000))\n+        Size(n.wrapping_mul(1000))\n";
    return_value_finding_in(&lib, diff)
}

#[test]
fn a_shared_type_name_beside_a_discarded_owner_value_is_not_exposed() -> Result<(), String> {
    let cases = [
        // The rerun's row: `Size` in another constructor's path is the only
        // thing the assertion shares with `Size(n.wrapping_mul(1000))`.
        "let _ = Size::kb(1);\n        assert_eq!(Size::mb(5).0, 5_000_000);",
        // A statement call drops the value the same way.
        "Size::kb(1);\n        assert_eq!(Size::mb(5).0, 5_000_000);",
        // A bound value the assertion never reads.
        "let _s = Size::kb(1);\n        assert_eq!(Size::mb(5).0, 5_000_000);",
        // The assertion builds the type itself.
        "let _ = Size::kb(1);\n        assert_eq!(Size(5).0, 5);",
        // Another local of the same type is not the owner's value.
        "let _a = Size::kb(1);\n        let b = Size::mb(5);\n        assert_eq!(b.0, 5_000_000);",
    ];
    for body in cases {
        let finding = type_name_finding(body)?;
        let class = classification(&finding);
        if class != "weakly_exposed" {
            return Err(format!(
                "expected weakly_exposed for {body}, found {class} ({}): {finding}",
                related_oracle(&finding)
            ));
        }
    }
    Ok(())
}

#[test]
fn a_shared_type_name_on_the_owner_value_stays_exposed() -> Result<(), String> {
    let cases = [
        // The owner call is the compared operand.
        "assert_eq!(Size::kb(18446744073709552).0, u64::MAX);",
        // A dropped call beside an assertion that carries a later call.
        "let _ = Size::kb(1);\n        assert_eq!(Size::mb(5).0, 5_000_000);\n        assert_eq!(Size::kb(2).0, 2000);",
    ];
    for body in cases {
        let finding = type_name_finding(body)?;
        let class = classification(&finding);
        if class != "exposed" {
            return Err(format!(
                "expected exposed for {body}, found {class} ({}): {finding}",
                related_oracle(&finding)
            ));
        }
    }
    Ok(())
}

#[test]
fn an_update_base_that_computes_a_kept_field_keeps_its_return_value_credit() -> Result<(), String> {
    // #18879 review: the outer update overrides `lift`, but its base copies
    // the owner's `lift` into `x`, which the assertion reads. The base is not
    // cut. The `field_construction` finding reads `weakly_exposed` here on
    // main already, for a reason this rule does not own.
    let body = "let p = origin_shift(3);\n        assert_eq!(Point { lift: 0, ..Point { x: p.lift, ..p } }.x, 1);";
    let [_, return_value] = struct_update_findings(body)?;
    match classification(&return_value) {
        "exposed" => Ok(()),
        other => Err(format!(
            "expected exposed for {body}, found {other}: {return_value}"
        )),
    }
}

#[test]
fn a_method_call_base_that_may_move_the_changed_field_stays_exposed() -> Result<(), String> {
    // #18879 review: the update overrides `lift`, but its base is a method
    // that moves the owner's `lift` into `x`, which the assertion reads. Only
    // a local, a literal-argument owner call or a `.clone()` is cut. As in
    // the computed-base case above, the `field_construction` finding reads
    // `weakly_exposed` for a reason this rule does not own.
    let items = "\nimpl Point {\n    pub fn copy_lift_to_x(self) -> Point {\n        Point { x: self.lift, ..self }\n    }\n}\n";
    let body = "let p = origin_shift(3);\n        assert_eq!(Point { lift: 0, ..p.copy_lift_to_x() }.x, 1);";
    let [_, return_value] = struct_update_findings_beside(body, items)?;
    match classification(&return_value) {
        "exposed" => Ok(()),
        other => Err(format!(
            "expected exposed for {body}, found {other} ({}): {return_value}",
            related_oracle(&return_value)
        )),
    }
}

/// #18807: the owner returns `Point { x: dx, lift: 1 }`, changed from
/// `lift: 0`, so the change has a `field_construction` and a `return_value`
/// finding. `body` is the whole body of the one test.
fn struct_update_findings(body: &str) -> Result<[Value; 2], String> {
    struct_update_findings_beside(body, "")
}

/// [`struct_update_findings`] with `items` placed after the owner.
fn struct_update_findings_beside(body: &str, items: &str) -> Result<[Value; 2], String> {
    let lib = format!(
        "#[derive(Debug, PartialEq, Clone, Copy)]\npub struct Point {{\n    pub x: i32,\n    pub lift: i32,\n}}\n\npub fn origin_shift(dx: i32) -> Point {{\n    Point {{ x: dx, lift: 1 }}\n}}\n{items}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -8,1 +8,1 @@\n-    Point { x: dx, lift: 0 }\n+    Point { x: dx, lift: 1 }\n";
    Ok([
        finding_in(&lib, diff, "field_construction")?,
        finding_in(&lib, diff, "return_value")?,
    ])
}

#[test]
fn a_struct_update_that_sets_the_changed_field_is_not_exposed() -> Result<(), String> {
    let cases = [
        // The issue's rows: the update replaces `lift` before any read, and
        // the closure's `p` is its parameter, not the test's local.
        "let p = origin_shift(3);\n        assert_eq!((|p: Point| p.lift)(Point { lift: 1, ..p }), 1);",
        "let p = origin_shift(3);\n        assert_eq!(Point { lift: 1, ..p }.lift, 1);",
        // The owner call itself as the update's base, and a clone of the
        // local.
        "let p = origin_shift(3);\n        assert_eq!(Point { lift: 1, ..p.clone() }.lift, 1);",
        "assert_eq!(Point { lift: 1, ..origin_shift(3) }.lift, 1);",
        // Compared whole: the updated record carries the test's `lift`.
        "let p = origin_shift(3);\n        assert_eq!(Point { lift: 1, ..p }, Point { x: 3, lift: 1 });",
        // A record the test built, beside a held but unread owner value.
        "let p = origin_shift(3);\n        assert_eq!(Point { x: 3, lift: 1 }.x, 3);\n        let _ = p;",
    ];
    for body in cases {
        for finding in struct_update_findings(body)? {
            let class = classification(&finding);
            if class != "weakly_exposed" {
                return Err(format!(
                    "expected weakly_exposed for {body}, found {class} ({}): {finding}",
                    related_oracle(&finding)
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_read_that_carries_the_changed_field_stays_exposed() -> Result<(), String> {
    let cases = [
        // The closure's argument is the owner's value.
        "let p = origin_shift(3);\n        assert_eq!((|p: Point| p.lift)(p), 1);",
        // A closure that captures the local reads it.
        "let p = origin_shift(3);\n        assert_eq!((|| p.lift)(), 1);",
        // Beside the updated record, the operand still reads `p.lift`.
        "let p = origin_shift(3);\n        assert_eq!(Point { lift: 0, ..p }.lift + p.lift, 1);",
        "let p = origin_shift(3);\n        assert_eq!(p.lift, 1);",
        // A spread base that keeps the changed field (#18879 review): the
        // closure's argument still carries the owner's `lift`.
        "let p = origin_shift(3);\n        assert_eq!((|p: Point| p.lift)(Point { x: 0, ..p }), 1);",
    ];
    for body in cases {
        for finding in struct_update_findings(body)? {
            let class = classification(&finding);
            if class != "exposed" {
                return Err(format!(
                    "expected exposed for {body}, found {class} ({}): {finding}",
                    related_oracle(&finding)
                ));
            }
        }
    }
    Ok(())
}
