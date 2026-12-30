#![cfg(not(ripr_lib_test_skip = "analysis::classify::arm_selection"))]
use super::*;
use crate::domain::{DeltaKind, ProbeId, SourceLocation, SymbolId};

fn owner(body: &str) -> FunctionSummary {
    use crate::analysis::facts::SharedFactSlice;
    FunctionSummary {
        id: SymbolId("src/lib.rs::unit".into()),
        name: "unit".into(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.to_string().into(),
        calls: SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: SharedFactSlice::empty(),
        source_role: crate::analysis::facts::FunctionSourceRole::Production,
        attrs: SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn arm(line: usize, expression: &str, removed: bool, family: ProbeFamily) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!("probe:src_lib_rs:{line}:match_arm")),
        location: SourceLocation::new("src/lib.rs", line, 1),
        owner: Some(SymbolId("src/lib.rs::unit".into())),
        family,
        delta: DeltaKind::Value,
        before: removed.then(|| expression.to_string()),
        after: (!removed).then(|| expression.to_string()),
        expression: expression.into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

const AFTER_REMOVAL: &str = "pub fn unit(n: u32) -> Unit {\n    match n {\n        2 => Unit::Byte,\n        3 => Unit::Kilo,\n        _ => Unit::Mega,\n    }\n}";

#[test]
fn a_removed_arm_shares_a_variant_another_arm_still_yields() {
    let probe = arm(3, "1 => Unit::Byte,", true, ProbeFamily::MatchArm);
    assert_eq!(
        shared_result_variants(&probe, &owner(AFTER_REMOVAL)),
        ["Byte"]
    );
}

#[test]
fn a_removed_arm_whose_variant_no_other_site_yields_shares_nothing() {
    let probe = arm(3, "1 => Unit::Giga,", true, ProbeFamily::MatchArm);
    assert!(shared_result_variants(&probe, &owner(AFTER_REMOVAL)).is_empty());
}

#[test]
fn a_present_arm_does_not_count_its_own_line() {
    let sole = arm(4, "3 => Unit::Kilo,", false, ProbeFamily::MatchArm);
    assert!(shared_result_variants(&sole, &owner(AFTER_REMOVAL)).is_empty());
    let body = "pub fn unit(n: u32) -> Unit {\n    match n {\n        1 => Unit::Byte,\n        2 => Unit::Byte,\n        _ => Unit::Mega,\n    }\n}";
    let twin = arm(3, "1 => Unit::Byte,", false, ProbeFamily::MatchArm);
    assert_eq!(shared_result_variants(&twin, &owner(body)), ["Byte"]);
}

#[test]
fn an_early_return_of_the_variant_is_another_site() {
    let body = "pub fn unit(n: Option<u32>) -> Unit {\n    let Some(n) = n else {\n        return Unit::Byte;\n    };\n    match n {\n        3 => Unit::Kilo,\n        _ => Unit::Mega,\n    }\n}";
    let probe = arm(6, "1 => Unit::Byte,", true, ProbeFamily::MatchArm);
    assert_eq!(shared_result_variants(&probe, &owner(body)), ["Byte"]);
}

#[test]
fn a_pattern_side_variant_is_never_listed() {
    let body = "pub fn unit(m: Mode) -> Unit {\n    match m {\n        Mode::Byte => Unit::Byte,\n        Mode::Kilo => Unit::Byte,\n    }\n}";
    let probe = arm(3, "Mode::Byte => Unit::Byte,", false, ProbeFamily::MatchArm);
    assert!(shared_result_variants(&probe, &owner(body)).is_empty());
}

#[test]
fn a_spelling_in_a_comment_or_string_is_not_a_site() {
    let body = "pub fn unit(n: u32) -> Unit {\n    // Unit::Byte is the default\n    log(\"Unit::Byte\");\n    match n {\n        3 => Unit::Kilo,\n        _ => Unit::Mega,\n    }\n}";
    let probe = arm(5, "1 => Unit::Byte, // Byte", true, ProbeFamily::MatchArm);
    assert!(shared_result_variants(&probe, &owner(body)).is_empty());
}

#[test]
fn other_families_and_lines_without_an_arrow_list_nothing() {
    let value = arm(3, "1 => Unit::Byte,", true, ProbeFamily::ReturnValue);
    assert!(shared_result_variants(&value, &owner(AFTER_REMOVAL)).is_empty());
    let no_arrow = arm(3, "Unit::Byte", true, ProbeFamily::MatchArm);
    assert!(shared_result_variants(&no_arrow, &owner(AFTER_REMOVAL)).is_empty());
}
