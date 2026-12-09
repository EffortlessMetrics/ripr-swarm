#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::absorbing_tail"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use std::path::PathBuf;

fn owner(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::f".to_string()),
        name: "f".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn predicate(expression: &str, line: usize, owner: &FunctionSummary) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:src_lib.rs:predicate:test".to_string()),
        location: SourceLocation::new("src/lib.rs", line, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn shape(body: &str) -> Option<AbsorbingTail> {
    let owner = owner(body);
    absorbing_tail_shape(&predicate("n == 5", 2, &owner), &owner)
}

const CLAMPED: &str =
    "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min(0)\n}";

/// The issue's shape and its exact absorbing siblings are recognized.
#[test]
fn literal_min_and_clamp_over_a_literal_choice_are_absorbed() {
    for (body, call, primitive) in [
        (CLAMPED, "r.min(0)", "u32"),
        (
            "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min(0u32)\n}",
            "r.min(0u32)",
            "u32",
        ),
        (
            "pub fn f(n: u8) -> usize {\n    let r: usize = if n == 5 { 3 } else { 4 };\n    r.min(0)\n}",
            "r.min(0)",
            "usize",
        ),
        (
            "pub fn f(n: i32) -> i32 {\n    let r: i32 = if n == 5 { 1 } else { 0 };\n    r.clamp(2, 2)\n}",
            "r.clamp(2, 2)",
            "i32",
        ),
    ] {
        let found = shape(body);
        assert_eq!(
            found,
            Some(AbsorbingTail {
                call: call.to_string(),
                primitive: primitive.to_string()
            }),
            "{body}"
        );
    }
    let owner = owner(CLAMPED);
    let probe = predicate("n == 5", 2, &owner);
    let found = shape(CLAMPED);
    assert!(found.is_some());
    if let Some(found) = found {
        let sink = sink_for(&probe, &owner, &found);
        assert_eq!(sink.kind, FlowSinkKind::Unknown);
        assert_eq!(sink.line, 2);
    }
}

/// The parked witness: a non-literal operand keeps the choice observable
/// (`n / 6` is 1 at `n == 6`), so it must never be absorbed.
#[test]
fn non_literal_operand_is_not_absorbed() {
    for body in [
        "pub fn f(n: u32) -> u32 {\n    let cap = n / 6;\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min(cap)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min(n)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.clamp(0, n)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.clamp(0, 1)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min(1)\n}",
    ] {
        assert!(shape(body).is_none(), "{body}");
    }
}

/// `min(0)` only absorbs an unsigned receiver; the return type must be a
/// plain primitive integer.
#[test]
fn signed_or_non_primitive_types_are_not_absorbed() {
    for body in [
        "pub fn f(n: i32) -> i32 {\n    let r: i32 = if n == 5 { 1 } else { -1 };\n    r.min(0)\n}",
        "pub fn f(n: u32) -> Count {\n    let r: Count = if n == 5 { Count(1) } else { Count(0) };\n    r.min(0)\n}",
        "pub fn f(n: u32) -> f64 {\n    let r: f64 = if n == 5 { 1.0 } else { 0.0 };\n    r.min(0.0)\n}",
        "pub fn f(n: u32) -> std::num::Wrapping<u32> {\n    let r = if n == 5 { 1 } else { 0 };\n    r.min(0)\n}",
        "pub fn f<u32>(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min(0)\n}",
    ] {
        assert!(shape(body).is_none(), "{body}");
    }
}

/// Anything beyond one straight-line `let` choice and one tail keeps the
/// ordinary sink: a second read, a shadow, a control-flow statement, a
/// nested item, a non-literal arm or an `else if` chain.
#[test]
fn other_body_shapes_are_not_absorbed() {
    for body in [
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    let s = r + 1;\n    r.min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    let r = 9;\n    r.min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    assert!(r < 9);\n    r.min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { return 3 } else { 0 };\n    r.min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { n } else { 0 };\n    r.min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else if n == 7 { 2 } else { 0 };\n    r.min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    fn min(self_: u32) -> u32 { self_ }\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    (r).min(0)\n}",
        "pub fn f(n: u32) -> u32 {\n    let r: u32 = if n == 5 { 1 } else { 0 };\n    r.min::<u32>(0)\n}",
    ] {
        assert!(shape(body).is_none(), "{body}");
    }
    // The probe must be the `if` condition on its own line.
    let owner = owner(CLAMPED);
    assert!(absorbing_tail_shape(&predicate("n == 5", 3, &owner), &owner).is_none());
    assert!(absorbing_tail_shape(&predicate("n == 6", 2, &owner), &owner).is_none());
    let mut other = predicate("n == 5", 2, &owner);
    other.family = ProbeFamily::ReturnValue;
    assert!(absorbing_tail_shape(&other, &owner).is_none());
}

/// The custom-dispatch controls: a workspace that can replace std's `min`
/// or `clamp`, or the primitive's name, is never absorbed. Verified with a
/// real `#![no_implicit_prelude]` crate whose `min` returns the receiver.
#[test]
fn a_workspace_that_can_replace_std_dispatch_is_not_absorbed() {
    let plain = "pub fn other(a: u32) -> u32 { a as u32 }\n";
    assert!(workspace_keeps_std_dispatch([plain, CLAMPED], "u32"));
    for hostile in [
        "#![no_implicit_prelude]\npub trait Ord2 { fn min(self, o: Self) -> Self; }",
        "#![no_core]\n",
        "pub trait Floor { fn min(self, o: u32) -> u32; }",
        "impl Floor for u32 {\n    fn  clamp(self, a: u32, b: u32) -> u32 { self }\n}",
        "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));",
        "type u32 = Wide;",
        "struct u32;",
        "mod u32 {}",
        "use other::Wide as u32;",
        "use other::{Wide as u32, Other};",
        "pub fn f() { let r#min = 1; }",
        "macro_rules! m { ($n:ident) => { fn $n(self) {} }; }",
        "macro_rules! m { ($n:ident) => { type  $n = Wide; }; }",
        "extern crate other as u32;",
    ] {
        assert!(
            !workspace_keeps_std_dispatch([plain, CLAMPED, hostile], "u32"),
            "{hostile}"
        );
    }
    // A different primitive's rename does not matter here.
    assert!(workspace_keeps_std_dispatch(
        [plain, "type u64 = Wide;"],
        "u32"
    ));
    // A macro that computes no item name does not refuse.
    assert!(workspace_keeps_std_dispatch(
        ["macro_rules! one { () => { 1 } }"],
        "u32"
    ));
    // A cast is not a rename.
    assert!(workspace_keeps_std_dispatch(
        ["use std::fmt;\nfn c(x: u64) -> u32 { x as u32 }"],
        "u32"
    ));
}
