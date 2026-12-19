#![cfg(not(ripr_lib_test_skip = "analysis::classify::value_transfer"))]
use super::*;

fn inputs(pairs: &[(&str, &str)]) -> ExactInputs {
    pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn matches_unsupported(outcome: &EvalOutcome, needle: &str) -> bool {
    matches!(outcome, EvalOutcome::Unsupported { earliest_edge } if earliest_edge.contains(needle))
}

/// Assertion wrapper: compares equal only to the expected
/// `TypedValue`, and prints the actual outcome on failure.
#[derive(Debug)]
struct ExactAssert(Result<TypedValue, String>);

impl PartialEq<TypedValue> for ExactAssert {
    fn eq(&self, other: &TypedValue) -> bool {
        matches!(&self.0, Ok(value) if value == other)
    }
}

fn exact(initializer: &str, table: &[(&str, &str)]) -> ExactAssert {
    let outcome = match evaluate_initializer(initializer, &inputs(table)) {
        EvalOutcome::Exact { value, .. } => Ok(value),
        other => Err(format!(
            "expected exact value for `{initializer}`, got {other:?}"
        )),
    };
    ExactAssert(outcome)
}

/// Assertion wrapper for the named unsupported edge.
#[derive(Debug)]
struct EdgeAssert(Result<String, String>);

impl PartialEq<&str> for EdgeAssert {
    fn eq(&self, other: &&str) -> bool {
        matches!(&self.0, Ok(edge) if edge == other)
    }
}

fn unsupported_edge(initializer: &str, table: &[(&str, &str)]) -> EdgeAssert {
    let outcome = match evaluate_initializer(initializer, &inputs(table)) {
        EvalOutcome::Unsupported { earliest_edge } => Ok(earliest_edge),
        other => Err(format!(
            "expected unsupported for `{initializer}`, got {other:?}"
        )),
    };
    EdgeAssert(outcome)
}

#[test]
fn integer_arithmetic_over_exact_indices_resolves_with_precedence() {
    let table = &[("input", "\"abcde\""), ("n", "6")];
    assert_eq!(exact("2 + 2", &[]), TypedValue::Index(4));
    assert_eq!(exact("input.len() % 2", table), TypedValue::Index(1));
    assert_eq!(exact("2 + 3 * 4", &[]), TypedValue::Index(14));
    assert_eq!(exact("(2 + 3) * 4", &[]), TypedValue::Index(20));
    assert_eq!(exact("n - 1 - 2", table), TypedValue::Index(3));
    assert_eq!(exact("n / 4", table), TypedValue::Index(1));
    assert_eq!(exact("\"a-b\".len() + 1", &[]), TypedValue::Index(4));
    assert_eq!(exact("(input).len()", table), TypedValue::Index(5));
}

#[test]
fn literal_only_integer_expressions_fold_to_their_value() {
    for (expression, folded) in [
        ("8 * 100", "800"),
        ("8 * 100,", "800"),
        ("(2 + 2) * 200", "800"),
        ("1000 - 200", "800"),
        ("40 + 2", "42"),
        ("2 + 3 * 4", "14"),
    ] {
        assert_eq!(
            super::fold_literal_integer(expression).as_deref(),
            Some(folded),
            "{expression}"
        );
    }
}

#[test]
fn literal_folding_refuses_everything_that_is_not_plain_integer_arithmetic() {
    for expression in [
        "800",
        "SCALE * 100",
        "scale * 100",
        "8u32 * 100",
        "-8 * 100",
        "1_000 * 2",
        "100000 * 100000",
        "5 - 6",
        "5 / 0",
        "5 % 0",
        "\"a\".len() + 1",
        "8 * 100 + x",
        "",
        "+",
    ] {
        assert_eq!(
            super::fold_literal_integer(expression),
            None,
            "{expression}"
        );
    }
}

#[test]
fn integer_arithmetic_fails_closed() {
    let table = &[("input", "\"abcde\""), ("n", "6")];
    for expression in [
        "n - 7",
        "n / 0",
        "n % 0",
        "-1 + n",
        "n + -1",
        "2147483648 + 1",
        "2147483647 + 1",
        "2147483649 - 2147483649",
        "46341 * 46341",
        "input + 1",
        "2u8 + 2",
        "200u8 * 2",
        "200 + 100u8",
        "n + missing",
        "n *",
    ] {
        assert!(
            matches!(
                evaluate_initializer(expression, &inputs(table)),
                EvalOutcome::Unsupported { .. }
            ),
            "{expression}"
        );
    }
}

#[test]
fn char_and_word_counts_resolve_from_a_text_literal() {
    let table = &[("input", "\"héllo wörld  x\"")];
    assert_eq!(
        exact("input.split_whitespace().count()", table),
        TypedValue::Index(3)
    );
    assert_eq!(exact("input.chars().count()", table), TypedValue::Index(14));
    assert!(matches!(
        evaluate_initializer("input.chars().count().count()", &inputs(table)),
        EvalOutcome::Unsupported { .. }
    ));
}

#[test]
fn string_normalizers_resolve_over_an_exact_text_row() {
    let table = &[("label", "\" Alpha \"")];
    for (expression, expected) in [
        ("label.trim()", "Alpha"),
        ("label.trim_start()", "Alpha "),
        ("label.trim_end()", " Alpha"),
        ("label.to_lowercase()", " alpha "),
        ("label.to_uppercase()", " ALPHA "),
        ("label.trim().to_lowercase()", "alpha"),
    ] {
        assert_eq!(
            exact(expression, table),
            TypedValue::Str(expected.into()),
            "{expression}"
        );
    }
    // A normalizer over a non-text receiver or with an argument stays
    // unread, and the ASCII-only folds stay outside the families.
    for expression in ["n.trim()", "label.trim(1)", "label.to_ascii_uppercase()"] {
        assert!(
            matches!(
                evaluate_initializer(expression, &inputs(&[("label", "\"x\""), ("n", "5")])),
                EvalOutcome::Unsupported { .. }
            ),
            "{expression}"
        );
    }
}

#[test]
fn literals_and_identifiers_resolve_exactly() {
    assert_eq!(exact("\"done\"", &[]), TypedValue::Str("done".into()));
    assert_eq!(exact("'x'", &[]), TypedValue::Char('x'));
    assert_eq!(exact("10", &[]), TypedValue::Index(10));
    assert_eq!(exact("true", &[]), TypedValue::Bool(true));
    assert_eq!(exact("delim", &[("delim", "'.'")]), TypedValue::Char('.'));
    assert_eq!(
        unsupported_edge("mystery", &[]),
        "identifier `mystery` is not one of the exact inputs"
    );
}

#[test]
fn if_else_reads_the_arm_a_boolean_input_selects() {
    let arms = [("KIB", "1_024"), ("KB", "1_000")];
    let with = |flag: &'static str| {
        let mut table = vec![("si", flag)];
        table.extend(arms);
        table
    };
    let selected = "if si { KIB } else { KB }";
    assert_eq!(exact(selected, &with("true")), TypedValue::Index(1_024));
    assert_eq!(exact(selected, &with("false")), TypedValue::Index(1_000));
    let negated = "if !si { KB } else { KIB }";
    assert_eq!(exact(negated, &with("true")), TypedValue::Index(1_024));
    assert_eq!(exact(negated, &with("false")), TypedValue::Index(1_000));
    assert_eq!(
        exact("if si { 7 } else { 9 }", &with("false")),
        TypedValue::Index(9)
    );
}

#[test]
fn if_else_arms_may_hold_braces_in_char_and_string_literals() {
    let table = [("flag", "true")];
    assert_eq!(
        exact("if flag { '}' } else { 'x' }", &table),
        TypedValue::Char('}')
    );
    assert_eq!(
        exact("if flag { '{' } else { 'x' }", &table),
        TypedValue::Char('{')
    );
    assert_eq!(
        exact("if flag { \"}\" } else { \"x\" }", &table),
        TypedValue::Str("}".into())
    );
    assert_eq!(
        exact("if !flag { '{' } else { 'x' }", &table),
        TypedValue::Char('x')
    );
}

#[test]
fn if_else_fails_closed_off_its_exact_shape() {
    let table = [("si", "true"), ("KIB", "1_024"), ("n", "3")];
    // An arm whose constant is not an exact input names that identifier.
    assert_eq!(
        unsupported_edge("if si { KIB } else { KB }", &[("si", "false")]),
        "identifier `KB` is not one of the exact inputs"
    );
    // The condition must be one boolean input, not a computed test.
    assert_eq!(
        unsupported_edge("if n { KIB } else { 0 }", &table),
        "if condition `n` is not a boolean input"
    );
    assert_eq!(
        unsupported_edge("if flag { KIB } else { 0 }", &table),
        "identifier `flag` is not one of the exact inputs"
    );
    // No `else`, trailing text, and a compound condition are not read.
    for shape in [
        "if si { KIB }",
        "if si { KIB } else { 0 } + 1",
        "if si && n { KIB } else { 0 }",
    ] {
        assert!(
            matches!(
                evaluate_initializer(shape, &inputs(&table)),
                EvalOutcome::Unsupported { .. }
            ),
            "`{shape}` must not evaluate"
        );
    }
}

#[test]
fn find_family_covers_present_absent_empty_and_multibyte() {
    let table = &[("input", "\"a.b\""), ("delim", "'.'")];
    assert_eq!(
        exact("input.rfind(delim)", table),
        TypedValue::OptIndex(Some(1))
    );
    assert_eq!(
        exact("input.find(delim)", table),
        TypedValue::OptIndex(Some(1))
    );
    let empty = &[("input", "\"\""), ("delim", "'.'")];
    assert_eq!(
        exact("input.rfind(delim)", empty),
        TypedValue::OptIndex(None)
    );
    let multi = &[("input", "\"aéb\""), ("delim", "'é'")];
    assert_eq!(
        exact("input.rfind(delim)", multi),
        TypedValue::OptIndex(Some(1))
    );
    let absent = &[("input", "\"ab\""), ("delim", "'x'")];
    assert_eq!(
        exact("input.rfind(delim)", absent),
        TypedValue::OptIndex(None)
    );
}

#[test]
fn the_3215_equality_chain_resolves_exactly() {
    let table = &[("input", "\"ab\""), ("delim", "'x'")];
    assert_eq!(
        exact("input.rfind(delim).map_or(1, |idx| idx)", table),
        TypedValue::Index(1)
    );
    assert_eq!(exact("delim.len_utf8()", table), TypedValue::Index(1));
    let present = &[("input", "\"a.b\""), ("delim", "'.'")];
    assert_eq!(
        exact("input.rfind(delim).map_or(0, |idx| idx)", present),
        TypedValue::Index(1)
    );
}

#[test]
fn try_operator_reports_the_complete_operation() {
    // #1724 review: `rest.rfind(close)?` reported the malformed edge
    // `close)?`. A `?` try operator is never evaluated, so the outcome
    // stays Unsupported — but the edge must name the complete operation.
    let table = &[("rest", "\"ab\""), ("close", "'b'")];
    assert_eq!(
        unsupported_edge("rest.rfind(close)?", table),
        "expression `rest.rfind(close)?` is not a supported operation chain"
    );
}

#[test]
fn option_defaults_compose_with_length_and_preserve_both_arms() -> Result<(), String> {
    for (argument, length) in [("\"--ab\"", 2), ("\"--a\"", 1), ("\"ab\"", 0)] {
        for (consumer, operation) in [
            ("map_or(\"\", |rest| rest)", "map_or"),
            ("unwrap_or(\"\")", "unwrap_or"),
        ] {
            let expression = format!("arg.strip_prefix(\"--\").{consumer}.len()");
            let outcome = evaluate_initializer(&expression, &inputs(&[("arg", argument)]));
            let EvalOutcome::Exact { value, provenance } = outcome else {
                return Err(format!("expected exact chain: {outcome:?}"));
            };
            assert_eq!(value, TypedValue::Index(length));
            assert_eq!(
                provenance
                    .iter()
                    .map(|step| step.operation.as_str())
                    .collect::<Vec<_>>(),
                ["strip_prefix", operation, "len"]
            );
        }
    }
    Ok(())
}

#[test]
fn option_chains_preserve_byte_lengths_and_the_work_limit() {
    assert_eq!(
        exact(
            "input.strip_prefix(\"--\").map_or(\"\", |rest| rest).len()",
            &[("input", "\"--é\"")]
        ),
        TypedValue::Index(2)
    );
    let long_chain = format!(
        "input.strip_prefix(\"--\").unwrap_or(\"\"){}.len()",
        ".trim()".repeat(8)
    );
    assert!(matches!(
        evaluate_initializer(&long_chain, &inputs(&[("input", "\"--ab\"")])),
        EvalOutcome::Unsupported { .. }
    ));
}

#[test]
fn option_defaults_refuse_wrong_element_types_and_opaque_defaults() {
    for argument in ["\"--ab\"", "\"ab\""] {
        let table = &[("arg", argument)];
        for expression in [
            "arg.strip_prefix(\"--\").map_or(0, |rest| rest).len()",
            "arg.strip_prefix(\"--\").unwrap_or(0).len()",
            "arg.strip_prefix(\"--\").unwrap_or(lookup()).len()",
            "arg.strip_prefix(\"--\").map_or(lookup(), |rest| rest).len()",
            "arg.strip_prefix(\"--\").map_or(\"\", |rest| other).len()",
            "arg.strip_prefix(\"--\").unwrap_or_else(|| \"\").len()",
        ] {
            assert!(
                matches!(
                    evaluate_initializer(expression, &inputs(table)),
                    EvalOutcome::Unsupported { .. }
                ),
                "{expression}"
            );
        }
    }
}

#[test]
fn map_or_fails_closed_on_non_identity_closures() {
    let table = &[("input", "\"ab\""), ("delim", "'x'")];
    assert_eq!(
        unsupported_edge("input.rfind(delim).map_or(0, |idx| idx + 1)", table),
        "map_or closure body is not the identity (only `|p| p` is evaluated)"
    );
    assert_eq!(
        unsupported_edge("input.rfind(delim).map_or_else(|| 0, |idx| idx)", table),
        "method `.map_or_else(|| 0, |idx| idx)` is not an evaluated operation family"
    );
}

#[test]
fn boolean_and_strip_families_resolve_exactly() {
    let table = &[("input", "\"alpha beta\"")];
    assert_eq!(
        exact("input.starts_with(\"alpha\")", table),
        TypedValue::Bool(true)
    );
    assert_eq!(
        exact("input.ends_with(\"omega\")", table),
        TypedValue::Bool(false)
    );
    assert_eq!(
        exact("input.contains(\"ph\")", table),
        TypedValue::Bool(true)
    );
    assert_eq!(
        exact("input.strip_prefix(\"alpha \")", table),
        TypedValue::OptStr(Some("beta".into()))
    );
    assert_eq!(
        exact("input.strip_prefix(\"omega\")", table),
        TypedValue::OptStr(None)
    );
    assert_eq!(
        exact("input.strip_suffix(\"beta\")", table),
        TypedValue::OptStr(Some("alpha ".into()))
    );
    assert_eq!(exact("input.len()", table), TypedValue::Index(10));
}

#[test]
fn chars_next_family_covers_empty_ascii_and_multibyte() {
    // `chars().next()` over a string input evaluates through the
    // chain as a char step.
    let ascii = &[("input", "\"ab\"")];
    assert_eq!(
        exact("input.chars().next()", ascii),
        TypedValue::OptChar(Some('a'))
    );
    let multi = &[("input", "\"éx\"")];
    assert_eq!(
        exact("input.chars().next_back()", multi),
        TypedValue::OptChar(Some('x'))
    );
    let empty = &[("input", "\"\"")];
    assert_eq!(
        exact("input.chars().next()", empty),
        TypedValue::OptChar(None)
    );
}

#[test]
fn checked_arithmetic_handles_success_and_overflow() {
    assert_eq!(
        exact("end.checked_add(1)", &[("end", "1")]),
        TypedValue::OptIndex(Some(2))
    );
    // Overflow and underflow both collapse to the `None` arm.
    assert_eq!(
        exact("end.checked_add(1)", &[("end", &usize::MAX.to_string())]),
        TypedValue::OptIndex(None)
    );
    assert_eq!(
        exact("end.checked_sub(2)", &[("end", "1")]),
        TypedValue::OptIndex(None)
    );
}

#[test]
fn slicing_honors_utf8_boundaries() -> Result<(), String> {
    // `é` occupies bytes 1..3: 3 is the first boundary after it.
    let table = &[("input", "\"aéb\""), ("end", "3")];
    assert_eq!(exact("&input[..end]", table), TypedValue::Str("aé".into()));
    let bad = &[("input", "\"aéb\""), ("end", "2")];
    match evaluate_initializer("&input[..end]", &inputs(bad)) {
        EvalOutcome::InvalidBoundary { reason } => {
            assert!(reason.contains("not a valid UTF-8 boundary"), "{reason}");
        }
        other => return Err(format!("expected invalid boundary, got {other:?}")),
    }
    Ok(())
}

#[test]
fn member_lookalikes_and_dynamic_inputs_fail_closed() {
    let table = &[("input", "\"ab\"")];
    assert_eq!(
        unsupported_edge("input.rfind(needle)", table),
        "identifier `needle` is not one of the exact inputs"
    );
    // A custom type with the same method name still evaluates only
    // when the receiver type matches the implemented family; a
    // non-string receiver fails closed.
    assert!(matches_unsupported(
        &evaluate_initializer("count.rfind(delim)", &inputs(table)),
        "not one of the exact inputs"
    ));
}

// #3295 review F1: string escapes follow Rust's grammar exactly;
// a misparsed escape must never produce a wrong exact value.
#[test]
fn string_escapes_evaluate_exactly() -> Result<(), String> {
    // The row values are the SOURCE TEXT of test-call literals
    // (backslash escapes as written), exactly what scalar_values
    // extracts from a call like `f("a\nb")`.
    assert_eq!(
        exact("input.len()", &[("input", "\"a\\nb\"")]),
        TypedValue::Index(3)
    );
    assert_eq!(
        exact("input.find(\"x\")", &[("input", "\"\\tx\"")]),
        TypedValue::OptIndex(Some(1))
    );
    assert_eq!(
        exact("input.len()", &[("input", "\"\\u{41}\"")]),
        TypedValue::Index(1)
    );
    assert_eq!(
        exact("input.find(\"y\")", &[("input", "\"x\\ny\"")]),
        TypedValue::OptIndex(Some(2))
    );
    // An unknown escape is not a string literal at all: the input
    // fails to parse and the chain fails closed instead of
    // guessing a value.
    assert!(matches_unsupported(
        &evaluate_initializer("input.len()", &inputs(&[("input", "\"a\\qb\"")])),
        "not a supported operation chain"
    ));
    Ok(())
}

#[test]
fn map_or_validates_the_eager_default_on_some_and_none() {
    for input in ["\"a:b\"", "\"ab\""] {
        let table = &[("input", input), ("n", "0")];
        assert!(matches_unsupported(
            &evaluate_initializer("input.rfind(':').map_or(1 / n, |i| i)", &inputs(table)),
            "divides by zero",
        ));
        assert!(matches_unsupported(
            &evaluate_initializer("input.rfind(':').map_or(mystery(), |i| i)", &inputs(table)),
            "not a supported operation chain",
        ));
    }
}

#[test]
fn map_or_keeps_eager_default_provenance_on_some_and_none() -> Result<(), String> {
    for (input, literal_value) in [("\"a:b\"", 1), ("\"ab\"", 7)] {
        let table = &[("input", input), ("n", "1")];
        match evaluate_initializer("input.rfind(':').map_or(1 / n, |i| i)", &inputs(table)) {
            EvalOutcome::Exact { value, provenance } => {
                assert_eq!(value, TypedValue::Index(1));
                let operations: Vec<_> = provenance
                    .iter()
                    .map(|step| step.operation.as_str())
                    .collect();
                assert_eq!(operations, ["rfind", "arith", "map_or"]);
            }
            other => return Err(format!("expected exact, got {other:?}")),
        }
        assert_eq!(
            exact("input.rfind(':').map_or(7, |i| i)", table),
            TypedValue::Index(literal_value)
        );
    }
    Ok(())
}

#[test]
fn map_or_preserves_receiver_and_default_failure_order() {
    let table = &[("input", "\"a:b\""), ("n", "0")];
    assert!(matches_unsupported(
        &evaluate_initializer("input.mystery().map_or(1 / n, |i| i + 1)", &inputs(table)),
        ".mystery(",
    ));
    assert!(matches_unsupported(
        &evaluate_initializer("input.rfind(':').map_or(1 / n, |i| i + 1)", &inputs(table)),
        "divides by zero",
    ));
}

#[test]
fn map_or_refuses_opaque_eager_defaults_on_both_arms() {
    for input in ["\"a:b\"", "\"ab\""] {
        for default in ["tick()", "panic!(\"default\")"] {
            let expression = format!("input.rfind(':').map_or({default}, |i| i)");
            assert!(matches_unsupported(
                &evaluate_initializer(&expression, &inputs(&[("input", input)])),
                "not a supported operation chain",
            ));
        }
    }
}

#[test]
fn map_or_default_arm_keeps_its_provenance_step() -> Result<(), String> {
    match evaluate_initializer(
        "input.rfind(delim).map_or(7, |idx| idx)",
        &inputs(&[("input", "\"ab\""), ("delim", "'x'")]),
    ) {
        EvalOutcome::Exact { value, provenance } => {
            assert_eq!(value, TypedValue::Index(7));
            assert_eq!(provenance.len(), 2, "rfind + the default arm");
            assert_eq!(provenance[1].operation, "map_or");
        }
        other => return Err(format!("expected exact, got {other:?}")),
    }
    Ok(())
}

#[test]
fn provenance_records_every_step() -> Result<(), String> {
    match evaluate_initializer(
        "input.rfind(delim).map_or(0, |idx| idx)",
        &inputs(&[("input", "\"a.b\""), ("delim", "'.'")]),
    ) {
        EvalOutcome::Exact { provenance, .. } => {
            assert_eq!(provenance.len(), 2);
            assert_eq!(provenance[0].operation, "rfind");
            assert_eq!(provenance[1].operation, "map_or");
        }
        other => return Err(format!("expected exact, got {other:?}")),
    }
    Ok(())
}

// #9329: the integer product reader stays a separate, closed entry.
#[test]
fn integer_product_reads_only_factors_and_checks_the_type_bound() {
    let inputs: ExactInputs = [("size", "3"), ("KIB", "1024"), ("name", "x1")]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let max = u128::from(u64::MAX);
    assert_eq!(
        evaluate_integer_product("size * KIB", &inputs, max),
        Some(3072)
    );
    assert_eq!(
        evaluate_integer_product(" 4 * 1024 ", &inputs, max),
        Some(4096)
    );
    assert_eq!(evaluate_integer_product("size", &inputs, max), Some(3));
    // The bound is the result type's maximum, checked at every step.
    assert_eq!(evaluate_integer_product("size * KIB", &inputs, 3071), None);
    let huge: ExactInputs = [("n", u64::MAX.to_string())]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    assert_eq!(evaluate_integer_product("n * 2", &huge, max), None);
    assert_eq!(evaluate_integer_product("n * 1", &huge, max), Some(max));
    // Nothing but `*` over literals and bound plain decimals.
    for expression in [
        "",
        "size *",
        "* size",
        "size * * KIB",
        "size + KIB",
        "size - 1",
        "(size) * 2",
        "size * missing",
        "name * 2",
        "size as u64",
        "size * 1u64",
        "size * -1",
        "size.pow(2)",
        "size ** 2",
        "1_024 * 2",
        "0x10 * 2",
    ] {
        assert_eq!(
            evaluate_integer_product(expression, &inputs, max),
            None,
            "{expression:?}"
        );
    }
}
