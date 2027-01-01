#![cfg(not(ripr_lib_test_skip = "analysis::classify::operand_pin"))]
use super::*;
use crate::analysis::facts::OracleFact;
use crate::domain::OracleStrength;
use std::path::PathBuf;

const OWNER: &str = "pub fn quote(unit: u64, quantity: u64) -> Quote {
    let subtotal = unit * quantity;
    let shipping = shipping_cents(subtotal);
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";

/// Use the real producer for declaration names, containers and bodies.
fn index_with(bodies: &[&str]) -> RustIndex {
    let path = PathBuf::from("src/lib.rs");
    let facts = crate::analysis::rust_index::summarize_file(path.clone(), bodies.join("\n"));
    assert!(
        !facts.used_lexical_fallback,
        "premise: parser facts available"
    );
    let mut index = RustIndex::default();
    index.insert_file(path, facts, true);
    index
}

// Older focused rule fixtures supply owner text separately from their
// index. Materialize that owner through the real producer so primitive
// binding proof never gets a test-only missing-context exemption.
fn operand_only_pin(
    expression: &str,
    owner_name: &str,
    owner_body: &str,
    imports: Option<&BTreeSet<String>>,
    tests: &[(&TestSummary, RelationReason)],
    index: &RustIndex,
) -> Option<OperandOnlyPin> {
    if let Some(owner) = index
        .functions()
        .iter()
        .find(|owner| owner.name == owner_name && owner.body.as_str() == owner_body)
    {
        return super::operand_only_pin(expression, owner, imports, tests, index);
    }
    let declarations = index
        .files()
        .values()
        .map(|facts| facts.source.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let index = index_with(&[owner_body, &declarations]);
    let owner = index
        .functions()
        .iter()
        .find(|owner| owner.name == owner_name)?;
    super::operand_only_pin(expression, owner, imports, tests, &index)
}

fn test_with(body_lines: &[&str]) -> TestSummary {
    TestSummary {
        name: "quote_test".to_string(),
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

fn pin_with(index: &RustIndex, tests: &[TestSummary]) -> Option<OperandOnlyPin> {
    let refs = tests
        .iter()
        .map(|test| (test, RelationReason::DirectOwnerCall))
        .collect::<Vec<_>>();
    operand_only_pin(
        "total_cents: subtotal + shipping",
        "quote",
        OWNER,
        Some(&BTreeSet::new()),
        &refs,
        index,
    )
}

fn pin(tests: &[TestSummary]) -> Option<OperandOnlyPin> {
    let index = index_with(&["fn shipping_cents(cents: u64) -> u64 { 499 }"]);
    pin_with(&index, tests)
}

#[test]
fn a_total_pinned_equal_to_its_subtotal_names_the_unseen_operand() {
    let found = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9000);",
    ])]);

    assert_eq!(
        found,
        Some(OperandOnlyPin {
            field: "total_cents".to_string(),
            sibling: "subtotal_cents".to_string(),
            unseen_operand: "shipping".to_string(),
        })
    );
}

#[test]
fn different_pinned_values_discriminate_the_operand() {
    let found = pin(&[test_with(&[
        "let q = quote(1_000, 1);",
        "assert_eq!(q.subtotal_cents, 1_000);",
        "assert_eq!(q.total_cents, 1_499);",
    ])]);

    assert_eq!(found, None);
}

#[test]
fn one_unpaired_pinning_test_keeps_the_credit() {
    let found = pin(&[
        test_with(&[
            "let q = quote(2_500, 4);",
            "assert_eq!(q.subtotal_cents, 9_000);",
            "assert_eq!(q.total_cents, 9_000);",
        ]),
        test_with(&[
            "let q = quote(1_000, 1);",
            "assert_eq!(q.total_cents, 1_499);",
        ]),
    ]);

    assert_eq!(found, None);
}

#[test]
fn a_receiver_not_bound_from_the_owner_is_not_read() {
    let found = pin(&[test_with(&[
        "let q = other(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ])]);

    assert_eq!(found, None);
}

#[test]
fn no_test_pinning_the_field_is_not_this_rule() {
    let found = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
    ])]);

    assert_eq!(found, None);
}

/// Review of #7077: a second receiver in the same test that pins the
/// field to a different value discriminates the dropped operand.
#[test]
fn a_second_receiver_pinning_the_field_keeps_the_credit() {
    let found = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "let r = quote(1_000, 1);",
        "assert_eq!(r.total_cents, 1_499);",
    ])]);

    assert_eq!(found, None);
}

/// Review of #7077: a pin ripr cannot parse (a custom message) still
/// mentions the field, so the rule fails closed.
#[test]
fn an_unread_pin_on_the_field_keeps_the_credit() {
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let with_message = test_with(&[
        "let q = quote(1_000, 1);",
        "assert_eq!(q.total_cents, 1_499, \"shipping added\");",
    ]);
    let read_out = test_with(&[
        "let total = quote(1_000, 1).total_cents;",
        "assert_eq!(total, 1_499);",
    ]);

    assert_eq!(pin(&[paired.clone(), with_message]), None);
    assert_eq!(pin(&[paired, read_out]), None);
}

#[test]
fn a_shadowed_receiver_is_not_read() {
    let found = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "let q = q.with_coupon(5);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ])]);

    assert_eq!(found, None);
}

#[test]
fn a_non_literal_expected_side_is_not_read() {
    let found = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, expected);",
        "assert_eq!(q.total_cents, expected);",
    ])]);

    assert_eq!(found, None);
}

/// One test sees the total equal the subtotal and another sees it equal
/// the shipping: each dropped operand is caught by one of them.
#[test]
fn tests_pairing_different_operands_keep_the_credit() {
    let found = pin(&[
        test_with(&[
            "let q = quote(2_500, 4);",
            "assert_eq!(q.subtotal_cents, 9_000);",
            "assert_eq!(q.total_cents, 9_000);",
        ]),
        test_with(&[
            "let q = quote(0, 4);",
            "assert_eq!(499, q.shipping_cents);",
            "assert_eq!(499, q.total_cents);",
        ]),
    ]);

    assert_eq!(found, None);
}

/// Re-review of #7077: a test that runs the owner and observes the
/// whole result never names the field, yet may see the dropped operand.
#[test]
fn a_whole_result_observer_keeps_the_credit() {
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let whole = test_with(&["assert_eq!(quote(1_000, 1), expected_quote());"]);
    let unrelated = test_with(&["assert_eq!(discounted(10_000), 9_000);"]);

    assert_eq!(pin(&[paired.clone(), whole]), None);
    let index = index_with(&["fn shipping_cents(cents: u64) -> u64 { 499 }"]);
    assert!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            OWNER,
            Some(&BTreeSet::new()),
            &[
                (&paired, RelationReason::DirectOwnerCall),
                (&unrelated, RelationReason::SameModule),
            ],
            &index,
        )
        .is_some()
    );
}

/// Codex review of #7084: a sibling pin that may not run cannot show
/// the field equals the operand.
#[test]
fn a_conditional_sibling_pin_keeps_the_credit() {
    let mut gated = test_with(&[
        "let q = quote(1_000, 1);",
        "assert_eq!(q.total_cents, 1_499);",
        "if false { assert_eq!(q.subtotal_cents, 1_499); }",
    ]);
    let mut cfg_gated = test_with(&[
        "let q = quote(1_000, 1);",
        "assert_eq!(q.total_cents, 1_499);",
        "#[cfg(any())] assert_eq!(q.subtotal_cents, 1_499);",
    ]);
    let mut short_circuit = test_with(&[
        "let q = quote(1_000, 1);",
        "assert_eq!(q.total_cents, 1_499);",
        "let _ = false && { assert_eq!(q.subtotal_cents, 1_499); true };",
    ]);
    // The parser records the gated pin as an assertion; `test_with`
    // only collects lines that start with `assert`.
    for test in [&mut gated, &mut cfg_gated, &mut short_circuit] {
        let mut fact = test.assertions[0].clone();
        fact.text = "assert_eq!(q.subtotal_cents, 1_499);".to_string();
        test.assertions.push(fact);
    }
    let ungated = test_with(&[
        "let q = quote(1_000, 1);",
        "assert_eq!(q.total_cents, 1_499);",
        "assert_eq!(q.subtotal_cents, 1_499);",
    ]);

    assert!(pin(&[ungated]).is_some());
    assert_eq!(pin(&[gated]), None);
    assert_eq!(pin(&[cfg_gated]), None);
    assert_eq!(pin(&[short_circuit]), None);
}

/// Codex review of #7084: a test related through a helper that calls
/// the owner may check the whole result without naming the owner; one
/// related only through proximity does not block the rule.
#[test]
fn a_helper_related_whole_result_check_keeps_the_credit() {
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let through_helper = test_with(&["assert_eq!(make_quote(), expected());"]);
    let index = index_with(&["fn shipping_cents(cents: u64) -> u64 { 499 }"]);
    let check = |reason| {
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            OWNER,
            Some(&BTreeSet::new()),
            &[
                (&paired, RelationReason::DirectOwnerCall),
                (&through_helper, reason),
            ],
            &index,
        )
    };

    let hands_to_helper = test_with(&["check_quote(quote(2_500, 4));"]);
    let without_assertions = operand_only_pin(
        "total_cents: subtotal + shipping",
        "quote",
        OWNER,
        Some(&BTreeSet::new()),
        &[
            (&paired, RelationReason::DirectOwnerCall),
            (&hands_to_helper, RelationReason::DirectOwnerCall),
        ],
        &index,
    );

    assert_eq!(check(RelationReason::HelperOwnerCall), None);
    assert!(check(RelationReason::SameModule).is_some());
    assert_eq!(without_assertions, None);
}

/// CodeRabbit review of #7084: the pinning test itself may also check
/// the whole result, which sees the operand the pins leave out.
#[test]
fn a_pinning_test_that_also_checks_the_whole_result_keeps_the_credit() {
    let found = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert_eq!(q, expected_quote());",
    ])]);
    let method = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert!(q.is_consistent());",
    ])]);
    let other_field = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.tier, Tier::Gold);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ])]);

    let helper = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "check_quote(&q);",
    ])]);
    let second_result = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "let r = quote(1_000, 1);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert_eq!(r, expected_r());",
    ])]);
    let in_fn = pin(&[test_with(&[
        "fn quote_test() {",
        "    let q = quote(2_500, 4); // gold",
        "    assert_eq!(q.subtotal_cents, 9_000);",
        "    assert_eq!(q.total_cents, 9_000);",
        "}",
    ])]);

    assert_eq!(found, None);
    assert_eq!(method, None);
    let helper_in_assertion = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert_eq!(make_quote(1_000, 1), expected_quote());",
    ])]);
    let owner_in_assertion = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert_eq!(quote(1_000, 1).tier, Tier::Standard);",
    ])]);
    let transformed = pin(&[test_with(&[
        "let q = quote(2_500, 4).with_coupon(500);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ])]);
    let transformed_next_line = pin(&[test_with(&[
        "let q = quote(2_500, 4)",
        "    .with_coupon(500);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ])]);
    let assert_named_helper = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert_quote_total(1_000, 1);",
    ])]);
    let custom_macro = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert_quote_ok!(1_000, 1);",
    ])]);
    let other_type = pin(&[test_with(&[
        "let q = Other::quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ])]);
    let module_path = pin(&[test_with(&[
        "let q = crate::quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ])]);
    let bracket_macro = pin(&[test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
        "assert_eq!(make_quote![1_000, 1].tier, Tier::Standard);",
    ])]);

    assert_eq!(helper, None);
    assert_eq!(helper_in_assertion, None);
    assert_eq!(owner_in_assertion, None);
    assert_eq!(transformed, None);
    assert_eq!(transformed_next_line, None);
    assert_eq!(assert_named_helper, None);
    assert_eq!(bracket_macro, None);
    assert_eq!(custom_macro, None);
    assert_eq!(other_type, None);
    assert!(module_path.is_some());
    assert_eq!(second_result, None);
    assert!(other_field.is_some());
    assert!(in_fn.is_some());
}

/// Codex review of #7084: text inside a string or comment in the struct
/// literal is not an initializer.
#[test]
fn a_string_or_comment_in_the_literal_is_not_read() {
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let owner_with = |extra: &str| {
        format!(
            "pub fn quote(unit: u64, quantity: u64) -> Quote {{
    let subtotal = unit * quantity;
    let shipping = 499;
    Quote {{
        subtotal_cents: displayed,{extra}
        total_cents: subtotal + shipping,
    }}
}}"
        )
    };
    let index = index_with(&["fn shipping_cents(cents: u64) -> u64 { 499 }"]);
    let check = |owner: &str| {
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &[(&paired, RelationReason::DirectOwnerCall)],
            &index,
        )
    };

    assert_eq!(
        check(&owner_with(" note: \"x, subtotal_cents: subtotal, y\",")),
        None
    );
    assert_eq!(
        check(&owner_with(" // , subtotal_cents: subtotal,\n")),
        None
    );
    assert!(check(OWNER).is_some());
}

/// Codex review of #7084: an operand of a custom type can overload the
/// operator, and an overloaded operator may carry side effects that
/// assertions on other fields observe, so its binding must prove a
/// primitive type before the downgrade.
#[test]
fn an_overloaded_operator_operand_keeps_the_credit() {
    let owner = "pub fn quote(unit: u64, quantity: u64) -> Quote {
    let subtotal = unit * quantity;
    let shipping = shipping_money(subtotal);
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let run = |index: &RustIndex| {
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            index,
        )
    };

    let custom = index_with(&["fn shipping_money(cents: u64) -> Money { Money(499) }"]);
    assert_eq!(run(&custom), None);
    let absent = RustIndex::default();
    assert_eq!(run(&absent), None);
    let disagreeing = index_with(&[
        "fn shipping_money(cents: u64) -> u64 { 499 }",
        "fn shipping_money(cents: u64) -> u32 { 499 }",
    ]);
    assert_eq!(run(&disagreeing), None);
    let agreeing = index_with(&[
        "fn shipping_money(cents: u64) -> u64 { 499 }",
        "fn shipping_money(cents: u64) -> u64 { 500 }",
    ]);
    assert!(run(&agreeing).is_some());
}

/// A parameter of a custom type overloads the operator just the same.
#[test]
fn a_custom_typed_parameter_keeps_the_credit() {
    let owner = "pub fn quote(subtotal: Money, shipping: Money) -> Quote {
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(Money(2_500), Money(4));",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let index = RustIndex::default();

    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &index,
        ),
        None
    );
}

/// Graphite review of #7084: a `let` that rebinds a primitive-typed
/// parameter shadows it, so the binding must prove primitive instead of
/// the name staying established from the signature.
#[test]
fn a_rebound_primitive_parameter_keeps_the_credit() {
    let owner = "pub fn quote(shipping: u64, quantity: u64) -> Quote {
    let subtotal = quantity * 4;
    let shipping = custom(subtotal);
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(499, 4);",
        "assert_eq!(q.subtotal_cents, 16);",
        "assert_eq!(q.total_cents, 16);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let custom = index_with(&["fn custom(cents: u64) -> Money { Money(1) }"]);
    let absent = RustIndex::default();

    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &custom,
        ),
        None
    );
    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &absent,
        ),
        None
    );
}

/// A rebound primitive parameter is primitive before the rebind, so its
/// own shadowing initializer may refer to it.
#[test]
fn a_rebound_parameter_established_by_its_own_binding() {
    let owner = "pub fn quote(shipping: u64, quantity: u64) -> Quote {
    let subtotal = quantity * 4;
    let shipping = shipping + 1;
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(499, 4);",
        "assert_eq!(q.subtotal_cents, 16);",
        "assert_eq!(q.total_cents, 16);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let index = RustIndex::default();

    assert!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &index,
        )
        .is_some()
    );
}

#[test]
fn a_non_primitive_callee_return_keeps_the_credit() {
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let tier = index_with(&["fn shipping_cents(cents: u64) -> Tier { Tier::Gold }"]);
    let result = index_with(&["fn shipping_cents(cents: u64) -> Result<u64, E> { Ok(499) }"]);

    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            OWNER,
            Some(&BTreeSet::new()),
            &refs,
            &tier,
        ),
        None
    );
    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            OWNER,
            Some(&BTreeSet::new()),
            &refs,
            &result,
        ),
        None
    );
}

#[test]
fn a_literal_and_param_chain_proves_without_calls() {
    let owner = "pub fn quote(unit: u64, quantity: u64) -> Quote {
    let subtotal = unit * quantity;
    let shipping = 499;
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let index = RustIndex::default();

    assert!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &index,
        )
        .is_some()
    );
}

#[test]
fn a_primitive_annotation_proves_the_binding() {
    let owner = "pub fn quote(unit: u64, quantity: u64) -> Quote {
    let subtotal = unit * quantity;
    let shipping: u64 = opaque();
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let index = RustIndex::default();

    assert!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &index,
        )
        .is_some()
    );
}

/// The annotation owns the type when present: `let s: Money = 499;`
/// binds a custom value even though the initializer reads as a literal.
#[test]
fn a_non_primitive_annotation_keeps_the_credit() {
    let owner = "pub fn quote(unit: u64, quantity: u64) -> Quote {
    let subtotal = unit * quantity;
    let shipping: Money = 499;
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let index = RustIndex::default();

    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &index,
        ),
        None
    );
}

#[test]
fn a_reference_primitive_return_proves_the_operand() {
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let reference = index_with(&["fn shipping_cents(cents: u64) -> &u64 { &499 }"]);

    assert!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            OWNER,
            Some(&BTreeSet::new()),
            &refs,
            &reference,
        )
        .is_some()
    );
}

#[test]
fn an_arithmetic_mix_with_a_call_keeps_the_credit() {
    let owner = "pub fn quote(unit: u64, quantity: u64) -> Quote {
    let subtotal = unit * quantity;
    let shipping = 1 + shipping_cents(subtotal);
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let index = index_with(&["fn shipping_cents(cents: u64) -> u64 { 499 }"]);

    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &index,
        ),
        None
    );
}

/// A string anywhere in the owner body could hide a binding or a type
/// this proof would misread, so such an owner keeps the credit.
#[test]
fn a_string_anywhere_in_the_owner_keeps_the_credit() {
    let owner = "pub fn quote(unit: u64, quantity: u64) -> Quote {
    let note = format!(\"{}\", 499);
    let subtotal = unit * quantity;
    let shipping = 499;
    Quote {
        subtotal_cents: subtotal,
        shipping_cents: shipping,
        total_cents: subtotal + shipping,
    }
}";
    let paired = test_with(&[
        "let q = quote(2_500, 4);",
        "assert_eq!(q.subtotal_cents, 9_000);",
        "assert_eq!(q.total_cents, 9_000);",
    ]);
    let refs = vec![(&paired, RelationReason::DirectOwnerCall)];
    let index = RustIndex::default();

    assert_eq!(
        operand_only_pin(
            "total_cents: subtotal + shipping",
            "quote",
            owner,
            Some(&BTreeSet::new()),
            &refs,
            &index,
        ),
        None
    );
}

const SHADOW_SOURCE: &str =
    include_str!("../../../../tests/fixtures/operand_callee_identity/let_shadow.rs");
const METHOD_SOURCE: &str =
    include_str!("../../../../tests/fixtures/operand_callee_identity/method_confusion.rs");
const PRIMITIVE_SOURCE: &str =
    include_str!("../../../../tests/fixtures/operand_callee_identity/primitive_control.rs");

fn parsed_pin(source: &str) -> Result<Option<OperandOnlyPin>, String> {
    let index = index_with(&[source]);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "quote")
        .ok_or("premise: quote indexed")?;
    assert_eq!(index.tests().len(), 1, "premise: one parsed test");
    let tests = index
        .tests()
        .iter()
        .map(|test| (test, RelationReason::DirectOwnerCall))
        .collect::<Vec<_>>();
    assert!(
        tests[0].0.assertions.len() >= 2,
        "premise: paired field oracles were parsed"
    );
    Ok(operand_only_pin(
        "total_cents: subtotal + shipping",
        &owner.name,
        owner.body.as_str(),
        Some(&BTreeSet::new()),
        &tests,
        &index,
    ))
}

#[test]
fn parsed_local_callee_bindings_do_not_prove_a_primitive_return() -> Result<(), String> {
    for binding in [
        "let shipping_cents = flat_rate;",
        "let (shipping_cents,) = (flat_rate,);",
        "let r#shipping_cents = flat_rate;",
        "let shipping_cents;\n    shipping_cents = flat_rate;",
        "use crate::flat_rate as shipping_cents;",
    ] {
        let source = SHADOW_SOURCE.replace("let shipping_cents = flat_rate;", binding);
        assert_eq!(parsed_pin(&source)?, None, "{binding}");
    }
    for parameter in [
        "shipping_cents: fn(u64) -> Shipping",
        "r#shipping_cents: fn(u64) -> Shipping",
        "(shipping_cents,): (fn(u64) -> Shipping,)",
    ] {
        let argument = if parameter.starts_with('(') {
            "(flat_rate,)"
        } else {
            "flat_rate"
        };
        let source = SHADOW_SOURCE
            .replace("    let shipping_cents = flat_rate;\n", "")
            .replace("quantity: u64)", &format!("quantity: u64, {parameter})"))
            .replace("quote(3_000, 3)", &format!("quote(3_000, 3, {argument})"));
        assert_eq!(parsed_pin(&source)?, None, "{parameter}");
    }
    for binding in [
        "use crate::local_rates::shipping_cents;",
        "use crate::local_rates::*;",
        "declare!(fn shipping_cents(_: u64) -> Shipping { Shipping });",
    ] {
        let source = format!(
            "mod local_rates {{ pub use crate::flat_rate as shipping_cents; }}\n\
                 macro_rules! declare {{ ($item:item) => {{ $item }}; }}\n{}",
            SHADOW_SOURCE.replace("let shipping_cents = flat_rate;", binding)
        );
        assert_eq!(parsed_pin(&source)?, None, "{binding}");
    }
    Ok(())
}

#[test]
fn parsed_associated_callees_do_not_prove_a_free_call_return() -> Result<(), String> {
    for source in [
        METHOD_SOURCE.to_string(),
        METHOD_SOURCE.replace("&self, _: u64", "_: u64"),
    ] {
        let index = index_with(&[&source]);
        let callees = index
            .functions()
            .iter()
            .filter(|function| function.name == "shipping_cents")
            .collect::<Vec<_>>();
        assert_eq!(callees.len(), 1, "premise: only the decoy has this name");
        assert!(matches!(
            callees[0].item.container,
            crate::analysis::facts::FunctionContainer::Inherent { .. }
        ));
        assert_eq!(parsed_pin(&source)?, None);
    }
    Ok(())
}

#[test]
fn parsed_qualified_primitive_call_is_not_shadowed_by_a_value() -> Result<(), String> {
    assert!(parsed_pin(PRIMITIVE_SOURCE)?.is_some());
    let source = PRIMITIVE_SOURCE
        .replace(
            "    let subtotal =",
            "    let shipping_cents = 7u64;\n    let subtotal =",
        )
        .replace(
            "= shipping_cents(subtotal)",
            "= crate::shipping_cents(subtotal)",
        );
    assert!(parsed_pin(&source)?.is_some());
    Ok(())
}

#[test]
fn only_bindings_in_scope_at_the_call_can_shadow_it() -> Result<(), String> {
    for replacement in [
        "let shipping = shipping_cents(subtotal);\n    let shipping_cents = 7u64;",
        "let shipping = shipping_cents(subtotal)   ;",
        "let shipping_cents = shipping_cents(subtotal);\n    let shipping = shipping_cents;",
    ] {
        let source =
            PRIMITIVE_SOURCE.replace("let shipping = shipping_cents(subtotal);", replacement);
        assert!(parsed_pin(&source)?.is_some(), "{replacement}");
    }
    Ok(())
}

#[test]
fn only_a_plain_binary_initializer_is_read() {
    for operator in ["+", "-", "*", "/", "%", "|", "^", "&"] {
        for (before, after) in [(" ", " "), ("", ""), ("", " "), (" ", ""), ("\t", "\n")] {
            let expression = format!("total: a{before}{operator}{after}b,");
            assert_eq!(
                binary_field_initializer(&expression),
                Some(("total", "a", "b")),
                "{expression}"
            );
        }
    }
    for expression in [
        "total: a + b + c",
        "total: f(a) + b",
        "total: a + a",
        "total: a::b + c",
        "total: a&&b",
        "total: a||b",
        "total: a<<b",
        "total: a>>b",
        "total: a==b",
        "total: a+=b",
        "total: a+b*c",
        "total: a+f(b)",
        "total: a+&b",
        "total: (a)+b",
        "total: a/*comment*/+b",
        "total: a/**/b",
        "total: a**b",
        "total: r#a+b",
        "total: -a+b",
    ] {
        assert_eq!(binary_field_initializer(expression), None, "{expression}");
    }
}

/// A repeat of the expression is looked for past its first character, however
/// many bytes that character takes (#21281).
#[test]
fn sibling_initializers_read_an_expression_that_starts_with_a_wide_letter() {
    let once = "Quote { net: subtotal, tax: étax }";
    assert_eq!(
        super::sibling_initializers(once, "étax"),
        Some(vec![("net", "subtotal"), ("tax", "étax")])
    );
    let twice = "Quote { net: étax, tax: étax }";
    assert_eq!(super::sibling_initializers(twice, "étax"), None);
}
