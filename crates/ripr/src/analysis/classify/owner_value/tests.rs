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

/// #19590: an owner that returned `Some(..)` or `Ok(..)` cannot satisfy a pin
/// naming the other variant of that enum, on either version.
#[test]
fn a_pin_on_the_other_variant_than_the_owner_returned_is_a_mismatch() {
    let half = "fn half(n: u32) -> Option<u32> {\n    if n % 2 == 1 {\n        return None;\n    }\n    Some(n / 2)\n}\n";
    assert!(differs(half, "half", "half(4)", "None"));
    assert!(!differs(half, "half", "half(5)", "None"));
    assert!(differs(DIV, "checked_div", "checked_div(17, 5)", "Err(())"));
    assert!(!differs(
        DIV,
        "checked_div",
        "checked_div(17, 0)",
        "Err(())"
    ));
    // A pin on the other enum does not compile, so it is no evidence.
    assert!(!differs(half, "half", "half(4)", "Err(())"));
    assert!(!differs(DIV, "checked_div", "checked_div(17, 5)", "None"));

    let change = ClosedChange::read(DIV, "checked_div", 4, "    Ok(a / b + 1)");
    assert!(change.is_some_and(|change| {
        change.provably_unpinned("checked_div", "checked_div(17, 5)", "Err(())")
            && !change.provably_unpinned("checked_div", "checked_div(17, 0)", "Err(())")
            && !change.provably_unpinned("checked_div", "checked_div(17, 5)", "Ok(3)")
    }));
}

#[test]
fn signed_arithmetic_truncates_toward_zero() {
    let neg = "fn q(a: i32, b: i32) -> i32 {\n    a / b\n}\n";
    assert!(!differs(neg, "q", "q(-7, 2)", "-3"));
    assert!(differs(neg, "q", "q(-7, 2)", "-4"));
    let rem = "fn r(a: i32, b: i32) -> i32 {\n    a % b\n}\n";
    assert!(!differs(rem, "r", "r(-7, 2)", "-1"));
}

/// #19571: `MIN % -1` and `MIN / -1` overflow at the declared signed width, so
/// the call panics and no pin is read as differing from a computed value.
#[test]
fn signed_minimum_by_minus_one_does_not_run() {
    let rem = "fn r(a: i32, b: i32) -> i32 {\n    a % b\n}\n";
    assert!(differs(rem, "r", "r(-2147483647, -1)", "5"));
    assert!(!differs(rem, "r", "r(-2147483647, -1)", "0"));
    assert!(!differs(rem, "r", "r(-2147483648, -1)", "5"));
    let wide = "fn r(a: i64, b: i64) -> i64 {\n    a % b\n}\n";
    assert!(differs(wide, "r", "r(-2147483648, -1)", "5"));
    assert!(!differs(wide, "r", "r(-9223372036854775808, -1)", "5"));
    let small = "fn r(a: i8, b: i8) -> i8 {\n    (a - 1) % b\n}\n";
    assert!(differs(small, "r", "r(-126, -1)", "5"));
    assert!(!differs(small, "r", "r(-127, -1)", "5"));
    let div = "fn q(a: i32, b: i32) -> i32 {\n    a / b\n}\n";
    assert!(!differs(div, "q", "q(-2147483648, -1)", "5"));
    assert!(differs(div, "q", "q(-2147483647, -1)", "5"));
}

/// #19571: a call both versions stop on with the same arithmetic panic gives
/// the test one outcome on either version, whatever it pins.
#[test]
fn both_versions_stopping_on_one_arithmetic_panic_are_unpinned() {
    let read =
        |definition: &str, line: usize, old: &str| ClosedChange::read(definition, "r", line, old);
    let rem = read(
        "fn r(a: i32, b: i32) -> i32 {\n    a % b\n}\n",
        1,
        "    a % b + 1",
    );
    assert!(rem.is_some(), "both versions are in the subset");
    let Some(rem) = rem else { return };
    for pinned in ["0", "1", "7"] {
        assert!(
            rem.provably_unpinned("r", "r(-2147483648, -1)", pinned),
            "{pinned}"
        );
        assert!(rem.provably_unpinned("r", "r(5, 0)", pinned), "{pinned}");
    }
    // One step from the minimum both versions return: 0 after, 1 before.
    assert!(!rem.provably_unpinned("r", "r(-2147483647, -1)", "0"));
    assert!(!rem.provably_unpinned("r", "r(-2147483647, -1)", "1"));
    assert!(rem.provably_unpinned("r", "r(-2147483647, -1)", "7"));

    // `&&` skips the remainder a zero divisor would stop on, so the tail's
    // division is the panic.
    let skipped = read(
        "fn r(a: i32, b: i32) -> i32 {\n    if b != 0 && a % b == 0 {\n        return 0;\n    }\n    a / b\n}\n",
        4,
        "    a / b + 1",
    );
    assert!(skipped.is_some_and(|change| change.provably_unpinned("r", "r(5, 0)", "0")));
    let returned = read(
        "fn r(a: i32, b: i32) -> i32 {\n    if b == 0 || a % b == 0 {\n        return 0;\n    }\n    a / b\n}\n",
        4,
        "    a / b + 1",
    );
    // The value readings evaluate both sides of `||`, so this call stays
    // unread: it is neither a panic nor a value.
    assert!(returned.is_some_and(|change| {
        !change.provably_unpinned("r", "r(5, 0)", "0")
            && !change.provably_unpinned("r", "r(5, 0)", "9")
    }));

    // A pin admitted here sits in a test without `should_panic`, so any
    // panic fails it: two different panics, or a panic on one version and a
    // value other than the pin on the other, fail the pin on both versions.
    // The pin of the value the returning version computes still credits.
    let kinds = read(
        "fn r(a: i32, b: i32) -> i32 {\n    a / b\n}\n",
        1,
        "    a % b",
    );
    assert!(kinds.is_some_and(|change| change.provably_unpinned("r", "r(5, 0)", "9")));
    let one_side = read(
        "fn r(a: i32, b: i32) -> i32 {\n    a / b\n}\n",
        1,
        "    a / (b + 1)",
    );
    assert!(
        one_side
            .as_ref()
            .is_some_and(|change| change.provably_unpinned("r", "r(5, 0)", "9"))
    );
    assert!(one_side.is_some_and(|change| !change.provably_unpinned("r", "r(5, 0)", "5")));
    // #19591 review: the same for the signed minimum by `-1`. Main read the
    // old remainder as `0` and withheld a pin of `7`; the panic keeps that.
    for (definition, old) in [
        (
            "fn r(a: i32, b: i32) -> i32 {\n    a % (b - 1)\n}\n",
            "    a % b",
        ),
        (
            "fn r(a: i32, b: i32) -> i32 {\n    a / (b - 1)\n}\n",
            "    a / b",
        ),
    ] {
        let mixed = read(definition, 1, old);
        assert!(mixed.is_some(), "{old}");
        let Some(mixed) = mixed else { return };
        assert!(
            mixed.provably_unpinned("r", "r(-2147483648, -1)", "7"),
            "{old}"
        );
    }
    let rem_mixed = read(
        "fn r(a: i32, b: i32) -> i32 {\n    a % (b - 1)\n}\n",
        1,
        "    a % b",
    );
    // `MIN % -2` is `0` after the change.
    assert!(rem_mixed.is_some_and(|change| !change.provably_unpinned(
        "r",
        "r(-2147483648, -1)",
        "0"
    )));
    let div_mixed = read(
        "fn r(a: i32, b: i32) -> i32 {\n    a / (b - 1)\n}\n",
        1,
        "    a / b",
    );
    // `MIN / -2` is `1073741824` after the change.
    assert!(div_mixed.is_some_and(|change| !change.provably_unpinned(
        "r",
        "r(-2147483648, -1)",
        "1073741824"
    )));

    // An overflow that panics only with overflow checks on is not read as a
    // panic (#19611 reads it as a wrap: a pin of neither wrapped value is
    // unpinned, a pin of either keeps its credit). A pointer-sized owner's 32-bit minimum is not its minimum on a
    // 64-bit target, so that call keeps its values: 0 after, 1 before.
    let checked = read(
        "fn r(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
        1,
        "    a + b + 1",
    );
    assert!(checked.is_some_and(|change| {
        change.provably_unpinned("r", "r(2147483647, 1)", "9")
            && !change.provably_unpinned("r", "r(2147483647, 1)", "-2147483648")
            && !change.provably_unpinned("r", "r(2147483647, 1)", "-2147483647")
    }));
    let pointer = read(
        "fn r(a: isize, b: isize) -> isize {\n    a % b\n}\n",
        1,
        "    a % b + 1",
    );
    assert!(pointer.is_some_and(|change| {
        !change.provably_unpinned("r", "r(-2147483648, -1)", "0")
            && !change.provably_unpinned("r", "r(-2147483648, -1)", "1")
            && change.provably_unpinned("r", "r(-2147483648, -1)", "7")
            && change.pin_discriminates("r", "r(-2147483648, -1)", "0")
            && change.provably_unpinned("r", "r(5, 0)", "7")
    }));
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

#[test]
fn built_receiver_changed_line_index_finds_the_guard() {
    use super::exact_err_pin_skips_changed_return;
    let owner = "    pub fn check(&self, x: i32) -> Result<i32, E> {\n        if x == 98 {\n            return Err(E::Bad);\n        }\n        if x == 2 {\n            return Err(E::Bad);\n        }\n        Ok(x)\n    }";
    // Second same-variant exit: changed line is the guard opening (see
    // `an_err_pin_at_another_exit_is_not_credited` for the same shape).
    const CHANGED_LINE: usize = 4;
    assert!(exact_err_pin_skips_changed_return(
        owner,
        CHANGED_LINE,
        "return Err(E::Bad);",
        "check",
        "P::default().check(98)",
        "Err(E::Bad)",
        Some("x"),
        None,
    ));
    assert!(!exact_err_pin_skips_changed_return(
        owner,
        2,
        "return Err(E::Bad);",
        "check",
        "P::default().check(98)",
        "Err(E::Bad)",
        Some("x"),
        None,
    ));
}

#[test]
fn forward_lib_skips_with_probe_expression_spelling() {
    use super::exact_err_pin_skips_changed_return;
    let owner = "pub fn check(x: i32) -> Result<i32, E> {\n    if x == 98 {\n        return Err(E::Bad);\n    }\n    if x == 2 {\n        return Err(E::Bad);\n    }\n    Ok(x)\n}";
    const CHANGED_LINE: usize = 5;
    for expr in ["return Err(E::Bad);", "Err(E::Bad)", "E::Bad"] {
        assert!(
            exact_err_pin_skips_changed_return(
                owner,
                CHANGED_LINE,
                expr,
                "check",
                "check(98)",
                "Err(E::Bad)",
                None,
                None,
            ),
            "expr={expr:?}"
        );
    }
}

#[test]
fn literal_guard_input_for_else_if_arm() {
    use super::literal_guard_input_for_line;
    let body = "if x == 1 {\n    return Err(A);\n} else if x == 2 {\n    return Err(B);\n}";
    assert_eq!(literal_guard_input_for_line(body, 3, Some("x")), Some(2));
    assert_eq!(literal_guard_input_for_line(body, 1, Some("x")), Some(1));
}

#[test]
fn literal_guard_input_ignores_closed_sequential_block() {
    use super::literal_guard_input_for_line;
    let body = "if x == 1 {\n    return Err(E::Bad);\n}\nif x > 5 {\n    return Err(E::Bad);\n}";
    assert_eq!(literal_guard_input_for_line(body, 4, Some("x")), Some(5));
}

#[test]
fn literal_guard_input_ignores_single_line_if_before_tail_return() {
    use super::literal_guard_input_for_line;
    let body = "if x == 1 { return Err(E::Bad); }\nreturn Err(E::Bad);";
    assert_eq!(literal_guard_input_for_line(body, 1, Some("x")), None);
}

#[test]
fn tail_if_arm_exact_pin_is_not_withheld() -> Result<(), String> {
    use super::ClosedChange;
    let after = "pub fn check(count: u32) -> Result<u32, OrderError> {\n    if count > 3 {\n        Err(OrderError::TooMany(2))\n    } else {\n        Ok(count)\n    }\n}";
    let change = ClosedChange::read(after, "check", 2, "        Err(OrderError::TooMany(1))")
        .ok_or("the changed owner is not read")?;
    assert!(!change.err_pin_misses_changed_exit(
        "check",
        "check(4)",
        "Err(OrderError::TooMany(2))",
    ));
    Ok(())
}

#[test]
fn else_if_final_arm_exact_pin_is_not_withheld() -> Result<(), String> {
    use super::ClosedChange;
    use super::exact_err_pin_skips_changed_return;
    let after = "pub fn check(count: u32) -> Result<u32, OrderError> {\n    if count > 9 {\n        Ok(9)\n    } else if count > 3 {\n        Ok(count)\n    } else {\n        Err(OrderError::TooFew(2))\n    }\n}";
    assert!(!exact_err_pin_skips_changed_return(
        after,
        6,
        "Err(OrderError::TooFew(2))",
        "check",
        "check(1)",
        "Err(OrderError::TooFew(2))",
        Some("count"),
        None,
    ));
    let change = ClosedChange::read(after, "check", 6, "        Err(OrderError::TooFew(1))")
        .ok_or("the changed owner is not read")?;
    assert!(
        !change.err_pin_misses_changed_exit("check", "check(1)", "Err(OrderError::TooFew(2))",)
    );
    Ok(())
}

#[test]
fn an_err_pin_at_another_exit_is_not_credited() {
    use super::exact_err_pin_skips_changed_return;
    let owner = "fn check(&self, x: i32) -> Result<i32, E> {\n    if x == 98 {\n        return Err(E::Bad);\n    }\n    if x == 2 {\n        return Err(E::Bad);\n    }\n    Ok(x)\n}";
    assert!(exact_err_pin_skips_changed_return(
        owner,
        4,
        "return Err(E::Bad);",
        "check",
        "P::default().check(98)",
        "Err(E::Bad)",
        Some("x"),
        None,
    ));
    assert!(!exact_err_pin_skips_changed_return(
        owner,
        4,
        "return Err(E::Bad);",
        "check",
        "check(2)",
        "Err(E::Bad)",
        Some("x"),
        None,
    ));
}

#[test]
fn unrelated_guard_name_does_not_falsely_withhold() {
    use super::exact_err_pin_skips_changed_return;
    let owner = "pub fn check(x: i32) -> Result<i32, E> {\n    if other == 98 {\n        return Err(E::Bad);\n    }\n    if x == 2 {\n        return Err(E::Bad);\n    }\n    Ok(x)\n}";
    const CHANGED_LINE: usize = 5;
    assert!(!exact_err_pin_skips_changed_return(
        owner,
        CHANGED_LINE,
        "return Err(E::Bad);",
        "check",
        "check(98)",
        "Err(E::Bad)",
        None,
        None,
    ));
}

#[test]
fn substring_owner_name_does_not_match_recheck() {
    use super::exact_err_pin_skips_changed_return;
    use super::integer_call_arguments_at_name;
    let owner = "pub fn check(x: i32) -> Result<i32, E> {\n    if x == 98 {\n        return Err(E::Bad);\n    }\n    Ok(x)\n}";
    assert_eq!(integer_call_arguments_at_name("recheck(98)", "check"), None);
    assert!(!exact_err_pin_skips_changed_return(
        owner,
        1,
        "return Err(E::Bad);",
        "check",
        "recheck(98)",
        "Err(E::Bad)",
        None,
        None,
    ));
}

#[test]
fn an_error_payload_must_agree_here_and_differ_in_the_same_reachable_variant() {
    for (guard, old, input, agrees) in [
        ("count > 50", "count - 58", 60, true),
        ("count > 50", "count - 58", 61, false),
        ("count > 50", "count - 58", 40, false),
        ("count == 60", "count - 58", 60, false),
        ("count > 50", "1 + 1", 60, false),
        ("count > 50", "count.count_ones() - 2", 60, false),
    ] {
        let arm = format!("    if {guard} {{ Err(OrderError::TooMany(2)) }} else {{ Ok(count) }}");
        let owner = format!("fn check(count: u32) -> Result<u32, OrderError> {{\n{arm}\n}}");
        let before = arm.replace("TooMany(2)", &format!("TooMany({old})"));
        let change =
            ClosedChange::selected_err(&owner, "check", 1, &before, "OrderError", "TooMany");
        assert_eq!(
            change.is_some_and(
                |change| change.selected_err_agrees_at("check", &format!("check({input})"))
            ),
            agrees,
            "{guard}, {old}, {input}"
        );
    }
}

/// #19190: the old field line reads through the old `let`, not the new one.
#[test]
fn an_old_field_line_reads_through_the_old_let() -> Result<(), String> {
    let new = "pub fn config(n: u32) -> Config {\n    let k = 2;\n    Config {\n        retries: k,\n    }\n}\n";
    let old = "pub fn config(n: u32) -> Config {\n    let k = 1;\n    Config {\n        retries: k + 1,\n    }\n}\n";
    let before = "        retries: k + 1";
    // Mixed (new `let k = 2` with the old `k + 1`) reads 3 for the old
    // version, so it treats a pin of 3 as the old value and does not refuse
    // it; the real old value is 2 (as is the new one), so the exact reading
    // refuses 3 and keeps 2.
    let mixed = ClosedChange::read_field(new, "config", 3, before, "retries", "u32")
        .ok_or("the mixed reading builds")?;
    let exact =
        ClosedChange::read_field_from_old_owner(new, old, "config", 3, before, "retries", "u32")
            .ok_or("the exact reading builds")?;
    assert!(!mixed.provably_unpinned("config", "config(0)", "3"));
    assert!(exact.provably_unpinned("config", "config(0)", "3"));
    assert!(!exact.provably_unpinned("config", "config(0)", "2"));
    // A different line count is not the same owner, even with a whole old
    // field line at the changed line.
    let shorter = "pub fn config(n: u32) -> Config {\n    let k = 1;\n    Config {\n        retries: k + 1,\n    }}\n";
    assert!(
        ClosedChange::read_field_from_old_owner(
            new, shorter, "config", 3, before, "retries", "u32"
        )
        .is_none()
    );
    Ok(())
}

/// #19611: a version whose arithmetic leaves the declared range wraps under
/// `--release` and panics otherwise; a pin neither version returns, in range
/// or wrapped, is unpinned, and a pin of a wrapped value is not.
#[test]
fn an_overflowing_version_is_unpinned_except_at_its_wrapped_value() {
    let read = |ty: &str, line: &str| {
        let owner = format!("fn s(a: {ty}, b: {ty}) -> {ty} {{\n    a + b\n}}\n");
        ClosedChange::read(&owner, "s", 1, line)
    };
    let u8_mul = read("u8", "    a * b");
    assert!(u8_mul.is_some(), "both versions are in the subset");
    let Some(u8_mul) = u8_mul else { return };
    // `250 + 10` wraps to 4, `250 * 10` to 196.
    for pinned in ["77", "0", "255"] {
        assert!(
            u8_mul.provably_unpinned("s", "s(250, 10)", pinned),
            "{pinned}"
        );
    }
    for pinned in ["4", "196"] {
        assert!(
            !u8_mul.provably_unpinned("s", "s(250, 10)", pinned),
            "{pinned}"
        );
    }
    // A call that does not overflow keeps the in-range reading.
    assert!(!u8_mul.provably_unpinned("s", "s(5, 5)", "25"));
    assert!(!u8_mul.provably_unpinned("s", "s(5, 5)", "10"));
    assert!(u8_mul.provably_unpinned("s", "s(5, 5)", "77"));

    // One version in range (`250 - 10` is 240), the other wrapping to 4.
    let sub = read("u8", "    a - b");
    assert!(sub.is_some(), "both versions are in the subset");
    let Some(sub) = sub else { return };
    assert!(!sub.provably_unpinned("s", "s(250, 10)", "240"));
    assert!(!sub.provably_unpinned("s", "s(250, 10)", "4"));
    assert!(sub.provably_unpinned("s", "s(250, 10)", "77"));

    // A signed owner wraps through the sign bit: `100 + 100` is -56.
    let signed = read("i8", "    a * b");
    assert!(signed.is_some(), "both versions are in the subset");
    let Some(signed) = signed else { return };
    assert!(!signed.provably_unpinned("s", "s(100, 100)", "-56"));
    assert!(signed.provably_unpinned("s", "s(100, 100)", "0"));

    // A pointer-sized owner's range here is the 32-bit one, not where that
    // type wraps: it is not read.
    let pointer = read("usize", "    a * b");
    assert!(pointer.is_some(), "both versions are in the subset");
    let Some(pointer) = pointer else { return };
    assert!(!pointer.provably_unpinned("s", "s(4000000000, 4000000000)", "77"));
}

/// #19611 review: the wrap is read only at the parameters' type. A widening
/// return (`-> u32` over `u8` parameters) or a literal-only operation is typed
/// by its context, so its out-of-range value is unread, never a wrap; and
/// `u128`, whose range here stops at `i128::MAX`, is unread too.
#[test]
fn an_overflow_outside_the_parameter_type_is_unread() {
    let widening = ClosedChange::read(
        "fn f(a: u8) -> u32 {\n    100 * 100\n}\n",
        "f",
        1,
        "    100 * 101",
    );
    assert!(widening.is_some(), "both versions are in the subset");
    // The after version returns 10000 as a `u32`: the pin tells the
    // versions apart and keeps its credit (wrapped at `u8` it read 16).
    assert!(widening.is_some_and(|change| !change.provably_unpinned("f", "f(1)", "10000")));
    // `100 * 3` is an `i32` here and never equals 44; wrapped at `u8` it
    // would (300 - 256), sending both versions down the guard and refusing
    // the discriminating tail pin 3.
    let literal_only = ClosedChange::read(
        "fn f(a: u8, b: u8) -> u8 {\n    if 100 * 3 == 44 {\n        return a;\n    }\n    a + b\n}\n",
        "f",
        4,
        "    a * b",
    );
    assert!(literal_only.is_some(), "both versions are in the subset");
    assert!(literal_only.is_some_and(|change| !change.provably_unpinned("f", "f(1, 2)", "3")));
    // `u128` stops at `i128::MAX` here, so its wrap is not read.
    let wide = ClosedChange::read(
        "fn s(a: u128, b: u128) -> u128 {\n    a + b\n}\n",
        "s",
        1,
        "    a - b",
    );
    assert!(wide.is_none_or(|change| !change.provably_unpinned("s", "s(1, 2)", "77")));
}

/// #19602: `*` vs `+` on `Money(a.0 … b.0)` agrees on `plus(2, 2)`.
#[test]
fn tuple_mul_to_plus_agrees_on_literal_operands() {
    let after = "pub fn plus(a: Money, b: Money) -> Money {\n    Money(a.0 * b.0)\n}";
    let before = "pub fn plus(a: Money, b: Money) -> Money {\n    Money(a.0 + b.0)\n}";
    let tuple = super::TupleOwner {
        type_name: "Money",
        inner: "i64",
        self_is_type: false,
    };
    let closed = super::ClosedChange::read_tuple_versions(after, before, "plus", &tuple);
    assert!(
        closed.as_ref().is_some_and(|closed| {
            closed.versions_agree("plus", "plus(2, 2)") && closed.versions_differ_somewhere()
        }),
        "closed subset must read both versions and separate somewhere"
    );
    assert!(super::lower_tuple_call("plus(Money(2), Money(2))", "plus", "Money").is_some());
}

/// #19572: whole-old-owner proof succeeds for an honest earlier-`let` change.
#[test]
fn whole_old_proof_credits_when_prefix_uses_parameters() {
    let new = "pub fn version(major: u64, minor: u64, patch: u64) -> Version {\n    let j = major + 5;\n    let k = 5;\n    Version {\n        major,\n        minor: k,\n        patch,\n    }\n}\n";
    let old = "pub fn version(major: u64, minor: u64, patch: u64) -> Version {\n    let j = major + 5;\n    let k = 1;\n    Version {\n        major,\n        minor: k + 1,\n        patch,\n    }\n}\n";
    let before = "        minor: k + 1";
    let exact =
        ClosedChange::read_field_from_old_owner(new, old, "version", 5, before, "minor", "u64");
    let siblings = [
        ("major".to_string(), "1".to_string()),
        ("patch".to_string(), "3".to_string()),
    ];
    assert!(
        exact.is_some(),
        "expected exact-old field reading for whole-old sibling proof"
    );
    if let Some(exact) = exact {
        assert!(exact.old_siblings_are_call_arguments(
            new,
            old,
            "version",
            5,
            "u64",
            "version(1, 2, 3)",
            &siblings
        ));
    }
}

/// #19572 / review round 12: a literal-only prefix `let` above `i32::MAX` is
/// not proof every old `let` provably runs.
#[test]
fn whole_old_proof_refuses_a_literal_only_overflow_let() {
    let new = "pub fn version(major: u64, minor: u64, patch: u64) -> Version {\n    let k = 5;\n    Version {\n        major,\n        minor: k,\n        patch,\n    }\n}\n";
    let old = "pub fn version(major: u64, minor: u64, patch: u64) -> Version {\n    let k = 3000000000;\n    Version {\n        major,\n        minor: k + 1,\n        patch,\n    }\n}\n";
    let before = "        minor: k + 1";
    let mixed = ClosedChange::read_field(new, "version", 4, before, "minor", "u64");
    let exact =
        ClosedChange::read_field_from_old_owner(new, old, "version", 4, before, "minor", "u64");
    let siblings = [
        ("major".to_string(), "1".to_string()),
        ("patch".to_string(), "3".to_string()),
    ];
    assert!(
        mixed.is_some() && exact.is_some(),
        "expected mixed and exact-old field readings"
    );
    if let (Some(mixed), Some(exact)) = (mixed, exact) {
        assert!(mixed.provably_unpinned("version", "version(1, 2, 3)", "2"));
        assert!(!exact.old_siblings_are_call_arguments(
            new,
            old,
            "version",
            4,
            "u64",
            "version(1, 2, 3)",
            &siblings
        ));
    }
}

/// #19572 / review round 12: a statement on the function opening-brace line
/// cannot prove siblings match.
#[test]
fn whole_old_proof_refuses_a_statement_on_the_opening_brace_line() {
    let new = "pub fn version(major: u64, minor: u64, patch: u64) -> Version { let _ = 0;\n    let k = 5;\n    Version {\n        major,\n        minor: k,\n        patch,\n    }\n}\n";
    let old = "pub fn version(major: u64, minor: u64, patch: u64) -> Version { let _ = 0;\n    let k = 1;\n    Version {\n        major,\n        minor: k + 1,\n        patch,\n    }\n}\n";
    let before = "        minor: k + 1";
    assert!(
        ClosedChange::read_field_from_old_owner(new, old, "version", 4, before, "minor", "u64")
            .is_none(),
        "a statement on the opening brace line must not form an exact old-owner reading"
    );
}
