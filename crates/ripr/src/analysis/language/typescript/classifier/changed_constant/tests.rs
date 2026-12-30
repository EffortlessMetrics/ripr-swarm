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
            ..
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

/// The operator change as read when `answer` runs both versions.
fn beside(old: &str, new: &str, answer: &dyn Fn(i64) -> Option<bool>) -> Option<TsChangedConstant> {
    let family = ProbeFamily::Predicate;
    let new_text = typescript_changed_boundary_text(Path::new("src/a.ts"), &family, Some(old), new);
    typescript_changed_operator(Some(old), new, &new_text, &|_, input| answer(input))
}

fn at(input: i64, finished: bool) -> Option<TsChangedConstant> {
    Some(TsChangedConstant::Discriminated {
        boundary_text: format!("x == {input}"),
        witness_literals: Vec::new(),
        fact_value: finished.then_some(input),
        strictness: false,
    })
}

/// #22276: a side is named exactly where the two operators differ beside the
/// value and agree at it, checked against the operators themselves.
#[test]
fn an_operator_change_that_agrees_at_the_value_names_a_side() {
    type Answer = fn(i64) -> bool;
    let operators: [(&str, Answer); 6] = [
        ("===", |x| x == 10),
        ("!==", |x| x != 10),
        ("<", |x| x < 10),
        ("<=", |x| x <= 10),
        (">", |x| x > 10),
        (">=", |x| x >= 10),
    ];
    let mut agreeing = 0;
    for (old, was) in operators {
        for (new, is) in operators {
            if old == new {
                continue;
            }
            let read = |answer: &dyn Fn(i64) -> Option<bool>| {
                beside(
                    &format!("  if (x {old} 10) {{"),
                    &format!("  if (x {new} 10) {{"),
                    answer,
                )
            };
            if was(10) != is(10) {
                assert_eq!(read(&|_| None), None, "{old} {new}");
                continue;
            }
            agreeing += 1;
            let first = if was(11) != is(11) { 11 } else { 9 };
            // Both versions run, neither runs, and no input changes the result.
            assert_eq!(
                read(&|x| Some(was(x) != is(x))),
                at(first, true),
                "{old} {new}"
            );
            assert_eq!(read(&|_| None), at(first, false), "{old} {new}");
            assert_eq!(
                read(&|_| Some(false)),
                Some(TsChangedConstant::Underived),
                "{old} {new}"
            );
        }
    }
    assert_eq!(agreeing, 12);
    // A guard that takes 11 away leaves 9.
    assert_eq!(
        beside("  if (x < 10) {", "  if (x > 10) {", &|x| Some(x < 10)),
        at(9, true)
    );
}

#[test]
fn an_operator_change_names_only_what_a_call_can_carry() {
    let unread = |old: &str, new: &str| beside(old, new, &|_| None);
    // A constant on the left reads mirrored.
    assert_eq!(
        unread("  if (10 === x) {", "  if (10 >= x) {"),
        at(9, false)
    );
    assert_eq!(
        unread("  if (xs.length === 0) {", "  if (xs.length >= 0) {")
            .map(|change| change.boundary_text().to_string()),
        Some("xs.length == 1".to_string())
    );
    for (old, new) in [
        ("  if (xs.length === 0) {", "  if (xs.length <= 0) {"),
        ("  if (x === limit) {", "  if (x >= limit) {"),
        ("  if (s === 'a') {", "  if (s >= 'a') {"),
        ("  if (x === 1.5) {", "  if (x >= 1.5) {"),
    ] {
        assert_eq!(
            unread(old, new),
            Some(TsChangedConstant::Underived),
            "{new}"
        );
    }
    for (old, new) in [
        ("  if (x == 10) {", "  if (x === 10) {"),
        ("  if (x === 10) return 1;", "  if (x >= 10) return 2;"),
        ("  if (x === 10) {", "  if (x >= 11) {"),
    ] {
        assert_eq!(unread(old, new), None, "{new}");
    }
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

#[test]
fn a_strictness_edit_names_the_input_only_loose_equality_accepts() {
    let edit = |old: &str, new: &str| {
        named(&format!("  if ({old}) {{"), &format!("  if ({new}) {{"))
            .map(|(boundary, witnesses, _)| (boundary, witnesses.join(" ")))
    };
    let expected = |boundary: &str, witnesses: &str| Some((boundary.into(), witnesses.into()));
    for (old, new, want) in [
        (
            "x == null",
            "x === null",
            expected("x == undefined", "undefined"),
        ),
        (
            "x === null",
            "x == null",
            expected("x == undefined", "undefined"),
        ),
        (
            "x != undefined",
            "x !== undefined",
            expected("x == null", "null"),
        ),
        (
            "null == x",
            "null === x",
            expected("x == undefined", "undefined"),
        ),
        (
            "x == 0",
            "x === 0",
            expected("x == \"0\"", "\"0\" \"\" false"),
        ),
        ("x == 12", "x === 12", expected("x == \"12\"", "\"12\"")),
        ("x == '12'", "x === '12'", expected("x == 12", "12")),
        ("x == true", "x === true", expected("x == 1", "1 \"1\"")),
        // Only the changed clause is read.
        (
            "x === '' || x == undefined",
            "x === '' || x === undefined",
            expected("x == null", "null"),
        ),
        // Only an object equals `"a"` loosely, a length is always a number,
        // and two parameters name no single input.
        ("x == 'a'", "x === 'a'", None),
        ("x == 1.50", "x === 1.50", None),
        ("x.length == 0", "x.length === 0", None),
        ("x == y", "x === y", None),
    ] {
        assert_eq!(edit(old, new), want, "{old} to {new}");
    }
    // The branch changed too, so the input may no longer decide.
    assert_eq!(
        read("  if (x == null) return 1;", "  if (x === null) return 2;"),
        Some(TsChangedConstant::Underived)
    );
    // Another operator is no strictness edit.
    assert_eq!(read("  if (x == null) {", "  if (x !== null) {"), None);
}

#[test]
fn a_strictness_input_must_be_able_to_decide() {
    // The inputs left for `if (<old>)` becoming `if (<new>)` after `above`.
    let left = |signature: &str, above: &str, old: &str, new: &str| {
        let line = format!("  if ({new}) {{");
        let source = format!(
            "export function f({signature}): number {{\n{above}\n{line}\n    return 1;\n  }}\n  return 2;\n}}\n"
        );
        let owners = extract_owners(Path::new("src/a.ts"), &source);
        let owner = owners.first()?;
        let old = format!("  if ({old}) {{");
        let text = typescript_changed_boundary_text(
            Path::new("src/a.ts"),
            &ProbeFamily::Predicate,
            Some(&old),
            &line,
        );
        let change = read(&old, &line)?;
        let edit = super::super::super::strictness_edit::StrictnessEdit::read(
            owner,
            3,
            &line,
            &text,
            None,
            change.strictness_inputs()?,
        )?;
        Some(edit.inputs().join(" "))
    };
    let some = |text: &str| Some(text.to_string());
    let zero = |signature: &str| left(signature, "", "x == 0", "x === 0");
    let nullish = |signature: &str, above: &str| left(signature, above, "x == null", "x === null");
    // The declared type.
    assert_eq!(zero("x: number"), some(""));
    assert_eq!(zero("x: number | null"), some(""));
    assert_eq!(zero("y: number, x: number | boolean"), some("false"));
    for open in ["x", "x: unknown", "x?: Id", "x: number | string | boolean"] {
        assert_eq!(zero(open), some("\"0\" \"\" false"), "{open}");
    }
    assert_eq!(nullish("x?: string", ""), some("undefined"));
    // A default in place of `undefined`.
    assert_eq!(nullish("x: unknown = 3", ""), some(""));
    assert_eq!(nullish("x: unknown = undefined", ""), some("undefined"));
    // The code above the line.
    assert_eq!(nullish("x: unknown", "  if (!x) return 9;"), some(""));
    assert_eq!(
        nullish("x: unknown", "  if (x === 1) return 9;"),
        some("undefined")
    );
    // The other clauses.
    for (old, new) in [
        ("!x || x == null", "!x || x === null"),
        ("x != null && x", "x !== null && x"),
        (
            "x === undefined || x == null",
            "x === undefined || x === null",
        ),
        (
            "x == 0 && typeof x === 'number'",
            "x === 0 && typeof x === 'number'",
        ),
    ] {
        assert_eq!(left("x: unknown", "", old, new), some(""), "{new}");
    }
    assert_eq!(
        left(
            "x: unknown, y: string",
            "",
            "y === 'x == undefined' || x == null",
            "y === 'x == undefined' || x === null"
        ),
        some("undefined")
    );
}
