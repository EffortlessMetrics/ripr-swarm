use super::{ASSERTION_MACROS, defines_macro, generic_builders, passing_calls};

#[test]
fn an_identifier_parameter_builder_is_counted() {
    for (source, expected) in [
        ("DecodeError::$v { c: 'g' }", 1),
        ("DecodeError::$v(1)", 1),
        ("E::$v\n    { c: 1 }", 1),
        ("A::$a { x: 1 }\nB::$b(2)", 2),
        // Whitespace between the tokens builds the same variant.
        ("DecodeError:: $v { c: 'g' }", 1),
        ("DecodeError :: $ v (1)", 1),
        ("E::\n    $v { c: 1 }", 1),
        // A path-qualified parameter names a variant whatever follows it.
        ("DecodeError::$v", 1),
        ("DecodeError::$v $b", 1),
        // A plain variant is not a parameter builder.
        ("DecodeError::InvalidChar { c: 'g' }", 0),
        // A whole `$v:path` or `$v:ty` fragment builds the variant too.
        ("$v { c: 1 }", 1),
        ("$ v (1)", 1),
        // A Unicode metavariable is an identifier too.
        ("DecodeError::$変数 { c: 'g' }", 1),
        ("DecodeError::$℘ { c: 'g' }", 1),
        ("$v\u{301} { c: 1 }", 1),
        // A repetition is not a parameter name.
        ("$($t:tt)*", 0),
    ] {
        assert_eq!(generic_builders(source), expected, "{source}");
    }
}

#[test]
fn a_call_passing_the_bare_variant_name_is_counted() {
    for (source, expected) in [
        ("bad!(InvalidChar)", 1),
        ("bad![InvalidChar]", 1),
        ("bad!(DecodeError::InvalidChar, 3)", 1),
        ("bad!(InvalidChar); bad!(InvalidChar)", 2),
        // Whitespace around the `!` is the same call.
        ("bad ! (InvalidChar)", 1),
        // Unicode whitespace still ends the name.
        ("bad!(InvalidChar\u{2028})", 1),
        ("bad!(\u{2028}InvalidChar)", 1),
        ("bad!(InvalidChar\u{200E})", 1),
        ("bad!(InvalidChar\u{200F})", 1),
        ("bad!(InvalidChar\u{2029})", 1),
        ("bad!(InvalidChar\u{85})", 1),
        ("bad !\n(InvalidChar)", 1),
        // Another variant, a longer or embedded name, or no argument.
        ("bad!(Empty)", 0),
        ("bad!(InvalidCharacter)", 0),
        ("bad!(MyInvalidChar)", 0),
        ("bad!()", 0),
        // Assertion macros and the macro definition itself are not builders.
        ("assert_eq!(x, InvalidChar)", 0),
        ("matches!(x, InvalidChar)", 0),
        ("macro_rules! bad { (InvalidChar) => {} }", 0),
        ("debug_assert_eq!(x, InvalidChar)", 0),
        // A production macro whose name merely contains `assert` may build it.
        ("reassert!(InvalidChar)", 1),
        ("assert_bad!(InvalidChar)", 1),
        // A negation is not a call.
        ("if !InvalidChar {}", 0),
    ] {
        assert_eq!(
            passing_calls(source, "InvalidChar", ASSERTION_MACROS),
            expected,
            "{source}"
        );
    }
}

#[test]
fn a_call_inside_a_test_body_is_counted() {
    // A test-side build is one more value the related test may compare.
    let source = "fn a() {}\nfn t() { let _x = bad!(InvalidChar); }\n";
    assert_eq!(passing_calls(source, "InvalidChar", ASSERTION_MACROS), 1);
}

#[test]
fn a_local_macro_shadowing_an_assertion_name_is_found() {
    assert!(defines_macro("macro_rules! assert { () => {} }", "assert"));
    assert!(defines_macro(
        "macro_rules !\n  assert_eq { () => {} }",
        "assert_eq"
    ));
    // Another macro, or a longer name, is not the shadow.
    assert!(!defines_macro(
        "macro_rules! assert_bad { () => {} }",
        "assert"
    ));
    assert!(!defines_macro("macro_rules! bad { () => {} }", "assert"));
    // A shadowed name drops out of the excluded list, so its call counts.
    assert_eq!(passing_calls("assert!(InvalidChar)", "InvalidChar", &[]), 1);
    assert_eq!(
        passing_calls("assert!(InvalidChar)", "InvalidChar", ASSERTION_MACROS),
        0
    );
}
