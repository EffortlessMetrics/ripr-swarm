#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::mask_pin"))]
use super::*;
use crate::analysis::facts::{FunctionSourceRole, OracleFact, OwnedRustIndex};
use crate::analysis::rust_index::{FileFacts, FunctionFact};
use crate::domain::{OracleStrength, SymbolId};
use std::collections::BTreeMap;
use std::path::PathBuf;

const OWNER: &str = "pub fn low_byte(n: u32) -> u8 {\n    (n & 0xff) as u8\n}";

fn index() -> RustIndex {
    let path = PathBuf::from("src/lib.rs");
    let function = FunctionFact {
        id: SymbolId("lib::low_byte".to_string()),
        name: "low_byte".to_string(),
        file: path.clone(),
        start_line: 1,
        end_line: 3,
        body: OWNER.into(),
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
    };
    RustIndex::from_owned(OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path,
                functions: vec![function.clone()],
                source: "".into(),
                ..FileFacts::default()
            },
        )]),
        functions: vec![function],
        ..Default::default()
    })
}

fn test_with(body_lines: &[&str]) -> TestSummary {
    TestSummary {
        name: "low_byte_test".to_string(),
        body: body_lines.join("\n").into(),
        assertions: body_lines
            .iter()
            .filter(|line| line.trim_start().starts_with("assert"))
            .map(|line| OracleFact {
                line: 1,
                text: line.trim().to_string(),
                kind: OracleKind::ExactValue,
                strength: OracleStrength::Strong,
                observed_tokens: Vec::new(),
                ok_value_observed: None,
            })
            .collect(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body_lines.len(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn unexercised(expression: &str, tests: &[TestSummary]) -> Option<UnexercisedMask> {
    let refs = tests
        .iter()
        .map(|test| (test, RelationReason::DirectOwnerCall))
        .collect::<Vec<_>>();
    unexercised_mask_bits(expression, "low_byte", OWNER, &refs, &index())
}

#[test]
fn a_pin_that_leaves_mask_bits_clear_names_them() {
    let tests = [test_with(&["assert_eq!(low_byte(0x1234), 0x34);"])];
    // 0x34 sets 0b0011_0100; the 0xff mask keeps 0b1100_1011 unexercised.
    let found = unexercised("(n & 0xff) as u8", &tests);
    assert_eq!(found.as_ref().map(|mask| mask.bits), Some(0xcb));
    assert!(
        found
            .iter()
            .all(|mask| mask.summary().contains(MASK_BITS_UNEXERCISED))
    );
}

#[test]
fn inputs_that_together_set_every_mask_bit_keep_the_credit() {
    let tests = [
        test_with(&["assert_eq!(low_byte(0x0f), 0x0f);"]),
        test_with(&["assert_eq!(low_byte(0xf0), 0xf0);"]),
    ];
    assert_eq!(unexercised("(n & 0xff) as u8", &tests), None);
    let one = [test_with(&["assert_eq!(low_byte(0xffff), 0xff);"])];
    assert_eq!(unexercised("(n & 0xff) as u8", &one), None);
}

#[test]
fn mask_bits_the_cast_drops_are_not_required() {
    let tests = [test_with(&["assert_eq!(low_byte(0xff), 0xff);"])];
    assert_eq!(unexercised("(n & 0x1ff) as u8", &tests), None);
}

#[test]
fn a_non_literal_input_or_conditional_pin_keeps_the_credit() {
    let variable = [test_with(&["assert_eq!(low_byte(word), 0x34);"])];
    assert_eq!(unexercised("(n & 0xff) as u8", &variable), None);
    let gated = [test_with(&[
        "if cfg!(debug_assertions) {",
        "assert_eq!(low_byte(0x1234), 0x34);",
        "}",
    ])];
    assert_eq!(unexercised("(n & 0xff) as u8", &gated), None);
}

#[test]
fn an_unread_owner_call_keeps_the_credit() {
    let tests = [test_with(&[
        "assert_eq!(low_byte(0x1234), 0x34);",
        "let other = low_byte(7);",
    ])];
    assert_eq!(unexercised("(n & 0xff) as u8", &tests), None);
}

#[test]
fn other_expression_shapes_are_not_read() {
    let tests = [test_with(&["assert_eq!(low_byte(0x1234), 0x34);"])];
    assert_eq!(unexercised("n as u8", &tests), None);
    assert_eq!(unexercised("(m & 0xff) as u8", &tests), None);
    assert_eq!(unexercised("(n & 0xff) as f32", &tests), None);
    assert_eq!(unexercised("(n & MASK) as u8", &tests), None);
}

#[test]
fn a_pointer_input_must_individually_set_every_kept_mask_bit() {
    let gate = PointerMaskGate::for_owner("(n & 0xff) as u8", "low_byte", OWNER, &index());
    assert!(!gate.admits("low_byte(0x1234)"));
    assert!(!gate.admits("low_byte(word)"));
    assert!(!gate.admits("low_byte(0xff, 0)"));
    assert!(gate.admits("low_byte(0xff)"));
    assert!(gate.admits("crate::low_byte(0xffffu32)"));
    let truncating = PointerMaskGate::for_owner("(n & 0x1ff) as u8", "low_byte", OWNER, &index());
    assert!(truncating.admits("low_byte(0xff)"));
}

#[test]
fn unread_or_zero_masks_do_not_enter_the_unmasked_pointer_branch() {
    for expression in [
        "(n & MASK) as u8",
        "(n&0xff) as u8",
        "(n & 0) as u8",
        "(n & 0x100) as u8",
        "(r#n & 0xff) as u8",
        "(n & 0xff) as Byte",
    ] {
        assert!(
            !PointerMaskGate::for_owner(expression, "low_byte", OWNER, &index())
                .admits("low_byte(0xff)"),
            "{expression}"
        );
    }
    assert!(
        PointerMaskGate::for_owner("n + 1", "low_byte", OWNER, &index()).admits("low_byte(word)")
    );
}

#[test]
fn an_owner_that_rebinds_the_operand_keeps_the_credit() {
    let tests = [test_with(&["assert_eq!(low_byte(0x1234), 0xb4);"])];
    for body in [
        "pub fn low_byte(n: u32) -> u8 {\n    let n = n | 0x80;\n    (n & 0xff) as u8\n}",
        "pub fn low_byte(n: u32) -> u8 {\n    let n = n << 4;\n    (n & 0xff) as u8\n}",
        "pub fn low_byte(n: u32) -> u8 {\n    let g = |n: u32| n | 0x80;\n    (g(n) & 0xff) as u8\n}",
        "pub fn low_byte(n: u32) -> u8 {\n    n += 1;\n    (n & 0xff) as u8\n}",
        "pub fn low_byte(n: u32) -> u8 {\n    n = n | 0x80;\n    (n & 0xff) as u8\n}",
    ] {
        let refs = tests
            .iter()
            .map(|test| (test, RelationReason::DirectOwnerCall))
            .collect::<Vec<_>>();
        assert_eq!(
            unexercised_mask_bits("(n & 0xff) as u8", "low_byte", body, &refs, &index()),
            None,
            "{body}"
        );
    }
}
