#![cfg(not(ripr_lib_test_skip = "analysis::classify::infection"))]
use super::{RangeConsumer, range_bound_change, range_endpoints_moved, several_range_change};

#[test]
fn an_edit_on_a_range_line_inside_a_macro_input_is_gated() {
    // #14538: `matches!` input is not parsed, so any edit on a line
    // holding a range operator is gated.
    let absorbing = |before: &str, after: &str| {
        range_bound_change(before, after).is_some_and(|kind| kind == RangeConsumer::Absorbing)
    };
    assert!(absorbing("matches!(n, 1..=5)", "matches!(n, 0..=5)"));
    assert!(absorbing("matches!(n, 0..=5)", "matches!(n, 0..=6)"));
    assert!(absorbing("matches!(n, 0 ..= 5)", "matches!(n, 0 ..= 6)"));
    assert!(absorbing(
        "matches!(n, 0..=MAX - 1)",
        "matches!(n, 0..=MAX - 2)"
    ));
    assert!(absorbing("matches!(n, -1..=5)", "matches!(n, 0..=5)"));
    assert!(absorbing("matches!(n, 0..=5)", "matches!(n, 1..5)"));
    assert!(absorbing(
        "matches!(a, 1..=5) || matches!(b, 1..=5)",
        "matches!(a, 0..=5) || matches!(b, 0..=5)"
    ));
    // Char endpoints are masked like strings.
    assert!(absorbing(
        "matches!(c, 'a'..='z')",
        "matches!(c, 'b'..='z')"
    ));
    assert!(absorbing(
        "matches!(c, 'a'..='z')",
        "matches!(c, 'b'..='y')"
    ));
    assert!(absorbing(
        "matches!(c, '\u{e9}'..='z')",
        "matches!(c, '\u{e8}'..='z')"
    ));
    assert!(absorbing(
        "matches!(c, 'é'..='z')",
        "matches!(c, 'è'..='z')"
    ));
    // An edit beside the ranges, a range added or removed, or a line
    // with no range operator is not gated here.
    assert!(range_bound_change("matches!(n, Some(5))", "matches!(n, Some(6))").is_none());
    assert!(!range_endpoints_moved(
        "[1, len, ..] => Status::Complete(*len as usize + 2),",
        "[1, len, ..] => Status::Complete(2 + *len as usize),"
    ));
    assert!(!range_endpoints_moved(
        "crc: crc(body),",
        "crc: crc(&body[..]),"
    ));
    assert!(!range_endpoints_moved(
        "b'0'..=b'9' | b'a'..=b'z' | b'_' => true,",
        "b'0'..=b'9' | b'a'..=b'z' => true,"
    ));
    assert!(!range_endpoints_moved("f(a...b)", "f(a...c)"));
    // A call or index inside an operand stays whole.
    assert!(absorbing(
        "println!(\"{}\", (0..=v.len() - 1).sum::<usize>())",
        "println!(\"{}\", (0..=v.len() - 2).sum::<usize>())"
    ));
    assert!(range_endpoints_moved(
        "m!((f(a, b)..=n))",
        "m!((f(c, b)..=n))"
    ));
    assert!(range_endpoints_moved("m!(0..=f(a, b))", "m!(0..=f(a, c))"));
    // A string or comment holding `..` is not a char endpoint.
    assert!(range_bound_change("say(\"Done..\")", "say(\"Finished..\")").is_none());
    assert!(range_bound_change("x // 0..5", "x // 0..6").is_none());
    // A string or comment elsewhere on the line does not hide a moved
    // char endpoint.
    assert!(
        range_bound_change("'a'..='z' => 1, // letters", "'b'..='z' => 1, // letters")
            .is_some_and(|kind| kind == RangeConsumer::Pattern)
    );
    assert!(absorbing(
        "matches!(c, 'a'..='z') && s == \"x\"",
        "matches!(c, 'b'..='z') && s == \"x\""
    ));
    assert!(range_bound_change("' '..='a' => 1,", "'a'..=' ' => 1,").is_some());
    // A char-like quote inside a string is string text.
    assert!(range_bound_change("say(\"'a'..='z'\")", "say(\"'b'..='z'\")").is_none());
    assert!(absorbing(
        "matches!(c, 'a'..='z') // 0..5",
        "matches!(c, 'b'..='z') // 0..5"
    ));
}

#[test]
fn several_changed_ranges_are_gated_unless_every_one_preserves_length() {
    // #14538: two absorbing sums changed on one line.
    assert!(matches!(
        several_range_change(
            "(0..=a).sum::<u32>() + (0..=b).sum::<u32>()",
            "(0..a).sum::<u32>() + (0..b).sum::<u32>()",
        ),
        Some(Some(RangeConsumer::Absorbing))
    ));
    // Two collected ranges keep the ordinary reading.
    assert!(matches!(
        several_range_change(
            "((0..=a).collect(), (0..=b).collect())",
            "((0..a).collect(), (0..b).collect())",
        ),
        Some(None)
    ));
    // A change outside the ranges is not this shape.
    assert!(
        several_range_change(
            "(0..=a).sum() + (0..=b).sum()",
            "(0..=a).sum() * (0..=b).sum()"
        )
        .is_none()
    );
    // A changed range nested inside a length-preserving one.
    assert!(matches!(
        several_range_change(
            "((0..(0..=a).sum()).collect(), (0..b).collect())",
            "((0..(0..a).sum()).collect(), (0..=b).collect())",
        ),
        Some(Some(RangeConsumer::Absorbing))
    ));
    // One range is the single-range path's job.
    assert!(several_range_change("(0..=a).sum()", "(0..a).sum()").is_none());
}

#[test]
fn an_unmapped_local_operand_names_the_input_that_would_settle_it() {
    let local = unresolved_boundary_summary(
        "boundary operand `unit` is a local or computed value ripr cannot map to the related tests' inputs, so it cannot tell which side of the boundary a test reaches",
    );
    assert!(local.ends_with(
        "activation/infection is unknown; a related test that passes literal inputs on each side of the boundary and asserts the exact results can check this change, but ripr settles it only when it can follow the value from those inputs"
    ));
    // A reason that is not about an operand keeps its own ending.
    let other = unresolved_boundary_summary("a compared argument is computed");
    assert!(other.ends_with("activation/infection is unknown"));
}

use super::super::super::rust_index::LiteralFact;
use super::*;
use std::path::PathBuf;

#[test]
fn predicate_infection_uses_matching_test_literal() {
    let probe = probe(ProbeFamily::Predicate, "value > 10");
    let test = test_with_literals(&["10"]);
    let activation = activation_with(&[("value = 10", ValueContext::FunctionArgument)]);
    let evidence = infection_evidence(&probe, &[&test], &activation);

    assert_eq!(evidence.state, StageState::Yes);
    assert_eq!(
        evidence.summary,
        "Detected test input literal matching changed boundary: 10"
    );
}

#[test]
fn predicate_literal_summary_elides_but_matching_uses_all_values() {
    let values: Vec<String> = (100..140).map(|i| i.to_string()).collect();
    let refs: Vec<&str> = values.iter().map(String::as_str).collect();
    let test = test_with_literals(&refs);
    let missing = probe(ProbeFamily::Predicate, "value > 999");
    let evidence = infection_evidence(&missing, &[&test], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Weak);
    assert!(
        evidence.summary.contains("24 values elided"),
        "{}",
        evidence.summary
    );
    assert!(
        evidence.summary.contains("100, 101"),
        "{}",
        evidence.summary
    );
    assert!(evidence.summary.len() < 1400, "{}", evidence.summary.len());

    // The boundary literal appears after the displayed window. An oracle
    // occurrence must still be recognized and must not become an input.
    let mut with_boundary = refs;
    with_boundary.push("42");
    let late = test_with_literals(&with_boundary);
    let boundary = probe(ProbeFamily::Predicate, "value > 42");
    let oracle_only = infection_evidence(&boundary, &[&late], &ActivationEvidence::default());
    assert_eq!(oracle_only.state, StageState::Weak);
    assert!(
        oracle_only.summary.contains("only outside"),
        "{}",
        oracle_only.summary
    );
    let activation = activation_with(&[("value = 42", ValueContext::FunctionArgument)]);
    let input = infection_evidence(&boundary, &[&late], &activation);
    assert_eq!(input.state, StageState::Yes);
    assert!(input.summary.contains("42"), "{}", input.summary);
}

#[test]
fn predicate_literal_summary_bounds_unicode_and_counts_unique_other_kinds() {
    let chars: Vec<String> = ('a'..='t').map(|c| format!("'{c}'")).collect();
    let mut refs: Vec<&str> = chars.iter().map(String::as_str).collect();
    refs.push("'a'"); // Other-kind summaries sort and deduplicate first.
    let test = test_with_literals(&refs);
    let numeric = probe(ProbeFamily::Predicate, "value > 1");
    let evidence = infection_evidence(&numeric, &[&test], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    assert!(
        evidence.summary.contains("4 values elided"),
        "{}",
        evidence.summary
    );

    // Directly construct an oversized fact to test the byte boundary and
    // UTF-8 handling independently of the source parser's literal grammar.
    let huge = format!("'{}'", "é".repeat(5_000));
    let test = test_with_literals(&[huge.as_str()]);
    let evidence = infection_evidence(&numeric, &[&test], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    assert!(
        evidence.summary.contains("1 value elided"),
        "{}",
        evidence.summary
    );
    assert!(evidence.summary.len() < 1400, "{}", evidence.summary.len());
}

#[test]
fn predicate_infection_matches_decimal_exponent_case() {
    let probe = probe(ProbeFamily::Predicate, "ratio < 4E-2");
    let test = test_with_literals(&["4e-2"]);
    let activation = activation_with(&[("ratio = 4e-2", ValueContext::FunctionArgument)]);
    let evidence = infection_evidence(&probe, &[&test], &activation);

    assert_eq!(evidence.state, StageState::Yes);
    assert_eq!(
        evidence.summary,
        "Detected test input literal matching changed boundary: 4e-2"
    );
}

#[test]
fn predicate_infection_names_an_unmatched_constant_boundary() {
    let constant = probe(ProbeFamily::Predicate, "amount >= DISCOUNT_THRESHOLD");
    let test = test_with_literals(&["10000"]);
    let evidence = infection_evidence(&constant, &[&test], &ActivationEvidence::default());

    assert_eq!(evidence.state, StageState::Unknown);
    assert!(
        evidence
            .summary
            .starts_with("Predicate compares against constant DISCOUNT_THRESHOLD; ripr cannot see its value statically"),
        "{}",
        evidence.summary
    );

    let parameter = probe(ProbeFamily::Predicate, "amount >= threshold");
    assert_eq!(
        infection_evidence(&parameter, &[&test], &ActivationEvidence::default()).summary,
        "Predicate compares `amount` with `threshold`, and ripr can read no literal or same-file constant for either, so it cannot tell which side of the boundary a test reaches (a value taken from a test input, the runtime or a random draw is not decidable statically; a test input that makes the two equal would settle it)"
    );
}

#[test]
fn predicate_infection_ignores_boundary_literal_used_only_as_expected_value() {
    // `assert_eq!(tax_bps("EU"), 2000)` in a related test that never
    // passes 2000 into the changed owner: the literal is the oracle's
    // expected value, not an input, so it cannot activate the boundary.
    let probe = probe(ProbeFamily::Predicate, "weight_grams > 2_000");
    let test = test_with_literals(&["2000"]);
    let activation = activation_with(&[("2000", ValueContext::AssertionArgument)]);
    let evidence = infection_evidence(&probe, &[&test], &activation);

    assert_eq!(evidence.state, StageState::Weak);
    assert_eq!(
        evidence.summary,
        "Related tests contain the changed boundary literal [2000] only outside the changed owner's inputs (for example as an expected value); no test input at the changed boundary was detected"
    );
}

/// #15343, #15344: a boundary that may reach the owner through an input
/// ripr does not read is unknown, never an absent input.
#[test]
fn an_unread_owner_input_holding_the_boundary_is_opaque() {
    let boundary = ["100".to_string()];
    let test_with = |body: &str, attrs: &[&str], calls: &[&str]| {
        let mut test = test_with_literals(&["100", "0"]);
        test.body = body.into();
        test.attrs = attrs
            .iter()
            .map(|attr| (*attr).to_string())
            .collect::<Vec<_>>()
            .into();
        test.calls = calls
            .iter()
            .map(|text| crate::analysis::facts::CallFact {
                name: "discount".to_string(),
                line: 2,
                text: (*text).to_string().into(),
            })
            .collect::<Vec<_>>()
            .into();
        test
    };
    let opaque = |test: &TestSummary| opaque_boundary_input(&[test], "discount", &boundary);
    // A same-file wrapper macro, unspliced and spliced (#9122).
    let wrapped = opaque(&test_with(
        "fn t() { macro_rules! check { ($i:expr, $o:expr) => { assert_eq!(discount($i), $o) }; } check!(100, 0); }",
        &[],
        &[],
    ));
    assert!(
        wrapped
            .as_deref()
            .is_some_and(|why| why.contains("`check!`")),
        "{wrapped:?}"
    );
    let spliced = opaque(&test_with(
        "fn t() { assert_eq!(discount(100), 0, \"input {}\", 100); }",
        &[],
        &[],
    ));
    assert!(spliced.is_some());
    // A local macro nested in a standard assertion.
    assert!(
        opaque(&test_with(
            "fn t() { macro_rules! d { ($x:expr) => { discount($x) }; } assert_eq!(d!(100), 0); }",
            &[],
            &[]
        ))
        .is_some()
    );
    // An rstest fixture parameter fed to the owner.
    let fixture = opaque(&test_with(
        "fn at_threshold(amount: u32) { assert_eq!(discount(amount), 0); }",
        &["#[rstest]"],
        &["assert_eq!(discount(amount), 0);"],
    ));
    assert!(
        fixture
            .as_deref()
            .is_some_and(|why| why.contains("fixture `amount`")),
        "{fixture:?}"
    );

    // Alternates that stay readable, so the absent-input reading stands.
    for (body, attrs, calls) in [
        // No unread macro holds the boundary; it feeds another function.
        (
            "fn t() { check!(50, 0); assert_eq!(other(100), 0); }",
            &["#[test]"][..],
            &[][..],
        ),
        (
            "fn t() { assert_eq!(discount_all(100), 0); }",
            &[][..],
            &[][..],
        ),
        // A macro the test does not define is no evidence; nor a negation.
        (
            "fn t() { info!(\"limit {}\", 100); assert_that!(discount(50)); }",
            &[][..],
            &[][..],
        ),
        ("fn t() { if !(x == 100) { return; } }", &[][..], &[][..]),
        // An owner call with the boundary that activation saw and declined.
        (
            "fn t() { assert_eq!(discount(100), 0); }",
            &[][..],
            &["assert_eq!(discount(100), 0);"][..],
        ),
        // Positional case rows bind bare parameters: no fixture.
        (
            "fn t(amount: u32, expected: u32) { assert_eq!(discount(amount), expected); }",
            &["#[rstest]", "#[case(50, 0)]"][..],
            &["assert_eq!(discount(amount), expected);"][..],
        ),
        (
            "fn t(amount: u32) { assert_eq!(discount(amount), 0); }",
            &["#[rstest(amount, case(50))]"][..],
            &["assert_eq!(discount(amount), 0);"][..],
        ),
        // `vec!` and the standard assertions are read.
        (
            "fn t() { assert_eq!(total(vec![100]), 0); }",
            &[][..],
            &[][..],
        ),
        // A `#[case]` or `#[values]` parameter is not a fixture.
        (
            "fn t(#[case] amount: u32) { assert_eq!(discount(amount), 0); }",
            &["#[rstest]", "#[case(50)]"][..],
            &["assert_eq!(discount(amount), 0);"][..],
        ),
        (
            "fn t(#[values(1, 2)] amount: u32) { assert_eq!(discount(amount), 0); }",
            &["#[rstest]"][..],
            &["assert_eq!(discount(amount), 0);"][..],
        ),
        // Without `#[rstest]` the parameter is no fixture.
        (
            "fn t(amount: u32) { assert_eq!(discount(amount), 0); }",
            &[][..],
            &["assert_eq!(discount(amount), 0);"][..],
        ),
        // A fixture beside a visible non-boundary literal: the literal
        // is a readable input, so its gap stands.
        (
            "fn t(ctx: Ctx) { assert_eq!(discount(&ctx, 50), 0); }",
            &["#[rstest]"][..],
            &["assert_eq!(discount(&ctx, 50), 0);"][..],
        ),
        // An owner call inside a macro that may discard it.
        (
            "fn t() { macro_rules! discard { ($($t:tt)*) => {}; } discard!(discount(100)); }",
            &[][..],
            &[][..],
        ),
        ("fn t() { skip!(discount(100)); }", &[][..], &[][..]),
        // A local macro that never calls the owner: 100 is an expected
        // value, not an input.
        (
            "fn t() { macro_rules! approx { ($a:expr, $b:expr) => { assert!(($a - $b) < 1) }; } approx!(discount(50), 100); }",
            &[][..],
            &[][..],
        ),
    ] {
        let test = test_with(body, attrs, calls);
        assert_eq!(opaque(&test), None, "{body}");
    }
}

/// #15343: through `infection_evidence_for_owner`, a fixture-fed owner
/// call reads unknown, a readable boundary input still reads reached,
/// and an expected-value-only boundary without a fixture stays weak.
#[test]
fn an_rstest_fixture_input_reads_unknown_through_the_owner_reading() {
    let body = "pub fn pick(amount: u32) -> u32 {\n    if amount >= 100 { 10 } else { 0 }\n}\n";
    let owner = owner_with_body(body);
    let mut changed = probe(ProbeFamily::Predicate, "amount >= 100");
    changed.location = SourceLocation::new("src/lib.rs", 2, 1);
    let evidence = |test: &TestSummary, activation: &ActivationEvidence| {
        infection_evidence_for_owner(
            &changed,
            &[test],
            activation,
            None,
            OwnerInputs {
                integer_names_rebound: false,
                owner: Some(&owner),
                literal_length_boundary: None,
                slice_counter_boundary: None,
                unary_tail: None,
                literal_condition: None,
                fold_helpers: None,
                owner_file_source: None,
                receiver_discriminants: None,
                receiver_constructors: None,
                moved_constant: None,
                index: &crate::analysis::RustIndex::default(),
                old_owner: None,
            },
            false,
            InputAssertionRebinding::default(),
        )
    };
    let rstest = |body: &str, attrs: &[&str], call: &str, literals: &[&str]| {
        let mut test = test_with_literals(literals);
        test.body = body.into();
        test.attrs = attrs
            .iter()
            .map(|attr| (*attr).to_string())
            .collect::<Vec<_>>()
            .into();
        test.calls = vec![crate::analysis::facts::CallFact {
            name: "pick".to_string(),
            line: 2,
            text: call.to_string().into(),
        }]
        .into();
        test
    };
    let fed = rstest(
        "fn at_threshold(amount: u32) { assert_eq!(pick(amount), 10); }",
        &["#[rstest]"],
        "assert_eq!(pick(amount), 10);",
        &["10"],
    );
    let unknown = evidence(&fed, &activation_with(&[]));
    assert_eq!(unknown.state, StageState::Unknown, "{}", unknown.summary);
    assert!(
        unknown.summary.contains("fixture `amount`"),
        "{}",
        unknown.summary
    );
    // A readable boundary input still wins over the opaque reading.
    let reached = evidence(
        &fed,
        &activation_with(&[("amount = 100", ValueContext::FunctionArgument)]),
    );
    assert_eq!(reached.state, StageState::Yes, "{}", reached.summary);
    // The boundary only as an expected value, with no fixture: weak.
    let oracle_only = rstest(
        "fn t() { assert_eq!(pick(50), 100); }",
        &["#[test]"],
        "assert_eq!(pick(50), 100);",
        &["50", "100"],
    );
    let weak = evidence(
        &oracle_only,
        &activation_with(&[("amount = 50", ValueContext::FunctionArgument)]),
    );
    assert_eq!(weak.state, StageState::Weak, "{}", weak.summary);
}

#[test]
fn predicate_infection_credits_the_same_literal_when_it_is_an_owner_input() {
    // Alternate of the expected-value case: the same boundary literal
    // passed as the owner's argument activates the boundary.
    let probe = probe(ProbeFamily::Predicate, "weight_grams > 2_000");
    let test = test_with_literals(&["2000", "400"]);
    let activation = activation_with(&[
        ("400", ValueContext::AssertionArgument),
        ("weight_grams = 2_000", ValueContext::FunctionArgument),
    ]);
    let evidence = infection_evidence(&probe, &[&test], &activation);

    assert_eq!(evidence.state, StageState::Yes);
    assert_eq!(
        evidence.summary,
        "Detected test input literal matching changed boundary: 2000"
    );
}

#[test]
fn predicate_infection_credits_table_row_inputs_but_not_enum_variants() {
    let probe = probe(ProbeFamily::Predicate, "amount > 10");
    let test = test_with_literals(&["10", "11"]);
    let table = activation_with(&[("10", ValueContext::TableRow)]);
    assert_eq!(
        infection_evidence(&probe, &[&test], &table).state,
        StageState::Yes
    );

    // A non-input context (an enum variant) never counts as an input.
    let enum_only = activation_with(&[("10", ValueContext::EnumVariant)]);
    assert_eq!(
        infection_evidence(&probe, &[&test], &enum_only).state,
        StageState::Weak
    );
}

#[test]
fn predicate_infection_names_the_boundary_when_tests_pass_no_literals() {
    let probe = probe(ProbeFamily::Predicate, "value > 10");
    let test = test_with_literals(&[]);
    let evidence = infection_evidence(&probe, &[&test], &ActivationEvidence::default());

    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "Related tests pass no literal ripr can compare with the changed boundary [10] (inputs are strings, computed values or fixtures); activation/infection is unknown, and if a test input drives the compared value, one that sits exactly on the boundary would settle it"
    );
}

#[test]
fn predicate_infection_does_not_compare_char_literals_with_numeric_boundaries() {
    let numeric = probe(ProbeFamily::Predicate, "value > 1");
    let chars = test_with_literals(&["'x'", "b','"]);
    let evidence = infection_evidence(&numeric, &[&chars], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "The only literals ripr reads in related tests are char/byte literals ['x', b','], which ripr does not compare with the changed numeric boundary [1]; activation/infection is unknown"
    );

    // A byte boundary counts byte literals only, not the char `'x'`.
    let byte = probe(ProbeFamily::Predicate, "digit > b'9'");
    let evidence = infection_evidence(&byte, &[&chars], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Weak);
    assert!(evidence.summary.contains("[b',']"), "{}", evidence.summary);
}

#[test]
fn non_predicate_infection_without_related_tests_is_unknown() {
    let probe = probe(ProbeFamily::ReturnValue, "value + 1");
    let evidence = infection_evidence(&probe, &[], &ActivationEvidence::default());

    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "No reachable tests were found, so infection cannot be established"
    );
}

#[test]
fn wildcard_discard_is_infection_unknown_even_with_related_tests() {
    let probe = probe(ProbeFamily::SideEffect, "let _ = compute_fee(amount)");
    let test = test_with_literals(&["42"]);
    let evidence = infection_evidence(&probe, &[&test], &ActivationEvidence::default());

    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "Changed value is bound to a discard pattern; it cannot infect a sink"
    );
}

#[test]
fn typed_wildcard_discard_is_infection_unknown() {
    let probe = probe(ProbeFamily::ReturnValue, "let _: u32 = helper(x)");
    let test = test_with_literals(&["1"]);
    let evidence = infection_evidence(&probe, &[&test], &ActivationEvidence::default());

    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "Changed value is bound to a discard pattern; it cannot infect a sink"
    );
}

#[test]
fn whitespace_padded_wildcard_discards_are_infection_unknown() {
    // #3233: the infection stage consumes the shared predicate directly,
    // so non-canonical whitespace shapes must classify as discards here
    // too — a regression to the old exact-prefix match in this stage
    // alone would fail this test even if the flow stage stayed correct.
    for expression in [
        "let _ : u32 = helper(x);",
        "let _=helper(x);",
        "let   _   =   helper(x);",
    ] {
        let probe = probe(ProbeFamily::ReturnValue, expression);
        let test = test_with_literals(&["1"]);
        let evidence = infection_evidence(&probe, &[&test], &ActivationEvidence::default());
        assert_eq!(
            evidence.state,
            StageState::Unknown,
            "`{expression}` must be a discard in the infection stage"
        );
    }
}

#[test]
fn named_binding_is_not_a_discard_stays_yes() {
    // `let _name = ...` is a named binding that could be used — must stay Yes
    let probe = probe(ProbeFamily::ReturnValue, "let _result = helper(a)");
    let test = test_with_literals(&["1"]);
    let evidence = infection_evidence(&probe, &[&test], &ActivationEvidence::default());

    assert_eq!(evidence.state, StageState::Yes);
}

#[test]
fn return_value_read_into_tail_stays_exposed() {
    // Control: `let result = helper(a); result + 1` (value read into return) must stay Yes
    let probe = probe(ProbeFamily::ReturnValue, "result + 1");
    let test = test_with_literals(&["1"]);
    let evidence = infection_evidence(&probe, &[&test], &ActivationEvidence::default());

    assert_eq!(evidence.state, StageState::Yes);
}

fn activation_with(facts: &[(&str, ValueContext)]) -> ActivationEvidence {
    ActivationEvidence {
        observed_values: facts
            .iter()
            .map(|(value, context)| ValueFact {
                file: None,
                line: 1,
                text: String::new(),
                value: (*value).to_string(),
                context: context.clone(),
            })
            .collect(),
        missing_discriminators: Vec::new(),
    }
}

fn probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new("src/lib.rs", 1, 1),
        owner: None,
        family,
        delta: DeltaKind::Value,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn test_with_literals(values: &[&str]) -> TestSummary {
    TestSummary {
        name: "value_boundary".to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 1,
        end_line: 3,
        body: "assert_eq!(score(10), 11);".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: values
            .iter()
            .map(|value| LiteralFact {
                line: 1,
                value: (*value).to_string(),
            })
            .collect(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn owner_with_body(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::pick".to_string()),
        name: "pick".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: crate::analysis::facts::FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn local_boundary_evidence(body: &str, test_literal: &str) -> StageEvidence {
    // The predicate sits on line 3 of the owner body.
    local_predicate_evidence(body, "val > surrogate_start", 3, test_literal)
}

fn local_predicate_evidence(
    body: &str,
    expression: &str,
    line: usize,
    test_literal: &str,
) -> StageEvidence {
    let mut changed = probe(ProbeFamily::Predicate, expression);
    changed.location = SourceLocation::new("src/lib.rs", line, 1);
    let owner = owner_with_body(body);
    let test = test_with_literals(&[test_literal]);
    let activation = activation_with(&[(
        &format!("val = {test_literal}"),
        ValueContext::FunctionArgument,
    )]);
    infection_evidence_for_owner(
        &changed,
        &[&test],
        &activation,
        None,
        OwnerInputs {
            integer_names_rebound: false,
            owner: Some(&owner),
            literal_length_boundary: None,
            slice_counter_boundary: None,
            unary_tail: None,
            literal_condition: None,
            fold_helpers: None,
            owner_file_source: None,
            receiver_discriminants: None,
            receiver_constructors: None,
            moved_constant: None,
            index: &crate::analysis::RustIndex::default(),
            old_owner: None,
        },
        true,
        InputAssertionRebinding::default(),
    )
}

fn added_string_arm_evidence(
    body: &str,
    before: &str,
    after: &str,
    inputs: &[&str],
    other_callers: bool,
) -> StageEvidence {
    added_string_arm_evidence_with(body, before, after, inputs, other_callers, false)
}

fn added_string_arm_evidence_with(
    body: &str,
    before: &str,
    after: &str,
    inputs: &[&str],
    other_callers: bool,
    assertion_macros_rebound: bool,
) -> StageEvidence {
    let mut changed = probe(ProbeFamily::Predicate, after);
    changed.before = Some(before.to_string());
    let owner = owner_with_body(body);
    let literals = inputs
        .iter()
        .filter_map(|input| input.split_once(" = ").map(|(_, value)| value))
        .collect::<Vec<_>>();
    let test = test_with_literals(&literals);
    let facts = inputs
        .iter()
        .map(|input| (*input, ValueContext::FunctionArgument))
        .collect::<Vec<_>>();
    let activation = activation_with(&facts);
    infection_evidence_for_owner(
        &changed,
        &[&test],
        &activation,
        None,
        OwnerInputs {
            integer_names_rebound: false,
            owner: Some(&owner),
            literal_length_boundary: None,
            slice_counter_boundary: None,
            unary_tail: None,
            literal_condition: None,
            fold_helpers: None,
            owner_file_source: None,
            receiver_discriminants: None,
            receiver_constructors: None,
            moved_constant: None,
            index: &crate::analysis::RustIndex::default(),
            old_owner: None,
        },
        other_callers,
        InputAssertionRebinding {
            possible: assertion_macros_rebound,
            after_module_resolution: assertion_macros_rebound,
        },
    )
}

/// #15027: integer and char arms read like string arms; every near miss,
/// including spellings that may share a value, stays unknown.
#[test]
fn an_input_equal_to_an_appended_integer_or_char_arm_reaches_the_change() {
    let int_body = "pub fn small(n: u32) -> bool {\n    n == 1 || n == 2\n}\n";
    let reached =
        added_string_arm_evidence(int_body, "n == 1", "n == 1 || n == 2", &["n = 2"], false);
    assert_eq!(reached.state, StageState::Yes, "{}", reached.summary);
    assert!(
        reached.summary.contains("integer-equality"),
        "{}",
        reached.summary
    );
    let char_body = "pub fn sep(c: char) -> bool {\n    c == ',' || c == ';'\n}\n";
    let reached = added_string_arm_evidence(
        char_body,
        "c == ','",
        "c == ',' || c == ';'",
        &["c = ';'"],
        false,
    );
    assert_eq!(reached.state, StageState::Yes, "{}", reached.summary);
    assert!(
        reached.summary.contains("char-equality"),
        "{}",
        reached.summary
    );
    // The string message is unchanged.
    let str_body =
        "pub fn pick(flag: &str) -> bool {\n    flag == \"-v\" || flag == \"--verbose\"\n}\n";
    let reached = added_string_arm_evidence(
        str_body,
        "flag == \"-v\"",
        "flag == \"-v\" || flag == \"--verbose\"",
        &["flag = \"--verbose\""],
        false,
    );
    assert!(
        reached
            .summary
            .contains("every original string-equality arm is false"),
        "{}",
        reached.summary
    );

    // Inputs that do not hit the added arm, or another caller.
    for (input, others) in [("n = 1", false), ("n = 3", false), ("n = 2", true)] {
        let evidence =
            added_string_arm_evidence(int_body, "n == 1", "n == 1 || n == 2", &[input], others);
        assert_ne!(
            evidence.state,
            StageState::Yes,
            "{input}: {}",
            evidence.summary
        );
    }
    // Integer types only: a newtype or float may compare otherwise.
    for body in [
        "pub fn small(n: Level) -> bool {\n    n == 1 || n == 2\n}\n",
        "pub fn small(n: f64) -> bool {\n    n == 1 || n == 2\n}\n",
        "pub fn small(n: &u32) -> bool {\n    n == 1 || n == 2\n}\n",
        "pub fn small(n: char) -> bool {\n    n == 1 || n == 2\n}\n",
    ] {
        let evidence =
            added_string_arm_evidence(body, "n == 1", "n == 1 || n == 2", &["n = 2"], false);
        assert_ne!(
            evidence.state,
            StageState::Yes,
            "{body}: {}",
            evidence.summary
        );
    }
    // `char` only for char literals.
    let wide = "pub fn sep(c: u8) -> bool {\n    c == ',' || c == ';'\n}\n";
    let evidence = added_string_arm_evidence(
        wide,
        "c == ','",
        "c == ',' || c == ';'",
        &["c = ';'"],
        false,
    );
    assert_ne!(evidence.state, StageState::Yes, "{}", evidence.summary);
    // Spellings that may share one value, mixed kinds and operator or
    // escaped chars decline.
    for (before, after, input) in [
        ("n == 5", "n == 5 || n == 05", "n = 05"),
        ("n == 5", "n == 5 || n == 5_u32", "n = 5_u32"),
        ("n == 5", "n == 5 || n == 0x5", "n = 0x5"),
        ("n == 10", "n == 10 || n == 1_0", "n = 1_0"),
        ("n == 1", "n == 1 || n == -2", "n = -2"),
        ("n == 1", "n == 1 || n == 1", "n = 1"),
        ("n == 1", "n == 1 || n == 'a'", "n = 'a'"),
    ] {
        let body = format!("pub fn small(n: u32) -> bool {{\n    {after}\n}}\n");
        let evidence = added_string_arm_evidence(&body, before, after, &[input], false);
        assert_ne!(
            evidence.state,
            StageState::Yes,
            "{after}: {}",
            evidence.summary
        );
    }
    for (before, after, input) in [
        ("c == 'A'", "c == 'A' || c == '\\x41'", "c = '\\x41'"),
        ("c == ','", "c == ',' || c == '|'", "c = '|'"),
        ("c == ','", "c == ',' || c == '!'", "c = '!'"),
        ("c == ','", "c == ',' || c == '\\''", "c = '\\''"),
    ] {
        let body = format!("pub fn sep(c: char) -> bool {{\n    {after}\n}}\n");
        let evidence = added_string_arm_evidence(&body, before, after, &[input], false);
        assert_ne!(
            evidence.state,
            StageState::Yes,
            "{after}: {}",
            evidence.summary
        );
    }
}

/// #14388 review: only types whose `==` against a literal compares the
/// text qualify for the appended string-arm reading.
#[test]
fn only_plain_string_types_compare_a_literal_by_text() {
    for accepted in [
        "&str",
        "& str",
        "&'a str",
        "&'static str",
        "String",
        "&String",
    ] {
        assert!(is_plain_string_type(accepted), "{accepted}");
    }
    for rejected in [
        "&mut str",
        "&&str",
        "Cow<str>",
        "impl AsRef<str>",
        "Box<str>",
        "T",
        "Option<&str>",
        "&'a",
        "&'a mut str",
        "Flag",
    ] {
        assert!(!is_plain_string_type(rejected), "{rejected}");
    }
}

/// #14388 (agent-eval `struct_field`): `flag == "-v"` gains
/// `|| flag == "--verbose"`; a related test calling the owner with
/// `"--verbose"` reaches the added arm. Every near miss stays unknown.
#[test]
fn an_input_equal_to_an_appended_string_arm_reaches_the_change() {
    let body =
        "pub fn pick(flag: &str) -> bool {\n    flag == \"-v\" || flag == \"--verbose\"\n}\n";
    let before = "flag == \"-v\"";
    let after = "flag == \"-v\" || flag == \"--verbose\"";
    let reached = added_string_arm_evidence(body, before, after, &["flag = \"--verbose\""], false);
    assert_eq!(reached.state, StageState::Yes, "{}", reached.summary);
    assert!(
        reached.summary.contains("\"--verbose\""),
        "{}",
        reached.summary
    );

    // The original arm's literal does not reach the added arm.
    let original = added_string_arm_evidence(body, before, after, &["flag = \"-v\""], false);
    assert_ne!(original.state, StageState::Yes, "{}", original.summary);
    // A non-matching input does not either.
    let other = added_string_arm_evidence(body, before, after, &["flag = \"-q\""], false);
    assert_ne!(other.state, StageState::Yes, "{}", other.summary);
    // Another caller may feed the owner other inputs.
    let wrapped = added_string_arm_evidence(body, before, after, &["flag = \"--verbose\""], true);
    assert_ne!(wrapped.state, StageState::Yes, "{}", wrapped.summary);
    // A rebound assertion macro may discard the owner call.
    let discarded =
        added_string_arm_evidence_with(body, before, after, &["flag = \"--verbose\""], false, true);
    assert_ne!(discarded.state, StageState::Yes, "{}", discarded.summary);
    // A parameter type with its own `PartialEq<&str>` may make an
    // original arm true on the new literal; plain string types qualify.
    let custom =
        "pub fn pick(flag: Flag) -> bool {\n    flag == \"-v\" || flag == \"--verbose\"\n}\n";
    let opaque = added_string_arm_evidence(custom, before, after, &["flag = \"--verbose\""], false);
    assert_ne!(opaque.state, StageState::Yes, "{}", opaque.summary);
    for plain in [
        "pub fn pick(flag: String) -> bool {\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick<'a>(flag: &'a str) -> bool {\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
    ] {
        let evidence =
            added_string_arm_evidence(plain, before, after, &["flag = \"--verbose\""], false);
        assert_eq!(
            evidence.state,
            StageState::Yes,
            "{plain}: {}",
            evidence.summary
        );
    }
    // The argument binds a different parameter.
    let two = "pub fn pick(mode: &str, flag: &str) -> bool {\n    flag == \"-v\" || flag == \"--verbose\"\n}\n";
    let elsewhere = added_string_arm_evidence(two, before, after, &["mode = \"--verbose\""], false);
    assert_ne!(elsewhere.state, StageState::Yes, "{}", elsewhere.summary);
    // A rebinding before the comparison changes what is compared.
    // The rebinding is paren-free so only the rebinding guard declines it.
    let shadowed = "pub fn pick(flag: &str, other: &str) -> bool {\n    let flag = other;\n    flag == \"-v\" || flag == \"--verbose\"\n}\n";
    let rebound =
        added_string_arm_evidence(shadowed, before, after, &["flag = \"--verbose\""], false);
    assert_ne!(rebound.state, StageState::Yes, "{}", rebound.summary);
    // A continuation after the changed line (`&& strict`) binds tighter
    // than the appended arm, so the chain does not end the expression.
    let continued = "pub fn pick(flag: &str, strict: bool) -> bool {\n    flag == \"-v\" || flag == \"--verbose\"\n        && strict\n}\n";
    let tail =
        added_string_arm_evidence(continued, before, after, &["flag = \"--verbose\""], false);
    assert_ne!(tail.state, StageState::Yes, "{}", tail.summary);
    // An early return on another parameter can keep the input away
    // from the chain, and so can an earlier `?`, `match` arm, panicking
    // macro, diverging call, index or division.
    for diverted in [
        "pub fn pick(flag: &str, strict: bool) -> bool {\n    if strict { return false; }\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick(flag: &str, gate: Option<()>) -> Option<bool> {\n    gate?;\n    Some(flag == \"-v\" || flag == \"--verbose\")\n}\n",
        "pub fn pick(flag: &str, mode: u8) -> bool {\n    match mode { 0 => false, _ => flag == \"-v\" || flag == \"--verbose\" }\n}\n",
        "pub fn pick(flag: &str, strict: bool) -> bool {\n    assert!(!strict);\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick(flag: &str, strict: bool) -> bool {\n    std::process::exit(i32::from(strict));\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick(flag: &str, at: usize) -> bool {\n    let _ = [true][at];\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick(flag: &str, by: u8) -> bool {\n    let _ = 1 / by;\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick(flag: &str, by: u8) -> bool {\n    let _ = 7 % by;\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick(flag: &str) -> bool {\n    let _g = move |x: u8| x;\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
        "pub fn pick(flag: &str) -> bool {\n    unreachable!{};\n    flag == \"-v\" || flag == \"--verbose\"\n}\n",
    ] {
        let evidence =
            added_string_arm_evidence(diverted, before, after, &["flag = \"--verbose\""], false);
        assert_ne!(
            evidence.state,
            StageState::Yes,
            "{diverted}: {}",
            evidence.summary
        );
    }
    // A struct-literal field (the agent-eval shape) is not diverted, and
    // the literal-first spelling reads the same.
    let field = "pub fn pick(flag: &str) -> Options {\n    Options {\n        retries: 3,\n        verbose: \"-v\" == flag || \"--verbose\" == flag,\n    }\n}\n";
    let flipped = added_string_arm_evidence(
        field,
        "\"-v\" == flag",
        "\"-v\" == flag || \"--verbose\" == flag",
        &["flag = \"--verbose\""],
        false,
    );
    assert_eq!(flipped.state, StageState::Yes, "{}", flipped.summary);
    // An `&&` chain, a duplicated literal and a non-literal arm decline.
    for (before, after) in [
        ("flag == \"-v\"", "flag == \"-v\" && flag == \"--verbose\""),
        (
            "flag == \"--verbose\"",
            "flag == \"--verbose\" || flag == \"--verbose\"",
        ),
        ("flag == \"-v\"", "flag == \"-v\" || flag == other"),
        ("flag == \"-v\"", "flag == \"-v\" || flag != \"--verbose\""),
    ] {
        let evidence =
            added_string_arm_evidence(body, before, after, &["flag = \"--verbose\""], false);
        assert_ne!(
            evidence.state,
            StageState::Yes,
            "{after}: {}",
            evidence.summary
        );
    }
}

#[test]
fn a_predicate_against_a_local_with_a_literal_initializer_reads_that_boundary() {
    // #11519 (fastrand): `val > surrogate_start` spells no literal, but
    // the local's live initializer is the boundary a test input hits.
    let owner = "fn pick(val: u32) -> bool {\n    let surrogate_start = 0xd800u32;\n    val > surrogate_start\n}\n";
    let evidence = local_boundary_evidence(owner, "0xd800u32");
    assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
    assert!(evidence.summary.contains("0xd800"), "{}", evidence.summary);
}

#[test]
fn a_local_initializer_is_read_from_either_operand_position() {
    let owner = "fn pick(val: u32) -> bool {\n    let surrogate_start = 0xd800u32;\n    surrogate_start < val\n}\n";
    let evidence = local_predicate_evidence(owner, "surrogate_start < val", 3, "0xd800u32");
    assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
}

#[test]
fn computed_local_does_not_contribute_its_operand_literals_as_boundaries() {
    let owner = "fn pick(low: u32, range: u32) -> bool {\n    let val = draw(0..=range) + low;\n    let surrogate_start = 0xd800u32;\n    val > surrogate_start\n}\n";
    let evidence = local_predicate_evidence(owner, "val > surrogate_start", 4, "0");
    assert_ne!(evidence.state, StageState::Yes, "{}", evidence.summary);
    assert!(evidence.summary.contains("0xd800"), "{}", evidence.summary);
    assert!(
        !evidence.summary.contains("boundary [0]"),
        "{}",
        evidence.summary
    );
    let reversed = local_predicate_evidence(owner, "surrogate_start < val", 4, "0");
    assert_ne!(reversed.state, StageState::Yes, "{}", reversed.summary);
    assert!(reversed.summary.contains("0xd800"), "{}", reversed.summary);
    let positive = local_predicate_evidence(owner, "val > surrogate_start", 4, "0xd800u32");
    assert_eq!(positive.state, StageState::Yes, "{}", positive.summary);
    let only_computed = "fn pick(low: u32) -> bool {\n    let val = low + 1;\n    val > other\n}\n";
    let unknown = local_predicate_evidence(only_computed, "val > other", 3, "1");
    assert_eq!(unknown.state, StageState::Unknown, "{}", unknown.summary);
}

#[test]
fn conditional_initializer_retains_literal_result_not_computed_parts() {
    let owner = "fn pick(val: u32, si: bool, qty: u32) -> bool {\n    let unit = if si && qty + 1 > 3 { 1000 + 1 } else { 1024 };\n    val < unit\n}\n";
    let literal = local_predicate_evidence(owner, "val < unit", 3, "1024");
    assert_eq!(literal.state, StageState::Yes, "{}", literal.summary);
    for operand in ["1", "3", "1000"] {
        let evidence = local_predicate_evidence(owner, "val < unit", 3, operand);
        assert_ne!(evidence.state, StageState::Yes, "{}", evidence.summary);
        assert!(evidence.summary.contains("1024"), "{}", evidence.summary);
    }
    let signed = "fn pick(val: i32, qty: i32) -> bool {\n    let unit = if qty + 1 > 3 { (-5) } else { ((1024)) };\n    val < unit\n}\n";
    for literal in ["-5", "1024"] {
        let evidence = local_predicate_evidence(signed, "val < unit", 3, literal);
        assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
    }
    let values = super::conditional_literal_results(
        "if qty + 1 > 3 { -(5) } else if flag { { 7 } } else { 9 }",
    );
    assert_eq!(values, vec!["-5", "7", "9"]);
    let values =
        super::conditional_literal_results("if qty + 1 > 3 { let x = 7; x } else { 9 + 1 }");
    assert!(values.is_empty(), "{values:?}");
    let guard = "fn pick(val: u32, qty: u32) -> bool {\n    let unit = if qty > 3 { 1 } else { 2 };\n    val < unit\n}\n";
    let not_boundary = local_predicate_evidence(guard, "val < unit", 3, "3");
    assert_ne!(
        not_boundary.state,
        StageState::Yes,
        "{}",
        not_boundary.summary
    );
    let boundary = local_predicate_evidence(guard, "val < unit", 3, "2");
    assert_eq!(boundary.state, StageState::Yes, "{}", boundary.summary);
}

#[test]
fn two_local_operands_and_multi_literal_initializers_contribute_their_literals() {
    let both = "fn pick(val: u32) -> bool {\n    let low = 5u32;\n    let high = 10u32;\n    low < high\n}\n";
    let evidence = local_predicate_evidence(both, "low < high", 4, "10u32");
    assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
    let multi = "fn pick(val: u32, si: bool) -> bool {\n    let unit = if si { 1000 } else { 1024 };\n    val < unit\n}\n";
    let evidence = local_predicate_evidence(multi, "val < unit", 3, "1024");
    assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
}

#[test]
fn a_shadowed_or_later_local_does_not_supply_the_boundary() {
    // The live declaration at the predicate is the computed one.
    let shadowed = "fn pick(val: u32) -> bool {\n    let surrogate_start = 0xd800u32;\n    let surrogate_start = compute();\n    val > surrogate_start\n}\n";
    let evidence = local_predicate_evidence(shadowed, "val > surrogate_start", 4, "0xd800u32");
    assert_eq!(evidence.state, StageState::Unknown, "{}", evidence.summary);
    // A declaration after the predicate line does not feed it.
    let later = "fn pick(val: u32) -> bool {\n    let hit = val > surrogate_start;\n    let surrogate_start = 0xd800u32;\n    hit\n}\n";
    let evidence = local_predicate_evidence(later, "val > surrogate_start", 2, "0xd800u32");
    assert_eq!(evidence.state, StageState::Unknown, "{}", evidence.summary);
}

#[test]
fn a_predicate_against_a_local_without_a_literal_initializer_stays_unknown() {
    // Discriminating negative: the same predicate shape, but the local is
    // computed, so no boundary is resolvable and infection stays unknown.
    let owner = "fn pick(val: u32) -> bool {\n    let surrogate_start = compute();\n    val > surrogate_start\n}\n";
    let evidence = local_boundary_evidence(owner, "0xd800u32");
    assert_eq!(evidence.state, StageState::Unknown, "{}", evidence.summary);
    // And with no declaration of the compared name at all.
    let bare = "fn pick(val: u32) -> bool {\n    let other = 1u32;\n    val > surrogate_start\n}\n";
    let evidence = local_boundary_evidence(bare, "0xd800u32");
    assert_eq!(evidence.state, StageState::Unknown, "{}", evidence.summary);
}

#[test]
fn unresolved_boundary_input_is_unknown_not_weak() {
    // #6674/#6693: the boundary literal 16 appears in the test only as
    // an array length; with the activation authority's unresolved
    // reason the stage abstains instead of asking for input 16.
    let probe = probe(ProbeFamily::Predicate, "16 < count");
    let test = test_with_literals(&["16", "17"]);
    let unresolved = infection_evidence_with_boundary_input(
        &probe,
        &[&test],
        &ActivationEvidence::default(),
        Some("boundary operand `count` is a local or computed value"),
    );
    assert_eq!(unresolved.state, StageState::Unknown);
    assert!(unresolved.summary.contains("boundary operand `count`"));

    // Negative control: without the reason the literal path still
    // reads weak.
    let weak = infection_evidence(&probe, &[&test], &ActivationEvidence::default());
    assert_eq!(weak.state, StageState::Weak);
}

#[test]
fn unresolved_boundary_input_is_not_credited_by_a_matching_input_literal() {
    // CodeRabbit review on #6796: `name.len() > 3` with an owner input
    // `3` would read `yes` from the literal match, though `3` is not
    // the length. The unresolved reason wins over that match.
    let probe = probe(ProbeFamily::Predicate, "name.len() > 3");
    let test = test_with_literals(&["3"]);
    let activation = activation_with(&[("3", ValueContext::FunctionArgument)]);
    let unresolved = infection_evidence_with_boundary_input(
        &probe,
        &[&test],
        &activation,
        Some("boundary operand `name.len()` is a local or computed value"),
    );
    assert_eq!(unresolved.state, StageState::Unknown);

    // Negative control: without the reason the literal match credits.
    let matched = infection_evidence(&probe, &[&test], &activation);
    assert_eq!(matched.state, StageState::Yes);

    // An exact observed equality still credits with the reason present.
    let observed = activation_with(&[("name.len() == 3", ValueContext::FunctionArgument)]);
    let exact = infection_evidence_with_boundary_input(
        &probe,
        &[&test],
        &observed,
        Some("boundary operand `name.len()` is a local or computed value"),
    );
    assert_eq!(exact.state, StageState::Yes);
}

#[test]
fn literal_kind_filter_reads_only_the_spelled_boundary_literals() {
    // Merge of #6796 with the literal-kind filter: test literals are
    // kept by the kind of the boundary literals left after computed
    // operands are dropped. With no boundary literal left the stage is
    // unknown before any test literal is consulted, so dropping every
    // test literal never turns into a weak "no match" claim.
    let computed = probe(ProbeFamily::Predicate, "ready && total < base * 3");
    let numeric = test_with_literals(&["3", "4"]);
    let evidence = infection_evidence(&computed, &[&numeric], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    assert!(
        evidence.summary.contains("no literal boundary"),
        "{}",
        evidence.summary
    );

    // A spelled boundary beside a computed one compares only literals
    // of its own kind: a char literal is not a numeric input.
    let mixed = probe(ProbeFamily::Predicate, "amount > 10 && total < base * 3");
    let chars = test_with_literals(&["'x'", "3"]);
    let evidence = infection_evidence(&mixed, &[&chars], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Weak);
    assert!(
        evidence.summary.contains("Tests have literals [3]"),
        "{}",
        evidence.summary
    );
    let only_chars = test_with_literals(&["'x'"]);
    let evidence = infection_evidence(&mixed, &[&only_chars], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    // #6902: the char literal is named as a kind mismatch.
    assert_eq!(
        evidence.summary,
        "The only literals ripr reads in related tests are char literals ['x'], which ripr does not compare with the changed numeric boundary [10]; activation/infection is unknown"
    );
}

#[test]
fn all_dropped_boundary_literals_read_the_no_literal_boundary_reason() {
    // ub-review on #6796: when every boundary literal is dropped (all
    // sit inside computed operands) and the literal-kind filter then
    // keeps no test literal, the summary is the no-literal-boundary
    // reason, never a no-static-path claim.
    let computed = probe(ProbeFamily::Predicate, "total < base * 3 || n == m + 1");
    let mixed_kinds = test_with_literals(&["3", "'x'", "1"]);
    let evidence = infection_evidence(&computed, &[&mixed_kinds], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "Predicate changed, but no literal boundary was visible in the changed expression"
    );
    assert!(!evidence.summary.contains("static path"));

    // A computed operand over a named constant (`LIMIT * 3`) is not the
    // constant itself, so it reads the same no-literal reason.
    let constant = probe(ProbeFamily::Predicate, "total < LIMIT * 3");
    let evidence = infection_evidence(&constant, &[&mixed_kinds], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "Predicate changed, but no literal boundary was visible in the changed expression"
    );
}

#[test]
fn computed_comparison_operand_is_not_its_contained_literal() {
    // #6671: `CURRENT - 2 > version` never compares against `2`.
    assert!(boundary_literals("CURRENT - 2 > manifest.version").is_empty());
    assert!(boundary_literals("s.len() < 2 + 2").is_empty());
    assert_eq!(boundary_literals("amount * 2 > 100"), vec!["100"]);
    assert_eq!(boundary_literals("amount > 10"), vec!["10"]);
    // Compound predicates (CodeRabbit review on #6796): each
    // comparison is read alone, so a literal inside a computed
    // operand is never the boundary of the whole condition.
    assert_eq!(
        boundary_literals("amount > 10 && total < base * 3"),
        vec!["10"]
    );
    assert!(boundary_literals("(count < 2 + 2) || flag").is_empty());
    // A closure default is not a comparison operand: unchanged.
    assert_eq!(
        boundary_literals("let end = input.rfind(delim).map_or_else(|| 1, |idx| idx);"),
        vec!["1"]
    );
    assert_eq!(
        boundary_literals("!(limit - 1 >= used) && used != 0"),
        vec!["0"]
    );
    // No computed operand anywhere keeps every literal, as before.
    assert_eq!(
        boundary_literals("amount > 10 && total < 20"),
        vec!["10", "20"]
    );
    let compound = probe(ProbeFamily::Predicate, "ready && total < base * 3");
    let test = test_with_literals(&["3"]);
    let evidence = infection_evidence(&compound, &[&test], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
    let probe = probe(ProbeFamily::Predicate, "CURRENT - 2 > manifest.version");
    let test = test_with_literals(&["2", "4", "5"]);
    let evidence = infection_evidence(&probe, &[&test], &ActivationEvidence::default());
    assert_eq!(evidence.state, StageState::Unknown);
}

/// #21440: the old line of an added operand is shown as its condition.
#[test]
fn an_old_line_is_shown_as_its_condition() {
    use super::condition_of_line;
    assert_eq!(condition_of_line("    if a > 0 {"), "a > 0");
    assert_eq!(condition_of_line("if a > 0 { 1 } else { 2 }"), "a > 0");
    assert_eq!(condition_of_line("} else if a > 0 {"), "a > 0");
    assert_eq!(condition_of_line("**x > 18"), "**x > 18");
}
