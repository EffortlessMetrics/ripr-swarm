//! #19069: owner-call shapes that read `exposed` although the real test passes
//! on the old and the new owner (RIPR-SPEC-0197, the #8659 same-value fold).
//! Case C: a second owner call whose value is discarded is not the separating
//! call. Case A: a nested owner call folds inner then outer. Case B: a float
//! zero input. A call whose value really reaches an assertion stays `exposed`.

use ripr::{CheckInput, CheckOutput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const CHANGED_LINE: usize = 2;

/// An owner definition and its pre-edit line, with the post-edit line.
struct Owner {
    signature: &'static str,
    old_line: &'static str,
    new_line: &'static str,
    expression: &'static str,
    /// Items placed after the owner at module level (a type alias).
    trailer: &'static str,
    /// Items placed at the top of the test module beside the test (a helper).
    module_items: &'static str,
}

const INT: Owner = Owner {
    signature: "pub fn weight(input: i32) -> i32",
    old_line: "    input * 2",
    new_line: "    input * 3",
    expression: "input * 3",
    trailer: "",
    module_items: "",
};

const FLOAT: Owner = Owner {
    signature: "pub fn weight(x: f64) -> f64",
    old_line: "    x * 2.0",
    new_line: "    x * 3.0",
    expression: "x * 3.0",
    trailer: "",
    module_items: "",
};

const ALIAS: Owner = Owner {
    signature: "pub fn weight(input: N) -> N",
    old_line: "    input * 2",
    new_line: "    input * 3",
    expression: "input * 3",
    trailer: "pub type N = i32;",
    module_items: "",
};

const STD_PRIMITIVE: Owner = Owner {
    signature: "pub fn weight(input: std::primitive::i32) -> std::primitive::i32",
    old_line: "    input * 2",
    new_line: "    input * 3",
    expression: "input * 3",
    trailer: "",
    module_items: "",
};

const CORE_PRIMITIVE: Owner = Owner {
    signature: "pub fn weight(input: core::primitive::i32) -> core::primitive::i32",
    old_line: "    input * 2",
    new_line: "    input * 3",
    expression: "input * 3",
    trailer: "",
    module_items: "",
};

const WITH_INC: Owner = Owner {
    signature: "pub fn weight(input: i32) -> i32",
    old_line: "    input * 2",
    new_line: "    input * 3",
    expression: "input * 3",
    trailer: "",
    module_items: "    use super::*;\n\n    fn inc(x: i32) -> i32 {\n        x + 1\n    }\n",
};

const COUNT_ZEROS: Owner = Owner {
    signature: "pub fn count_zeros(input: u32) -> u32",
    old_line: "    input * 2",
    new_line: "    input * 3",
    expression: "input * 3",
    trailer: "",
    module_items: "    use super::*;\n",
};

const BYTE_ALIAS: Owner = Owner {
    signature: "pub fn weight(input: B) -> B",
    old_line: "    input * 2",
    new_line: "    input * 3",
    expression: "input * 3",
    trailer: "pub type B = u8;",
    module_items: "",
};

fn library(owner: &Owner, test_body: &str) -> String {
    format!(
        "{} {{\n{}\n}}\n{}\n#[cfg(test)]\nmod tests {{\n{}    #[test]\n    fn holds_weight() {{\n{test_body}\n    }}\n}}\n",
        owner.signature, owner.new_line, owner.trailer, owner.module_items
    )
}

fn diff(owner: &Owner, source: &str) -> String {
    let mut body = String::new();
    for (index, line) in source.lines().enumerate() {
        if index + 1 == CHANGED_LINE {
            body.push_str(&format!("-{}\n+{line}\n", owner.old_line));
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{body}",
        count = source.lines().count()
    )
}

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the one finding on the changed line, after asserting the
/// fixture produced it from the intended expression.
fn class_of_owner(owner: &Owner, test_body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-owner-call-separation-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = TempRepo(root.clone());
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"owner-call-separation\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    let source = library(owner, test_body);
    std::fs::write(root.join("src/lib.rs"), &source).map_err(|error| error.to_string())?;
    std::fs::write(root.join("diff.patch"), diff(owner, &source))
        .map_err(|error| error.to_string())?;
    let output: CheckOutput = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    drop(repo);
    let observed = || {
        output
            .findings
            .iter()
            .map(|finding| {
                format!(
                    "{}:{}:{}",
                    finding.probe.location.line,
                    finding.class.as_str(),
                    finding.probe.expression
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let on_line: Vec<_> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == CHANGED_LINE)
        .collect();
    let [finding] = on_line.as_slice() else {
        return Err(format!(
            "expected one finding on line {CHANGED_LINE}; observed {}",
            observed()
        ));
    };
    if !finding.probe.expression.contains(owner.expression) {
        return Err(format!(
            "finding is not the changed expression: {}",
            observed()
        ));
    }
    Ok(finding.class.clone())
}

fn assert_class(test_body: &str, expected: ExposureClass) -> Result<(), String> {
    assert_class_of(&INT, test_body, expected)
}

fn assert_class_of(owner: &Owner, test_body: &str, expected: ExposureClass) -> Result<(), String> {
    let class = class_of_owner(owner, test_body)?;
    if class == expected {
        Ok(())
    } else {
        Err(format!(
            "`{}` read {}, expected {}",
            test_body.trim(),
            class.as_str(),
            expected.as_str()
        ))
    }
}

fn assert_float_class(test_body: &str, expected: ExposureClass) -> Result<(), String> {
    let class = class_of_owner(&FLOAT, test_body)?;
    if class == expected {
        Ok(())
    } else {
        Err(format!(
            "float `{}` read {}, expected {}",
            test_body.trim(),
            class.as_str(),
            expected.as_str()
        ))
    }
}

const BARE_ZERO: &str = "        assert_eq!(crate::weight(0), 0);";

#[test]
fn bare_call_at_absorbing_input_is_weakly_exposed() -> Result<(), String> {
    assert_class(BARE_ZERO, ExposureClass::WeaklyExposed)
}

// ---- Case C: a second owner call whose value never reaches an assertion ----

#[test]
fn issue_case_c_discarded_underscore_binding_reads_weak() -> Result<(), String> {
    assert_class(
        "        let _u = crate::weight(4);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn case_c_wildcard_binding_reads_weak() -> Result<(), String> {
    assert_class(
        "        let _ = crate::weight(4);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn case_c_expression_statement_reads_weak() -> Result<(), String> {
    assert_class(
        "        crate::weight(4);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn case_c_discarded_call_after_the_assertion_reads_weak() -> Result<(), String> {
    assert_class(
        "        assert_eq!(crate::weight(0), 0);\n        let _u = crate::weight(4);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn case_c_bound_and_asserted_stays_exposed() -> Result<(), String> {
    assert_class(
        "        let u = crate::weight(4);\n        assert_eq!(u, 12);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_c_bound_and_asserted_beside_absorbing_call_stays_exposed() -> Result<(), String> {
    assert_class(
        "        let u = crate::weight(4);\n        assert_eq!(u, 12);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_c_separating_assertion_beside_absorbing_assertion_stays_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(crate::weight(4), 12);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_c_value_passed_to_helper_stays_exposed() -> Result<(), String> {
    assert_class(
        "        check(crate::weight(4));\n        assert_eq!(crate::weight(0), 0);\n    }\n\n    fn check(value: i32) {\n        assert_eq!(value, 12);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_c_underscore_name_read_later_stays_exposed() -> Result<(), String> {
    assert_class(
        "        let _u = crate::weight(4);\n        assert_eq!(_u, 12);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_c_value_stored_in_vec_and_asserted_stays_exposed() -> Result<(), String> {
    assert_class(
        "        let all = vec![crate::weight(4)];\n        assert_eq!(all[0], 12);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_c_value_stored_in_struct_and_asserted_stays_exposed() -> Result<(), String> {
    assert_class(
        "        struct Holder { value: i32 }\n        let held = Holder { value: crate::weight(4) };\n        assert_eq!(held.value, 12);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_c_discarded_call_that_overflows_on_the_new_owner_stays_exposed() -> Result<(), String> {
    // 1_000_000_000 * 3 overflows i32: the new owner panics here, the old
    // one returns, so the test is a true kill despite the discarded value.
    assert_class(
        "        let _ = crate::weight(1_000_000_000);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

// ---- Case A: a nested owner call ----

#[test]
fn issue_case_a_nested_absorbing_call_reads_weak() -> Result<(), String> {
    assert_class(
        "        assert_eq!(crate::weight(crate::weight(0)), 0);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn case_a_nested_call_in_vec_index_reads_weak() -> Result<(), String> {
    assert_class(
        "        assert_eq!(vec![crate::weight(crate::weight(0))][0], 0);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn case_a_nested_separating_input_stays_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(crate::weight(crate::weight(1)), 9);",
        ExposureClass::Exposed,
    )
}

#[test]
fn case_a_nested_call_with_separating_inner_only_stays_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(crate::weight(crate::weight(4)), 36);",
        ExposureClass::Exposed,
    )
}

// ---- Case B: a float zero input ----
// Not fixed: the owner fold is integer-only (`Value` is `Int | Bool`), so
// `weight(0.0)` is never folded and keeps its reading (#19069 case B). Only the
// separating-input control is pinned here.

#[test]
fn case_b_float_separating_input_stays_exposed() -> Result<(), String> {
    assert_float_class(
        "        assert_eq!(crate::weight(1.0), 3.0);",
        ExposureClass::Exposed,
    )
}

// ---- Withhold must never remove true credit (#19069 review) ----
// Each row below is a test that fails on exactly one version of the owner, so
// it is a true kill and must read `exposed`.

const DISCARDED_OVERFLOW: &str =
    "        let _u = crate::weight(1_000_000_000);\n        assert_eq!(crate::weight(0), 0);";
const DISCARDED_STATEMENT_OVERFLOW: &str =
    "        crate::weight(1_000_000_000);\n        assert_eq!(crate::weight(0), 0);";

#[test]
fn alias_return_discarded_overflow_stays_exposed() -> Result<(), String> {
    // `type N = i32`: the fold has no width for `N`, so an overflow would look
    // like a completed scalar; an unrecognized type refuses the skip.
    assert_class_of(&ALIAS, DISCARDED_OVERFLOW, ExposureClass::Exposed)?;
    assert_class_of(&ALIAS, DISCARDED_STATEMENT_OVERFLOW, ExposureClass::Exposed)
}

#[test]
fn path_qualified_primitive_discarded_overflow_stays_exposed() -> Result<(), String> {
    assert_class_of(&STD_PRIMITIVE, DISCARDED_OVERFLOW, ExposureClass::Exposed)?;
    assert_class_of(&CORE_PRIMITIVE, DISCARDED_OVERFLOW, ExposureClass::Exposed)
}

#[test]
fn byte_alias_discarded_overflow_stays_exposed() -> Result<(), String> {
    assert_class_of(
        &BYTE_ALIAS,
        "        let _u = crate::weight(100);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )?;
    assert_class_of(
        &BYTE_ALIAS,
        "        crate::weight(100);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

#[test]
fn alias_owner_discarded_non_overflowing_call_keeps_the_conservative_reading() -> Result<(), String>
{
    // Remaining false `exposed`: this test passes on both versions, but an
    // alias-typed owner is not skipped (the fold cannot enforce its width), so
    // the discarded call stays counted. Conservative: a false `exposed` is
    // accepted here, lost true credit is not.
    assert_class_of(
        &ALIAS,
        "        let _u = crate::weight(4);\n        assert_eq!(crate::weight(0), 0);",
        ExposureClass::Exposed,
    )
}

#[test]
fn alias_owner_nested_absorbing_call_keeps_the_conservative_reading() -> Result<(), String> {
    // Same conservative reading for the nested fold (remaining false exposed).
    assert_class_of(
        &ALIAS,
        "        assert_eq!(crate::weight(crate::weight(0)), 0);",
        ExposureClass::Exposed,
    )
}

const USE_OWNER: &str = "        use crate::weight;\n";

#[test]
fn nested_argument_with_text_after_the_inner_call_stays_exposed() -> Result<(), String> {
    for (pin, expected) in [
        ("vec![weight(weight(0) + 1)][0]", 3),
        ("vec![weight(weight(0) * 5 + 2)][0]", 6),
        ("vec![weight(weight(0) - 4)][0]", -12),
        ("vec![weight(weight(0) + weight(4))][0]", 36),
        ("vec![weight(weight(weight(0) + 1))][0]", 9),
        ("vec![weight(weight(0) as i32 + 4)][0]", 12),
        ("vec![weight(weight(0).max(4))][0]", 12),
        ("vec![crate::weight(crate::weight(0) + 1)][0]", 3),
        ("weight(weight(0) + 1)", 3),
    ] {
        assert_class(
            &format!("{USE_OWNER}        assert_eq!({pin}, {expected});"),
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

#[test]
fn wrapper_around_the_inner_call_is_not_transparent_in_a_nested_argument() -> Result<(), String> {
    // `inc(x) = x + 1`: the outer call sees 1, so the new owner returns 3 and
    // the old one 2. Each assertion fails on exactly one version.
    for (call, expected) in [
        ("weight(inc(weight(0)))", 3),
        ("weight(inc(weight(0)))", 2),
        ("vec![weight(inc(weight(0)))][0]", 3),
        ("vec![weight(inc(weight(0)))][0]", 2),
    ] {
        assert_class_of(
            &WITH_INC,
            &format!("        assert_eq!({call}, {expected});"),
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

#[test]
fn nested_path_call_to_another_function_of_the_owner_name_stays_exposed() -> Result<(), String> {
    // `u32::count_zeros(0)` is the std method (32), not the owner: the outer
    // owner call sees 32, so the old owner returns 64 and the new one 96.
    // Each assertion fails on exactly one version. A path on the inner call
    // is not resolved, so it is never folded through the owner's body.
    for (call, expected) in [
        ("count_zeros(u32::count_zeros(0))", 64),
        ("count_zeros(u32::count_zeros(0))", 96),
        ("vec![count_zeros(u32::count_zeros(0))][0]", 64),
        ("vec![count_zeros(u32::count_zeros(0))][0]", 96),
    ] {
        assert_class_of(
            &COUNT_ZEROS,
            &format!("        assert_eq!({call}, {expected});"),
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}
