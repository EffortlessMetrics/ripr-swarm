#![cfg(not(ripr_lib_test_skip = "analysis::classify::boundary_pairing"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::rust_index::{CallFact, LiteralFact, OracleFact, extract_identifier_tokens};
use std::path::PathBuf;

// These units isolate semantic pairing of already-admitted oracle facts.
// Public API/runtime controls exercise the real parser-backed admission.
fn entry<'a>(
    chain: Option<&'a HelperChain>,
    rows: TestActivation<'a>,
) -> Option<WrapperEntryPairing<'a>> {
    chain.map(|chain| WrapperEntryPairing {
        chain,
        test_activation: rows,
        entry_loan: &|_, _| None,
    })
}

fn pairing_with_admitted_oracles(
    probe: &Probe,
    owner: Option<&FunctionSummary>,
    tests: &[&TestSummary],
    activation: &ActivationEvidence,
) -> bool {
    let source = owner
        .map(|owner| owner.body.to_string())
        .unwrap_or_default();
    pairing_in_owner_file(probe, owner, tests, activation, &source)
}

/// [`pairing_with_admitted_oracles`] with the owner's file holding
/// `source`, which the RIPR-SPEC-0265 `Vec` gate reads.
fn pairing_in_owner_file(
    probe: &Probe,
    owner: Option<&FunctionSummary>,
    tests: &[&TestSummary],
    activation: &ActivationEvidence,
    source: &str,
) -> bool {
    let mut index = RustIndex::default();
    if let Some(owner) = owner {
        index.insert_file_only(
            owner.file.clone(),
            crate::analysis::rust_index::summarize_file(owner.file.clone(), source.to_string()),
        );
    }
    has_same_test_boundary_oracle_pairing(
        probe,
        owner,
        tests,
        activation,
        &|_, _| true,
        &|_, _| false,
        &|_, _| None,
        None,
        &index,
    )
}

// #13625: only a whole call through a plain module path is a qualified
// entry spelling; anything else keeps the bare-name reading.
#[test]
fn path_qualified_whole_call_reads_only_a_whole_plain_path_call() {
    assert_eq!(
        path_qualified_whole_call("krate::inner::entry(10)", "entry"),
        Some("krate::inner")
    );
    assert_eq!(
        path_qualified_whole_call(" crate::entry (10) ", "entry"),
        Some("crate")
    );
    for refused in [
        "entry(10)",
        "other::entry(10).wrapping_add(1)",
        "krate::entry(10) * 0",
        "krate::entry_two(10)",
        "krate::sub_entry(10)",
        "Type::<T>::entry(10)",
        "x.krate::entry(10)",
        "::entry(10)",
        "krate::inner::entry",
    ] {
        assert_eq!(
            path_qualified_whole_call(refused, "entry"),
            None,
            "{refused}"
        );
    }
}

#[test]
fn field_assignment_row_pairs_assert_eq_call_text() {
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 53,
            text: "is_stale(&manifest)".to_string(),
            value: "manifest.version == CURRENT".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    let call = CallFact {
        line: 53,
        name: "is_stale".into(),
        text: "assert_eq!(is_stale(&manifest), true);".into(),
    };
    assert!(activation_marks_boundary_call(
        &activation,
        &call,
        std::path::Path::new("tests/a.rs")
    ));
}

/// #14726: the same line in another test file is another call.
#[test]
fn located_row_marks_only_a_call_in_its_own_file() {
    let row = |file: Option<&str>| ActivationEvidence {
        observed_values: vec![ValueFact {
            file: file.map(PathBuf::from),
            line: 5,
            text: String::new(),
            value: "flag == \"--verbose\"".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    let call = CallFact {
        line: 5,
        name: "options_from_flag".into(),
        text: "assert!(options_from_flag(\"-v\").verbose);".into(),
    };
    let here = std::path::Path::new("tests/eval_reference.rs");
    assert!(activation_marks_boundary_call(
        &row(Some("tests/eval_reference.rs")),
        &call,
        here
    ));
    assert!(!activation_marks_boundary_call(
        &row(Some("tests/t.rs")),
        &call,
        here
    ));
    // A row with no recorded file keeps the line rule.
    assert!(activation_marks_boundary_call(&row(None), &call, here));
}

#[test]
fn split_tests_do_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let boundary = test_summary(
        "boundary",
        "let _ = gate(10); let _ = gate(9);",
        vec![
            call("gate", "let _ = gate(10);"),
            call("gate", "let _ = gate(9);"),
        ],
        vec![],
        &["10", "9"],
    );
    let far = test_summary(
        "far",
        "assert_eq!(gate(100), true);",
        vec![call("gate", "assert_eq!(gate(100), true);")],
        vec![exact("assert_eq!(gate(100), true);")],
        &["100"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&boundary, &far],
            &ActivationEvidence::default(),
        ),
        "a no-oracle boundary call plus a far exact oracle must not pair"
    );
}

#[test]
fn same_call_assert_eq_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let paired = test_summary(
        "paired_boundary",
        "assert_eq!(gate(10), true);",
        vec![call("gate", "assert_eq!(gate(10), true);")],
        vec![exact("assert_eq!(gate(10), true);")],
        &["10"],
    );
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "assert_eq!(gate(10), true) must pair"
    );
}

/// #6713: `Gate::gate(10)` in the assertion is not the free `gate`;
/// the bare spelling on the same assertion is the control.
#[test]
fn same_named_type_path_call_does_not_pair_for_free_owner() {
    let probe = predicate_probe("input >= 10");
    let mut owner = gate_owner();
    owner.impl_context = crate::analysis::facts::FunctionImplContext::Free;
    let type_path = test_summary(
        "type_path_boundary",
        "let _ = gate(1); assert_eq!(Gate::gate(10), true);",
        vec![
            call("gate", "let _ = gate(1);"),
            call("gate", "assert_eq!(Gate::gate(10), true);"),
        ],
        vec![exact("assert_eq!(Gate::gate(10), true);")],
        &["1", "10"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&type_path],
            &ActivationEvidence::default(),
        ),
        "Gate::gate(10) must not pair for a free gate"
    );
    let bare = test_summary(
        "bare_boundary",
        "assert_eq!(Gate::gate(1), gate(10));",
        vec![call("gate", "assert_eq!(Gate::gate(1), gate(10));")],
        vec![exact("assert_eq!(Gate::gate(1), gate(10));")],
        &["1", "10"],
    );
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&bare],
            &ActivationEvidence::default(),
        ),
        "the bare gate(10) beside Gate::gate(1) must pair"
    );
}

#[test]
fn buried_if_expression_argument_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let buried = test_summary(
        "buried_if",
        "assert_eq!(gate(if false { 10 } else { 50 }), true);",
        vec![call(
            "gate",
            "assert_eq!(gate(if false { 10 } else { 50 }), true);",
        )],
        vec![exact(
            "assert_eq!(gate(if false { 10 } else { 50 }), true);",
        )],
        &["10", "50"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&buried],
            &ActivationEvidence::default(),
        ),
        "gate(if false {{ 10 }} else {{ 50 }}) evaluates to 50, so mentioning 10 must not pair"
    );
}

#[test]
fn buried_max_call_argument_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let buried = test_summary(
        "buried_max",
        "assert_eq!(gate(std::cmp::max(10, 50)), true);",
        vec![call(
            "gate",
            "assert_eq!(gate(std::cmp::max(10, 50)), true);",
        )],
        vec![exact("assert_eq!(gate(std::cmp::max(10, 50)), true);")],
        &["10", "50"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&buried],
            &ActivationEvidence::default(),
        ),
        "gate(std::cmp::max(10, 50)) evaluates to 50, so mentioning 10 must not pair"
    );
}

#[test]
fn buried_if_expression_in_assert_bang_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let buried = test_summary(
        "buried_assert_bang",
        "assert!(gate(if false { 10 } else { 50 }));",
        vec![call("gate", "assert!(gate(if false { 10 } else { 50 }));")],
        vec![exact("assert!(gate(if false { 10 } else { 50 }));")],
        &["10", "50"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&buried],
            &ActivationEvidence::default(),
        ),
        "a bool-owner assert!(gate(if false {{ 10 }} else {{ 50 }})) pin must not pair from a buried literal"
    );
}

#[test]
fn buried_if_expression_does_not_pair_via_activation_equality() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let buried = test_summary(
        "buried_if_activation",
        "assert_eq!(gate(if false { 10 } else { 50 }), true);",
        vec![call(
            "gate",
            "assert_eq!(gate(if false { 10 } else { 50 }), true);",
        )],
        vec![exact(
            "assert_eq!(gate(if false { 10 } else { 50 }), true);",
        )],
        &["10", "50"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(gate(if false { 10 } else { 50 }), true); | first scalar".to_string(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&buried], &activation),
        "a false activation == fact from a buried scalar must not restore pairing"
    );
}

#[test]
fn subtraction_from_boundary_literal_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut subtracted = test_summary(
        "subtracted",
        "let offset = 1;\nassert_eq!(gate(10-offset), false);",
        vec![call("gate", "assert_eq!(gate(10-offset), false);")],
        vec![exact("assert_eq!(gate(10-offset), false);")],
        &["10", "1"],
    );
    subtracted.calls[0].line = 2;
    subtracted.assertions[0].line = 2;
    subtracted.end_line = 3;
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 2,
            text: "assert_eq!(gate(10-offset), false); | first scalar".to_string(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&subtracted],
            &ActivationEvidence::default(),
        ),
        "gate(10-offset) evaluates to 9 when offset is 1, so mentioning 10 must not pair"
    );
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&subtracted], &activation),
        "a false activation == fact from 10-offset must not restore pairing"
    );
}

#[test]
fn local_bound_to_boundary_literal_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let paired = test_summary(
        "local_boundary",
        "let threshold = 10;\nassert_eq!(gate(threshold), true);",
        vec![call("gate", "assert_eq!(gate(threshold), true);")],
        vec![exact("assert_eq!(gate(threshold), true);")],
        &["10"],
    );
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "let threshold = 10; assert_eq!(gate(threshold), true) must pair"
    );
}

#[test]
fn named_constant_activation_equality_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let paired = test_summary(
        "const_boundary",
        "assert_eq!(gate(LIMIT), true);",
        vec![call("gate", "assert_eq!(gate(LIMIT), true);")],
        vec![exact("assert_eq!(gate(LIMIT), true);")],
        &["10"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(gate(LIMIT), true); | named constant".to_string(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
        "gate(LIMIT) must pair when infection already recorded input == 10"
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "gate(LIMIT) must not pair from the identifier spelling alone"
    );
}

#[test]
fn path_qualified_named_constant_activation_equality_pairs() {
    let probe = predicate_probe("items >= BULK_ITEMS");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::bulk_rate".to_string()),
        name: "bulk_rate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 6,
        body: "pub fn bulk_rate(items: u32) -> u32 { if items >= BULK_ITEMS { 90 } else { 100 } }"
            .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let paired = test_summary(
        "bulk_rate_boundary",
        "assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90);",
        vec![call(
            "bulk_rate",
            "assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90);",
        )],
        vec![exact("assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90);")],
        &["90"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90); | argument names constant BULK_ITEMS"
                .to_string(),
            value: "items == BULK_ITEMS".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
        "bulk_rate(parcels::BULK_ITEMS) must pair when infection recorded items == BULK_ITEMS"
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "parcels::BULK_ITEMS must not pair from the path spelling alone"
    );
}

#[test]
fn named_constant_pairs_despite_compound_unrelated_argument() {
    let probe = predicate_probe("input >= 10");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::gate".to_string()),
        name: "gate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: "pub fn gate(input: u32, context: u32) -> bool { input >= 10 }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let paired = test_summary(
        "const_with_context",
        "assert_eq!(gate(LIMIT, make_context()), true);",
        vec![call(
            "gate",
            "assert_eq!(gate(LIMIT, make_context()), true);",
        )],
        vec![exact("assert_eq!(gate(LIMIT, make_context()), true);")],
        &["10"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(gate(LIMIT, make_context()), true); | named constant".to_string(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
        "gate(LIMIT, make_context()) must pair when infection recorded input == 10 on the compared parameter"
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "without the activation == fact, LIMIT plus a compound extra argument must not pair"
    );
}

#[test]
fn compound_compared_argument_does_not_pair_via_unrelated_identifier() {
    let probe = predicate_probe("input >= 10");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::gate".to_string()),
        name: "gate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: "pub fn gate(input: u32, marker: u32) -> bool { input >= 10 }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let buried = test_summary(
        "buried_with_marker",
        "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true);",
        vec![call(
            "gate",
            "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true);",
        )],
        vec![exact(
            "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true);",
        )],
        &["10", "50"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(gate(if false { 10 } else { 50 }, LIMIT), true); | first scalar"
                .to_string(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&buried], &activation),
        "a compound compared argument must not pair just because an extra argument is an identifier"
    );
}

#[test]
fn aliased_operand_buried_literal_does_not_pair_via_activation() {
    let probe = predicate_probe("amount >= threshold");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::gate".to_string()),
        name: "gate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 5,
        body: "pub fn gate(raw: u32, threshold: u32) -> bool {\n    let amount = raw;\n    amount >= threshold\n}"
            .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let buried = test_summary(
        "aliased_buried",
        "assert_eq!(gate(if false { 10 } else { 50 }, 10), true);",
        vec![call(
            "gate",
            "assert_eq!(gate(if false { 10 } else { 50 }, 10), true);",
        )],
        vec![exact(
            "assert_eq!(gate(if false { 10 } else { 50 }, 10), true);",
        )],
        &["10", "50"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(gate(if false { 10 } else { 50 }, 10), true); | first scalar"
                .to_string(),
            value: "amount == threshold".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&buried], &activation),
        "a buried literal on an aliased input must not pair just because the named parameter is a literal"
    );
}

#[test]
fn aliased_operand_named_constant_activation_still_pairs() {
    let probe = predicate_probe("amount >= threshold");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::gate".to_string()),
        name: "gate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 5,
        body: "pub fn gate(raw: u32, threshold: u32) -> bool {\n    let amount = raw;\n    amount >= threshold\n}"
            .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let paired = test_summary(
        "aliased_const",
        "assert_eq!(gate(LIMIT, 10), true);",
        vec![call("gate", "assert_eq!(gate(LIMIT, 10), true);")],
        vec![exact("assert_eq!(gate(LIMIT, 10), true);")],
        &["10"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(gate(LIMIT, 10), true); | named constant".to_string(),
            value: "amount == threshold".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
        "gate(LIMIT, 10) must still pair on an aliased operand when every argument is a name or literal"
    );
}

#[test]
fn typed_literal_argument_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let paired = test_summary(
        "typed_literal",
        "assert_eq!(gate(10u32), true);",
        vec![call("gate", "assert_eq!(gate(10u32), true);")],
        vec![exact("assert_eq!(gate(10u32), true);")],
        &["10"],
    );
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "assert_eq!(gate(10u32), true) is the boundary literal itself and must pair"
    );
}

#[test]
fn same_test_split_calls_do_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mixed = test_summary(
        "mixed",
        "let _ = gate(10);\nassert_eq!(gate(100), true);",
        vec![
            call("gate", "let _ = gate(10);"),
            call("gate", "assert_eq!(gate(100), true);"),
        ],
        vec![exact("assert_eq!(gate(100), true);")],
        &["10", "100"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&mixed],
            &ActivationEvidence::default(),
        ),
        "boundary call and far oracle in the same test still need the oracle on the boundary call"
    );
}

#[test]
fn same_line_split_calls_do_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mixed = test_summary(
        "mixed",
        "let _ = gate(10); assert_eq!(gate(100), true);",
        vec![
            call("gate", "let _ = gate(10); assert_eq!(gate(100), true);"),
            call("gate", "let _ = gate(10); assert_eq!(gate(100), true);"),
        ],
        vec![exact("let _ = gate(10); assert_eq!(gate(100), true);")],
        &["10", "100"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&mixed],
            &ActivationEvidence::default(),
        ),
        "a same-line unasserted boundary call plus a far exact oracle must not pair"
    );
}

#[test]
fn irrelevant_argument_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::gate".to_string()),
        name: "gate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: "pub fn gate(input: u32, marker: u32) -> bool { input >= 10 }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let far = test_summary(
        "far",
        "assert_eq!(gate(100, 10), true);",
        vec![call("gate", "assert_eq!(gate(100, 10), true);")],
        vec![exact("assert_eq!(gate(100, 10), true);")],
        &["100", "10"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&far],
            &ActivationEvidence::default(),
        ),
        "a boundary literal in an unused argument must not pair"
    );
}

#[test]
fn shadowed_boundary_binding_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut shadowed = test_summary(
        "shadowed",
        "let got = gate(10);\nlet got = gate(100);\nassert_eq!(got, true);",
        vec![
            call("gate", "let got = gate(10);"),
            call("gate", "let got = gate(100);"),
        ],
        vec![exact("assert_eq!(got, true);")],
        &["10", "100"],
    );
    shadowed.calls[0].line = 1;
    shadowed.calls[1].line = 2;
    shadowed.assertions[0].line = 3;
    shadowed.end_line = 4;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&shadowed],
            &ActivationEvidence::default(),
        ),
        "asserting a binding that later shadows the boundary result must not pair"
    );
}

#[test]
fn short_let_bound_name_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut bound = test_summary(
        "bound",
        "let x = gate(10);\nassert_eq!(x, true);",
        vec![call("gate", "let x = gate(10);")],
        vec![exact("assert_eq!(x, true);")],
        &["10"],
    );
    bound.calls[0].line = 1;
    bound.assertions[0].line = 2;
    bound.end_line = 3;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&bound],
            &ActivationEvidence::default(),
        ),
        "let x = gate(10); assert_eq!(x, true) must pair"
    );
}

#[test]
fn let_bound_boundary_call_asserted_later_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut bound = test_summary(
        "bound",
        "let got = gate(10);\nassert_eq!(got, true);",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    bound.calls[0].line = 1;
    bound.assertions[0].line = 2;
    bound.end_line = 3;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&bound],
            &ActivationEvidence::default(),
        ),
        "let got = gate(10); assert_eq!(got, true) must pair"
    );
}

#[test]
fn typed_let_bound_boundary_call_asserted_later_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut bound = test_summary(
        "bound",
        "let got: bool = gate(10);\nassert_eq!(got, true);",
        vec![call("gate", "let got: bool = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    bound.calls[0].line = 1;
    bound.assertions[0].line = 2;
    bound.end_line = 3;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&bound],
            &ActivationEvidence::default(),
        ),
        "let got: bool = gate(10); assert_eq!(got, true) must pair"
    );
}

#[test]
fn post_assertion_mutation_does_not_void_an_earlier_assertion_pairing() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut late_mut = test_summary(
        "late_mut",
        "let mut got = gate(10);\nassert_eq!(got, true);\ngot = false;",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    late_mut.calls[0].line = 1;
    late_mut.assertions[0].line = 2;
    late_mut.end_line = 4;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&late_mut],
            &ActivationEvidence::default(),
        ),
        "a mutation after the assertion must not void pairing for that assertion (#7042 item 1)"
    );
    let mut early_mut = test_summary(
        "early_mut",
        "let mut got = gate(10);\ngot = false;\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    early_mut.calls[0].line = 1;
    early_mut.assertions[0].line = 3;
    early_mut.end_line = 4;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&early_mut],
            &ActivationEvidence::default(),
        ),
        "pre-assertion mutation must still void the binding (#7004 control)"
    );
}

#[test]
fn block_comment_interior_mutation_does_not_void_the_binding() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut commented = test_summary(
        "commented",
        "let got = gate(10);\n/* got = true; */\nassert_eq!(got, true);",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    commented.calls[0].line = 1;
    commented.assertions[0].line = 3;
    commented.end_line = 4;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&commented],
            &ActivationEvidence::default(),
        ),
        "a mutation-shaped substring inside a block comment must not void (#7042 item 2)"
    );
}

#[test]
fn inner_block_mutation_does_not_void_an_outer_boundary_binding() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut nested = test_summary(
        "nested",
        "let got = gate(10);\n{\n    let mut got = false;\n    got = true;\n}\nassert_eq!(got, true);",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    nested.calls[0].line = 1;
    nested.assertions[0].line = 6;
    nested.end_line = 7;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&nested],
            &ActivationEvidence::default(),
        ),
        "inner-scope mutation of a shadow name must not void the outer boundary binding (#7042 item 3)"
    );
    let mut inner_assert = test_summary(
        "inner_assert",
        "let got = gate(10);\n{\n    let got = true;\n    assert_eq!(got, true);\n}",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    inner_assert.calls[0].line = 1;
    inner_assert.assertions[0].line = 3;
    inner_assert.end_line = 5;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&inner_assert],
            &ActivationEvidence::default(),
        ),
        "an inner non-boundary shadow assertion must not pair through the outer boundary binding"
    );
    let mut sibling_blocks = test_summary(
        "sibling_blocks",
        "let got = gate(100);\n{\n    let got = gate(10);\n}\n{\n    assert_eq!(got, true);\n}",
        vec![
            call("gate", "let got = gate(100);"),
            call("gate", "let got = gate(10);"),
        ],
        vec![exact("assert_eq!(got, true);")],
        &["100", "10"],
    );
    sibling_blocks.calls[0].line = 1;
    sibling_blocks.calls[1].line = 2;
    sibling_blocks.assertions[0].line = 5;
    sibling_blocks.end_line = 6;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&sibling_blocks],
            &ActivationEvidence::default(),
        ),
        "a sibling block's boundary binding must not pair an outer far-input assertion"
    );
    let mut inner_borrow = test_summary(
        "inner_borrow",
        "let mut got = gate(10);\n{\n    let r = &mut got;\n    *r = true;\n}\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    inner_borrow.calls[0].line = 1;
    inner_borrow.assertions[0].line = 5;
    inner_borrow.end_line = 6;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&inner_borrow],
            &ActivationEvidence::default(),
        ),
        "a mutable borrow of an outer binding inside a block must void pairing"
    );
}

#[test]
fn reassigned_boundary_binding_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut rebound = test_summary(
        "rebound",
        "let mut got = gate(10);\ngot = true;\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    rebound.calls[0].line = 1;
    rebound.assertions[0].line = 3;
    rebound.end_line = 4;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&rebound],
            &ActivationEvidence::default(),
        ),
        "asserting a binding reassigned after the boundary call must not pair"
    );
    let same_line = test_summary(
        "same_line_rebound",
        "let got = gate(10); got = true; assert_eq!(got, true);",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&same_line],
            &ActivationEvidence::default(),
        ),
        "a same-line post-let reassignment voids the binding too"
    );
}

#[test]
fn compound_assigned_boundary_binding_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut compounded = test_summary(
        "compounded",
        "let mut got = gate(10);\ngot |= true;\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    compounded.calls[0].line = 1;
    compounded.assertions[0].line = 3;
    compounded.end_line = 4;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&compounded],
            &ActivationEvidence::default(),
        ),
        "asserting a binding compound-assigned after the boundary call must not pair"
    );
}

#[test]
fn mutably_borrowed_boundary_binding_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut borrowed = test_summary(
        "borrowed",
        "let mut got = gate(10);\nlet r = &mut got;\n*r = true;\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    borrowed.calls[0].line = 1;
    borrowed.assertions[0].line = 4;
    borrowed.end_line = 5;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&borrowed],
            &ActivationEvidence::default(),
        ),
        "asserting a binding mutably borrowed after the boundary call must not pair"
    );
}

#[test]
fn lifetime_annotated_borrow_voids_the_binding() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut borrowed = test_summary(
        "borrowed_lifetime",
        "let mut got = gate(10);\nlet r = &'a mut got;\n*r = true;\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    borrowed.calls[0].line = 1;
    borrowed.assertions[0].line = 4;
    borrowed.end_line = 5;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&borrowed],
            &ActivationEvidence::default(),
        ),
        "a lifetime-annotated mutable borrow must void the binding through the masked path"
    );
}

#[test]
fn unmutated_let_mut_binding_still_pairs() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut bound = test_summary(
        "bound_mut",
        "let mut got = gate(10);\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    bound.calls[0].line = 1;
    bound.assertions[0].line = 2;
    bound.end_line = 3;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&bound],
            &ActivationEvidence::default(),
        ),
        "let mut alone must not void the binding"
    );
    let mut rebound_then_bound = test_summary(
        "rebound_then_bound",
        "let mut got = false;\ngot = true;\nlet got = gate(10);\nassert_eq!(got, true);",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    rebound_then_bound.calls[0].line = 3;
    rebound_then_bound.assertions[0].line = 4;
    rebound_then_bound.end_line = 5;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&rebound_then_bound],
            &ActivationEvidence::default(),
        ),
        "a mutation before the boundary let must not void the fresh binding"
    );
}

#[test]
fn newline_split_reassignment_voids_the_binding() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut split = test_summary(
        "newline_split_rebound",
        "let mut got = gate(10);\ngot\n= true;\nassert_eq!(got, true);",
        vec![call("gate", "let mut got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    split.calls[0].line = 1;
    split.assertions[0].line = 4;
    split.end_line = 5;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&split],
            &ActivationEvidence::default(),
        ),
        "got\\n= true must void the binding the same way got = true does"
    );
    let mut unmutated_multiline = test_summary(
        "unmutated_multiline",
        "let got = gate(10);\nassert_eq!(\n    got,\n    true\n);",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(\n    got,\n    true\n);")],
        &["10"],
    );
    unmutated_multiline.calls[0].line = 1;
    unmutated_multiline.assertions[0].line = 2;
    unmutated_multiline.end_line = 6;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&unmutated_multiline],
            &ActivationEvidence::default(),
        ),
        "a multiline exact assertion on an unmutated binding must still pair"
    );
    let mut unmutated_block = test_summary(
        "unmutated_block",
        "if true {\n    let got = gate(10);\n    assert_eq!(got, true);\n}",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10"],
    );
    unmutated_block.calls[0].line = 2;
    unmutated_block.assertions[0].line = 3;
    unmutated_block.end_line = 5;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&unmutated_block],
            &ActivationEvidence::default(),
        ),
        "an unmutated let on its own line inside a block must still pair"
    );
}

#[test]
fn quoted_boundary_argument_on_a_let_bound_call_still_pairs() {
    let probe = predicate_probe("input == \"alpha\"");
    let mut owner = gate_owner();
    owner.body = "pub fn gate(input: &str) -> bool { input == \"alpha\" }".into();
    let mut bound = test_summary(
        "quoted_bound",
        "let got = gate(\"alpha\");\nassert_eq!(got, true);",
        vec![call("gate", "let got = gate(\"alpha\");")],
        vec![exact("assert_eq!(got, true);")],
        &[],
    );
    bound.calls[0].line = 1;
    bound.assertions[0].line = 2;
    bound.end_line = 3;
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: String::new(),
            value: "input == \"alpha\"".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&bound], &activation),
        "gate(\"alpha\") must keep the let-bound call on the boundary; masking is only for mutation"
    );
}

#[test]
fn string_interior_let_does_not_replace_a_real_binding() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut off_boundary = test_summary(
        "string_let_false_credit",
        "let got = gate(5);\nlet _s = \"\nlet got = gate(10);\n\";\nassert_eq!(got, true);",
        vec![call("gate", "let got = gate(5);")],
        vec![exact("assert_eq!(got, true);")],
        &["5", "10"],
    );
    off_boundary.calls[0].line = 1;
    off_boundary.assertions[0].line = 5;
    off_boundary.end_line = 6;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&off_boundary],
            &ActivationEvidence::default(),
        ),
        "a let that exists only inside a string must not promote an off-boundary binding"
    );
    let mut real_boundary = test_summary(
        "string_let_no_clobber",
        "let got = gate(10);\nlet _s = \"\nlet got = gate(5);\n\";\nassert_eq!(got, true);",
        vec![call("gate", "let got = gate(10);")],
        vec![exact("assert_eq!(got, true);")],
        &["10", "5"],
    );
    real_boundary.calls[0].line = 1;
    real_boundary.assertions[0].line = 5;
    real_boundary.end_line = 6;
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&real_boundary],
            &ActivationEvidence::default(),
        ),
        "a string-interior let must not clobber a real unmutated boundary binding"
    );
}

#[test]
fn segment_mutation_detector_reads_assignments_and_borrows() {
    for mutation in [
        "got = true",
        "got=true",
        "got = 1",
        "got += 1",
        "got -= 1",
        "got *= 2",
        "got /= 2",
        "got %= 2",
        "got &= mask",
        "got |= flag",
        "got ^= mask",
        "got <<= 1",
        "got >>= 1",
        "*got = true",
        "foo(); got = true",
    ] {
        assert!(
            segment_mutates_bound_name(mutation, "got"),
            "{mutation} must void got"
        );
    }
    for borrow in [
        "&mut got",
        "&mut  got",
        "& mut got",
        "&'a mut got",
        "&'static mut got",
        "&'_ mut got",
        "foo(&mut got)",
        "let r = &mut got",
        "let r: &'a mut bool = &mut got",
    ] {
        assert!(
            segment_mutates_bound_name(borrow, "got"),
            "{borrow} must void got"
        );
    }
    for innocent in [
        "assert_eq!(got, true)",
        "assert!(got == true)",
        "assert!(got != true)",
        "if got { true } else { false }",
        "match x { got => true }",
        "let x = got",
        "foo(got)",
        "got.foo()",
        "&got",
        "got + 1 == 2",
        "0..got",
    ] {
        assert!(
            !segment_mutates_bound_name(innocent, "got"),
            "{innocent} must not void got"
        );
    }
    assert!(!segment_mutates_bound_name("got0 = true", "got"));
    assert!(!segment_mutates_bound_name("mygot = true", "got"));
    assert!(!segment_mutates_bound_name("", "got"));
    assert!(!segment_mutates_bound_name("got = true", ""));
}

#[test]
fn let_binding_name_requires_keyword_boundary_and_allows_type_ascription() {
    assert_eq!(
        let_binding_name("let got = gate(10);").as_deref(),
        Some("got")
    );
    assert_eq!(
        let_binding_name("let mut got = gate(10);").as_deref(),
        Some("got")
    );
    assert_eq!(
        let_binding_name("let got: bool = gate(10);").as_deref(),
        Some("got")
    );
    assert_eq!(
        let_binding_name("let mut got: bool = gate(10);").as_deref(),
        Some("got")
    );
    assert_eq!(let_binding_name("letter = gate(10);"), None);
    assert_eq!(let_binding_name("let_got = gate(10);"), None);
    assert_eq!(let_binding_name("let _ = gate(10);"), None);
}

#[test]
fn pairing_argument_values_keep_direct_inputs_and_drop_buried_literals() {
    let local = test_summary(
        "local",
        "let threshold = 10;\nassert_eq!(gate(threshold), true);",
        vec![],
        vec![],
        &["10"],
    );
    assert_eq!(
        pairing_argument_values(
            &local,
            "10",
            crate::analysis::classify::argument_fold::FoldScope::default()
        ),
        vec!["10".to_string()]
    );
    assert_eq!(
        pairing_argument_values(
            &local,
            "10u32",
            crate::analysis::classify::argument_fold::FoldScope::default()
        ),
        vec!["10".to_string()]
    );
    assert_eq!(
        pairing_argument_values(
            &local,
            "-10",
            crate::analysis::classify::argument_fold::FoldScope::default()
        ),
        vec!["-10".to_string()]
    );
    assert!(
        pairing_argument_values(
            &local,
            "10-offset",
            crate::analysis::classify::argument_fold::FoldScope::default()
        )
        .is_empty(),
        "subtraction of a local is not the boundary literal"
    );
    assert!(argument_is_whole_numeric_literal("1.5e-3"));
    assert!(argument_is_whole_numeric_literal("-10"));
    assert!(argument_is_whole_numeric_literal("10u32"));
    assert!(!argument_is_whole_numeric_literal("10-offset"));
    assert!(!argument_is_whole_numeric_literal("10+1"));
    assert_eq!(
        pairing_argument_values(
            &local,
            "threshold",
            crate::analysis::classify::argument_fold::FoldScope::default()
        ),
        vec!["10".to_string()]
    );
    assert!(
        pairing_argument_values(
            &local,
            "if false { 10 } else { 50 }",
            crate::analysis::classify::argument_fold::FoldScope::default()
        )
        .is_empty(),
        "an if-expression that mentions 10 is not the boundary input"
    );
    assert!(
        pairing_argument_values(
            &local,
            "std::cmp::max(10, 50)",
            crate::analysis::classify::argument_fold::FoldScope::default()
        )
        .is_empty(),
        "a call that mentions 10 is not the boundary input"
    );
    assert!(
        pairing_argument_values(
            &local,
            "LIMIT",
            crate::analysis::classify::argument_fold::FoldScope::default()
        )
        .is_empty(),
        "an unresolved name is not a pairing argument; infection == facts cover named constants"
    );
    assert!(
        pairing_argument_values(
            &local,
            "parcels::BULK_ITEMS",
            crate::analysis::classify::argument_fold::FoldScope::default()
        )
        .is_empty(),
        "a path-qualified constant is not a pairing argument value; infection == facts cover it"
    );
    assert!(argument_is_path_identifier("parcels::BULK_ITEMS"));
    assert!(argument_is_activation_fallback_shape("parcels::BULK_ITEMS"));
    assert!(!argument_is_path_identifier("std::cmp::max(10, 50)"));
    assert!(!argument_is_activation_fallback_shape(
        "std::cmp::max(10, 50)"
    ));
}

#[test]
fn two_parameter_equal_args_in_assert_eq_pair() {
    let probe = predicate_probe("amount >= discount_threshold");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::discounted_total".to_string()),
        name: "discounted_total".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 6,
        body: "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 { amount }"
            .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let paired = test_summary(
        "equality_threshold_discounts",
        "assert_eq!(discounted_total(100, 100), 90);",
        vec![call(
            "discounted_total",
            "assert_eq!(discounted_total(100, 100), 90);",
        )],
        vec![exact("assert_eq!(discounted_total(100, 100), 90);")],
        &["100", "90"],
    );
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "equal parameter arguments in the asserted owner call must pair"
    );
}

#[test]
fn weak_assertion_on_boundary_call_does_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let weak = test_summary(
        "smoke",
        "assert!(gate(10));",
        vec![call("gate", "assert!(gate(10));")],
        vec![OracleFact {
            line: 1,
            text: "assert!(gate(10));".to_string(),
            kind: OracleKind::RelationalCheck,
            strength: OracleStrength::Weak,
            observed_tokens: extract_identifier_tokens("assert!(gate(10));"),
            ok_value_observed: None,
        }],
        &["10"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&weak],
            &ActivationEvidence::default(),
        ),
        "a weak oracle on the boundary call is not a discriminating pairing"
    );
}

#[test]
fn activation_equality_fact_pairs_when_call_args_are_not_probe_literals() {
    let probe = predicate_probe("final_label == \"alpha\"");
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::classify".to_string()),
        name: "classify".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 9,
        end_line: 16,
        body: "pub fn classify(input: &str) -> &'static str { input }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let paired = test_summary(
        "word_label_is_word",
        "assert_eq!(classify(\"word\"), \"word\");",
        vec![call(
            "classify",
            "assert_eq!(classify(\"word\"), \"word\");",
        )],
        vec![exact("assert_eq!(classify(\"word\"), \"word\");")],
        &["word"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "assert_eq!(classify(\"word\"), \"word\"); | helper hop".to_string(),
            value: "final_label == \"alpha\"".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&paired], &activation),
        "an activation == fact on the asserted owner call must pair even when the call args are not the probe literals"
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&paired],
            &ActivationEvidence::default(),
        ),
        "without the activation == fact, classify(\"word\") must not pair against final_label == \"alpha\""
    );
}

fn wrapper_chain(wrapper_body: &str) -> HelperChain {
    let mut wrapper = gate_owner();
    wrapper.name = "order_discount".to_string();
    wrapper.id = SymbolId("src/lib.rs::order_discount".to_string());
    wrapper.body = wrapper_body.to_string().into();
    HelperChain {
        hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
            caller: wrapper,
            call_text: "if is_bulk(qty) {".to_string(),
            arguments: vec!["qty".to_string()],
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        }],
        stop_above: None,
    }
}

fn bulk_owner() -> FunctionSummary {
    let mut owner = gate_owner();
    owner.name = "is_bulk".to_string();
    owner.id = SymbolId("src/lib.rs::is_bulk".to_string());
    owner.body = "fn is_bulk(qty: u32) -> bool { 10 <= qty }"
        .to_string()
        .into();
    owner
}

fn transferred_boundary_row(line: usize, assertion: &str) -> ActivationEvidence {
    ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line,
            text: format!("{assertion} | exact input qty = 10; literal operand 10 = 10"),
            value: "qty == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    }
}

const FORWARDING_WRAPPER: &str =
    "pub fn order_discount(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else { 0 }\n}";

// #6694 / #6672: the wrapper's exact pin on the boundary input pairs with
// the private helper's boundary when the wrapper forwards the helper's
// result to its return and activation bound the row down the chain.
#[test]
fn forwarding_wrapper_oracle_pairs_with_the_helper_boundary() {
    let probe = predicate_probe("10 <= qty");
    let owner = bulk_owner();
    let assertion = "assert_eq!(order_discount(10), 5);";
    let test = test_summary(
        "ten_items_earn_the_bulk_discount",
        assertion,
        vec![call("order_discount", assertion)],
        vec![exact(assertion)],
        &["10", "5"],
    );
    let activation = transferred_boundary_row(1, assertion);
    let chain = wrapper_chain(FORWARDING_WRAPPER);
    let pairs = |chain: Option<&HelperChain>, activation: &ActivationEvidence| {
        has_same_test_boundary_oracle_pairing(
            &probe,
            Some(&owner),
            &[&test],
            activation,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            entry(chain, &|_| activation.clone()),
            &RustIndex::default(),
        )
    };
    assert!(pairs(Some(&chain), &activation));
    // Discriminating controls: no chain, no transferred boundary row,
    // or a wrapper that drops the helper's result never pair.
    assert!(!pairs(None, &activation));
    assert!(!pairs(Some(&chain), &ActivationEvidence::default()));
    let dropping = wrapper_chain(
        "pub fn order_discount(qty: u32) -> u32 {\n    let _ = is_bulk(qty);\n    5\n}",
    );
    assert!(!pairs(Some(&dropping), &activation));
}

#[test]
fn wrapper_oracle_off_the_boundary_line_does_not_pair() {
    // The boundary row sits on a call with no oracle; the asserted
    // wrapper call is a far input on another line.
    let probe = predicate_probe("10 <= qty");
    let owner = bulk_owner();
    let boundary_call = "let _ = order_discount(10);";
    let far = "assert_eq!(order_discount(12), 5);";
    let mut far_oracle = exact(far);
    far_oracle.line = 2;
    let test = test_summary(
        "split",
        &format!("{boundary_call}\n{far}"),
        vec![call("order_discount", boundary_call)],
        vec![far_oracle],
        &["10", "12", "5"],
    );
    let activation = transferred_boundary_row(1, boundary_call);
    assert!(!has_same_test_boundary_oracle_pairing(
        &probe,
        Some(&owner),
        &[&test],
        &activation,
        &|_, _| true,
        &|_, _| false,
        &|_, _| None,
        entry(Some(&wrapper_chain(FORWARDING_WRAPPER)), &|_| activation
            .clone()),
        &RustIndex::default(),
    ));
}

fn pairs_through_forwarding_wrapper(
    assertion: &str,
    activation: &ActivationEvidence,
    wrapper_body: &str,
) -> bool {
    let test = test_summary(
        "wrapper_pin",
        assertion,
        vec![call("order_discount", assertion)],
        vec![exact(assertion)],
        &["10"],
    );
    has_same_test_boundary_oracle_pairing(
        &predicate_probe("10 <= qty"),
        Some(&bulk_owner()),
        &[&test],
        activation,
        &|_, _| true,
        &|_, _| false,
        &|_, _| None,
        entry(Some(&wrapper_chain(wrapper_body)), &|_| activation.clone()),
        &RustIndex::default(),
    )
}

// #6780 review N1: a same-line direct owner call at the boundary must
// not pair a far wrapper pin through the line-level row.
#[test]
fn same_line_owner_row_does_not_pair_a_far_wrapper_pin() {
    let line = "let ok = is_bulk(10); assert_eq!(order_discount(3), 0);";
    let mut oracle = exact("assert_eq!(order_discount(3), 0);");
    oracle.line = 1;
    let test = test_summary(
        "same_line",
        line,
        vec![call("is_bulk", line), call("order_discount", line)],
        vec![oracle],
        &["10", "3", "0"],
    );
    assert!(!has_same_test_boundary_oracle_pairing(
        &predicate_probe("10 <= qty"),
        Some(&bulk_owner()),
        &[&test],
        &transferred_boundary_row(1, line),
        &|_, _| true,
        &|_, _| false,
        &|_, _| None,
        entry(Some(&wrapper_chain(FORWARDING_WRAPPER)), &|_| {
            transferred_boundary_row(1, line)
        }),
        &RustIndex::default(),
    ));
}

// #6780 review N2: the entry guard refuses a second entry call and an
// assertion that also names the owner.
#[test]
fn entry_guard_refuses_repeated_entry_calls_and_owner_mentions() {
    let repeated = "assert_eq!(order_discount(10), order_discount(10));";
    assert!(!pairs_through_forwarding_wrapper(
        repeated,
        &transferred_boundary_row(1, repeated),
        FORWARDING_WRAPPER,
    ));
    // Two owner calls keep the owner-call fallback out of the way, so
    // only the entry path could pair here.
    let names_owner =
        "assert_eq!(order_discount(10), u32::from(is_bulk(1)) * 5 + u32::from(is_bulk(2)));";
    assert!(!pairs_through_forwarding_wrapper(
        names_owner,
        &transferred_boundary_row(1, names_owner),
        FORWARDING_WRAPPER,
    ));
    // #6780 review round 2: a scalar buried in a compound entry
    // argument is not the input the wrapper receives.
    for buried in [
        "assert_eq!(order_discount(std::cmp::max(10, 50)), 5);",
        "assert_eq!(order_discount(10 * 2), 5);",
        "assert_eq!(order_discount(10 + extra), 5);",
        "assert_eq!(order_discount(10.max(cap)), 5);",
    ] {
        assert!(
            !pairs_through_forwarding_wrapper(
                buried,
                &transferred_boundary_row(1, buried),
                FORWARDING_WRAPPER,
            ),
            "{buried} must not pair"
        );
    }
    // Control: the plain pin pairs.
    let plain = "assert_eq!(order_discount(10), 5);";
    assert!(pairs_through_forwarding_wrapper(
        plain,
        &transferred_boundary_row(1, plain),
        FORWARDING_WRAPPER,
    ));
}

// #6780 review (CodeRabbit): a transferred boundary row from test A must
// not pair test B's wrapper pin on the same line in another file. Both
// write the same entry call text; only A binds `qty` to the boundary.
#[test]
fn another_tests_same_line_row_does_not_pair_the_wrapper_pin() {
    let probe = predicate_probe("10 <= qty");
    let owner = bulk_owner();
    let line = "assert_eq!(order_discount(qty), 5);";
    let mut boundary_test = test_summary(
        "boundary_input_without_admitted_oracle",
        &format!("let qty = 10;\n{line}"),
        vec![call("order_discount", line)],
        Vec::new(),
        &["10", "5"],
    );
    boundary_test.file = PathBuf::from("tests/a.rs");
    let mut far_oracle = exact(line);
    far_oracle.line = 2;
    let mut far_test = test_summary(
        "far_input_with_oracle",
        &format!("let qty = 3;\n{line}"),
        vec![call("order_discount", line)],
        vec![far_oracle],
        &["3", "5"],
    );
    far_test.file = PathBuf::from("tests/b.rs");
    // The run-wide row carries only line and text: it cannot name A.
    let run_wide = transferred_boundary_row(2, line);
    let own_rows = |test: &TestSummary| {
        if test.file == boundary_test.file && test.name == boundary_test.name {
            transferred_boundary_row(2, line)
        } else {
            ActivationEvidence::default()
        }
    };
    let chain = wrapper_chain(FORWARDING_WRAPPER);
    assert!(!has_same_test_boundary_oracle_pairing(
        &probe,
        Some(&owner),
        &[&boundary_test, &far_test],
        &run_wide,
        &|_, _| true,
        &|_, _| false,
        &|_, _| None,
        entry(Some(&chain), &own_rows),
        &RustIndex::default(),
    ));
    // Control: the same far test pairs when its own rows hold the boundary.
    assert!(has_same_test_boundary_oracle_pairing(
        &probe,
        Some(&owner),
        &[&boundary_test, &far_test],
        &run_wide,
        &|_, _| true,
        &|_, _| false,
        &|_, _| None,
        entry(Some(&chain), &|_| transferred_boundary_row(2, line)),
        &RustIndex::default(),
    ));
}

// #6780 review B1 / B3: a wrapper that rebinds the forwarded parameter,
// or branches into a computed value, does not pair.
#[test]
fn rebinding_or_computed_branch_wrappers_do_not_pair() {
    let plain = "assert_eq!(order_discount(10), 5);";
    let row = transferred_boundary_row(1, plain);
    for body in [
        "pub fn order_discount(qty: u32) -> u32 {\n    let qty = qty * 2;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn order_discount(mut qty: u32) -> u32 {\n    qty += 1;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn order_discount(qty: u32) -> u32 {\n    if is_bulk(qty) { qty / 2 } else { 5 }\n}",
    ] {
        assert!(
            !pairs_through_forwarding_wrapper(plain, &row, body),
            "{body}"
        );
    }
}

/// #6713: a same-line receiver call `w.classify(..)` is not a second
/// call of a free `classify`, so the line still names the free owner
/// once and its activation `==` fact pairs. A non-free owner keeps
/// counting both calls and refuses the line-level fallback.
#[test]
fn free_owner_line_fallback_ignores_same_named_receiver_call() {
    let probe = predicate_probe("final_label == \"alpha\"");
    let line = "assert_eq!(classify(\"word\"), w.classify(\"x\"));";
    let test = test_summary(
        "word_label",
        line,
        vec![call("classify", line)],
        vec![exact(line)],
        &["word"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: format!("{line} | helper hop"),
            value: "final_label == \"alpha\"".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    let mut owner = gate_owner();
    owner.name = "classify".to_string();
    owner.impl_context = crate::analysis::facts::FunctionImplContext::Free;
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
        "w.classify(..) is not a call of the free classify"
    );
    owner.impl_context = crate::analysis::facts::FunctionImplContext::Unknown;
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
        "an owner reachable through a receiver keeps both calls ambiguous"
    );
}

#[test]
fn comments_and_strings_in_operands_do_not_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let mut commented = test_summary(
        "commented",
        "let got = gate(10);\nassert_eq!(gate(50), true /* got */);",
        vec![
            call("gate", "let got = gate(10);"),
            call("gate", "assert_eq!(gate(50), true /* got */);"),
        ],
        vec![exact("assert_eq!(gate(50), true /* got */);")],
        &["10", "50"],
    );
    commented.calls[1].line = 2;
    commented.assertions[0].line = 2;
    commented.end_line = 3;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&commented],
            &ActivationEvidence::default(),
        ),
        "a boundary binding named only in an operand comment must not pair"
    );
    let quoted = test_summary(
        "quoted",
        "assert_eq!(gate(50), true, \"{}\", \"gate(10)\"); assert_eq!(gate(50) /* gate(10) */, true);",
        vec![call("gate", "assert_eq!(gate(50) /* gate(10) */, true);")],
        vec![exact("assert_eq!(gate(50) /* gate(10) */, true);")],
        &["10", "50"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&quoted],
            &ActivationEvidence::default(),
        ),
        "an owner call spelled inside a comment is not a boundary call"
    );
}

#[test]
fn quoted_owner_text_on_the_line_keeps_the_activation_fallback() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let line = "let note = \"gate(50)\"; assert!(gate(n));";
    let quoted = test_summary(
        "quoted",
        line,
        vec![call("gate", line)],
        vec![exact("assert!(gate(n));")],
        &[],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: String::new(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&quoted], &activation),
        "a quoted owner spelling is not a second call on the line"
    );
}

#[test]
fn a_line_at_the_call_fact_budget_keeps_the_activation_fallback_closed() {
    use crate::analysis::extract::MAX_CALL_FACTS_PER_LINE;
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let line = "assert!(gate(n));";
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: String::new(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    let with_facts = |count: usize| {
        test_summary(
            "budget",
            line,
            (0..count).map(|_| call("gate", line)).collect(),
            vec![exact(line)],
            &[],
        )
    };
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&with_facts(MAX_CALL_FACTS_PER_LINE - 1)],
            &activation
        ),
        "control: a line one fact under the budget keeps the fallback"
    );
    // Identical facts count once, so only the budget guard refuses.
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&with_facts(MAX_CALL_FACTS_PER_LINE)],
            &activation
        ),
        "a line at the budget may have dropped another owner call"
    );
}

#[test]
fn a_fact_from_another_test_file_does_not_pair_a_loan_call_on_the_same_line() {
    let (test, assertion, loan, mut activation) = loan_case(CHECK, "check(10, true);", 2);
    // A fact that names its source file pairs only inside that file: a
    // second file's call on the same line with the same text is a
    // different call (#9509 review).
    activation.observed_values[0].file = Some(test.file.clone());
    assert!(loan_pairs(&test, &assertion, &loan, &activation), "control");
    activation.observed_values[0].file = Some(std::path::PathBuf::from("tests/other.rs"));
    assert!(!loan_pairs(&test, &assertion, &loan, &activation));
}

#[test]
fn a_loan_call_line_at_the_call_fact_budget_does_not_pair() {
    use crate::analysis::extract::MAX_CALL_FACTS_PER_LINE;
    let (mut test, assertion, loan, activation) = loan_case(CHECK, "check(10, true);", 2);
    assert!(loan_pairs(&test, &assertion, &loan, &activation), "control");
    let helper_call = test.calls[0].clone();
    // Identical helper facts pass the "every fact is the helper call"
    // check, so only the budget guard can refuse the full line.
    test.calls
        .extend((1..MAX_CALL_FACTS_PER_LINE).map(|_| helper_call.clone()));
    assert!(!loan_pairs(&test, &assertion, &loan, &activation));
}

#[test]
fn line_activation_does_not_pair_through_another_owner_call_on_the_line() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let line = "let got = gate(10); assert!(gate(50));";
    let mixed = test_summary(
        "mixed",
        line,
        vec![call("gate", line), call("gate", line)],
        vec![exact("assert!(gate(50));")],
        &["10", "50"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: String::new(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&mixed], &activation),
        "a boundary activation from gate(10) must not pair through the far assert!(gate(50)) on its line"
    );
    let alone = test_summary(
        "alone",
        "assert!(gate(50));",
        vec![call("gate", "assert!(gate(50));")],
        vec![exact("assert!(gate(50));")],
        &["50"],
    );
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&alone], &activation),
        "a line holding only the asserted owner call keeps the activation fallback"
    );
}

#[test]
fn table_columns_meet_within_a_row_and_rstest_cases_cross_every_row() {
    let probe = predicate_probe("left == right");
    let mut owner = gate_owner();
    owner.body = "pub fn gate(left: u32, right: u32) -> bool { left == right }".into();
    let call = |body: &str| test_summary("t", body, vec![], vec![], &[]);
    let arguments = ["left".to_string(), "right".to_string()];
    // One table, 100 in each column but never in the same row.
    let across = call(
        "fn t() {\n    for (left, right) in [(100, 99), (99, 100)] {\n        assert!(!gate(left, right));\n    }\n}",
    );
    assert!(!argument_list_activates_boundary(
        &probe,
        &owner,
        &across,
        &arguments,
        crate::analysis::classify::argument_fold::FoldScope::default()
    ));
    let within = call(
        "fn t() {\n    for (left, right) in [(100, 99), (100, 100)] {\n        assert!(gate(left, right) == (left == right));\n    }\n}",
    );
    assert!(argument_list_activates_boundary(
        &probe,
        &owner,
        &within,
        &arguments,
        crate::analysis::classify::argument_fold::FoldScope::default()
    ));
    // An rstest case column beside a table column: each case runs every
    // row, so `left = 100` meets the `right = 100` row.
    let mut crossed = call(
        "fn t(#[case] left: u32) {\n    for right in [99, 100] {\n        assert!(gate(left, right) == (left == right));\n    }\n}",
    );
    crossed.attrs = vec![
        "#[rstest]".to_string(),
        "#[case(100)]".to_string(),
        "#[case(99)]".to_string(),
    ]
    .into();
    assert!(argument_list_activates_boundary(
        &probe,
        &owner,
        &crossed,
        &arguments,
        crate::analysis::classify::argument_fold::FoldScope::default()
    ));
}

fn predicate_probe(expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 1),
        owner: Some(SymbolId("src/lib.rs::gate".to_string())),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

/// #6482: `fn check(input: u32, want: bool) { assert_eq!(gate(input),
/// want); }` called as `check(10, true)` on line 2 of the test.
fn loan_case(
    helper: &str,
    call_text: &str,
    activation_line: usize,
) -> (TestSummary, OracleFact, HelperLoan, ActivationEvidence) {
    let assertion = OracleFact {
        line: 9,
        ..exact("assert_eq!(gate(input), want);")
    };
    let mut test = test_summary(
        "through_helper",
        call_text,
        vec![CallFact {
            line: 2,
            ..call("check", call_text)
        }],
        vec![assertion.clone()],
        &["10"],
    );
    test.calls.push(CallFact {
        line: 9,
        ..call("gate", "assert_eq!(gate(input), want);")
    });
    let loan = HelperLoan {
        name: "check".to_string(),
        helper: helper.to_string(),
        parameters: vec!["input".to_string(), "want".to_string()],
        call_lines: vec![2],
        eager_call_lines: Vec::new(),
    };
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: activation_line,
            text: format!("{call_text} | input"),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    (test, assertion, loan, activation)
}

const CHECK: &str = "fn check(input: u32, want: bool) { assert_eq!(gate(input), want); }";

fn loan_pairs(
    test: &TestSummary,
    assertion: &OracleFact,
    loan: &HelperLoan,
    activation: &ActivationEvidence,
) -> bool {
    has_same_test_boundary_oracle_pairing(
        &predicate_probe("input >= 10"),
        Some(&gate_owner()),
        &[test],
        activation,
        &|_, _| true,
        &|_, _| false,
        &|_, candidate| (candidate == assertion).then(|| loan.clone()),
        None,
        &RustIndex::default(),
    )
}

/// A borrowed assertion names the helper's parameter `got`; the test's
/// own `let got = gate(10);` is another binding. Neither the bound-name
/// nor the direct-call path may pair it, only an approved loan (#6482).
#[test]
fn a_borrowed_assertion_pairs_only_through_its_loan() {
    let assertion = OracleFact {
        line: 9,
        ..exact("assert_eq!(got, true);")
    };
    let body = "let got = gate(10);\ncheck(gate(50));";
    let test = test_summary(
        "shared_name",
        body,
        vec![
            CallFact {
                line: 1,
                ..call("gate", "let got = gate(10);")
            },
            CallFact {
                line: 2,
                ..call("check", "check(gate(50));")
            },
        ],
        vec![assertion.clone()],
        &["10", "50"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: "let got = gate(10); | input".to_string(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    let pairs = |test: &TestSummary| {
        has_same_test_boundary_oracle_pairing(
            &predicate_probe("input >= 10"),
            Some(&gate_owner()),
            &[test],
            &activation,
            &|_, _| true,
            &|_, _| false,
            &|_, _| None,
            None,
            &RustIndex::default(),
        )
    };
    assert!(!pairs(&test));
    // Control: the same assertion written in the test's own body pairs
    // through the bound name.
    let mut inline = test.clone();
    inline.assertions[0].line = 3;
    assert!(pairs(&inline), "control");
}

#[test]
fn a_borrowed_helper_assertion_pairs_through_the_boundary_call() {
    let (test, assertion, loan, activation) = loan_case(CHECK, "check(10, true);", 2);
    assert!(loan_pairs(&test, &assertion, &loan, &activation));
    // Control: without the loan the helper's assertion names only the
    // helper's parameter, so nothing pairs.
    assert!(!has_same_test_boundary_oracle_pairing(
        &predicate_probe("input >= 10"),
        Some(&gate_owner()),
        &[&test],
        &activation,
        &|_, _| true,
        &|_, _| false,
        &|_, _| None,
        None,
        &RustIndex::default(),
    ));
}

#[test]
fn a_borrowed_helper_assertion_pairs_only_on_an_exact_mapping() {
    let (test, assertion, loan, activation) = loan_case(CHECK, "check(10, true);", 2);
    // The boundary fact sits on another line than the helper's call.
    let (_, _, _, elsewhere) = loan_case(CHECK, "check(10, true);", 3);
    assert!(!loan_pairs(&test, &assertion, &loan, &elsewhere));
    // The call is not one the admission saw as eager and alone on its
    // line.
    let unlisted = HelperLoan {
        call_lines: Vec::new(),
        ..loan.clone()
    };
    assert!(!loan_pairs(&test, &assertion, &unlisted, &activation));
    // Parameters that cannot be mapped (a pattern or rebound name).
    let unmapped = HelperLoan {
        parameters: Vec::new(),
        ..loan.clone()
    };
    assert!(!loan_pairs(&test, &assertion, &unmapped, &activation));
    // A second owner call in the helper: the boundary may reach that one.
    let twice = HelperLoan {
        helper:
            "fn check(input: u32, want: bool) { let _ = gate(1); assert_eq!(gate(input), want); }"
                .to_string(),
        ..loan.clone()
    };
    assert!(!loan_pairs(&test, &assertion, &twice, &activation));
    // A computed or partial operand is not the parameter passed on.
    for text in [
        "assert_eq!(gate(input + 1), want);",
        "assert_eq!(gate(input) || other(), want);",
        "assert_eq!({ let input = 1; gate(input) }, want);",
    ] {
        let computed = OracleFact {
            line: 9,
            ..exact(text)
        };
        let mut computed_test = test.clone();
        computed_test.assertions = vec![computed.clone()];
        assert!(
            !loan_pairs(&computed_test, &computed, &loan, &activation),
            "{text}"
        );
    }
    // The test's call on that line names another function.
    let mut other_call = test.clone();
    other_call.calls[0].name = "other".to_string();
    assert!(!loan_pairs(&other_call, &assertion, &loan, &activation));
    // Another call shares the line (inside a macro the syntax scan
    // cannot see into): the line's fact may describe that call.
    let mut crowded = test.clone();
    crowded.calls.push(CallFact {
        line: 2,
        ..call("gate", "assert!(gate(10) || true);")
    });
    assert!(!loan_pairs(&crowded, &assertion, &loan, &activation));
    // A fact on the same line number that names another call (another
    // file's test, pooled into one activation) is not this call's.
    let mut foreign = activation.clone();
    foreign.observed_values[0].text = "let _ = gate(10); | input".to_string();
    assert!(!loan_pairs(&test, &assertion, &loan, &foreign));
    let mut untexted = activation.clone();
    untexted.observed_values[0].text = String::new();
    assert!(!loan_pairs(&test, &assertion, &loan, &untexted));
    // A zero-argument owner call maps no parameter.
    let empty = OracleFact {
        line: 9,
        ..exact("assert_eq!(gate(), want);")
    };
    let mut empty_test = test.clone();
    empty_test.assertions = vec![empty.clone()];
    assert!(!loan_pairs(&empty_test, &empty, &loan, &activation));
    // A helper call passing a local or computed input: another test's
    // identical call on the same line may bind it to a different value,
    // and its pooled fact would then pair this test's far input.
    for call_text in [
        "check(n, true);",
        "check(LIMIT + 1, true);",
        "check(n(), true);",
    ] {
        let (test, assertion, loan, activation) = loan_case(CHECK, call_text, 2);
        assert!(
            !loan_pairs(&test, &assertion, &loan, &activation),
            "{call_text}"
        );
    }
    // A comment or string before the call could feed the argument
    // parser text that is not this call's.
    for call_text in [
        "/* check(10, true) */ check(n, true);",
        "let _ = \"check(10, true)\"; check(n, true);",
    ] {
        let (test, assertion, loan, activation) = loan_case(CHECK, call_text, 2);
        assert!(
            !loan_pairs(&test, &assertion, &loan, &activation),
            "{call_text}"
        );
    }
    // A pooled fact for the same line and text whose value is not the
    // literal this call feeds the owner (another file's `check` with its
    // parameters swapped): `check(50, true)` feeds `input` 50, not 10.
    let (fifty, fifty_assertion, fifty_loan, mut swapped) = loan_case(CHECK, "check(50, true);", 2);
    swapped.observed_values[0].value = "input == 10".to_string();
    assert!(!loan_pairs(&fifty, &fifty_assertion, &fifty_loan, &swapped));
    // A typed literal feeds the same value the direct path reads:
    // `check(10u32, true)` pairs with `input == 10`, and `check(11u32,
    // true)` does not.
    let (typed, typed_assertion, typed_loan, typed_activation) =
        loan_case(CHECK, "check(10u32, true);", 2);
    assert!(loan_pairs(
        &typed,
        &typed_assertion,
        &typed_loan,
        &typed_activation
    ));
    let (eleven, eleven_assertion, eleven_loan, eleven_activation) =
        loan_case(CHECK, "check(11u32, true);", 2);
    assert!(!loan_pairs(
        &eleven,
        &eleven_assertion,
        &eleven_loan,
        &eleven_activation
    ));
    assert!(!same_scalar_literal("10", "ten"));
    // Only decimal integers read past their spelling: `0x10` is 16, not
    // the `0` a leading-digit reader would see.
    let (hex, hex_assertion, hex_loan, mut hex_zero) = loan_case(CHECK, "check(0x10, true);", 2);
    hex_zero.observed_values[0].value = "input == 0".to_string();
    assert!(!loan_pairs(&hex, &hex_assertion, &hex_loan, &hex_zero));
    assert!(same_scalar_literal("0x10", "0x10"));
    assert!(same_scalar_literal("1_000i64", "1000"));
    assert!(same_scalar_literal("-10i32", "-10"));
    for (fed, literal) in [
        ("0x10", "0"),
        ("0b1", "0"),
        ("1.5", "1"),
        ("1e3", "1"),
        ("10u32", "-10"),
    ] {
        assert!(!same_scalar_literal(fed, literal), "{fed} vs {literal}");
    }
    // A conjunction pairs only when every term is a literal the call
    // feeds (`gate(x, y)` reached with `check(0, 0)`).
    let fed = [
        ("x".to_string(), "0".to_string()),
        ("y".to_string(), "0".to_string()),
    ];
    assert!(fact_matches_fed_literals("y == 0 && x == 0", &fed));
    assert!(!fact_matches_fed_literals("y == 0 && x == 1", &fed));
    assert!(!fact_matches_fed_literals("y == 0 || x == 0", &fed));
    assert!(!fact_matches_fed_literals("y == 0 && x > 0", &fed));
    assert!(!fact_matches_fed_literals("y == 0 && z == 0", &fed));
    // The fact must name the owner parameter that literal reaches.
    let mut renamed = activation.clone();
    renamed.observed_values[0].value = "other == 10".to_string();
    assert!(!loan_pairs(&test, &assertion, &loan, &renamed));
    assert!(loan_pairs(&test, &assertion, &loan, &activation), "control");
}

/// RIPR-SPEC-0265 rule 1 pairing: an admitted assertion pairs with
/// the element boundary when its owner call's literal sequence reaches
/// the boundary; another run, an unread argument, a constant boundary
/// or a consumer outside the rule does not pair.
#[test]
fn adaptor_element_boundary_pairs_only_a_run_that_reaches_it() {
    let pairs = |tail: &str, expression: &str, assertion: &str| {
        let mut owner = gate_owner();
        owner.body = format!("pub fn gate(xs: &[i32]) -> usize {{ {tail} }}").into();
        owner.item.has_body = true;
        let test = test_summary(
            "element",
            assertion,
            vec![call("gate", assertion)],
            vec![exact(assertion)],
            &[],
        );
        pairing_with_admitted_oracles(
            &predicate_probe(expression),
            Some(&owner),
            &[&test],
            &ActivationEvidence::default(),
        )
    };
    let filter = "xs.iter().filter(|&&x| x > 0).count()";
    assert!(pairs(filter, "x > 0", "assert_eq!(gate(&[-1, 0, 3]), 1);"));
    assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&[3, 7]), 2);"));
    assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&v), 1);"));
    assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&[0; 2]), 0);"));
    // An expected side that reaches the owner compares it with itself.
    assert!(!pairs(
        filter,
        "x > 0",
        "assert_eq!(gate(&[0, 3]), gate(&[0, 3]));"
    ));
    assert!(!pairs(
        filter,
        "x > 0",
        "assert_ne!(gate(&[0, 3]), gate(&[5]) + 1);"
    ));
    // A bound expected side is read through the test's parsed `let`s,
    // pinned end to end in `tests/iterator_adaptor_propagation.rs`.
    // A boundary that is not one whole decimal literal is never read
    // from its leading digits (`0x10` is not 0, `1e3` is not 1).
    for (owner, expression, assertion) in [
        (
            "xs.iter().filter(|&&x| x > 0x10).count()",
            "x > 0x10",
            "assert_eq!(gate(&[0, 20]), 1);",
        ),
        (
            "xs.iter().filter(|&&x| x > 0x7f).count()",
            "x > 0x7f",
            "assert_eq!(gate(&[0, 200]), 1);",
        ),
        (
            "xs.iter().filter(|&&x| x > 1e3).count()",
            "x > 1e3",
            "assert_eq!(gate(&[1, 2000]), 1);",
        ),
    ] {
        assert!(!pairs(owner, expression, assertion), "{expression}");
    }
    // A hex element never reads as a decimal one.
    assert!(!pairs(filter, "x > 0", "assert_eq!(gate(&[0x0, 3]), 1);"));
    // A same-file constant boundary is not read here (fail closed).
    assert!(!pairs(
        "xs.iter().filter(|&&x| x > LIMIT).count()",
        "x > LIMIT",
        "assert_eq!(gate(&[0]), 0);"
    ));
    // `map` + `count` ignores the closure value.
    assert!(!pairs(
        "xs.iter().map(|&x| x > 0).count()",
        "x > 0",
        "assert_eq!(gate(&[0]), 1);"
    ));
    // Only a whole owner call pairs: an index, `len` or `is_empty` of
    // the result is a projection that may not tell `>` from `>=`.
    let map = "xs.iter().map(|&x| x > 0).collect::<Vec<_>>()";
    assert!(pairs(
        map,
        "x > 0",
        "assert_eq!(gate(&[0, 5]), [false, true]);"
    ));
    assert!(pairs(
        map,
        "x > 0",
        "assert_ne!([true, true], gate(&[0, 5]));"
    ));
    for projection in [
        "assert_eq!(gate(&[0, 5])[1], true);",
        "assert_eq!(gate(&[0, 5]).len(), 2);",
        "assert!(!gate(&[0, 5]).is_empty());",
        "assert_eq!(gate(&[0, 5]).first(), Some(&false));",
    ] {
        assert!(!pairs(map, "x > 0", projection), "{projection}");
    }
    // `any` stops at 5 before the boundary element decides.
    let any = "xs.iter().any(|&x| x > 0)";
    assert!(pairs(any, "x > 0", "assert_eq!(gate(&[-2, 0]), false);"));
    assert!(!pairs(any, "x > 0", "assert_eq!(gate(&[5, 0]), true);"));
    // The `assert!` condition, with at most one `!`, is the operand.
    assert!(pairs(any, "x > 0", "assert!(!gate(&[-2, 0]));"));
    assert!(!pairs(any, "x > 0", "assert!(gate(&[-2, 0]) == false);"));
}

/// #17961: the whole-tail `return_value` probe re-reads as the closure
/// comparison's predicate view only when the closure body compares the
/// element against a literal boundary; the paired view then requires a
/// pinned run that reaches that boundary.
#[test]
fn adaptor_tail_return_probe_pairs_as_its_closure_predicate() {
    let view_for = |body: &str, expression: &str| {
        let mut owner = gate_owner();
        owner.body = format!("pub fn gate(xs: &[i32]) -> usize {{ {body} }}").into();
        owner.item.has_body = true;
        let mut probe = predicate_probe(expression);
        probe.family = ProbeFamily::ReturnValue;
        adaptor_tail_return_pairing_probe(&probe, &owner)
    };
    let tail = "xs.iter().filter(|&&x| x > 0).count()";
    let view = view_for(tail, tail);
    assert!(view.is_some(), "comparison tail re-reads as its predicate");
    let Some(view) = view else {
        return;
    };
    assert_eq!(view.family, ProbeFamily::Predicate);
    assert_eq!(view.expression, "x > 0");
    // The view pairs only on a run that reaches the boundary.
    let mut owner = gate_owner();
    owner.body = format!("pub fn gate(xs: &[i32]) -> usize {{ {tail} }}").into();
    owner.item.has_body = true;
    let pairs = |assertion: &str| {
        let test = test_summary(
            "element",
            assertion,
            vec![call("gate", assertion)],
            vec![exact(assertion)],
            &[],
        );
        pairing_with_admitted_oracles(
            &view,
            Some(&owner),
            &[&test],
            &ActivationEvidence::default(),
        )
    };
    assert!(pairs("assert_eq!(gate(&[-1, 0, 3]), 1);"));
    assert!(!pairs("assert_eq!(gate(&[3, 7]), 2);"));
    // An arithmetic closure body and a non-tail expression keep the
    // return-value reading.
    assert!(
        view_for(
            "xs.iter().map(|&x| x * 2).sum()",
            "xs.iter().map(|&x| x * 2).sum()"
        )
        .is_none()
    );
    assert!(view_for(tail, "x > 0").is_none());
    assert!(
        view_for(
            "xs.iter().filter(|&&x| x > LIMIT).count()",
            "xs.iter().filter(|&&x| x > LIMIT).count()"
        )
        .is_none()
    );
}

/// RIPR-SPEC-0265: activation's element fact on a `let` line never
/// makes the bound local a boundary local; `r[1]` and `r.len()`
/// observe projections that cannot tell `x > 0` from `x >= 0`.
#[test]
fn adaptor_element_fact_never_pairs_a_bound_projection() {
    let mut owner = gate_owner();
    owner.body =
        "pub fn gate(xs: &[i32]) -> Vec<bool> { xs.iter().map(|&x| x > 0).collect() }".into();
    owner.item.has_body = true;
    let pairs = |assertion: &str, bound: bool| {
        let call_line = if bound {
            "let r = gate(xs);"
        } else {
            assertion
        };
        let body = if bound {
            format!(
                "fn element() {{\n    for xs in [&[0, 5]] {{\n        {call_line}\n        {assertion}\n    }}\n}}"
            )
        } else {
            format!("fn element() {{\n    for xs in [&[0, 5]] {{\n        {assertion}\n    }}\n}}")
        };
        let mut oracle = exact(assertion);
        oracle.line = if bound { 4 } else { 3 };
        let mut owner_call = call("gate", call_line);
        owner_call.line = 3;
        let test = test_summary(
            "element",
            &body,
            vec![owner_call],
            vec![oracle],
            &["0", "5"],
        );
        let activation = ActivationEvidence {
            observed_values: vec![ValueFact {
                file: None,
                line: 3,
                text: format!("{call_line} | element x = 0 of xs"),
                value: "x == 0".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: Vec::new(),
        };
        pairing_with_admitted_oracles(
            &predicate_probe("x > 0"),
            Some(&owner),
            &[&test],
            &activation,
        )
    };
    assert!(pairs("assert_eq!(gate(xs), [false, true]);", false));
    assert!(!pairs("assert_eq!(r[1], true);", true));
    assert!(!pairs("assert_eq!(r.len(), 2);", true));
    assert!(!pairs("assert_eq!(gate(xs)[1], true);", false));
}

/// RIPR-SPEC-0265: a `collect` into a `Vec` the owner's file rebinds
/// pairs no element boundary, through the same gate as the pin.
#[test]
fn adaptor_element_boundary_refuses_a_rebound_vec() {
    let mut owner = gate_owner();
    owner.body =
        "pub fn gate(xs: &[i32]) -> Vec<bool> { xs.iter().map(|&x| x > 0).collect() }".into();
    owner.item.has_body = true;
    let assertion = "assert_eq!(gate(&[0, 5]), [false, true]);";
    let test = test_summary(
        "element",
        assertion,
        vec![call("gate", assertion)],
        vec![exact(assertion)],
        &[],
    );
    let pairs = |items: &str| {
        pairing_in_owner_file(
            &predicate_probe("x > 0"),
            Some(&owner),
            &[&test],
            &ActivationEvidence::default(),
            &format!("{}\n{items}", owner.body),
        )
    };
    assert!(pairs(""));
    assert!(!pairs("type Vec<T> = std::collections::BTreeSet<T>;"));
    assert!(!pairs("use std::collections::BTreeSet as Vec;"));
}

fn gate_owner() -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::gate".to_string()),
        name: "gate".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: "pub fn gate(input: u32) -> bool { input >= 10 }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    }
}

fn test_summary(
    name: &str,
    body: &str,
    calls: Vec<CallFact>,
    assertions: Vec<OracleFact>,
    literals: &[&str],
) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/gate.rs"),
        start_line: 1,
        end_line: 4,
        body: body.into(),
        calls: calls.into(),
        assertions,
        literals: literals
            .iter()
            .map(|value| LiteralFact {
                line: 1,
                value: (*value).to_string(),
            })
            .collect::<Vec<_>>()
            .into(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn mentions_owner_call_sees_a_turbofish_owner_call() {
    // #15277 review: the #6780 "assertion holds no direct owner call"
    // refusal must see `owner::<u8>(3)`, while the exact `!= 1` helper
    // counts keep reading plain calls only.
    assert!(mentions_owner_call(
        "assert_eq!(wrapper(10), owner::<u8>(3));",
        "owner"
    ));
    assert!(mentions_owner_call(
        "assert_eq!(wrapper(10), owner(3));",
        "owner"
    ));
    assert!(!mentions_owner_call("assert_eq!(wrapper(10), 3);", "owner"));
    assert_eq!(owner_call_count("owner::<u8>(2)", "owner"), 0);
}

#[test]
fn byte_string_arguments_are_whole_scalar_literals() {
    for literal in ["b\"ab\"", "br\"ab\"", "br#\"a\"b\"#", "b'a'"] {
        assert!(argument_is_whole_byte_string_literal(literal), "{literal}");
    }
    for refused in [
        "ab\"ab\"",
        "x + b\"1\"",
        "b\"a\" + b\"b\"",
        "decode(b\"ab\")",
        "b\"",
        "br#\"#",
        "br\"",
    ] {
        assert!(!argument_is_whole_byte_string_literal(refused), "{refused}");
    }
}

#[test]
fn malformed_byte_string_literals_do_not_panic() {
    for literal in ["b\"", "br#\"#", "br\"", "b'"] {
        let _ = argument_is_whole_byte_string_literal(literal);
    }
}

#[test]
fn diagnostic_arguments_mentioning_owner_do_not_count_as_pairing_operands() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let line = "assert_eq!(gate(10), true, \"msg {:?}\", gate(50));";
    let test = test_summary(
        "diag",
        line,
        vec![call("gate", line)],
        vec![exact(line)],
        &["10", "50"],
    );
    assert!(
        pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&test],
            &ActivationEvidence::default(),
        ),
        "boundary call in the compared operand still pairs"
    );
    let boundary_only_in_diag = test_summary(
        "diag_only",
        "assert!(true, \"got {:?}\", gate(50));",
        vec![call("gate", "assert!(true, \"got {:?}\", gate(50));")],
        vec![exact("assert!(true, \"got {:?}\", gate(50));")],
        &["50"],
    );
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&boundary_only_in_diag],
            &ActivationEvidence::default(),
        ),
        "an owner call only in a diagnostic argument must not pair"
    );
}

#[test]
fn computed_owner_arguments_do_not_use_activation_line_fallback() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let line = "assert_eq!(gate(10 * 2), true);";
    let test = test_summary(
        "computed",
        line,
        vec![call("gate", line)],
        vec![exact(line)],
        &["20"],
    );
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 1,
            text: String::new(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
        "computed arguments must not earn activation fallback credit"
    );
}

#[test]
fn trailing_comment_after_wrapped_assert_does_not_extend_physical_span() {
    let body = concat!(
        "assert_eq!(\n",
        "    gate(10),\n",
        "    true\n",
        "); // trailing\n",
        "gate(50);\n"
    );
    let mut oracle = exact("assert_eq!(");
    oracle.line = 2;
    oracle.text = "assert_eq!(".to_string();
    let mut test = test_summary(
        "span",
        body,
        vec![call("gate", "gate(50);")],
        vec![oracle],
        &[],
    );
    test.end_line = 6;
    test.calls[0].line = 6;
    test.calls.push(call("gate", "    gate(10),"));
    test.calls[1].line = 3;
    assert!(
        !assertion_line_is_strongly_asserted(&test, &test.assertions[0], 6),
        "a following call line must not inherit the wrapped assertion span"
    );
    assert!(
        assertion_line_is_strongly_asserted(&test, &test.assertions[0], 3),
        "continuation lines stay inside the span"
    );
}

#[test]
fn multiline_owner_call_arguments_parse_for_pairing() {
    let inner = "decode_to_slice(b\"6\", &mut output_3),\n            Err(FromHexError::OddLength)";
    let args = super::super::activation::call_arguments(inner, "decode_to_slice");
    assert!(args.is_some(), "multiline call arguments");
    assert_eq!(args.unwrap_or_default().len(), 2);
}

#[test]
fn rust_hex_decode_to_slice_wrapped_odd_length_pairs() {
    let mut probe = predicate_probe("data.len() % 2 == 1");
    probe.before = Some("data.len() % 2 != 0".to_string());
    let mut owner = gate_owner();
    owner.name = "decode_to_slice".to_string();
    owner.id = SymbolId("src/lib.rs::decode_to_slice".to_string());
    owner.body = concat!(
        "pub fn decode_to_slice<T: AsRef<[u8]>>(data: T, out: &mut [u8]) -> Result<(), ()> {\n",
        "    let data = data.as_ref();\n",
        "    if data.len() % 2 == 1 { return Err(()); }\n",
        "    Ok(())\n",
        "}\n"
    )
    .into();
    let wrapped = "assert_eq!(\n            decode_to_slice(b\"6\", &mut output_3),\n            Err(FromHexError::OddLength)\n        );";
    let prefix = concat!(
        "        let mut output_1 = [0; 4];\n",
        "        decode_to_slice(b\"6b697769\", &mut output_1).unwrap();\n",
        "        assert_eq!(&output_1, b\"kiwi\");\n",
        "\n",
        "        let mut output_2 = [0; 5];\n",
        "        decode_to_slice(b\"6b69776973\", &mut output_2).unwrap();\n",
        "        assert_eq!(&output_2, b\"kiwis\");\n",
        "\n",
        "        let mut output_3 = [0; 4];\n",
        "\n",
    );
    let body = format!("{prefix}{wrapped}\n");
    assert!(
        body.contains("decode_to_slice(b\"6\", &mut output_3)"),
        "fixture must embed the wrapped continuation-line call"
    );
    assert!(
        !body.contains("{wrapped}"),
        "fixture must not retain a concat/format placeholder"
    );
    let mut odd_call = call("decode_to_slice", "decode_to_slice(b\"6\", &mut output_3),");
    odd_call.line = 496;
    let wrapped_oracle = OracleFact {
        line: 495,
        text: wrapped.to_string(),
        kind: OracleKind::ExactErrorVariant,
        strength: OracleStrength::Strong,
        observed_tokens: extract_identifier_tokens(wrapped),
        ok_value_observed: None,
    };
    let mut test = test_summary(
        "test_decode_to_slice",
        &body,
        vec![
            CallFact {
                line: 486,
                ..call(
                    "decode_to_slice",
                    "decode_to_slice(b\"6b697769\", &mut output_1).unwrap();",
                )
            },
            CallFact {
                line: 490,
                ..call(
                    "decode_to_slice",
                    "decode_to_slice(b\"6b69776973\", &mut output_2).unwrap();",
                )
            },
            odd_call,
        ],
        vec![
            exact("assert_eq!(&output_1, b\"kiwi\");"),
            exact("assert_eq!(&output_2, b\"kiwis\");"),
            wrapped_oracle,
        ],
        &["6"],
    );
    test.file = PathBuf::from("src/lib.rs");
    test.start_line = 484;
    test.end_line = 499;
    test.assertions[0].line = 487;
    test.assertions[1].line = 491;
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: Some(PathBuf::from("src/lib.rs")),
            line: 496,
            text: String::new(),
            value: "data.len() % 2 == 1".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_in_owner_file(
            &probe,
            Some(&owner),
            &[&test],
            &activation,
            owner.body.as_ref(),
        ),
        "materialized rust-hex row must pair"
    );
}

#[test]
fn wrapped_owner_call_assertions_pair_with_boundary_facts_on_continuation_lines() {
    let probe = predicate_probe("data.len() % 2 != 0");
    let mut owner = gate_owner();
    owner.body = "pub fn decode<T: AsRef<[u8]>>(data: T) -> Result<usize, u8> {\n    let data = data.as_ref();\n    if data.len() % 2 != 0 { return Err(1); }\n    Ok(data.len() / 2)\n}\n".into();
    owner.name = "decode".into();
    let wrapped =
        "assert_eq!(decode(\"6b\"), Ok(1));\nassert_eq!(\n    decode(b\"6\"),\n    Err(1)\n);";
    let mut odd_call = call("decode", "decode(b\"6\")");
    odd_call.line = 4;
    let mut even_call = call("decode", "assert_eq!(decode(\"6b\"), Ok(1));");
    even_call.line = 2;
    let mut oracle = exact("assert_eq!(\n    decode(b\"6\"),\n    Err(1)\n);");
    oracle.line = 3;
    let mut test = test_summary(
        "wrapped_byte_row",
        wrapped,
        vec![even_call, odd_call],
        vec![exact("assert_eq!(decode(\"6b\"), Ok(1));"), oracle],
        &["6b", "6"],
    );
    test.assertions[0].line = 2;
    test.end_line = 6;
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 4,
            text: "decode(b\"6\")".to_string(),
            value: "data == b\"6\"".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation,),
        "wrapped byte-string row must pair"
    );
}

#[test]
fn wrapped_assertion_without_owner_result_pin_stays_unpaired() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let body = "assert_eq!(\n    gate(9),\n    gate(10)\n);";
    let mut odd_call = call("gate", "gate(9)");
    odd_call.line = 3;
    let mut test = test_summary(
        "both_calls",
        body,
        vec![odd_call],
        vec![exact("assert_eq!(\n    gate(9),\n    gate(10)\n);")],
        &["9", "10"],
    );
    test.assertions[0].line = 2;
    test.end_line = 5;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&test],
            &ActivationEvidence::default(),
        ),
        "comparing two owner calls must not pair a boundary input with a discriminating oracle"
    );
}

#[test]
fn later_owner_call_outside_assertion_span_does_not_attach_to_opening_oracle() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let body = "assert_eq!(&out, b\"kiwi\");\n    gate(10);";
    let mut test = test_summary(
        "later_call",
        body,
        vec![call("gate", "gate(10);")],
        vec![exact("assert_eq!(&out, b\"kiwi\");")],
        &["10"],
    );
    test.assertions[0].line = 2;
    test.end_line = 4;
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 3,
            text: String::new(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
        "an oracle without the owner call must not pair via a later gate call outside the assertion span"
    );
}

#[test]
fn callback_assertion_without_owner_does_not_line_fallback_pair() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let body = "assert_eq!(open, true); check(gate(10));";
    let mut gate_call = call("gate", "check(gate(10));");
    gate_call.line = 2;
    let mut test = test_summary(
        "callback",
        body,
        vec![gate_call],
        vec![exact("assert_eq!(open, true);")],
        &["10"],
    );
    test.assertions[0].line = 2;
    test.end_line = 3;
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 2,
            text: "check(gate(10)); | exact input input = 10; literal operand 10 = 10".to_string(),
            value: "input == 10".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        !pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
        "a callback oracle must not pair via line fallback when it never names the owner call"
    );
}

#[test]
fn same_line_sibling_assertion_keeps_its_own_spaced_owner_call() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let body = "assert_eq!(gate(10), true); assert_eq!(gate (9), true);";
    let mut second = exact("assert_eq!(gate (9), true);");
    second.line = 2;
    let mut first = exact("assert_eq!(gate(10), true);");
    first.line = 2;
    let mut test = test_summary(
        "siblings",
        body,
        vec![
            call("gate", "assert_eq!(gate(10), true);"),
            call("gate", "assert_eq!(gate (9), true);"),
        ],
        vec![first, second],
        &["9", "10"],
    );
    test.end_line = 3;
    let activation = ActivationEvidence {
        observed_values: vec![ValueFact {
            file: None,
            line: 2,
            text: "assert_eq!(gate (9), true); | exact input input = 9; literal operand 9 = 9"
                .to_string(),
            value: "input == 9".to_string(),
            context: ValueContext::FunctionArgument,
        }],
        missing_discriminators: Vec::new(),
    };
    assert!(
        pairing_with_admitted_oracles(&probe, Some(&owner), &[&test], &activation),
        "the spaced second assert on a shared row must pair with its own owner call"
    );
}

#[test]
fn wrapped_assertions_on_a_different_call_stay_unpaired() {
    let probe = predicate_probe("input >= 10");
    let owner = gate_owner();
    let body = "assert_eq!(\n    other(9),\n    true\n);";
    let mut test = test_summary(
        "other_call",
        body,
        vec![],
        vec![exact("assert_eq!(\n    other(9),\n    true\n);")],
        &["9"],
    );
    test.assertions[0].line = 2;
    test.end_line = 5;
    assert!(
        !pairing_with_admitted_oracles(
            &probe,
            Some(&owner),
            &[&test],
            &ActivationEvidence::default(),
        ),
        "a wrapped assertion on another call must not pair with gate's boundary"
    );
}

#[test]
fn a_turbofish_block_tail_meets_the_local_binding_refusal() {
    // #15277: `gate::<u8>(5)` is the same bare call as `gate(5)`, so a
    // test-local `gate` that could capture it refuses the block tail. A
    // module-path call cannot be captured by a local binding.
    let mut owner = gate_owner();
    owner.item.container = crate::analysis::facts::FunctionContainer::Free;
    let shadowed = "fn t() { let gate = |x: u32| x > 3; let n = { gate::<u8>(5) }; }";
    let clean = "fn t() { let n = { gate::<u8>(5) }; }";
    assert!(
        bound_result::boundary_call("let n = { gate::<u8>(5) }", &owner, shadowed).is_none(),
        "a turbofish block tail beside a local `gate` must not bind the owner result"
    );
    assert!(
        bound_result::boundary_call("let n = { gate::<u8>(5) }", &owner, clean)
            .is_some_and(|result| result.block_tail && result.text == "gate::<u8>(5)"),
        "a turbofish block tail with no local `gate` binds the owner result"
    );
    assert!(
        bound_result::boundary_call(
            "let n = { m::gate(5) }",
            &owner,
            "fn t() { let gate = |x: u32| x > 3; let n = { m::gate(5) }; }",
        )
        .is_some_and(|result| result.block_tail),
        "a module-path block tail is not captured by a local `gate`"
    );
}

fn call(name: &str, text: &str) -> CallFact {
    CallFact {
        line: 1,
        name: name.to_string(),
        text: text.to_string().into(),
    }
}

fn exact(text: &str) -> OracleFact {
    OracleFact {
        line: 1,
        text: text.to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: extract_identifier_tokens(text),
        ok_value_observed: None,
    }
}

/// #20121: a destructuring assignment that names the local replaces the bound
/// value, as a plain assignment does.
#[test]
fn destructuring_assignment_voids_the_bound_name() {
    for write in [
        "(got, _) = (true, 0)",
        "(_, got) = (0, true)",
        "[got, _] = pair",
        "((got), other) = both",
        "(a, (b, got)) = nested",
        "if ready { (got, _) = (true, 0)",
    ] {
        assert!(
            place_pattern_assigns_bound_name(write, "got"),
            "{write} must void got"
        );
    }
    for innocent in [
        "let (a, b) = (got, 1)",
        "let (got, b) = (true, 1)",
        "x = got",
        "(x, y) = (got, 1)",
        "table[got] = 1",
        "table[got] += 1",
        "(table[got], x) = (1, 2)",
        "(got, n) = (got.clone(), 1)",
        "(got, other) = (other, got)",
        "[got] = [got]",
        "(t[got]) = 1",
        "(f(got), x) = (1, 2)",
        "(other.got, _) = (true, 0)",
        "(*got, _) = (true, 0)",
        "(got, total) += 1",
        "assert_eq!(got, true)",
        "assert!((got, 1) == (true, 1))",
        "assert!((got, 1) != (true, 1))",
        "assert!((got, 1) <= (true, 1))",
        "match (got, 1) { (true, _) => 1, _ => 2 }",
        "(gotten, _) = (true, 0)",
        "S { f: got } = value",
        "",
    ] {
        assert!(
            !place_pattern_assigns_bound_name(innocent, "got"),
            "{innocent} must not void got"
        );
    }
}

/// #20121: a statement that calls `clone_from` on a `let mut` local with an
/// argument that does not mention it voids it; every other method call is
/// read past.
#[test]
fn a_replacing_method_call_voids_a_mutable_local() {
    for write in [
        "got.clone_from(&true)",
        "got . clone_from(&true)",
        "got.clone_from(&other)",
        "if ready { got.clone_from(&true)",
        "} got.clone_from(&true)",
    ] {
        assert!(
            statement_replaces_through_method(write, "got"),
            "{write} must void got"
        );
    }
    for innocent in [
        "got.sort()",
        "got.pop()",
        "got.truncate(2)",
        "got.validate()",
        "got.to_string()",
        "got.iter().for_each(|x| println!(\"{x}\"))",
        "got.clear()",
        "got.clone_from(&got.clone())",
        "got.clone_from",
        "got.clone_from_slice(&[1])",
        "got.clone().clone_from(&true)",
        "assert!(got.is_empty())",
        "let n = got.len()",
        "other.clone_from(&got)",
        "gotten.clear()",
        "got",
        "",
    ] {
        assert!(
            !statement_replaces_through_method(innocent, "got"),
            "{innocent} must not void got"
        );
    }
    let names = mutable_let_names(
        "let mut got = over(10);\nlet plain = 1;\nlet  mut  other: bool = true;\nlet mutable = 2;",
    );
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        ["got".to_string(), "other".to_string()]
    );
}

/// #17514: a longer name that ends in the callee does not end the search,
/// also when the callee's first letter is wider than one byte.
#[test]
fn a_callee_with_a_wide_first_letter_is_found_after_a_longer_name() {
    let text = "xétage(1); étage(2)";
    let calls: Vec<_> = owner_call_argument_lists(text, "étage")
        .into_iter()
        .map(|(_, arguments)| arguments)
        .collect();
    assert_eq!(calls, vec![vec!["2".to_string()]]);
    assert_eq!(find_ident_at("xétage étage", "étage"), Some(8));
}

/// #22257: a whole-body return wrapped in parentheses uses the full `before`
/// text when rebuilding the pre-change chain.
#[test]
fn unpaired_return_gate_refuses_wrapped_whole_body_mask() {
    let owner_body = "pub fn own(x: i64, f: bool) -> bool {\n    (x >= 100 && f)\n}";
    let owner = FunctionSummary {
        id: SymbolId("src/wrapped.rs::own".to_string()),
        name: "own".to_string(),
        file: PathBuf::from("src/wrapped.rs"),
        start_line: 1,
        end_line: 3,
        body: owner_body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:wrapped".to_string()),
        location: SourceLocation::new("src/wrapped.rs", 2, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Control,
        before: Some("(x > 100 && f)".to_string()),
        after: Some(">=".to_string()),
        expression: "(x >= 100 && f)".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let assertion = "assert_eq!(own(100, false), false);";
    let test = test_summary(
        "pins",
        assertion,
        vec![call("own", assertion)],
        vec![exact(assertion)],
        &["false"],
    );
    let mut index = RustIndex::default();
    index.insert_file_only(
        owner.file.clone(),
        crate::analysis::rust_index::summarize_file(owner.file.clone(), owner_body.to_string()),
    );
    index.insert_file_only(
        test.file.clone(),
        crate::analysis::rust_index::summarize_file(
            test.file.clone(),
            format!("#[test]\nfn pins() {{\n    {assertion}\n}}\n"),
        ),
    );
    assert!(unpaired_return_gate(true, &probe, &owner, &[&test], &index, |_, _| true).is_some());
}
