use super::*;

fn read(old: &str, new: &str) -> Option<TsChangedConstant> {
    let file = Path::new("src/a.ts");
    let new_text = typescript_changed_boundary_text(file, &ProbeFamily::Predicate, Some(old), new);
    typescript_changed_constant(file, &ProbeFamily::Predicate, Some(old), new, &new_text)
}

fn named(old: &str, new: &str) -> Option<(String, Vec<String>, Option<i64>)> {
    match read(old, new)? {
        TsChangedConstant::Discriminated {
            boundary_text,
            witness_literals,
            fact_value,
        } => Some((boundary_text, witness_literals, fact_value)),
        TsChangedConstant::Underived => None,
    }
}

#[test]
fn ordering_constant_change_names_the_input_between_the_constants() {
    // `x > 5` to `x > 4`: only `x == 5` is answered differently.
    assert_eq!(
        named("  if (x > 5) return true;", "  if (x > 4) return true;"),
        Some(("x == 5".to_string(), vec!["5".to_string()], Some(5)))
    );
    // `x > 4` to `x > 5`: `x == 5` again, now the new constant.
    assert_eq!(
        named("  if (x > 4) return true;", "  if (x > 5) return true;"),
        Some(("x == 5".to_string(), vec!["5".to_string()], Some(5)))
    );
    assert_eq!(
        named(
            "  if (out.length > 1) out.pop();",
            "  if (out.length > 0) out.pop();"
        ),
        Some((
            "out.length == 1".to_string(),
            vec!["1".to_string()],
            Some(1)
        ))
    );
    // `>=`/`<` change on `[min, max)`.
    assert_eq!(
        named("  if (x >= 5) {", "  if (x >= 4) {").map(|named| named.0),
        Some("x == 4".to_string())
    );
    assert_eq!(
        named("  if (x < 5) {", "  if (x < 4) {").map(|named| named.0),
        Some("x == 4".to_string())
    );
    assert_eq!(
        named("  if (x <= 5) {", "  if (x <= 4) {").map(|named| named.0),
        Some("x == 5".to_string())
    );
    // A constant on the left reads mirrored: `5 < x` is `x > 5`.
    assert_eq!(
        named("  if (5 < x) {", "  if (4 < x) {").map(|named| named.0),
        Some("x == 5".to_string())
    );
    // A wide range names its included end and pins no single fact input.
    assert_eq!(
        named("  if (x > 10) {", "  if (x > 4) {"),
        Some(("x == 10".to_string(), vec!["10".to_string()], None))
    );
}

#[test]
fn equality_constant_change_witnesses_both_values() {
    assert_eq!(
        named(
            "  if (opts.params === false) {",
            "  if (opts.params === true) {"
        ),
        Some((
            "opts.params == true".to_string(),
            vec!["true".to_string(), "false".to_string()],
            None
        ))
    );
    assert_eq!(
        named(
            "  if (patch.op === \"replace\") {",
            "  if (patch.op === \"add\") {"
        )
        .map(|named| named.1),
        Some(vec!["\"add\"".to_string(), "\"replace\"".to_string()])
    );
    assert_eq!(
        named("  if (x === 5) {", "  if (x === 4) {"),
        Some((
            "x == 4".to_string(),
            vec!["4".to_string(), "5".to_string()],
            Some(4)
        ))
    );
    assert_eq!(
        named("  if (x === 4n) {", "  if (x === 4) {"),
        Some((
            "x == 4".to_string(),
            vec!["4".to_string(), "4n".to_string()],
            Some(4)
        ))
    );
    assert_eq!(
        named("  if (x == 5) {", "  if (x == 4) {").map(|named| named.2),
        Some(None)
    );
    // Above the contiguous-integer precision boundary both spellings round
    // to the same Number, so this is another semantic no-op.
    assert_eq!(
        read(
            "  if (x === 9007199254740993) {",
            "  if (x === 9007199254740992) {"
        ),
        Some(TsChangedConstant::Underived)
    );
}

#[test]
fn other_edits_are_not_a_constant_change() {
    // Operator edit, subject edit, unchanged line, and two literals.
    assert_eq!(read("  if (x > 5) {", "  if (x >= 5) {"), None);
    assert_eq!(read("  if (x > 5) {", "  if (y > 5) {"), None);
    assert_eq!(read("  if (x > 5) {", "  if (x > LIMIT) {"), None);
    assert_eq!(read("  if (x > LIMIT) {", "  if (x > MAX) {"), None);
    assert_eq!(
        typescript_changed_constant(
            Path::new("src/a.ts"),
            &ProbeFamily::Predicate,
            None,
            "  if (x > 4) {",
            "  if (x > 4) {"
        ),
        None
    );
}

#[test]
fn unordered_ordering_constant_withholds_the_boundary() {
    assert_eq!(
        read("  if (name > \"m\") {", "  if (name > \"n\") {"),
        Some(TsChangedConstant::Underived)
    );
    assert_eq!(
        read("  if (x > 0x10) {", "  if (x > 0x11) {"),
        Some(TsChangedConstant::Underived)
    );
}

#[test]
fn adjusted_fact_points_at_the_discriminating_input_or_drops() {
    let input = |value: i64| {
        TypeScriptBoundaryFact::Input(TypeScriptBoundaryInput {
            parameter: "x".to_string(),
            index: 0,
            operand: value.to_string(),
            value,
        })
    };
    let narrow = read("  if (x > 5) {", "  if (x > 4) {");
    assert_eq!(
        narrow.and_then(|change| change.adjust_fact(input(4))),
        Some(input(5))
    );
    let wide = read("  if (x > 10) {", "  if (x > 4) {");
    assert_eq!(wide.and_then(|change| change.adjust_fact(input(4))), None);
    let equality = read("  if (x === 5) {", "  if (x === 4) {");
    assert_eq!(
        equality.and_then(|change| change.adjust_fact(input(4))),
        Some(input(4))
    );
}

#[test]
fn negative_ordering_constant_withholds_the_boundary() {
    // The call-input reader cannot match `-1`, so naming it would ask for an
    // input a test may already pass.
    assert_eq!(
        read("  if (x > -1) {", "  if (x > -2) {"),
        Some(TsChangedConstant::Underived)
    );
}

#[test]
fn two_spellings_of_one_value_name_no_boundary() {
    assert_eq!(
        read("  if (x > 5) {", "  if (x > 5.0) {"),
        Some(TsChangedConstant::Underived)
    );
    for (old, new) in [
        ("  if (x === 5.0) {", "  if (x === 5) {"),
        ("  if (x !== 5) {", "  if (x !== 5.0) {"),
        ("  if (x == 5.0) {", "  if (x == 5) {"),
        ("  if (x === -0) {", "  if (x === 0) {"),
        ("  if (x === -0.0) {", "  if (x === 0) {"),
    ] {
        assert_eq!(read(old, new), Some(TsChangedConstant::Underived), "{new}");
    }
}

#[test]
fn a_change_elsewhere_on_the_line_withholds_the_boundary() {
    // The arm changed too: at `x == 5` both versions return `false`, so the
    // input between the constants does not discriminate.
    assert_eq!(
        read("  if (x > 5) return true;", "  if (x > 4) return false;"),
        Some(TsChangedConstant::Underived)
    );
    // The constant also spelled in the arm, with only the comparison's
    // constant changed, is still a constant-only edit.
    assert_eq!(
        named(
            "  if (x === true) return true;",
            "  if (x === false) return true;"
        )
        .map(|named| named.0),
        Some("x == false".to_string())
    );
    // Trailing whitespace alone is not a change.
    assert_eq!(
        named("  if (x > 5) return true;  ", "  if (x > 4) return true;").map(|named| named.0),
        Some("x == 5".to_string())
    );
}

#[test]
fn a_coercing_loose_equality_withholds_the_boundary() {
    // `x == 0` and `x == false` decide alike; so do `"1"` and `1`.
    for (old, new) in [
        ("  if (x == 0) {", "  if (x == false) {"),
        ("  if (x != 1) {", "  if (x != true) {"),
        ("  if (x == \"1\") {", "  if (x == 1) {"),
        ("  if (x == null) {", "  if (x == undefined) {"),
    ] {
        assert_eq!(read(old, new), Some(TsChangedConstant::Underived), "{new}");
    }
    // Two numbers or two strings keep their values apart.
    assert_eq!(
        named("  if (x == 5) {", "  if (x == 4) {").map(|named| named.1),
        Some(vec!["4".to_string(), "5".to_string()])
    );
    assert!(named("  if (op != \"a\") {", "  if (op != \"b\") {").is_some());
}

#[test]
fn an_array_literal_with_a_slash_reads_no_length() {
    assert_eq!(array_literal_length("[/a,b/]"), None);
    assert_eq!(array_literal_length("[a / b, c]"), None);
    assert_eq!(array_literal_length("[\"a,b\", c]"), Some(2));
    assert_eq!(array_literal_length("[]"), Some(0));
}

#[test]
fn a_clause_of_a_larger_condition_is_named_without_witnesses() {
    for (old, new) in [
        ("  if (x > 5 && enabled) {", "  if (x > 4 && enabled) {"),
        ("  if (ready || x > 5) {", "  if (ready || x > 4) {"),
    ] {
        assert_eq!(
            named(old, new),
            Some(("x == 5".to_string(), Vec::new(), None)),
            "{new}"
        );
    }
}
