//! Public-API controls for an exact pin through a same-file integer helper
//! (#19142, RIPR-SPEC-0197 "Through a same-file integer helper").
//!
//! `assert_eq!(inc(weight(4)), 13)` is red on the old `input * 2` and green on
//! the new `input * 3`. The owner pin reads a bare owner call only, so the
//! helper used to leave it `weakly_exposed`. The pin now reads through exactly
//! one uniquely resolved, closed-subset integer helper, and only where the
//! helper tells the two versions' values apart and the literal is one of the
//! two helper results. Every row asserts the class of the single finding on
//! the changed line, so a malformed fixture fails instead of passing silently.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Row {
    name: &'static str,
    /// The owner's integer type, for its parameter and return.
    ty: &'static str,
    old_tail: &'static str,
    new_tail: &'static str,
    /// Items after the owner, outside the test module.
    top: &'static str,
    /// Items inside the test module, before the test.
    module: &'static str,
    /// The test body.
    body: &'static str,
    expected: ExposureClass,
}

const INC: &str = "fn inc(x: i32) -> i32 { x + 1 }";

fn row(name: &'static str, module: &'static str, body: &'static str, class: ExposureClass) -> Row {
    Row {
        name,
        ty: "i32",
        old_tail: "input * 2",
        new_tail: "input * 3",
        top: "",
        module,
        body,
        expected: class,
    }
}

fn source(row: &Row, tail: &str) -> String {
    format!(
        "pub fn weight(input: {ty}) -> {ty} {{
    {tail}
}}
{top}
#[cfg(test)]
mod tests {{
    use super::*;
    {module}

    #[test]
    fn t() {{
        {body}
    }}
}}
",
        ty = row.ty,
        top = row.top,
        module = row.module,
        body = row.body,
    )
}

fn diff(row: &Row) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn weight(input: {ty}) -> {ty} {{
-    {old}
+    {new}
 }}
",
        ty = row.ty,
        old = row.old_tail,
        new = row.new_tail,
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-owner-pin-helper-wrapped-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"helper-wrapped\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class of the one return-value finding on the changed line 2.
fn class_of(row: &Row) -> Result<ExposureClass, String> {
    let findings = TempRepo::create(&source(row, row.new_tail), &diff(row))?.findings()?;
    let mut on_line = findings.iter().filter(|finding| {
        finding.probe.location.line == 2 && finding.probe.family == ProbeFamily::ReturnValue
    });
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "{}: premise: exactly one return-value finding on line 2, got {other:?} in {findings:?}",
            row.name
        )),
    }
}

fn check(rows: Vec<Row>) -> Result<(), String> {
    let mut failures = Vec::new();
    for row in &rows {
        let class = class_of(row)?;
        if class != row.expected {
            failures.push(format!(
                "{}: expected {:?}, got {class:?}",
                row.name, row.expected
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn a_pin_through_a_same_file_integer_helper_exposes_the_owner_change() -> Result<(), String> {
    use ExposureClass::{Exposed, WeaklyExposed};
    let helper = |name, module, body| row(name, module, body, Exposed);
    check(vec![
        helper(
            "issue_example",
            "fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        helper(
            "reversed_operands",
            "fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(13, inc(weight(4)));",
        ),
        // The bare call reads `exposed` on either version's value, so the
        // helper read mirrors it: the pin passes on one version, fails on the
        // other.
        helper(
            "old_version_value",
            "fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 9);",
        ),
        helper(
            "guard_helper",
            "fn cap(x: i32) -> i32 { if x > 100 { return 100; } x - 1 }",
            "assert_eq!(cap(weight(4)), 11);",
        ),
        // Premise: the same shape with the bare call is `exposed` today.
        helper("bare_call_premise", INC, "assert_eq!(weight(4), 12);"),
        // The helper is read only for the pin it carries: the old, unpinned
        // reading of the same helper and input stays weak.
        row(
            "wrong_literal_neither_version",
            INC,
            "assert_eq!(inc(weight(4)), 99);",
            WeaklyExposed,
        ),
    ])
}

#[test]
fn a_helper_that_cannot_carry_the_pin_keeps_the_weak_reading() -> Result<(), String> {
    use ExposureClass::WeaklyExposed as Weak;
    let weak = |name, module, body| row(name, module, body, Weak);
    let mut rows = vec![
        // The owner is 0 on both versions, so the helper sees one input.
        weak("absorbing_input", INC, "assert_eq!(inc(weight(0)), 1);"),
        weak(
            "constant_helper",
            "fn k(_x: i32) -> i32 { 13 }",
            "assert_eq!(k(weight(4)), 13);",
        ),
        // 8 and 12 both collapse.
        weak(
            "dividing_helper",
            "fn half(x: i32) -> i32 { x / 100 }",
            "assert_eq!(half(weight(4)), 0);",
        ),
        weak(
            "modulo_helper",
            "fn par(x: i32) -> i32 { x % 4 }",
            "assert_eq!(par(weight(4)), 0);",
        ),
        weak(
            "method_in_helper",
            "fn sat(x: i32) -> i32 { x.min(5) }",
            "assert_eq!(sat(weight(4)), 5);",
        ),
        weak(
            "panicking_helper",
            "fn inc(x: i32) -> i32 { assert!(x > 0); x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "looping_helper",
            "fn inc(x: i32) -> i32 { let mut y = x; while y < 0 { y += 1; } y + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "helper_calling_the_owner",
            "fn inc(x: i32) -> i32 { weight(x) + 1 }",
            "assert_eq!(inc(weight(4)), 37);",
        ),
        weak(
            "closure_shadows_helper",
            INC,
            "let inc = |x: i32| x + 100; assert_eq!(inc(weight(4)), 112);",
        ),
        weak(
            "nested_fn_shadows_helper",
            INC,
            "fn inc(x: i32) -> i32 { x + 100 } assert_eq!(inc(weight(4)), 112);",
        ),
        weak(
            "helper_passed_as_a_value",
            INC,
            "let f = inc; assert_eq!(inc(weight(4)), 13); let _ = f;",
        ),
        weak(
            "generic_helper",
            "fn inc<T: std::ops::Add<Output = T> + From<u8>>(x: T) -> T { x + T::from(1) }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "two_argument_helper",
            "fn add(x: i32, y: i32) -> i32 { x + y }",
            "assert_eq!(add(weight(4), 1), 13);",
        ),
        weak(
            "method_on_the_owner_call",
            "trait Inc { fn inc(self) -> i32; } impl Inc for i32 { fn inc(self) -> i32 { self + 1 } }",
            "assert_eq!(weight(4).inc(), 13);",
        ),
        weak(
            "nested_helper_calls",
            INC,
            "assert_eq!(inc(inc(weight(4))), 14);",
        ),
        weak("boolean_assert_form", INC, "assert!(inc(weight(4)) == 13);"),
        weak(
            "two_cfg_arms_of_one_helper",
            "#[cfg(not(test))] fn inc(x: i32) -> i32 { x + 100 }\n    #[cfg(test)] fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "cfg_gated_single_helper",
            "#[cfg(all())] fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        // The one `inc` is another module's, imported by name: the helper is
        // not in the test's own module, so no credit.
        weak(
            "helper_imported_from_another_module",
            "mod other { pub fn inc(x: i32) -> i32 { x + 100 } } use other::inc;",
            "assert_eq!(inc(weight(4)), 112);",
        ),
        weak(
            "wrapper_of_another_return_type",
            "fn wide(x: i32) -> i64 { 1 }",
            "assert_eq!(wide(weight(4)), 1);",
        ),
    ];
    // The one `inc` is the parent's, reached through the test module's glob.
    rows.push(Row {
        top: "fn inc(x: i32) -> i32 { x + 1 }",
        ..weak(
            "helper_in_the_parent_module",
            "",
            "assert_eq!(inc(weight(4)), 13);",
        )
    });
    // An explicit import beats the glob of the parent's helper.
    rows.push(Row {
        top: "pub mod other { pub fn inc(x: i32) -> i32 { x + 100 } }\nfn inc(x: i32) -> i32 { x + 1 }",
        ..weak(
            "explicit_import_beats_parent_helper",
            "use crate::other::inc;",
            "assert_eq!(inc(weight(4)), 112);",
        )
    });
    // The file narrows `u32`, so a fold in the built-in range is unsound.
    rows.push(Row {
        ty: "u32",
        old_tail: "input * 2",
        new_tail: "input * 3",
        top: "type u32 = u8;\nfn bump(x: u32) -> u32 { x + 1 }",
        ..weak(
            "narrowed_integer_alias",
            "",
            "assert_eq!(bump(weight(100)), 301);",
        )
    });
    // Overflow on the new version only: the fold refuses it.
    rows.push(Row {
        ty: "u8",
        top: "fn bump(x: u8) -> u8 { x + 1 }",
        ..weak(
            "overflow_on_one_version",
            "",
            "assert_eq!(bump(weight(100)), 201);",
        )
    });
    check(rows)
}

/// Reviewer shapes that must never read `exposed`: another assertion of the
/// same test can contradict the pin, and a helper that does not compile or may
/// be compiled out is not the function the fold read. Each row keeps the
/// parent's reading.
#[test]
fn a_second_mention_or_an_unreadable_helper_signature_never_reads_exposed() -> Result<(), String> {
    use ExposureClass::{ReachableUnrevealed, WeaklyExposed as Weak};
    let weak = |name, module, body| row(name, module, body, Weak);
    let mut rows = vec![
        // Another assertion of the same test mentions the helper and owner.
        weak(
            "second_assertion_other_input",
            INC,
            "assert_eq!(inc(weight(4)), 13); assert_eq!(inc(weight(5)), 99);",
        ),
        weak(
            "second_assertion_contradicts_old",
            INC,
            "assert_eq!(inc(weight(4)), 13); assert_eq!(inc(weight(4)), 10);",
        ),
        weak(
            "second_assertion_contradicts_old_again",
            INC,
            "assert_eq!(inc(weight(4)), 13); assert_eq!(inc(weight(4)), 9);",
        ),
        weak(
            "second_assertion_assert_ne",
            INC,
            "assert_eq!(inc(weight(4)), 13); assert_ne!(inc(weight(4)), 13);",
        ),
        weak(
            "first_assertion_wrong_second_right",
            INC,
            "assert_eq!(inc(weight(4)), 99); assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "owner_mentioned_again_by_a_let",
            INC,
            "assert_eq!(inc(weight(4)), 13); let _ = weight(5);",
        ),
        weak(
            "helper_mentioned_again_by_a_let",
            INC,
            "assert_eq!(inc(weight(4)), 13); let _ = inc(7);",
        ),
        // Helper signature.
        weak(
            "helper_i64_for_an_i32_owner",
            "fn inc(x: i64) -> i64 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "helper_u32_for_an_i32_owner",
            "fn inc(x: u32) -> u32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "unsafe_helper",
            "unsafe fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "async_helper",
            "async fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        // Attributes the line scan cannot see.
        weak(
            "two_attributes_on_one_line",
            "#[inline] #[cfg(any())] fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "cfg_then_doc_comment_then_fn",
            "#[cfg(not(test))]\n    /// doc\n    fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        weak(
            "cfg_then_multiline_allow_then_fn",
            "#[cfg(not(test))]\n    #[allow(\n        dead_code\n    )]\n    fn inc(x: i32) -> i32 { x + 1 }",
            "assert_eq!(inc(weight(4)), 13);",
        ),
        // Only `assert_eq!` is read through the helper.
        row(
            "debug_assert_eq_keeps_the_parent_reading",
            INC,
            "debug_assert_eq!(inc(weight(4)), 13);",
            ReachableUnrevealed,
        ),
    ];
    // The owner's two versions disagree with the helper's parameter type.
    rows.push(Row {
        ty: "u32",
        top: "fn inc(x: u64) -> u32 { 1 }",
        ..weak(
            "helper_parameter_wider_than_the_owner_return",
            "",
            "assert_eq!(inc(weight(4)), 1);",
        )
    });
    check(rows)
}
