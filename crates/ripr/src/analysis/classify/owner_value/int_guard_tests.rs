#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value"))]
//! #19534 (second slice): the integer-guard reading of the closed guard-return
//! pin (RIPR-SPEC-0197): comparisons of integer parameters, an opaque tail.

use super::*;

const IS_SMALL: &str = "pub fn is_small(n: i32) -> bool {\n    if n < 10 {\n        return false;\n    }\n    expensive(n)\n}\n";

fn is_small() -> Option<ClosedChange> {
    ClosedChange::read(IS_SMALL, "is_small", 2, "        return true;")
}

fn owner(head: &str, cond: &str, lit: &str, tail: &str) -> String {
    format!("pub fn f({head} {{\n    if {cond} {{\n        return {lit};\n    }}\n    {tail}\n}}\n")
}

fn change(head: &str, cond: &str, (old, new): (&str, &str), tail: &str) -> Option<ClosedChange> {
    ClosedChange::read(
        &owner(head, cond, new, tail),
        "f",
        2,
        &format!("        return {old};"),
    )
}

/// A guard's changed return is credited only where the literal arguments take
/// it; the tail is never evaluated.
#[test]
fn an_int_guard_return_discriminates_only_where_the_arguments_take_it() {
    let change = is_small();
    assert!(change.is_some(), "premise: both versions read as guards");
    let Some(change) = change else {
        return;
    };
    assert!(change.reads_int_guards() && !change.reads_strings());
    let pin = |call: &str, expected: &str| change.pin_discriminates("is_small", call, expected);
    for call in ["is_small(3)", "is_small(9)", "is_small(-1)", "is_small(0,)"] {
        assert!(pin(call, "true"), "{call}");
    }
    assert!(pin("is_small(3)", "false") && pin("is_small(9)", "true"));
    // The guard is skipped, so the opaque tail answers: no evidence.
    assert!(!pin("is_small(10)", "true") && !pin("is_small(10)", "false"));
    // Neither version returns it, and a non-bool pin is not a bool.
    assert!(!pin("is_small(3)", "7") && !pin("is_small(3)", "1"));
    // Arguments the integer reading does not read.
    for call in [
        "is_small(3u8)",
        "is_small(0x3)",
        "is_small(1_0)",
        "is_small(n)",
        "is_small(3 + 0)",
        "is_small(3 as i32)",
        "is_small(i32::MIN)",
        "is_small(3, 4)",
        "is_small()",
        "is_small(2147483648)",
        "is_small(\"3\")",
        "other(3)",
    ] {
        assert!(!pin(call, "true"), "{call}");
    }
    // Never a refusal: the neither-version gate does not read this reading.
    assert!(!change.provably_unpinned("is_small", "is_small(3)", "7"));
    assert!(!change.versions_agree("is_small", "is_small(3)"));
}

/// One argument that takes the guard and one that skips it, per operator.
#[test]
fn each_comparison_operator_takes_its_boundary_exactly() {
    for (operator, taken, skipped) in [
        ("<", 4, 5),
        ("<=", 5, 6),
        ("==", 5, 4),
        ("!=", 4, 5),
        (">", 6, 5),
        (">=", 5, 4),
    ] {
        let change = change(
            "n: i32) -> bool",
            &format!("n {operator} 5"),
            ("true", "false"),
            "expensive(n)",
        );
        let credited = |argument: i32| {
            change.as_ref().is_some_and(|change| {
                change.pin_discriminates("f", &format!("f({argument})"), "true")
            })
        };
        assert!(credited(taken), "{operator} takes {taken}");
        assert!(!credited(skipped), "{operator} skips {skipped}");
    }
}

#[test]
fn compound_conditions_follow_the_operators_and_the_evaluator() {
    let owner = |cond: &str| change("n: i32) -> bool", cond, ("true", "false"), "g(n)");
    let takes = |cond: &str, argument: &str| {
        owner(cond)
            .is_some_and(|change| change.pin_discriminates("f", &format!("f({argument})"), "true"))
    };
    assert!(takes("n > 0 && n < 10", "5") && !takes("n > 0 && n < 10", "10"));
    assert!(takes("n < 0 || n > 100", "200") && !takes("n < 0 || n > 100", "5"));
    assert!(takes("!(n > 5)", "3") && !takes("!(n > 5)", "9") && takes("!!(n > 5)", "9"));
    assert!(takes("(n + 1) > 5", "9") && !takes("(n + 1) > 5", "2"));
    assert!(takes("(n < 0 || n > 100) && n != 200", "300"));
    assert!(!takes("(n < 0 || n > 100) && n != 200", "200"));
    assert!(takes("n % 2 == 0", "4") && !takes("n % 2 == 0", "5"));
    assert!(takes("n < 0", "-3") && !takes("n < 0", "3"));
    // An evaluation that is not definite is no evidence, on either side of
    // a short circuit.
    assert!(!takes("n / 0 > 1", "3"));
    assert!(!takes("n + 2147483647 > 5", "3"));
    assert!(!takes("n < 10 || n + 2147483647 > 5", "3"));
    assert!(!takes("n < 10 && n / (n - 3) > 1", "3"));
    // `!n < 5` is a bitwise not of the integer, not a negated comparison.
    assert!(owner("!n < 5").is_none());
    assert!(owner("!(n) < 5").is_none());
    assert!(owner("!-n < 5").is_none());
}

#[test]
fn parameter_types_decide_the_ranges() {
    let unsigned = |cond: &str, argument: &str| {
        change("n: u8) -> bool", cond, ("true", "false"), "g(n)")
            .is_some_and(|change| change.pin_discriminates("f", &format!("f({argument})"), "true"))
    };
    assert!(unsigned("n == 0", "0") && !unsigned("n < 5", "255"));
    assert!(!unsigned("n == 0", "-1") && !unsigned("n > 10", "256"));
    assert!(!unsigned("n < 300", "3") && !unsigned("n > -1", "3"));
    assert!(!unsigned("n - 1 < 5", "0"), "unsigned underflow");
    assert!(!unsigned("n + 250 > 5", "10"), "u8 overflow");
}

#[test]
fn the_return_literal_must_fit_the_declared_return_type() {
    let reads = |head: &str, pair: (&str, &str)| change(head, "n < 10", pair, "g(n)").is_some();
    assert!(reads("n: i32) -> bool", ("true", "false")));
    assert!(reads("n: u32) -> f64", ("1.0", "0.5")));
    assert!(reads("n: i64) -> i64", ("0", "-1")));
    assert!(reads("n: i64) -> u8", ("1", "2")));
    assert!(!reads("n: u32) -> f32", ("1.0", "0.5")));
    assert!(!reads("n: u32) -> i32", ("true", "false")));
    assert!(!reads("n: u32) -> f64", ("1", "2")));
    assert!(!reads("n: u32) -> bool", ("1", "0")));
    assert!(!reads("n: u32) -> u8", ("1", "300")));
    assert!(!reads("n: u32) -> u32", ("1", "-1")));
    // #20724: owned text and a `'static` text are read.
    assert!(reads("n: u32) -> &'static str", ("\"a\"", "\"b\"")));
    assert!(reads(
        "n: u32) -> String",
        ("\"a\".to_string()", "\"b\".to_string()")
    ));
    assert!(!reads("n: u32) -> Option<u32>", ("Some(1)", "Some(2)")));
    assert!(!reads("n: u32) -> f64", ("1.0", "true")));
    assert!(!reads("n: u32", ("1", "2")), "no return type");
    assert!(!reads("n: u32) -> impl Sized", ("1", "2")));
}

#[test]
fn an_owner_outside_the_grammar_is_not_read_as_guards() {
    let refused = |head: &str, cond: &str, tail: &str| {
        let source = owner(head, cond, "true", tail);
        ClosedOwner::read(&source, "f").is_none_or(|owner| !owner.int_guards)
    };
    for (what, head, cond) in [
        (
            "mixed integer types",
            "n: i32, d: u8) -> bool",
            "n < 10 && d == 0",
        ),
        ("&str parameter", "s: &str, n: i32) -> bool", "n < 10"),
        ("float parameter", "n: f64) -> bool", "n < 1.0"),
        ("char parameter", "n: char) -> bool", "n < 'a'"),
        ("generic", "n: T) -> bool", "n < 10"),
        ("reference", "n: &i32) -> bool", "*n < 10"),
        ("mutable binding", "mut n: i32) -> bool", "n < 10"),
        ("receiver", "&self, n: i32) -> bool", "n < 10"),
        ("method call", "n: i32) -> bool", "n.is_positive()"),
        ("abs call", "n: i32) -> bool", "n.abs() < 10"),
        ("cast", "n: i32) -> bool", "(n as i64) < 10"),
        ("const", "n: i32) -> bool", "n < LIMIT"),
        ("path const", "n: i32) -> bool", "n < i32::MAX"),
        ("call", "n: i32) -> bool", "n < lim()"),
        ("bare bool", "n: i32) -> bool", "n"),
        ("bitand", "n: i32) -> bool", "n & 1 == 0"),
        ("shift", "n: i32) -> bool", "n << 1 < 10"),
        ("chained", "n: i32) -> bool", "n < 10 < 20"),
        ("unknown name", "n: i32) -> bool", "n < m"),
        ("duplicate parameter", "n: i32, n: i32) -> bool", "n < 10"),
    ] {
        assert!(refused(head, cond, "g(n)"), "{what}");
    }
    // No guard at all, or a body that ends on its last guard, has nothing to read.
    assert!(ClosedOwner::read("pub fn f(n: i32) -> bool {\n    g(n)\n}\n", "f").is_none());
    let no_tail = "pub fn f(n: i32) -> bool {\n    if n < 10 {\n        return true;\n    }\n}\n";
    assert!(ClosedOwner::read(no_tail, "f").is_none());
}

#[test]
fn a_statement_ends_the_guard_sequence_and_the_rest_is_opaque() {
    let two = |between: &str| {
        format!(
            "pub fn f(n: i32) -> bool {{\n    if n < 0 {{\n        return false;\n    }}\n{between}    if n < 10 {{\n        return true;\n    }}\n    g(n)\n}}\n"
        )
    };
    // The second guard is read when nothing sits between the guards...
    let source = two("").replace("return true;", "return false;");
    let second = ClosedChange::read(&source, "f", 5, "        return true;");
    assert!(second.is_some_and(|change| {
        change.pin_discriminates("f", "f(5)", "true")
            && !change.pin_discriminates("f", "f(-5)", "true")
    }));
    // ...and not when a statement does (it may rebind `n`, or panic).
    for between in [
        "    let n = n * 2;\n",
        "    debug_assert!(n != 7);\n",
        "    n.hash();\n",
    ] {
        let source = two(between).replace("return true;", "return false;");
        assert!(
            ClosedChange::read(
                &source,
                "f",
                between.lines().count() + 5,
                "        return true;"
            )
            .is_none(),
            "{between}"
        );
    }
}

/// #20058 item 1 on the integer-guard reading: float literals that collapse
/// at `f32` do not discriminate, because the spelled `f64` may be `f32`.
#[test]
fn float_literals_that_collapse_at_f32_do_not_discriminate_int_guard() {
    let collapsed = change("n: u32) -> f64", "n == 0", ("1.0", "1.00000001"), "g(n)");
    assert!(collapsed.is_some_and(|change| {
        !change.pin_discriminates("f", "f(0)", "1.0")
            && !change.pin_discriminates("f", "f(0)", "1.00000001")
    }));
    let separated = change("n: u32) -> f64", "n == 0", ("1.0", "1.000001"), "g(n)");
    assert!(separated.is_some_and(|change| change.pin_discriminates("f", "f(0)", "1.0")));
}

/// The diff must change exactly one guard's returned literal: the same
/// parameters, conditions and tail, so the tail is never what changed.
#[test]
fn only_one_changed_guard_return_is_read() {
    let two = "pub fn f(n: i32) -> bool {\n    if n < 0 {\n        return false;\n    }\n    if n < 10 {\n        return false;\n    }\n    g(n)\n}\n";
    assert!(ClosedChange::read(two, "f", 2, "        return true;").is_some());
    // The old line differs in more than the literal.
    assert!(ClosedChange::read(two, "f", 1, "    if n < 1 {").is_none());
    // The old line equals the new one: no change to read.
    assert!(ClosedChange::read(two, "f", 2, "        return false;").is_none());
    // The changed line is the tail.
    assert!(ClosedChange::read(two, "f", 7, "    h(n)").is_none());
    // Equal float spellings are one value, so nothing changed.
    let float =
        "pub fn f(n: u32) -> f64 {\n    if n < 10 {\n        return 1.00;\n    }\n    g(n)\n}\n";
    assert!(ClosedChange::read(float, "f", 2, "        return 1.0;").is_none());
    assert!(ClosedChange::read(float, "f", 2, "        return 0.5;").is_some());
}

/// An owner the integer rule reads whole keeps that reading, and the new one
/// never reads it as the audit's current owner.
#[test]
fn the_integer_rule_keeps_the_owners_it_reads() {
    let whole = "pub fn f(n: i64) -> i64 {\n    if n < 0 {\n        return 1;\n    }\n    n\n}\n";
    let owner = ClosedOwner::read(whole, "f");
    assert!(owner.is_some_and(|owner| !owner.int_guards && !owner.strings));
    let change = ClosedChange::read(whole, "f", 2, "        return 0;");
    assert!(change.is_some_and(
        |change| !change.reads_int_guards() && change.pin_discriminates("f", "f(-1)", "0")
    ));
    // The tail is outside the integer rule here, so the guard reading applies.
    let helper =
        "pub fn f(n: i64) -> i64 {\n    if n < 0 {\n        return 1;\n    }\n    g(n)\n}\n";
    assert!(ClosedOwner::read(helper, "f").is_some_and(|owner| owner.int_guards));
    assert!(ClosedChange::current(helper, "f").is_none());
    let current = ClosedOwner::read_ints(helper, "f");
    assert!(current.is_none());
}

/// #19571 on this reading: a guard both versions panic on (`MIN % -1`, a zero
/// divisor) is no evidence; a taken guard still discriminates.
#[test]
fn a_guard_both_versions_panic_on_is_no_evidence() {
    let text = "pub fn f(a: i8, b: i8) -> bool {\n    if a % b == 0 {\n        return true;\n    }\n    g(a)\n}\n";
    let rem = ClosedChange::read(text, "f", 2, "        return false;");
    assert!(rem.as_ref().is_some_and(ClosedChange::reads_int_guards));
    let Some(rem) = rem else {
        return;
    };
    for call in ["f(-128, -1)", "f(5, 0)"] {
        assert!(!rem.pin_discriminates("f", call, "true"), "{call}");
    }
    assert!(rem.pin_discriminates("f", "f(-127, -1)", "true"));
}

#[test]
fn ok_err_flips_when_guard_relaxes_at_boundary() {
    let old = "pub fn chk(n: i32) -> Result<i32, &'static str> {\n    if n > 10 {\n        return Err(\"x\");\n    }\n    Ok(n)\n}\n";
    let new = "pub fn chk(n: i32) -> Result<i32, &'static str> {\n    if n >= 10 {\n        return Err(\"x\");\n    }\n    Ok(n)\n}\n";
    let change = ClosedChange::from_owner_versions(old, new, "chk").expect("closed owner reading");
    assert!(change.ok_err_discriminant_flips("chk", "chk(10)"));
}
