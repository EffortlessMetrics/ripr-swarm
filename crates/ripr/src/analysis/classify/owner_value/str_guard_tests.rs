#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value"))]
//! #19534: the `&str` emptiness-guard reading of the closed guard-return pin
//! (RIPR-SPEC-0197).

use super::*;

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

/// #20058 item 1: a spelled `f64` may really be `f32` (`type f64 = f32;`, a
/// macro-emitted alias, a `use .. as f64`), and no alias scan closes every
/// such route, so a float guard change is credited only when the two
/// literals also differ after rounding to `f32`.
#[test]
fn float_literals_that_collapse_at_f32_do_not_discriminate() {
    // 1.0 and 1.00000001 are distinct `f64`s but one `f32`.
    let owner = |early: &str| {
        format!(
            "pub fn normalized(a: &str, b: &str) -> f64 {{\n    if a.is_empty() && b.is_empty() {{\n        return {early};\n    }}\n    1.0 - (dist(a, b) as f64) / (a.len().max(b.len()) as f64)\n}}\n"
        )
    };
    let collapsed =
        ClosedChange::read(&owner("1.00000001"), "normalized", 2, "        return 1.0;");
    assert!(collapsed.is_some(), "premise: both versions read as `&str`");
    assert!(collapsed.is_some_and(|change| {
        !change.pin_discriminates("normalized", "normalized(\"\", \"\")", "1.0")
            && !change.pin_discriminates("normalized", "normalized(\"\", \"\")", "1.00000001")
    }));
    // A change that also separates at `f32` keeps its credit.
    let separated = ClosedChange::read(&owner("1.000001"), "normalized", 2, "        return 1.0;");
    assert!(separated.is_some_and(|change| {
        change.pin_discriminates("normalized", "normalized(\"\", \"\")", "1.0")
    }));
    // The pinned literal is read at the same widths: a pin between the two
    // `f64`s is neither version.
    let apart = ClosedChange::read(&owner("0.0"), "normalized", 2, "        return 1.0;");
    assert!(apart.is_some_and(|change| {
        change.pin_discriminates("normalized", "normalized(\"\", \"\")", "1.0")
            && !change.pin_discriminates("normalized", "normalized(\"\", \"\")", "1.00000001")
    }));
    // A literal below `f32` range rounds to `-0.0` there, which equals `0.0`.
    let tiny = ClosedChange::read(&owner("0.0"), "normalized", 2, "        return -1e-50;");
    assert!(tiny.is_some(), "premise: both versions read as `&str`");
    assert!(tiny.is_some_and(|change| {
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
        // The integer rule alone: the integer-guard reading (#19534, second
        // slice) reads the last two with an opaque tail.
        assert!(ClosedOwner::read_ints(source, "f").is_none(), "{source}");
    }
    assert!(ClosedOwner::read_ints(NORMALIZED, "normalized").is_none());
    assert!(ClosedChange::current(NORMALIZED, "normalized").is_none());
}

/// Return types outside the subset label (`Result` with non-`&'static str`
/// errors, and plain generics) still allow the integer reading; `returns`
/// stays `None` (#21933).
#[test]
fn read_ints_continues_when_subset_return_label_is_none() {
    let source = "pub fn f(a: u32) -> Result<u32, String> {\n    if a == 0 {\n        return Ok(1);\n    }\n    Ok(a)\n}\n";
    assert!(
        ClosedOwner::read_ints(source, "f")
            .is_some_and(|owner| owner.returns.is_none())
    );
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
