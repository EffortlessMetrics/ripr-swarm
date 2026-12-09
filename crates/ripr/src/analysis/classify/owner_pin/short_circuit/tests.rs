use super::*;

fn tail(signature: &str, changed: &str) -> Option<ShortCircuitTail> {
    ShortCircuitTail::parse(&format!("{signature}\n    {changed}\n}}"), changed)
}

#[test]
fn reads_homogeneous_comparison_chains_over_parameters() {
    for (function, changed) in [
        ("fn is_origin(x: i32, y: i32) -> bool {", "y == 0 && x == 0"),
        (
            "fn is_weekend(day: u8) -> bool {",
            "day % 7 == 6 || day % 7 == 0",
        ),
        ("fn f(a: bool, b: u8) -> bool {", "!a && b >= 3 && 10 > b"),
        ("fn f(c: char, n: i64) -> bool {", "c == 'x' || n / 2 != -1"),
    ] {
        assert!(tail(function, changed).is_some(), "{changed}");
    }
}

#[test]
fn refuses_anything_that_can_call_panic_or_mix_operators() {
    for (function, changed) in [
        // Mixed operators need precedence.
        ("fn f(a: bool, b: bool, c: bool) -> bool {", "a || b && c"),
        // A call, index, field, cast, parenthesis or method.
        ("fn f(a: bool, b: u8) -> bool {", "a || check(b)"),
        ("fn f(a: bool, xs: &[u8]) -> bool {", "a && xs[0] == 1"),
        ("fn f(&self, a: bool) -> bool {", "a && self.on"),
        ("fn f(a: bool, b: u8) -> bool {", "a && b as u32 == 1"),
        ("fn f(a: bool, b: u8) -> bool {", "a && (b == 1)"),
        ("fn f(a: bool, s: &str) -> bool {", "a && s.is_empty()"),
        // Arithmetic that can overflow, or a division by a variable.
        ("fn f(a: u8, b: u8) -> bool {", "a == 0 || a + b == 3"),
        ("fn f(a: u8, b: u8) -> bool {", "b != 0 && a / b == 3"),
        ("fn f(a: u8) -> bool {", "a != 1 && a % 0 == 3"),
        // A constant, a float, two literals, a macro.
        ("fn f(a: u8) -> bool {", "a == LIMIT && a > 1"),
        ("fn f(a: f64) -> bool {", "a > 1.5 && a < 2.0"),
        ("fn f(a: u8) -> bool {", "1 == 1 && a > 1"),
        ("fn f(a: u8) -> bool {", "a > 1 && matches!(a, 3)"),
        // `!` binds to the atom, not the comparison.
        ("fn f(x: i32, y: i32) -> bool {", "!x == 0 && y == 0"),
        // An escaped char could name one char two ways.
        ("fn f(c: char, y: u8) -> bool {", "c == '\\n' || y == 0"),
        // A receiver or a pattern parameter.
        ("fn f(self, a: u8) -> bool {", "a > 1 && a < 3"),
        ("fn f((a, b): (u8, u8)) -> bool {", "a > 1 && b < 3"),
        // Generic signatures are not read.
        ("fn f<T: Into<u8>>(a: u8) -> bool {", "a > 1 && a < 3"),
        // A statement before the chain could rebind a parameter.
        (
            "fn f(x: i32, y: i32) -> bool {\n    let x = x + 1;",
            "x == 0 && y == 1",
        ),
    ] {
        assert!(tail(function, changed).is_none(), "{changed}");
    }
}

/// #15030: a plain string parameter compared with escape-free string
/// literals reads by text; other types, escapes, raw strings and
/// ordering comparisons stay unread.
#[test]
fn reads_plain_string_equality_chains_and_refuses_the_rest() -> Result<(), String> {
    for (function, changed) in [
        (
            "fn f(flag: &str) -> bool {",
            "flag == \"-v\" || flag == \"--verbose\"",
        ),
        (
            "fn f(flag: &'a str) -> bool {",
            "\"-v\" == flag || flag == \"<\"",
        ),
        (
            "fn f(flag: String, n: u8) -> bool {",
            "flag != \"x\" && n > 1",
        ),
        (
            "fn f(flag: &String) -> bool {",
            "flag == \"a||b\" || flag == \"c\"",
        ),
        (
            "fn f(flag: &str) -> bool {",
            "flag == \"a\" || flag == \"a/b\"",
        ),
        (
            "fn f(flag: &str) -> bool {",
            "flag == \"100%\" || flag == \"x\"",
        ),
    ] {
        assert!(tail(function, changed).is_some(), "{function} {changed}");
    }
    for (function, changed) in [
        // A type with its own `PartialEq<&str>`.
        (
            "fn f(flag: Flag) -> bool {",
            "flag == \"-v\" || flag == \"--verbose\"",
        ),
        (
            "fn f(flag: Cow<str>) -> bool {",
            "flag == \"-v\" || flag == \"x\"",
        ),
        // Escapes, raw and byte strings.
        (
            "fn f(flag: &str) -> bool {",
            "flag == \"\\n\" || flag == \"x\"",
        ),
        (
            "fn f(flag: &str) -> bool {",
            "flag == r\"x\" || flag == \"y\"",
        ),
        (
            "fn f(flag: &[u8]) -> bool {",
            "flag == b\"x\" || flag == b\"y\"",
        ),
        // Ordering on strings is not read.
        (
            "fn f(flag: &str) -> bool {",
            "flag < \"m\" || flag == \"z\"",
        ),
        // A string literal against an integer parameter.
        (
            "fn f(n: u8, flag: &str) -> bool {",
            "n == \"1\" || flag == \"x\"",
        ),
    ] {
        assert!(tail(function, changed).is_none(), "{function} {changed}");
    }
    let chain = tail(
        "fn f(flag: &str) -> bool {",
        "flag == \"-v\" || flag == \"--verbose\"",
    )
    .ok_or("chain")?;
    let value = |flag: &str| chain.operands[0].evaluate(&[Some(flag.to_string())]);
    assert_eq!(value("\"-v\""), Some(true));
    assert_eq!(value("\"--verbose\""), Some(false));
    // A non-string or escaped argument is unreadable, not unequal.
    assert_eq!(value("1"), None);
    assert_eq!(value("\"-\\x76\""), None);
    Ok(())
}

#[test]
fn changed_operands_are_never_evaluated_only_when_every_run_short_circuits() -> Result<(), String> {
    let names = || vec!["x".to_string(), "y".to_string()];
    let run = |x: &str, y: &str| vec![Some(x.to_string()), Some(y.to_string())];
    let or = ShortCircuitTail::from_chain(names(), "x == 0 || y == 1").ok_or("or")?;
    let or_before = ShortCircuitTail::from_chain(names(), "x == 0 || y == 0").ok_or("before")?;
    // `x == 0` holds on every run, so `||` never reaches `y == 1`.
    assert!(or.changed_operands_never_evaluated(&or_before, &[run("0", "3"), run("0", "0")]));
    // One run with `x != 0` evaluates it; an unreadable run proves nothing.
    assert!(!or.changed_operands_never_evaluated(&or_before, &[run("0", "3"), run("1", "1")]));
    assert!(!or.changed_operands_never_evaluated(
        &or_before,
        &[run("0", "3"), vec![None, Some("1".to_string())]]
    ));
    assert!(!or.changed_operands_never_evaluated(&or_before, &[]));
    // The first operand is evaluated on every run.
    let first = ShortCircuitTail::from_chain(names(), "x == 1 || y == 0").ok_or("first")?;
    assert!(!first.changed_operands_never_evaluated(&or_before, &[run("0", "3")]));
    // `&&` short-circuits on `false`.
    let and = ShortCircuitTail::from_chain(names(), "x == 0 && y == 1").ok_or("and")?;
    let and_before = ShortCircuitTail::from_chain(names(), "x == 0 && y == 0").ok_or("ab")?;
    assert!(and.changed_operands_never_evaluated(&and_before, &[run("5", "1")]));
    assert!(!and.changed_operands_never_evaluated(&and_before, &[run("0", "1")]));
    // A different operator never compares.
    assert!(!or.changed_operands_never_evaluated(&and_before, &[run("0", "3")]));
    Ok(())
}

#[test]
fn evaluates_operands_on_literal_values() -> Result<(), String> {
    let chain = tail("fn f(x: i32, y: i32) -> bool {", "x == 0 && y == 1").ok_or("chain")?;
    let value =
        |x: &str, y: &str| chain.operands[0].evaluate(&[Some(x.to_string()), Some(y.to_string())]);
    assert_eq!(value("0", "9"), Some(true));
    assert_eq!(value("1", "9"), Some(false));
    assert_eq!(
        chain.operands[0].evaluate(&[None, Some("1".to_string())]),
        None
    );
    let weekend =
        tail("fn f(day: u8) -> bool {", "day % 7 == 6 || day % 7 == 0").ok_or("weekend")?;
    assert_eq!(
        weekend.operands[0].evaluate(&[Some("13".to_string())]),
        Some(true)
    );
    assert_eq!(
        weekend.operands[0].evaluate(&[Some("7".to_string())]),
        Some(false)
    );
    let negated = tail("fn f(a: bool, b: u8) -> bool {", "!!!a || b > 1").ok_or("negated")?;
    assert_eq!(
        negated.operands[0].evaluate(&[Some("true".to_string()), None]),
        Some(false)
    );
    Ok(())
}

#[test]
fn truth_table_rows_must_separate_every_one_step_mutant() -> Result<(), String> {
    let and = tail("fn f(a: bool, b: bool) -> bool {", "a && b").ok_or("and")?;
    let run = |a: &str, b: &str| vec![Some(a.to_string()), Some(b.to_string())];
    let (tt, tf, ft, ff) = (
        run("true", "true"),
        run("true", "false"),
        run("false", "true"),
        run("false", "false"),
    );
    // The three-row pin separates the swap, both constants and each negation.
    assert!(and.runs_tell_apart_one_step_mutants(&[tt.clone(), tf.clone(), ft.clone()]));
    assert!(and.runs_tell_apart_one_step_mutants(&[tt.clone(), tf.clone(), ft, ff.clone()]));
    // No row where the operands differ: `a || b` agrees everywhere.
    assert!(!and.runs_tell_apart_one_step_mutants(&[tt.clone(), ff.clone()]));
    // `(true, false)` alone agrees with the constant `false` and with `!a && b`.
    assert!(!and.runs_tell_apart_one_step_mutants(std::slice::from_ref(&tf)));
    // `(true, true)` and `(true, false)` already separate every mutant.
    assert!(and.runs_tell_apart_one_step_mutants(&[tt.clone(), tf.clone()]));
    // A chain whose first operand is negated reads through `evaluate`.
    let not_a = tail("fn f(a: bool, b: bool) -> bool {", "!a && b").ok_or("not")?;
    assert!(not_a.runs_tell_apart_one_step_mutants(&[
        run("false", "true"),
        tf.clone(),
        ff.clone()
    ]));
    // Without the all-false row `!a || b` agrees with `!a && b`.
    assert!(!not_a.runs_tell_apart_one_step_mutants(&[run("false", "true"), tf.clone()]));
    // An unreadable argument, or no run at all, proves nothing.
    assert!(!and.runs_tell_apart_one_step_mutants(&[tt.clone(), vec![None, None]]));
    assert!(!and.runs_tell_apart_one_step_mutants(&[]));
    // `||` mirrors: the same table, read through its own connective.
    let or = tail("fn f(a: bool, b: bool) -> bool {", "a || b").ok_or("or")?;
    assert!(or.runs_tell_apart_one_step_mutants(&[ff, tf.clone(), run("false", "true")]));
    assert!(!or.runs_tell_apart_one_step_mutants(&[tt, tf]));
    // A comparison operand has a literal boundary, not a truth table.
    let compare = tail("fn f(a: bool, b: u8) -> bool {", "a && b > 1").ok_or("cmp")?;
    assert!(!compare.runs_tell_apart_one_step_mutants(&[
        vec![Some("true".to_string()), Some("2".to_string())],
        vec![Some("true".to_string()), Some("0".to_string())],
        vec![Some("false".to_string()), Some("2".to_string())],
    ]));
    Ok(())
}

const POW2: &str = "pub const fn is_pow2(n: u32) -> bool {\n    n & (n - 1) == 0\n}";

fn run(values: &[&str]) -> Vec<Option<String>> {
    values.iter().map(|value| Some(value.to_string())).collect()
}

#[test]
fn a_guard_operand_change_is_whole_top_level_operands_only() {
    // Dropped (the body holds the shorter chain) and added (the longer).
    let dropped = GuardOperandChange::read(POW2, "n & (n - 1) == 0", "n != 0 && n & (n - 1) == 0");
    assert!(dropped.is_some());
    assert_eq!(
        dropped.as_ref().map(|change| change.differing.len()),
        Some(1)
    );
    let added = "fn f(n: u32, on: bool) -> bool {\n    on || n > 3 || n == 0\n}";
    let change = GuardOperandChange::read(added, "on || n > 3 || n == 0", "    n > 3;");
    assert_eq!(change.as_ref().map(|change| change.operator), Some("||"));
    assert_eq!(
        change.as_ref().map(|change| change.differing.len()),
        Some(2)
    );
    for (function, changed, before) in [
        // A rewritten operand is not a dropped one.
        (POW2, "n & (n - 1) == 0", "n != 0 && n & (n - 2) == 0"),
        // Nothing dropped, or the same operand count.
        (POW2, "n & (n - 1) == 0", "n & (n - 1) == 0"),
        (POW2, "n & (n - 1) == 0", "n | (n - 1) == 0"),
        // The differing operand must be one this module evaluates.
        (POW2, "n & (n - 1) == 0", "check(n) && n & (n - 1) == 0"),
        (POW2, "n & (n - 1) == 0", "n - 1 != 0 && n & (n - 1) == 0"),
        // Both operators need precedence.
        (
            POW2,
            "n & (n - 1) == 0",
            "n != 0 && n & (n - 1) == 0 || n == 7",
        ),
        // An operator inside a parenthesis is not a flat chain.
        (
            "fn f(n: u32) -> bool {\n    g(n > 1)\n}",
            "g(n > 1)",
            "g(n != 0 && n > 1)",
        ),
        // An earlier statement may rebind the parameter.
        (
            "fn f(n: u32) -> bool {\n    let n = n + 1;\n    n > 1\n}",
            "n > 1",
            "n != 0 && n > 1",
        ),
        // A receiver or pattern parameter is not read.
        (
            "fn f(&self, n: u32) -> bool {\n    n > 1\n}",
            "n > 1",
            "n != 0 && n > 1",
        ),
    ] {
        assert_eq!(
            GuardOperandChange::read(function, changed, before),
            None,
            "{before} -> {changed}"
        );
    }
}

#[test]
fn guard_operand_runs_agree_only_when_every_run_reads_the_identity_value() -> Result<(), String> {
    let and = GuardOperandChange::read(POW2, "n & (n - 1) == 0", "n != 0 && n & (n - 1) == 0")
        .ok_or("the dropped guard must read")?;
    assert!(and.runs_agree(&[run(&["4"]), run(&["6"])]));
    // `n == 0` is where the guard decided.
    assert!(!and.runs_agree(&[run(&["4"]), run(&["0"])]));
    // No run, or an unread argument, shows nothing.
    assert!(!and.runs_agree(&[]));
    assert!(!and.runs_agree(&[run(&["4"]), vec![None]]));
    let function = "fn f(n: u32, on: bool) -> bool {\n    n > 3\n}";
    let or = GuardOperandChange::read(function, "n > 3", "on || n > 3")
        .ok_or("the dropped `||` guard must read")?;
    // `||` is unchanged by a `false` operand.
    assert!(or.runs_agree(&[run(&["9", "false"])]));
    assert!(!or.runs_agree(&[run(&["9", "true"])]));
    Ok(())
}

#[test]
fn a_wrapper_assertion_text_still_names_the_pinned_call() {
    // #14194 review: the guard gate reads the module's own reader, not
    // `activation::call_arguments`. Asserting the other reader can pass
    // while production rejects both wrappers, which is how the earlier
    // repair looked covered. The wrapper text here is the call text the
    // owner-pin arms derive, which is the plain call the reader must find.
    assert_eq!(
        super::call_arguments("is_pow2(4)", "is_pow2"),
        Some(vec!["4".to_string()])
    );
    assert_eq!(
        super::call_arguments("is_pow2(6)", "is_pow2"),
        Some(vec!["6".to_string()])
    );
    // The helper assertion a substituted pin reads from carries no call of
    // the owner, so it must not be mistaken for one.
    assert_eq!(
        super::call_arguments("assert_eq!(actual, true)", "is_pow2"),
        None
    );
    // And a text holding the owner twice is refused rather than guessed.
    assert_eq!(
        super::call_arguments("is_pow2(4) != is_pow2(6)", "is_pow2"),
        None
    );
}

#[test]
fn layout_whitespace_cannot_invert_the_chain_direction() {
    // #14194 review: choosing the longer chain by byte length let a
    // retained operand padded with layout whitespace become the longer
    // string, so the direction inverted and the rule was skipped
    // (fail-open). The direction is now picked by operand count.
    let function = "fn f(n: u32) -> bool {\n    check(n, \"a b\")\n}";
    let padded = GuardOperandChange::read(
        function,
        "check(n,                              \"a b\")",
        "n != 0 && check(n, \"a b\")",
    );
    assert!(
        padded.is_some(),
        "a padded retained operand must still read as the shorter chain"
    );
    assert_eq!(
        padded.as_ref().map(|change| change.differing.len()),
        Some(1)
    );
    // The same edit with the padding on the other side reads the same.
    let padded_before = GuardOperandChange::read(
        function,
        "check(n, \"a b\")",
        "n != 0 &&   check(n,     \"a b\")",
    );
    assert_eq!(
        padded_before.as_ref().map(|change| change.differing.len()),
        Some(1)
    );
}

#[test]
fn a_string_literal_edit_is_not_a_retained_operand() {
    // #14194 review: whitespace inside a string literal is content, not
    // layout. Collapsing it makes `check(n, "a  b")` and
    // `check(n, "a b")` compare equal, so the literal edit reads as a
    // retained operand and only the dropped guard decides the change.
    let function = "fn f(n: u32) -> bool {\n    check(n, \"a b\")\n}";
    assert_eq!(
        GuardOperandChange::read(
            function,
            "check(n, \"a b\")",
            "n != 0 && check(n, \"a  b\")"
        ),
        None
    );
    // Layout outside the literal is still ignored.
    let spaced = "fn f(n: u32) -> bool {\n    check(n, \"a b\")\n}";
    assert!(
        GuardOperandChange::read(
            spaced,
            "check(n, \"a b\")",
            "n != 0 &&   check(n,   \"a b\")"
        )
        .is_some()
    );
}

#[test]
fn layout_whitespace_does_not_hide_a_retained_operand() {
    // #14194 review: the operand comparison kept the presence of a space, so
    // `n % 2 == 0` and `n%2==0` compared unequal and the dropped guard
    // was not read (fail-open). Layout whitespace is not part of the
    // operand's identity.
    let compact = "fn f(n: u32) -> bool {\n    n%2==0\n}";
    let change = GuardOperandChange::read(compact, "n%2==0", "n != 0 && n % 2 == 0");
    assert_eq!(
        change.as_ref().map(|change| change.differing.len()),
        Some(1)
    );
    // The same edit with the spacing on the other side reads the same.
    let spaced = "fn f(n: u32) -> bool {\n    n % 2 == 0\n}";
    let change = GuardOperandChange::read(spaced, "n % 2 == 0", "n != 0 && n%2==0");
    assert_eq!(
        change.as_ref().map(|change| change.differing.len()),
        Some(1)
    );
}

#[test]
fn a_space_that_separates_words_is_part_of_the_retained_operand() {
    // #15149: stripping every space read `a as u8 == 0` and `aasu8 == 0`
    // as one retained operand, so a rewrite looked like a dropped guard.
    // They are different token sequences; the rewritten cast operand is
    // not an item 1 operand, so the edit is not read.
    let merged = "fn f(n: u32, a: u32, aasu8: u8) -> bool {\n    aasu8 == 0\n}";
    assert_eq!(
        GuardOperandChange::read(merged, "aasu8 == 0", "n != 0 && a as u8 == 0"),
        None
    );
    // The layout-only spelling of the same cast is still retained.
    let spaced = "fn f(n: u32, a: u32) -> bool {\n    a as u8 == 0\n}";
    assert_eq!(
        GuardOperandChange::read(spaced, "a as u8 == 0", "n != 0 && a  as  u8==0")
            .map(|change| change.differing.len()),
        Some(1)
    );
}

#[test]
fn a_layout_only_generic_close_keeps_the_dropped_guard_read() -> Result<(), String> {
    // #15537 review: splitting `>>` and `> >` into different tokens read
    // this layout-only edit of the retained operand as a rewrite, so the
    // withholding was dropped (fail-open toward exposed).
    let function = "fn f(n: u32, a: usize) -> bool {\n    a == size_of::<Vec<Vec<u8>>>()\n}";
    let change = GuardOperandChange::read(
        function,
        "a == size_of::<Vec<Vec<u8>>>()",
        "n != 0 && a == size_of::<Vec<Vec<u8> > >()",
    )
    .ok_or("the layout-only retained operand must read as retained")?;
    assert_eq!(change.differing.len(), 1);
    // Every run leaves the dropped `n != 0` true: the pin is withheld.
    assert!(change.runs_agree(&[run(&["1", "24"]), run(&["7", "0"])]));
    Ok(())
}

#[test]
fn a_tuple_field_spacing_edit_keeps_the_dropped_guard_read() -> Result<(), String> {
    // #15537 review: `0.0` absorbed a decimal point, so `((n,),).0 .0`
    // and `((n,),).0.0` compared unequal and the dropped guard was not
    // read (fail-open toward exposed). Both spacing directions.
    let tight = "fn f(n: u32) -> bool {\n    ((n,),).0.0 == 4\n}";
    let change = GuardOperandChange::read(tight, "((n,),).0.0 == 4", "n != 0 && ((n,),).0 .0 == 4")
        .ok_or("the spaced tuple field must read as the retained operand")?;
    assert_eq!(change.differing.len(), 1);
    assert!(change.runs_agree(&[run(&["4"]), run(&["5"])]));
    let spaced = "fn f(n: u32) -> bool {\n    ((n,),).0 .0 == 4\n}";
    let change =
        GuardOperandChange::read(spaced, "((n,),).0 .0 == 4", "n != 0 && ((n,),).0.0 == 4")
            .ok_or("the tight tuple field must read as the retained operand")?;
    assert_eq!(change.differing.len(), 1);
    Ok(())
}

#[test]
fn operand_tokens_split_words_and_merge_punctuation_runs() {
    assert_eq!(operand_tokens("a as u8"), ["a", "as", "u8"]);
    assert_eq!(operand_tokens("aasu8"), ["aasu8"]);
    assert_ne!(operand_tokens("a as u8"), operand_tokens("aasu8"));
    assert_eq!(operand_tokens("a%2"), operand_tokens("a % 2"));
    assert_eq!(operand_tokens("x == -1"), ["x", "==-", "1"]);
    assert_eq!(operand_tokens("x==-1"), operand_tokens("x == -1"));
    assert_eq!(operand_tokens("x&&y"), ["x", "&&", "y"]);
    // Spacing inside a punctuation run is layout only (#15537 review):
    // reading these as different would drop the withholding.
    assert_eq!(operand_tokens("x & &y"), operand_tokens("x&&y"));
    assert_eq!(operand_tokens("a > = b"), operand_tokens("a >= b"));
    assert_eq!(operand_tokens("a < < 2"), operand_tokens("a << 2"));
    assert_eq!(
        operand_tokens("Vec<Vec<u8> >"),
        operand_tokens("Vec<Vec<u8>>")
    );
    assert_eq!(operand_tokens("v < 1.5"), ["v", "<", "1", ".", "5"]);
    // A tuple-field chain reads the same whatever the spacing between
    // its fields (#15537 review), in both directions.
    assert_eq!(operand_tokens("x.0.0"), operand_tokens("x.0 .0"));
    assert_eq!(operand_tokens("x.0 .0"), operand_tokens("x.0.0"));
    assert_eq!(operand_tokens("x.0.0"), ["x", ".", "0", ".", "0"]);
    assert_eq!(
        operand_tokens("check(n, \"a  b\")"),
        ["check", "(", "n", ",", "\"a  b\"", ")"]
    );
}

#[test]
fn a_char_literal_operator_is_not_an_arithmetic_split() -> Result<(), String> {
    // #14194 review: `parse_atom` split `'/'` as a division operator, so
    // the dropped `c != '/'` guard was refused and the rule was skipped.
    let function = "fn f(c: char) -> bool {\n    c != 'x'\n}";
    let change = GuardOperandChange::read(function, "c != 'x'", "c != '/' && c != 'x'")
        .ok_or("the dropped char guard must read")?;
    assert_eq!(change.differing.len(), 1);
    // `'y'` is neither `'/'` nor `'x'`, so both versions return true;
    // `'/'` is where the dropped guard decided.
    assert!(change.runs_agree(&[run(&["'y'"])]));
    assert!(!change.runs_agree(&[run(&["'/'"])]));
    Ok(())
}

#[test]
fn a_quote_char_literal_does_not_flip_the_literal_scan() {
    // #14194 review: a `'"'` char literal flipped the quote-and-escape
    // scan, so whitespace inside the following string collapsed and the
    // literal edit read as a retained operand.
    let function = "fn f(n: u32) -> bool {\n    check(n, '\"', \"a b\")\n}";
    assert_eq!(
        GuardOperandChange::read(
            function,
            "check(n, '\"', \"a b\")",
            "n != 0 && check(n, '\"', \"a  b\")"
        ),
        None
    );
    // A raw string is literal data too.
    let raw = "fn f(n: u32) -> bool {\n    check(n, r#\"a b\"#)\n}";
    assert_eq!(
        GuardOperandChange::read(
            raw,
            "check(n, r#\"a b\"#)",
            "n != 0 && check(n, r#\"a  b\"#)"
        ),
        None
    );
}

#[test]
fn whitespace_inside_a_raw_string_with_an_inner_quote_is_content() {
    // #15021: an inner `"` inside a hashed raw string is content, not
    // the literal's end, so the whitespace after it is content too. Read
    // as a string boundary, the edit `"b"  c` -> `"b" c` would read as
    // the same operand and as retained (a false agreement).
    let pinned = r##"check(n,r#"a "b"  c"#)"##;
    let edited = r##"check(n,r#"a "b" c"#)"##;
    let function = format!("fn f(n: u32) -> bool {{\n    {edited}\n}}");
    // The operands differ only by one space inside the literal.
    assert_eq!(pinned.replacen("\"  c", "\" c", 1), edited);
    assert_ne!(operand_tokens(pinned), operand_tokens(edited));
    // The literal, inner quote and double space included, is one entry.
    assert!(
        operand_tokens(pinned)
            .iter()
            .any(|token| token.contains("a \"b\"  c")),
        "{:?}",
        operand_tokens(pinned)
    );
    assert_eq!(
        GuardOperandChange::read(&function, edited, &format!("n != 0 && {pinned}")),
        None
    );
    // Two hashes, and a `"#` inside the literal that does not close it.
    let deeper = r###"check(n,r##"a "# b"##)"###;
    assert!(
        operand_tokens(deeper)
            .iter()
            .any(|token| token.contains("a \"# b")),
        "{:?}",
        operand_tokens(deeper)
    );
    // Alternate: layout whitespace outside the same literal is ignored,
    // so the retained operand still reads and only the guard differs.
    let spaced = r##"check(n,   r#"a "b"  c"#)"##;
    assert_eq!(operand_tokens(spaced), operand_tokens(pinned));
    let change = GuardOperandChange::read(
        &format!("fn f(n: u32) -> bool {{\n    {pinned}\n}}"),
        pinned,
        &format!("n != 0 && {spaced}"),
    );
    assert_eq!(
        change.as_ref().map(|change| change.differing.len()),
        Some(1)
    );
}

/// #17328: a settled chain reads fields and calls in whole operands, refuses
/// any operand that may skip part of itself, and needs the same chain on a
/// read old side.
#[test]
fn a_settled_chain_needs_whole_operands_and_the_same_old_chain() {
    for (changed, operator) in [
        ("self.major >= 1 && self.pre.is_empty()", "&&"),
        ("self.major == 0 || !self.pre.is_empty()", "||"),
        ("a > 0 && check(b) && self.v[0] == 2", "&&"),
    ] {
        assert_eq!(
            settled_chain_operator(changed, None),
            Some((operator, false)),
            "{changed}"
        );
    }
    for changed in [
        // Not a chain, or a mixed one.
        "self.pre.is_empty()",
        "a || b && c",
        // A nested chain, closure, block, macro, branch, `?`, `.await` or
        // skipping combinator inside an operand.
        "a && (b || c)",
        "a && (b && c)",
        "a && xs.iter().all(|x| *x > 0)",
        "a && { b }",
        "a && matches!(k, K::A)",
        "a && if b { c } else { d }",
        "a && f()?",
        "a && f().await",
        "a && x.map_or(false, g)",
        "a && x.is_some_and(g)",
    ] {
        assert_eq!(settled_chain_operator(changed, None), None, "{changed}");
    }
    let changed = "self.major >= 1 && self.pre.is_empty()";
    assert_eq!(
        settled_chain_operator(
            changed,
            Some("        self.major >= 2 && self.pre.is_empty()")
        ),
        Some(("&&", true))
    );
    assert_eq!(
        settled_chain_operator(
            changed,
            Some("return self.major > 1 && self.pre.len() == 0;")
        ),
        Some(("&&", true))
    );
    for before in [
        // An added guard, a dropped one, or another operator.
        "self.pre.is_empty()",
        "self.major >= 1 && self.pre.is_empty() && self.ok",
        "self.major >= 1 || self.pre.is_empty()",
    ] {
        assert_eq!(
            settled_chain_operator(changed, Some(before)),
            None,
            "{before}"
        );
    }
}

/// #17328 review: an operand that calls a short-circuiting or lazy method
/// may settle without running its function argument (`all` over an empty
/// iterator is `true` without calling `Item::ready`), so it is refused; a
/// field or method merely named like one is not a call of it.
#[test]
fn a_settled_chain_refuses_an_operand_that_may_skip_its_function_argument() {
    for changed in [
        "self.on && self.items.iter().all(Item::ready)",
        "self.on && self.items.iter().any(Item::ready)",
        "self.on && self.items.iter().find(is_ready).is_none()",
        "self.on && self.items.iter().find_map(ready_id).is_none()",
        "self.on && self.items.iter().position(is_ready) == None",
        "self.on && self.items.iter().take_while(is_ready).count() == 0",
        "self.on && self.items.iter().skip_while(is_ready).count() == 0",
        "self.on && self.items.iter().try_for_each(check).is_ok()",
        "self.on && self.items.iter().map(Item::ready).count() == 2",
        "self.on && self.limit.map_or(true, in_range)",
        "self.on && self.limit.is_some_and(in_range)",
        "self.on && self.limit.unwrap_or_else(default_limit) > 0",
        "self.on && self.limit.and_then(checked).is_some()",
        "self.on && self.limit.or_else(fallback).is_some()",
        "self.on && self.limit.filter(in_range).is_some()",
        "self.on && self.ready.then(compute).is_some()",
        "self.on && Iterator::all::<_>(&mut self.items.iter(), Item::ready)",
    ] {
        assert_eq!(settled_chain_operator(changed, None), None, "{changed}");
    }
    // Control: a field or plain method merely named like one still reads.
    for changed in [
        "self.on && self.all",
        "self.on && self.any_ready()",
        "self.on && self.items.len() == 2",
    ] {
        assert_eq!(
            settled_chain_operator(changed, None),
            Some(("&&", false)),
            "{changed}"
        );
    }
}
