#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value"))]
use super::*;

const DIV: &str = "pub fn checked_div(a: u32, b: u32) -> Result<u32, ()> {\n    if b == 0 {\n        return Err(());\n    }\n    Ok(a / b)\n}\n";

fn differs(definition: &str, name: &str, call: &str, expected: &str) -> bool {
    ClosedOwner::read(definition, name)
        .is_some_and(|owner| owner.provably_differs(name, call, expected))
}

const CONFIG: &str =
    "pub fn config(n: u32) -> Result<Config, ()> {\n    Ok(Config { retries: n + 1 })\n}\n";

fn field_change(before: &str, ty: &str) -> Option<ClosedChange> {
    ClosedChange::read_field(CONFIG, "config", 1, before, "retries", ty)
}

/// #12394 item 5: a struct field's initializer is read as a scalar owner.
#[test]
fn a_field_initializer_is_unpinned_only_when_neither_version_computes_it() {
    let change = field_change("    Ok(Config { retries: n + 2 })", "u32");
    assert!(change.is_some(), "premise: both versions read");
    let Some(change) = change else {
        return;
    };
    assert!(change.provably_unpinned("config", "config(2)", "9"));
    // The new value (3) and the old value (4) each tell the versions apart.
    assert!(!change.provably_unpinned("config", "config(2)", "3"));
    assert!(!change.provably_unpinned("config", "config(2)", "4"));
    // A call outside the subset, or a non-decimal pin, is no evidence.
    assert!(!change.provably_unpinned("config", "config(n)", "9"));
    assert!(!change.provably_unpinned("config", "config(2)", "limit"));
}

/// #12865 review: rustfmt wraps a long initializer with the operator on the
/// next line, so a changed line that ends without a terminator may be only
/// the head of the expression. It is not read, instead of read as `n`.
#[test]
fn a_wrapped_initializer_is_not_read_as_its_first_line() {
    let wrapped = "pub fn config(n: u32) -> Result<Config, ()> {\n    Ok(Config {\n        retries: n\n            + 1,\n    })\n}\n";
    let change = ClosedChange::read_field(
        wrapped,
        "config",
        2,
        "        retries: n + 2,",
        "retries",
        "u32",
    );
    assert!(change.is_none());
}

/// #12865 review: a statement on the opening-brace line is not scanned, so the
/// field would be read from the unrebound parameter. The owner is not read.
#[test]
fn a_statement_on_the_opening_brace_line_leaves_the_owner_unread() {
    let owner = "pub fn config(n: u32) -> Result<Config, ()> { let n = n + 1;\n    Ok(Config { retries: n + 1 })\n}\n";
    let change = ClosedChange::read_field(
        owner,
        "config",
        1,
        "    Ok(Config { retries: n + 2 })",
        "retries",
        "u32",
    );
    assert!(change.is_none());
}

#[test]
fn a_field_initializer_outside_the_subset_is_not_read() {
    // A different integer type for the field than for the parameters.
    assert!(field_change("    Ok(Config { retries: n + 2 })", "u8").is_none());
    // A non-integer field type, a string, a call, a second mention.
    assert!(field_change("    Ok(Config { retries: n + 2 })", "String").is_none());
    assert!(field_change("    Ok(Config { retries: \"a\" })", "u32").is_none());
    assert!(field_change("    Ok(Config { retries: f(n) })", "u32").is_none());
    assert!(field_change("    Ok(Config { retries: n, retries: 1 })", "u32").is_none());
    // A multi-line old text, or none.
    assert!(field_change("", "u32").is_none());
    assert!(field_change("a\nb", "u32").is_none());
}

/// #12865 review: a `let n = n + 1;` above the field rebinds the
/// parameter, so the field reads through it in both directions.
#[test]
fn a_straight_line_rebinding_is_resolved_into_the_field() {
    let owner = "pub fn config(n: u32) -> Result<Config, ()> {\n    let n = n + 1;\n    Ok(Config { retries: n + 1 })\n}\n";
    let read = |definition: &str, changed_line, before: &str| {
        ClosedChange::read_field(definition, "config", changed_line, before, "retries", "u32")
    };
    let change = read(owner, 2, "    Ok(Config { retries: n + 2 })");
    assert!(change.is_some(), "premise: both versions read");
    let Some(change) = change else {
        return;
    };
    // config(2): new (2 + 1) + 1 = 4, old (2 + 1) + 2 = 5.
    assert!(!change.provably_unpinned("config", "config(2)", "4"));
    assert!(!change.provably_unpinned("config", "config(2)", "5"));
    // 3 is what the changed line alone would compute, and no version does.
    assert!(change.provably_unpinned("config", "config(2)", "3"));
    // A second binding sees the first; a later one shadows an earlier name.
    let chained = "pub fn config(n: u32) -> Result<Config, ()> {\n    let a = n + 1;\n    let n = a * 2;\n    Ok(Config { retries: n + 1 })\n}\n";
    let Some(chained) = read(chained, 3, "    Ok(Config { retries: n + 2 })") else {
        return;
    };
    // config(2): a = 3, n = 6, new 7, old 8.
    assert!(!chained.provably_unpinned("config", "config(2)", "7"));
    assert!(!chained.provably_unpinned("config", "config(2)", "8"));
    assert!(chained.provably_unpinned("config", "config(2)", "4"));
    // Anything else before the field leaves the owner unread: a guard, a
    // mutation, a `mut` or typed binding, a binding inside the literal.
    for before_field in [
        "    if n == 0 {\n        return Err(());\n    }\n",
        "    n += 1;\n",
        "    let mut n = n + 1;\n",
        "    let n: u32 = n + 1;\n",
        "    let n = n + 1; let m = 2;\n",
    ] {
        let definition = format!(
            "pub fn config(n: u32) -> Result<Config, ()> {{\n{before_field}    Ok(Config {{ retries: n + 1 }})\n}}\n"
        );
        let changed = 1 + before_field.matches('\n').count();
        assert!(
            read(&definition, changed, "    Ok(Config { retries: n + 2 })").is_none(),
            "{before_field:?}"
        );
    }
}

const REBOUND: &str = "pub fn config(n: u32) -> Result<Config, ()> {\n    let n = n + 1;\n    Ok(Config { retries: n + 1 })\n}\n";

/// #12865 review: a `let` above the literal rebinds the parameter the
/// field reads, so the versions are `(n + 1) + 1` and `(n + 1) + 2`.
#[test]
fn a_rebinding_above_the_field_is_resolved_not_ignored() {
    let change = ClosedChange::read_field(
        REBOUND,
        "config",
        2,
        "    Ok(Config { retries: n + 2 })",
        "retries",
        "u32",
    );
    assert!(change.is_some(), "premise: both versions read");
    let Some(change) = change else {
        return;
    };
    // config(2): new 4, old 5. 3 (the value read without the `let`) and 9
    // are neither; 4 and 5 each tell the versions apart.
    assert!(change.provably_unpinned("config", "config(2)", "3"));
    assert!(change.provably_unpinned("config", "config(2)", "9"));
    assert!(!change.provably_unpinned("config", "config(2)", "4"));
    assert!(!change.provably_unpinned("config", "config(2)", "5"));
}

#[test]
fn a_statement_the_reader_cannot_follow_leaves_the_owner_unread() {
    let read = |body: &str| {
        let definition = format!(
            "pub fn config(n: u32) -> Result<Config, ()> {{\n{body}    Ok(Config {{ retries: n + 1 }})\n}}\n"
        );
        let line = definition.lines().count() - 2;
        ClosedChange::read_field(
            &definition,
            "config",
            line,
            "    Ok(Config { retries: n + 2 })",
            "retries",
            "u32",
        )
        .is_some()
    };
    assert!(read(""));
    assert!(read("    let m = n * 2;\n"));
    // A guard, a mutation, a `mut` or typed binding, a block value.
    assert!(!read("    if n == 0 {\n        return Err(());\n    }\n"));
    assert!(!read("    let mut n = n;\n"));
    assert!(!read("    let n: u32 = n + 1;\n"));
    assert!(!read("    let n = { n + 1 };\n"));
    assert!(!read("    n += 1;\n"));
}

#[test]
fn the_initializer_stops_at_the_literal_s_closing_bracket_or_comma() {
    let read = |line, field| field_initializer(line, field, true);
    let read_source = |line, field| field_initializer(line, field, false);
    assert_eq!(
        read("Ok(Config { retries: n + 1 })", "retries").as_deref(),
        Some("n + 1")
    );
    assert_eq!(
        read("    retries: (n + 1) * 2,", "retries").as_deref(),
        Some("(n + 1) * 2")
    );
    // A longer field name is another field.
    assert_eq!(read("Ok(Config { max_retries: 4 })", "retries"), None);
    assert_eq!(read("retries::new(1)", "retries"), None);
    // An initializer that reaches the end of the line unterminated may
    // continue on the next one (`retries: n` then `+ 1,`), so it is not read.
    assert_eq!(read_source("    retries: n", "retries"), None);
    assert_eq!(
        read_source("    retries: n // wrapped below", "retries"),
        None
    );
    // The removed side is the probe's text, comma already stripped.
    assert_eq!(read("retries: n + 2", "retries").as_deref(), Some("n + 2"));
}

#[test]
fn a_wrong_literal_provably_differs_and_the_right_one_does_not() {
    assert!(differs(DIV, "checked_div", "checked_div(17, 5)", "Ok(4)"));
    assert!(!differs(DIV, "checked_div", "checked_div(17, 5)", "Ok(3)"));
}

#[test]
fn a_guard_exit_is_the_other_variant() {
    assert!(differs(DIV, "checked_div", "checked_div(17, 0)", "Ok(0)"));
    assert!(!differs(
        DIV,
        "checked_div",
        "checked_div(17, 0)",
        "Err(())"
    ));
}

#[test]
fn multi_line_calls_read_like_single_line_ones() {
    assert!(differs(
        DIV,
        "checked_div",
        "checked_div(\n    17,\n    5,\n)",
        "Ok(4)"
    ));
}

#[test]
fn anything_outside_the_subset_is_no_evidence() {
    // overflow in the parameter type
    let add = "fn add(a: u8, b: u8) -> u8 {\n    a + b\n}\n";
    assert!(!differs(add, "add", "add(200, 100)", "7"));
    assert!(differs(add, "add", "add(2, 3)", "6"));
    // division by zero without a guard
    let div = "fn q(a: u32, b: u32) -> u32 {\n    a / b\n}\n";
    assert!(!differs(div, "q", "q(1, 0)", "9"));
    // a suffixed literal, a name, an expression argument
    assert!(!differs(
        DIV,
        "checked_div",
        "checked_div(17u32, 5)",
        "Ok(4)"
    ));
    assert!(!differs(DIV, "checked_div", "checked_div(x, 5)", "Ok(4)"));
    assert!(!differs(
        DIV,
        "checked_div",
        "checked_div(16 + 1, 5)",
        "Ok(4)"
    ));
    // a method call, a cast, a let, a loop in the owner
    for body in [
        "a.pow(2)",
        "(a as u32) + b",
        "let c = a + b;\n    c",
        "for _ in 0..a {}\n    a",
    ] {
        let owner = format!("fn f(a: u32, b: u32) -> u32 {{\n    {body}\n}}\n");
        assert!(!differs(&owner, "f", "f(1, 2)", "99"), "{body}");
    }
    // mixed parameter types, a generic, a receiver
    assert!(ClosedOwner::read("fn f(a: u32, b: u64) -> u64 { a }", "f").is_none());
    assert!(ClosedOwner::read("fn f<T>(a: u32) -> u32 { a }", "f").is_none());
    assert!(ClosedOwner::read("fn f(&self, a: u32) -> u32 { a }", "f").is_none());
}

#[test]
fn a_pinned_variant_the_owner_returns_is_not_a_mismatch() {
    let half = "fn half(n: u32) -> Option<u32> {\n    if n % 2 == 1 {\n        return None;\n    }\n    Some(n / 2)\n}\n";
    assert!(differs(half, "half", "half(4)", "Some(3)"));
    assert!(!differs(half, "half", "half(4)", "Some(2)"));
    assert!(differs(half, "half", "half(5)", "Some(2)"));
    assert!(!differs(half, "half", "half(5)", "None"));
    // a plain literal against a wrapped return does not compile
    assert!(!differs(half, "half", "half(4)", "3"));
}

#[test]
fn signed_arithmetic_truncates_toward_zero() {
    let neg = "fn q(a: i32, b: i32) -> i32 {\n    a / b\n}\n";
    assert!(!differs(neg, "q", "q(-7, 2)", "-3"));
    assert!(differs(neg, "q", "q(-7, 2)", "-4"));
    let rem = "fn r(a: i32, b: i32) -> i32 {\n    a % b\n}\n";
    assert!(!differs(rem, "r", "r(-7, 2)", "-1"));
}

#[test]
fn mismatched_braces_are_no_evidence_not_a_panic() {
    assert!(ClosedOwner::read("fn f(a: u32) -> u32 } a {", "f").is_none());
    assert!(ClosedOwner::read("fn f(a: u32) -> u32 {", "f").is_none());
}

#[test]
fn a_literal_neither_version_returns_is_unpinned() {
    // The tail moved from `Ok(a / b + 1)` (4 for 17, 5) to `Ok(a / b)` (3).
    let change = ClosedChange::read(DIV, "checked_div", 4, "    Ok(a / b + 1)");
    assert!(change.is_some(), "both versions are in the subset");
    let Some(change) = change else { return };
    let unpinned =
        |expected: &str| change.provably_unpinned("checked_div", "checked_div(17, 5)", expected);
    assert!(!unpinned("Ok(3)"), "the new value");
    assert!(!unpinned("Ok(4)"), "the old value");
    assert!(unpinned("Ok(9)"));
    // an old line outside the subset reads no evidence
    assert!(ClosedChange::read(DIV, "checked_div", 4, "    Ok(a.pow(2))").is_none());
    // a multi-line or empty old text is not one replaced line
    assert!(
        ClosedChange::read(DIV, "checked_div", 4, "    let c = 1;\n    Ok(a / b + c)").is_none()
    );
    assert!(ClosedChange::read(DIV, "checked_div", 4, "  ").is_none());
}

/// #14387: an exact pin tells the versions apart only at an input where
/// they differ, and only when it names one of the two results.
#[test]
fn a_pin_discriminates_only_where_the_versions_differ_and_it_names_one() {
    let after = "pub fn discount(total: u32) -> u32 {\n    if total > 500 {\n        return 1;\n    }\n    if total >= 100 {\n        return total / 5;\n    }\n    0\n}\n";
    let change = ClosedChange::read(after, "discount", 5, "        return total / 10;");
    assert!(change.is_some(), "premise: both versions read");
    let Some(change) = change else {
        return;
    };
    // 200 takes the changed guard: 20 before, 40 after.
    assert!(change.pin_discriminates("discount", "discount(200)", "20"));
    assert!(change.pin_discriminates("discount", "discount(200)", "40"));
    // A value neither version returns, an earlier guard, the tail.
    assert!(!change.pin_discriminates("discount", "discount(200)", "99"));
    assert!(!change.pin_discriminates("discount", "discount(600)", "1"));
    assert!(!change.pin_discriminates("discount", "discount(50)", "0"));
    // Arguments the subset does not read, and an out-of-range one.
    assert!(!change.pin_discriminates("discount", "discount(n)", "20"));
    assert!(!change.pin_discriminates("discount", "discount(100 + 100)", "20"));
    assert!(!change.pin_discriminates("discount", "discount(-1)", "0"));
    // An `Err` exit's payload is not evaluated, so it never discriminates.
    let errs = ClosedChange::read(DIV, "checked_div", 2, "        return Err(1);");
    assert!(errs.is_some_and(|errs| !errs.pin_discriminates(
        "checked_div",
        "checked_div(4, 0)",
        "Err(())"
    )));
}

/// #14387: a tail `if`/`else if`/`else` chain reads as guards and a tail,
/// so a changed branch value discriminates where its branch runs.
#[test]
fn a_tail_if_else_chain_reads_as_guards_and_a_tail() {
    let after = "pub fn rate(t: u32) -> u32 {\n    if t > 500 {\n        1\n    } else if t >= 100 {\n        t / 5\n    } else {\n        0\n    }\n}\n";
    let change = ClosedChange::read(after, "rate", 4, "        t / 10");
    assert!(change.is_some(), "premise: both versions read");
    let Some(change) = change else {
        return;
    };
    assert!(change.pin_discriminates("rate", "rate(200)", "40"));
    assert!(change.pin_discriminates("rate", "rate(200)", "20"));
    assert!(!change.pin_discriminates("rate", "rate(600)", "1"));
    assert!(!change.pin_discriminates("rate", "rate(50)", "0"));
    // A chain without a final `else`, or a branch holding more than its
    // value, is outside the subset.
    for outside in [
        "pub fn rate(t: u32) -> u32 {\n    if t > 5 {\n        1\n    } else if t > 2 {\n        2\n    }\n}\n",
        "pub fn rate(t: u32) -> u32 {\n    if t > 5 {\n        t;\n        1\n    } else {\n        0\n    }\n}\n",
        "pub fn rate(t: u32) -> u32 {\n    if t > 5 {\n        1\n    } else {\n        0\n    }\n    2\n}\n",
    ] {
        assert!(ClosedOwner::read(outside, "rate").is_none(), "{outside}");
    }
}

const NORMALIZED: &str = "pub fn normalized(a: &str, b: &str) -> f64 {\n    if a.is_empty() && b.is_empty() {\n        return 0.0;\n    }\n    1.0 - (dist(a, b) as f64) / (a.len().max(b.len()) as f64)\n}\n";

fn normalized_change() -> Option<ClosedChange> {
    ClosedChange::read(NORMALIZED, "normalized", 2, "        return 1.0;")
}

/// RIPR-SPEC-0197 early-return literal guards: the `&str` reading credits a
/// pin only where the literal arguments take the changed guard.
#[test]
fn a_str_guard_return_discriminates_only_where_the_literals_take_it() {
    let change = normalized_change();
    assert!(change.is_some(), "premise: both versions read as `&str`");
    let Some(change) = change else {
        return;
    };
    assert!(change.reads_strings());
    let pin = |call: &str, expected: &str| change.pin_discriminates("normalized", call, expected);
    assert!(pin("normalized(\"\", \"\")", "1.0"));
    assert!(pin("normalized(\"\", \"\")", "0.0"));
    assert!(pin("normalized(\"\", \"\")", "0.00"));
    // The tail answers a non-empty argument: reaching the opaque tail is not
    // evidence, whatever is pinned.
    assert!(!pin("normalized(\"a\", \"\")", "1.0"));
    assert!(!pin("normalized(\"\", \"b\")", "0.0"));
    // Neither version returns it.
    assert!(!pin("normalized(\"\", \"\")", "0.5"));
    // Arguments the reading does not read.
    for call in [
        "normalized(e, e)",
        "normalized(r\"\", r\"\")",
        "normalized(\"\\u{0}\", \"\")",
        "normalized(&String::new(), \"\")",
        "normalized(\"\")",
        "normalized(0, 0)",
        "normalized(\"\", \"\").abs()",
    ] {
        assert!(!pin(call, "1.0"), "{call}");
    }
    // An integer pin is not a float pin, and a string is not a float.
    assert!(!pin("normalized(\"\", \"\")", "1"));
    assert!(!pin("normalized(\"\", \"\")", "\"1.0\""));
    // Both versions are one reading, and a refuse-only gate never reads it.
    assert!(!change.provably_unpinned("normalized", "normalized(\"\", \"\")", "0.5"));
}

#[test]
fn equal_float_spellings_are_one_value() {
    let same = ClosedChange::read(NORMALIZED, "normalized", 2, "        return 0.00;");
    assert!(same.is_some_and(|change| {
        !change.pin_discriminates("normalized", "normalized(\"\", \"\")", "0.0")
    }));
    let negative_zero = ClosedChange::read(NORMALIZED, "normalized", 2, "        return -0.0;");
    assert!(negative_zero.is_some_and(|change| {
        !change.pin_discriminates("normalized", "normalized(\"\", \"\")", "0.0")
    }));
}

#[test]
fn a_str_owner_outside_the_grammar_is_not_read() {
    let owner = |signature: &str, body: &str| format!("pub fn f({signature}\n{body}\n}}\n");
    for (what, source) in [
        // Parameter types.
        (
            "String",
            owner(
                "a: String) -> f64 {",
                "    if a.is_empty() { return 1.0; }\n    0.5",
            ),
        ),
        (
            "ref String",
            owner(
                "a: &String) -> f64 {",
                "    if a.is_empty() {\n return 1.0;\n }\n    0.5",
            ),
        ),
        (
            "mut str",
            owner(
                "a: &mut str) -> f64 {",
                "    if a.is_empty() {\n return 1.0;\n }\n    0.5",
            ),
        ),
        (
            "slice",
            owner(
                "a: &[u8]) -> f64 {",
                "    if a.is_empty() {\n return 1.0;\n }\n    0.5",
            ),
        ),
        (
            "pattern",
            owner(
                "mut a: &str) -> f64 {",
                "    if a.is_empty() {\n return 1.0;\n }\n    0.5",
            ),
        ),
        (
            "no params",
            owner(") -> f64 {", "    if true {\n return 1.0;\n }\n    0.5"),
        ),
        (
            "duplicate",
            owner(
                "a: &str, a: &str) -> f64 {",
                "    if a.is_empty() {\n return 1.0;\n }\n    0.5",
            ),
        ),
        // Return types.
        (
            "generic return",
            owner(
                "a: &str) -> impl Into<f64> {",
                "    if a.is_empty() {\n return 1.0;\n }\n    0.5",
            ),
        ),
        (
            "f32 float",
            owner(
                "a: &str) -> f32 {",
                "    if a.is_empty() {\n return 1.0;\n }\n    0.5",
            ),
        ),
        (
            "unit return",
            owner("a: &str) {", "    if a.is_empty() {\n return;\n }\n    ()"),
        ),
        // No tail after the last guard.
        (
            "guard only",
            owner(
                "a: &str) -> f64 {",
                "    if a.is_empty() {\n return 1.0;\n }",
            ),
        ),
    ] {
        assert!(
            ClosedOwner::read(&source, "f").is_none(),
            "{what}: {source}"
        );
    }
}

#[test]
fn a_statement_or_a_foreign_guard_ends_the_guards_and_the_rest_is_opaque() {
    let ends_early = |body: &str| {
        let source = format!("pub fn f(a: &str, b: &str) -> f64 {{\n{body}\n}}\n");
        // Nothing the call can reach is evaluated, whatever it passes.
        ClosedOwner::read(&source, "f").is_none_or(|owner| {
            owner.run_with_exit(&[0, 0]).is_none() && owner.run_with_exit(&[1, 1]).is_none()
        })
    };
    for body in [
        "    let a = a.trim();\n    if a.is_empty() {\n return 1.0;\n }\n    0.5",
        "    debug_assert!(true);\n    if a.is_empty() {\n return 1.0;\n }\n    0.5",
        "    for _ in 0..1 {}\n    if a.is_empty() {\n return 1.0;\n }\n    0.5",
        "    if a == b {\n return 1.0;\n }\n    0.5",
        "    if a.is_empty() && helper(b) {\n return 1.0;\n }\n    0.5",
        "    if a.len() == 0 {\n return 1.0;\n }\n    0.5",
        "    if a.is_empty() {\n log();\n return 1.0;\n }\n    0.5",
        "    if a.is_empty() {\n return 1.0 + 1.0;\n }\n    0.5",
        "    if a.is_empty() {\n return 1e0;\n }\n    0.5",
        "    if a.is_empty() {\n return 1.0f64;\n }\n    0.5",
        "    if a.is_empty() {\n return 'a';\n }\n    0.5",
    ] {
        assert!(ends_early(body), "{body}");
    }
}

/// An `else` after a guard stops the guards too: the guard's own branch still
/// returns, but a call that does not take it reaches the opaque rest.
#[test]
fn an_else_after_a_guard_leaves_the_untaken_call_unread() {
    let source = "pub fn f(a: &str) -> f64 {\n    if a.is_empty() {\n        return 1.0;\n    } else {\n        return 2.0;\n    }\n    0.5\n}\n";
    let owner = ClosedOwner::read(source, "f");
    assert!(
        owner
            .as_ref()
            .is_some_and(|owner| owner.run_with_exit(&[1]).is_none())
    );
    assert!(owner.is_some_and(|owner| owner.run_with_exit(&[0]).is_some()));
}

/// The wider lexer and the new condition forms belong to the `&str` reading
/// alone: an integer owner holding a `.`, a `!` or a float is still refused.
#[test]
fn the_integer_reading_does_not_widen() {
    for source in [
        "pub fn f(a: u32) -> Result<u32, ()> {\n    if a == 0 {\n        return Err(a.to_string());\n    }\n    Ok(a)\n}\n",
        "pub fn f(a: u32) -> u32 {\n    if !(a == 0) {\n        return 1;\n    }\n    2\n}\n",
        "pub fn f(a: u32) -> f64 {\n    if a == 0 {\n        return 1.0;\n    }\n    2.0\n}\n",
    ] {
        assert!(ClosedOwner::read(source, "f").is_none(), "{source}");
    }
    assert!(ClosedOwner::read_ints(NORMALIZED, "normalized").is_none());
    assert!(ClosedChange::current(NORMALIZED, "normalized").is_none());
}

/// The `&str` lexer reads only a plain string whose text is its value, and
/// only `digits.digits` as a float.
#[test]
fn the_str_lexer_names_only_literals_whose_text_is_their_value() {
    let one = |text: &str| lex_source(text);
    assert_eq!(one("\"ab\""), Some(vec![Token::Str("ab".to_string())]));
    assert_eq!(one("\"\""), Some(vec![Token::Str(String::new())]));
    for escaped in ["\"a\\nb\"", "\"\\u{61}\"", "\"a\\\"b\""] {
        assert_eq!(one(escaped), Some(vec![Token::Other]), "{escaped}");
    }
    assert_eq!(
        one("r\"ab\""),
        Some(vec![Token::Ident("r".to_string()), Token::Other])
    );
    assert!(
        one("r#\"ab\"#")
            .is_some_and(|tokens| !tokens.iter().any(|token| matches!(token, Token::Str(_))))
    );
    assert_eq!(
        one("b\"ab\""),
        Some(vec![Token::Ident("b".to_string()), Token::Other])
    );
    assert_eq!(one("1.25"), Some(vec![Token::Float("1.25".to_string())]));
    assert_eq!(one("7"), Some(vec![Token::Int("7".to_string())]));
    for odd in ["1e0", "1.0f64", "1_000", "0x1", "2u8"] {
        assert_eq!(one(odd), Some(vec![Token::Other]), "{odd}");
    }
    // The integer lexer is unchanged: a float, a string or a `.` refuses.
    for text in ["1.0", "a.b", "\"a\"", "!a"] {
        assert!(lex(text).is_none(), "{text}");
    }
}
