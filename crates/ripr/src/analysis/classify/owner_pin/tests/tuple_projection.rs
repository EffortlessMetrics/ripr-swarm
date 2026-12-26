//! #12796: a one-field integer tuple struct built whole by the changed tail is
//! pinned by `owner(..).0` the way `owner(..) == T(literal)` pins it, on a
//! method called through a tuple-constructor receiver (`Money(2).add(..)`),
//! under the standard operator trait the test file imports.

use super::super::lexical_tuple_one_field_builtin_integer;
use super::*;
use std::path::Path;

const ADD_LIB: &str = "use std::ops::Add;\n\n#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\nimpl Add for Money {\n    type Output = Money;\n    fn add(self, other: Money) -> Money {\n        Self(other.0 + self.0)\n    }\n}\n";
const ADD_CHANGED: &str = "Self(other.0 + self.0)";

fn admitted_by_add_pin(lib: &str, tests: &str) -> Result<usize, String> {
    let index = index(&[(LIB, lib), (TESTS, tests)]);
    let pin = establish(&index, "add", ADD_CHANGED)
        .ok_or_else(|| "the owner pin must establish".to_string())?;
    Ok(admitted_texts(&index, &pin).len())
}

fn test_file(imports: &str, body: &str) -> String {
    format!("use demo::Money;\n{imports}\n#[test]\nfn adds() {{\n{body}\n}}\n")
}

#[test]
fn a_projection_of_a_bound_or_inline_result_pins_the_tuple_value() -> Result<(), String> {
    for (label, body) in [
        (
            "bound result",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
        ),
        (
            "inline result",
            "    assert_eq!(Money(2).add(Money(3)).0, 5);",
        ),
        (
            "projection on the expected side",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(5, r.0);",
        ),
    ] {
        let tests = test_file("use std::ops::Add;\n", body);
        assert_eq!(admitted_by_add_pin(ADD_LIB, &tests)?, 1, "{label}");
    }
    Ok(())
}

#[test]
fn a_projection_that_does_not_read_the_changed_value_is_not_a_pin() -> Result<(), String> {
    let std_add = "use std::ops::Add;\n";
    for (label, imports, body) in [
        // The trait must be the standard one the file imports.
        (
            "no trait import",
            "",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
        ),
        (
            "foreign trait import",
            "use other::Add;\n",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
        ),
        (
            "renamed trait import",
            "use std::ops::Add as Plus;\n",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
        ),
        // Both operands projected compares two reads, not a literal.
        (
            "projection against a projection",
            std_add,
            "    let r = Money(2).add(Money(3));\n    let s = Money(2).add(Money(3));\n    assert_eq!(r.0, s.0);",
        ),
        // The binding is read again, so it may be changed before the read.
        (
            "binding used elsewhere",
            std_add,
            "    let r = Money(2).add(Money(3));\n    let again = r;\n    assert_eq!(r.0, 5);\n    assert_eq!(again.0, 5);",
        ),
        // Another receiver type is not the owner's.
        (
            "other receiver type",
            std_add,
            "    let r = Other(2).add(Money(3));\n    assert_eq!(r.0, 5);",
        ),
        // A projection of anything but the field of the owner's own result.
        (
            "field two",
            std_add,
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.1, 5);",
        ),
    ] {
        let tests = test_file(imports, body);
        assert_eq!(admitted_by_add_pin(ADD_LIB, &tests)?, 0, "{label}");
    }
    Ok(())
}

#[test]
fn lexical_one_field_tuple_struct_accepts_trailing_comma_not_second_field() {
    let reject = index(&[(LIB, "pub struct Money(pub i64, pub i64);\n")]);
    assert!(
        lexical_tuple_one_field_builtin_integer(&reject, Path::new(LIB), "Money").is_none(),
        "multi-field tuple struct"
    );
    let accept = index(&[(LIB, "pub struct Money(pub i64,);\n")]);
    assert_eq!(
        lexical_tuple_one_field_builtin_integer(&accept, Path::new(LIB), "Money"),
        Some("i64"),
        "single field with trailing comma"
    );
}

#[test]
fn the_struct_must_be_one_built_in_integer_field() -> Result<(), String> {
    let body = "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);";
    let tests = test_file("use std::ops::Add;\n", body);
    for (label, struct_decl) in [
        ("string field", "pub struct Money(pub String);"),
        ("float field", "pub struct Money(pub f64);"),
        ("two fields", "pub struct Money(pub i64, pub i64);"),
        ("named field", "pub struct Money { pub v: i64 }"),
        ("generic", "pub struct Money<T>(pub T);"),
    ] {
        let lib = ADD_LIB.replace("pub struct Money(pub i64);", struct_decl);
        let index = index(&[(LIB, &lib), (TESTS, &tests)]);
        let admitted = establish(&index, "add", ADD_CHANGED)
            .map_or(0, |pin| admitted_texts(&index, &pin).len());
        assert_eq!(admitted, 0, "{label}");
    }
    Ok(())
}

#[test]
fn a_tail_that_is_not_the_whole_tuple_value_has_no_projection_pin() {
    // The tuple is built from two arguments, or something else wraps it.
    for (label, lib_tail) in [
        ("two arguments", "Self(other.0 + self.0, 0)"),
        ("wrapped", "Self(other.0 + self.0).clone()"),
        ("another type", "Other(other.0 + self.0)"),
    ] {
        let lib = ADD_LIB.replace("Self(other.0 + self.0)", lib_tail);
        let tests = test_file(
            "use std::ops::Add;\n",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
        );
        let index = index(&[(LIB, &lib), (TESTS, &tests)]);
        let admitted =
            establish(&index, "add", lib_tail).map_or(0, |pin| admitted_texts(&index, &pin).len());
        assert_eq!(admitted, 0, "{label}");
    }
}

/// The standard Iterator's changed Option slot has its own whole-component
/// pin; retain each independently established owner, dispatch and field gate.
#[test]
fn iterator_option_tuple_projection_establishes_and_pins_its_actual_component() -> Result<(), String>
{
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rust_same_method_owner_type_positive");
    let lib =
        std::fs::read_to_string(fixture.join("input/src/lib.rs")).map_err(|e| e.to_string())?;
    let source = format!(
        "{lib}\n#[cfg(test)]\nmod tests {{\n use super::*;\n #[test]\n fn observes() {{\n  let it=WhileSome {{remaining:2}};\n  assert_eq!(it.size_hint().1,Some(it.remaining));\n }}\n}}\n"
    );
    let index = index(&[(LIB, &source)]);
    let owner = owner(&index, "size_hint");
    let mut probe = return_probe(owner, "(0, Some(self.remaining))");
    probe.before = Some("(0, None)".to_string());
    probe.after = Some(probe.expression.clone());
    let pin = OwnerReturnPin::establish(&probe, owner, &index).ok_or("owner pin missing")?;
    assert_eq!(
        admitted_texts(&index, &pin).len(),
        1,
        "actual projected assertion must pin its receiver's changed slot"
    );
    Ok(())
}

/// The pin for the tuple-struct owner whose changed line used to read
/// `before`, so the closed subset can read both versions (#12808).
fn admitted_with_before(
    lib: &str,
    owner_name: &str,
    changed: &str,
    before: &str,
    tests: &str,
) -> Result<usize, String> {
    let index = index(&[(LIB, lib), (TESTS, tests)]);
    let owner = owner(&index, owner_name);
    let mut probe = return_probe(owner, changed);
    probe.before = Some(before.to_string());
    let pin = OwnerReturnPin::establish(&probe, owner, &index)
        .ok_or_else(|| "the owner pin must establish".to_string())?;
    Ok(admitted_texts(&index, &pin).len())
}

const ADD_BEFORE: &str = "Self(other.0 - self.0)";
const PLUS_LIB: &str = "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\npub fn plus(a: Money, b: Money) -> Money {\n    Money(a.0 + b.0)\n}\n";

#[test]
fn operands_both_versions_agree_on_are_not_a_pin() -> Result<(), String> {
    let std_add = "use std::ops::Add;\n";
    for (label, body) in [
        (
            "bound projection",
            "    let r = Money(0).add(Money(0));\n    assert_eq!(r.0, 0);",
        ),
        (
            "inline projection",
            "    assert_eq!(Money(0).add(Money(0)).0, 0);",
        ),
        (
            "whole value",
            "    let r = Money(0).add(Money(0));\n    assert_eq!(r, Money(0));",
        ),
    ] {
        let tests = test_file(std_add, body);
        let admitted = admitted_with_before(ADD_LIB, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
        assert_eq!(admitted, 0, "{label}");
    }
    // Without the old line the closed subset has nothing to compare.
    let tests = test_file(std_add, "    assert_eq!(Money(0).add(Money(0)).0, 0);");
    assert_eq!(admitted_by_add_pin(ADD_LIB, &tests)?, 1, "no old line");
    Ok(())
}

#[test]
fn operands_the_versions_tell_apart_stay_a_pin() -> Result<(), String> {
    let std_add = "use std::ops::Add;\n";
    for (label, body) in [
        // 3 - 2 = 1 before, 2 + 3 = 5 after.
        (
            "bound projection",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
        ),
        (
            "whole value",
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r, Money(5));",
        ),
        // -2 + 3 = 1 after, 3 - -2 = 5 before.
        (
            "negative operand",
            "    let r = Money(-2).add(Money(3));\n    assert_eq!(r.0, 1);",
        ),
    ] {
        let tests = test_file(std_add, body);
        let admitted = admitted_with_before(ADD_LIB, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
        assert_eq!(admitted, 1, "{label}");
    }
    Ok(())
}

/// #19592: 3 - 2 = 1 before and 2 + 3 = 5 after, so a pinned integer that is
/// neither fails on both versions and is not a pin.
#[test]
fn a_pinned_integer_neither_version_returns_is_not_a_pin() -> Result<(), String> {
    let std_add = "use std::ops::Add;\n";
    for (label, body, expected) in [
        (
            "projection",
            "    assert_eq!(Money(2).add(Money(3)).0, 99);",
            0,
        ),
        (
            "whole value",
            "    assert_eq!(Money(2).add(Money(3)), Money(99));",
            0,
        ),
        (
            "negative",
            "    assert_eq!(Money(2).add(Money(3)), Money(-5));",
            0,
        ),
        (
            "the old value",
            "    assert_eq!(Money(2).add(Money(3)), Money(1));",
            1,
        ),
        (
            "the new value",
            "    assert_eq!(Money(2).add(Money(3)).0, 5);",
            1,
        ),
        // A pinned operand the subset does not read keeps the pin.
        (
            "computed pin",
            "    assert_eq!(Money(2).add(Money(3)).0, 90 + 9);",
            1,
        ),
    ] {
        let tests = test_file(std_add, body);
        let admitted = admitted_with_before(ADD_LIB, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
        assert_eq!(admitted, expected, "{label}");
    }
    Ok(())
}

/// #19592 review: a hand-written `PartialEq` may match a value neither version
/// returns, so the whole-value form keeps its pin there; the `.0` projection
/// compares integers and is still read.
#[test]
fn a_whole_value_pin_under_a_hand_written_equality_keeps_the_pin() -> Result<(), String> {
    let lib = ADD_LIB.replace(
        "#[derive(Debug, Clone, Copy, PartialEq)]",
        "#[derive(Debug, Clone, Copy)]",
    ) + "\nimpl PartialEq for Money {\n    fn eq(&self, other: &Money) -> bool {\n        self.0 % 10 == other.0 % 10\n    }\n}\n";
    let std_add = "use std::ops::Add;\n";
    for (label, body, expected) in [
        (
            "whole value",
            "    assert_eq!(Money(2).add(Money(3)), Money(15));",
            1,
        ),
        (
            "projection",
            "    assert_eq!(Money(2).add(Money(3)).0, 15);",
            0,
        ),
    ] {
        let tests = test_file(std_add, body);
        let admitted = admitted_with_before(&lib, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
        assert_eq!(admitted, expected, "{label}");
    }
    Ok(())
}

/// #19592 review: a bare integer compared with the whole struct, not its
/// `.0`, runs through a `PartialEq<i64>` impl that may match a value neither
/// version returns, so it keeps its reading.
#[test]
fn a_bare_integer_pin_without_the_projection_keeps_the_pin() -> Result<(), String> {
    let lib = ADD_LIB.to_string()
        + "\nimpl PartialEq<i64> for Money {\n    fn eq(&self, other: &i64) -> bool {\n        self.0 % 10 == *other % 10\n    }\n}\n";
    let std_add = "use std::ops::Add;\n";
    let tests = test_file(std_add, "    assert_eq!(Money(2).add(Money(3)), 15);");
    let unprojected = admitted_with_before(&lib, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
    let tests = test_file(std_add, "    assert_eq!(Money(2).add(Money(3)).0, 15);");
    let projected = admitted_with_before(&lib, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
    assert_eq!((unprojected, projected), (1, 0));
    Ok(())
}

/// #19592 review: the neither-version check reads a let-bound projection and
/// either operand order; a float literal ending in `.0` is not a projection,
/// so a hand-written `PartialEq<f64>` keeps its reading, and a projection
/// compared with `Money(n)` runs through the integer's `PartialEq<Money>`.
#[test]
fn a_bound_or_reversed_projection_and_a_float_literal() -> Result<(), String> {
    let std_add = "use std::ops::Add;\n";
    for (label, lib, body, expected) in [
        (
            "let-bound projection",
            ADD_LIB.to_string(),
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 99);",
            0,
        ),
        (
            "let-bound projection of the new value",
            ADD_LIB.to_string(),
            "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
            1,
        ),
        (
            "reversed operands",
            ADD_LIB.to_string(),
            "    assert_eq!(99, Money(2).add(Money(3)).0);",
            0,
        ),
        (
            "float literal",
            ADD_LIB.to_string()
                + "\nimpl PartialEq<f64> for Money {\n    fn eq(&self, other: &f64) -> bool {\n        (self.0 % 10) as f64 == *other % 10.0\n    }\n}\n",
            "    assert_eq!(Money(2).add(Money(3)), 15.0);",
            1,
        ),
        (
            "projection against the constructor",
            ADD_LIB.to_string()
                + "\nimpl PartialEq<Money> for i64 {\n    fn eq(&self, other: &Money) -> bool {\n        self % 10 == other.0 % 10\n    }\n}\n",
            "    assert_eq!(Money(2).add(Money(3)).0, Money(15));",
            1,
        ),
    ] {
        let tests = test_file(std_add, body);
        let admitted = admitted_with_before(&lib, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
        assert_eq!(admitted, expected, "{label}");
    }
    Ok(())
}

#[test]
fn operands_the_subset_cannot_read_keep_the_pin() -> Result<(), String> {
    let std_add = "use std::ops::Add;\n";
    for (label, body) in [
        (
            "bound operand",
            "    let a = Money(0);\n    let r = a.add(Money(0));\n    assert_eq!(r.0, 0);",
        ),
        (
            "computed operand",
            "    let r = Money(0 * 1).add(Money(0));\n    assert_eq!(r.0, 0);",
        ),
    ] {
        let tests = test_file(std_add, body);
        let admitted = admitted_with_before(ADD_LIB, "add", ADD_CHANGED, ADD_BEFORE, &tests)?;
        assert_eq!(admitted, 1, "{label}");
    }
    Ok(())
}

#[test]
fn plus_agreeing_matches_not_admitted() -> Result<(), String> {
    for (label, call, expected) in [
        (
            "operands both versions agree on",
            "matches!(plus(Money(2), Money(2)), Money(4))",
            0,
        ),
        (
            "operands the versions tell apart",
            "matches!(plus(Money(2), Money(3)), Money(5))",
            1,
        ),
    ] {
        let tests = format!(
            "use demo::{{Money, plus}};\n\n#[test]\nfn adds() {{\n    assert!({call});\n}}\n"
        );
        let admitted = admitted_with_before(
            PLUS_LIB,
            "plus",
            "Money(a.0 + b.0)",
            "Money(a.0 * b.0)",
            &tests,
        )?;
        assert_eq!(admitted, expected, "{label}");
    }
    Ok(())
}

#[test]
fn rule6_withholds_repeated_literal_binding_operands() -> Result<(), String> {
    let lib = PLUS_LIB.replace("Money(a.0 + b.0)", "Money(a.0 * b.0)");
    let tests = "use demo::{Money, plus};\n\n#[test]\nfn agreeing() {\n    let a = Money(2);\n    assert_eq!(plus(a, a), Money(4));\n}\n";
    let index = index(&[(LIB, &lib), (TESTS, tests)]);
    let owner = owner(&index, "plus");
    let mut probe = return_probe(owner, "Money(a.0 + b.0)");
    probe.family = ProbeFamily::CallDeletion;
    probe.before = Some("Money(a.0 * b.0)".to_string());
    let pin =
        OwnerReturnPin::establish_tuple_rule6_token_withhold(&probe, owner, &index, None, None)
            .ok_or_else(|| "tuple withhold pin".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "agreeing")
        .ok_or_else(|| "test".to_string())?;
    let assertion = test
        .assertions
        .iter()
        .find(|fact| fact.text.contains("plus(a, a)"))
        .ok_or_else(|| "assertion".to_string())?;
    let syntax = OwnerPinSyntax::default();
    assert!(pin.agreeing_tuple_rule6_withholds_token(test, assertion, &index, &syntax));
    Ok(())
}

#[test]
fn rule6_withholds_bound_result_operands() -> Result<(), String> {
    let lib = PLUS_LIB.replace("Money(a.0 + b.0)", "Money(a.0 * b.0)");
    let tests = "use demo::{Money, plus};\n\n#[test]\nfn agreeing() {\n    let r = plus(Money(2), Money(2));\n    assert_eq!(r, Money(4));\n}\n";
    let index = index(&[(LIB, &lib), (TESTS, tests)]);
    let owner = owner(&index, "plus");
    let mut probe = return_probe(owner, "Money(a.0 + b.0)");
    probe.family = ProbeFamily::CallDeletion;
    probe.before = Some("Money(a.0 * b.0)".to_string());
    let pin =
        OwnerReturnPin::establish_tuple_rule6_token_withhold(&probe, owner, &index, None, None)
            .ok_or_else(|| "tuple withhold pin".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "agreeing")
        .ok_or_else(|| "test".to_string())?;
    let assertion = test
        .assertions
        .iter()
        .find(|fact| fact.text.contains("assert_eq!(r, Money(4))"))
        .ok_or_else(|| "assertion".to_string())?;
    let syntax = OwnerPinSyntax::default();
    assert!(pin.agreeing_tuple_rule6_withholds_token(test, assertion, &index, &syntax));
    Ok(())
}

#[test]
fn rule6_withholds_constructor_token_on_matches_agreeing_plus() -> Result<(), String> {
    let lib = "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\npub fn plus(a: Money, b: Money) -> Money {\n    Money(a.0 * b.0)\n}\n";
    let tests =
        "#[test]\nfn agreeing() {\n    assert!(matches!(plus(Money(2), Money(2)), Money(4)));\n}\n";
    let index = index(&[(LIB, lib), (TESTS, tests)]);
    let owner = owner(&index, "plus");
    let mut probe = return_probe(owner, "Money(a.0 + b.0)");
    probe.family = ProbeFamily::CallDeletion;
    probe.before = Some("Money(a.0 * b.0)".to_string());
    let pin =
        OwnerReturnPin::establish_tuple_rule6_token_withhold(&probe, owner, &index, None, None)
            .ok_or_else(|| "tuple withhold pin".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "agreeing")
        .ok_or_else(|| "test".to_string())?;
    let assertion = test
        .assertions
        .iter()
        .find(|fact| fact.text.contains("matches!"))
        .ok_or_else(|| "assertion".to_string())?;
    let syntax = OwnerPinSyntax::default();
    assert!(
        pin.agreeing_tuple_rule6_withholds_token(test, assertion, &index, &syntax),
        "agreeing matches should withhold the constructor token"
    );
    Ok(())
}

#[test]
fn rule6_refuses_mut_literal_binding_operands() -> Result<(), String> {
    let lib = PLUS_LIB.replace("Money(a.0 + b.0)", "Money(a.0 * b.0)");
    let tests = "use demo::{Money, plus};\n\n#[test]\nfn separating() {\n    let mut a = Money(2);\n    assert_eq!(plus(a, a), Money(4));\n}\n";
    let index = index(&[(LIB, &lib), (TESTS, tests)]);
    let owner = owner(&index, "plus");
    let mut probe = return_probe(owner, "Money(a.0 + b.0)");
    probe.before = Some("Money(a.0 * b.0)".to_string());
    let pin =
        OwnerReturnPin::establish_tuple_rule6_token_withhold(&probe, owner, &index, None, None)
            .ok_or_else(|| "tuple withhold pin".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "separating")
        .ok_or_else(|| "test".to_string())?;
    let assertion = test
        .assertions
        .first()
        .ok_or_else(|| "assertion".to_string())?;
    let syntax = OwnerPinSyntax::default();
    assert!(
        !pin.agreeing_tuple_rule6_withholds_token(test, assertion, &index, &syntax),
        "mut bindings must not withhold"
    );
    Ok(())
}

#[test]
fn rule6_refuses_field_assignment_on_literal_binding() -> Result<(), String> {
    let lib = PLUS_LIB.replace("Money(a.0 + b.0)", "Money(a.0 * b.0)");
    let tests = "use demo::{Money, plus};\n\n#[test]\nfn separating() {\n    let a = Money(2);\n    a.0 = 3;\n    assert_eq!(plus(a, a), Money(6));\n}\n";
    let index = index(&[(LIB, &lib), (TESTS, tests)]);
    let owner = owner(&index, "plus");
    let mut probe = return_probe(owner, "Money(a.0 + b.0)");
    probe.before = Some("Money(a.0 * b.0)".to_string());
    let pin =
        OwnerReturnPin::establish_tuple_rule6_token_withhold(&probe, owner, &index, None, None)
            .ok_or_else(|| "tuple withhold pin".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "separating")
        .ok_or_else(|| "test".to_string())?;
    let assertion = test
        .assertions
        .first()
        .ok_or_else(|| "assertion".to_string())?;
    let syntax = OwnerPinSyntax::default();
    assert!(
        !pin.agreeing_tuple_rule6_withholds_token(test, assertion, &index, &syntax),
        "field assignment before the call must not withhold"
    );
    Ok(())
}

#[test]
fn rule6_refuses_unrelated_operator_syntax_on_free_function_owner() -> Result<(), String> {
    let lib = "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\nimpl std::ops::Add for Money {\n    type Output = Money;\n    fn add(self, other: Money) -> Money {\n        Money(self.0 * other.0)\n    }\n}\n\npub fn add(a: Money, b: Money) -> Money {\n    Money(a.0 * b.0)\n}\n";
    let tests = "use demo::Money;\nuse std::ops::Add;\n\n#[test]\nfn separating() {\n    assert_eq!(add(Money(2), Money(3)), Money(2) + Money(2));\n}\n";
    let index = index(&[(LIB, lib), (TESTS, tests)]);
    let owner = owner(&index, "add");
    let mut probe = return_probe(owner, "Money(a.0 + b.0)");
    probe.before = Some("Money(a.0 * b.0)".to_string());
    let pin =
        OwnerReturnPin::establish_tuple_rule6_token_withhold(&probe, owner, &index, None, None)
            .ok_or_else(|| "tuple withhold pin".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "separating")
        .ok_or_else(|| "test".to_string())?;
    let assertion = test
        .assertions
        .first()
        .ok_or_else(|| "assertion".to_string())?;
    let syntax = OwnerPinSyntax::default();
    assert!(
        !pin.agreeing_tuple_rule6_withholds_token(test, assertion, &index, &syntax),
        "unrelated operator syntax must not stand in for a free-function call"
    );
    Ok(())
}

#[test]
fn operator_syntax_withholds_when_mul_to_plus_agrees_on_literals() -> Result<(), String> {
    let lib = "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\nimpl std::ops::Add for Money {\n    type Output = Money;\n    fn add(self, other: Money) -> Money {\n        Money(self.0 + other.0)\n    }\n}\n";
    for (label, assertion, expected) in [
        (
            "operands both versions agree on",
            "    assert_eq!(Money(2) + Money(2), Money(4));",
            true,
        ),
        (
            "operands the versions tell apart",
            "    assert_eq!(Money(2) + Money(3), Money(5));",
            false,
        ),
    ] {
        let tests = test_file("use std::ops::Add;\n", assertion);
        let index = index(&[(LIB, lib), (TESTS, &tests)]);
        let owner = owner(&index, "add");
        let mut probe = return_probe(owner, "Money(self.0 + other.0)");
        probe.before = Some("Money(self.0 * other.0)".to_string());
        let pin =
            OwnerReturnPin::establish_tuple_rule6_token_withhold(&probe, owner, &index, None, None)
                .ok_or_else(|| "tuple withhold pin".to_string())?;
        // Operator syntax withholds credit and is never a pin of its own.
        assert_eq!(admitted_texts(&index, &pin).len(), 0, "{label}");
        let syntax = OwnerPinSyntax::default();
        let withheld = index.tests().iter().any(|test| {
            test.assertions
                .iter()
                .any(|fact| pin.agreeing_tuple_rule6_withholds_token(test, fact, &index, &syntax))
        });
        assert_eq!(withheld, expected, "{label}");
    }
    Ok(())
}

#[test]
fn a_free_function_tuple_owner_withholds_the_agreeing_operands() -> Result<(), String> {
    let tests =
        |body: &str| format!("use demo::{{Money, plus}};\n#[test]\nfn adds() {{\n{body}\n}}\n");
    for (label, body, expected) in [
        (
            "zero operands",
            "    assert_eq!(plus(Money(0), Money(0)), Money(0));",
            0,
        ),
        (
            "operands the versions tell apart",
            "    assert_eq!(plus(Money(2), Money(3)), Money(5));",
            1,
        ),
    ] {
        let admitted = admitted_with_before(
            PLUS_LIB,
            "plus",
            "Money(a.0 + b.0)",
            "Money(a.0 - b.0)",
            &tests(body),
        )?;
        assert_eq!(admitted, expected, "{label}");
    }
    Ok(())
}

#[test]
fn a_rewrite_equal_on_every_input_keeps_the_pin() -> Result<(), String> {
    // `other.0 + self.0` to `self.0 + other.0` returns the same value for
    // every operand pair, so it is not an operand-specific blind spot.
    let tests = test_file(
        "use std::ops::Add;\n",
        "    let r = Money(2).add(Money(3));\n    assert_eq!(r.0, 5);",
    );
    let admitted = admitted_with_before(
        ADD_LIB,
        "add",
        ADD_CHANGED,
        "Self(self.0 + other.0)",
        &tests,
    )?;
    assert_eq!(admitted, 1);
    Ok(())
}

#[test]
fn operand_order_decides_whether_the_versions_agree() -> Result<(), String> {
    // after: self * other + other; before: self + other. They agree exactly
    // when self is 0 or other is 1, so swapping receiver and argument in the
    // lowered call changes the answer.
    let lib = "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\nimpl Money {\n    pub fn mix(self, other: Money) -> Money {\n        Self(self.0 * other.0 + other.0)\n    }\n}\n";
    let changed = "Self(self.0 * other.0 + other.0)";
    let before = "Self(self.0 + other.0)";
    for (label, body, expected) in [
        (
            "receiver zero: versions agree",
            "    let r = Money(0).mix(Money(7));\n    assert_eq!(r.0, 7);",
            0,
        ),
        (
            "argument zero: versions differ",
            "    let r = Money(7).mix(Money(0));\n    assert_eq!(r.0, 7);",
            1,
        ),
    ] {
        let tests = test_file("", body);
        let admitted = admitted_with_before(lib, "mix", changed, before, &tests)?;
        assert_eq!(admitted, expected, "{label}");
    }
    Ok(())
}

#[test]
fn a_parameter_named_like_the_lowered_receiver_is_not_lowered() -> Result<(), String> {
    // `self_` would alias the receiver in the lowered owner, so the owner is
    // outside the subset and the discriminating pin keeps its credit.
    let lib = "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\n\nimpl Money {\n    pub fn mix(self, self_: Money) -> Money {\n        Self(self_.0 * self.0)\n    }\n}\n";
    let tests = test_file(
        "",
        "    let r = Money(2).mix(Money(0));\n    assert_eq!(r.0, 0);",
    );
    let admitted = admitted_with_before(
        lib,
        "mix",
        "Self(self_.0 * self.0)",
        "Self(self_.0 + self.0)",
        &tests,
    )?;
    assert_eq!(admitted, 1);
    Ok(())
}
