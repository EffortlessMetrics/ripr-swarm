#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::*;
use std::collections::BTreeSet;

fn vars(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

// Control 1 (POSITIVE): unwrap_err binding + named variant → upgrade fires.
#[test]
fn is_unwrap_err_bound_error_assertion_upgrades_named_variant() {
    let bound = vars(&["err"]);
    assert!(
        is_unwrap_err_bound_error_assertion("assert_eq!(err, CalcError::Negative);", &bound),
        "exact variant assertion on bound var must be recognized"
    );
    assert!(
        is_unwrap_err_bound_error_assertion("assert!(matches!(err, CalcError::Negative));", &bound),
        "matches! variant assertion on bound var must be recognized"
    );
}

#[test]
fn is_unwrap_err_bound_error_assertion_upgrades_constructor_payload_equality() -> Result<(), String>
{
    let bound = vars(&["err"]);
    if !is_unwrap_err_bound_error_assertion(
        r#"assert_eq!(err, CargoAllowError::new(format!("duplicate allow id `{}`", id)));"#,
        &bound,
    ) {
        return Err(
            "exact constructor-payload equality on bound error must be recognized".to_string(),
        );
    }
    if is_unwrap_err_bound_error_assertion("assert_eq!(err, expected_error);", &bound) {
        return Err(
            "opaque expected variables must not be promoted to exact error variants".to_string(),
        );
    }
    if is_unwrap_err_bound_error_assertion(
        r#"assert_ne!(err, CargoAllowError::new(format!("duplicate allow id `{}`", id)));"#,
        &bound,
    ) {
        return Err("negative constructor-payload assertions must not be promoted".to_string());
    }
    if is_unwrap_err_bound_error_assertion("assert_ne!(err, CalcError::Negative);", &bound) {
        return Err("negative enum-variant assertions must not be promoted".to_string());
    }
    Ok(())
}

// #12266: the inline `<call>.unwrap_err()` operand pins the same value as
// the bound variable.
#[test]
fn inline_unwrap_err_equality_with_a_named_variant_is_recognized() {
    for line in [
        r#"assert_eq!(Vec::from_hex("1").unwrap_err(), FromHexError::OddLength);"#,
        "assert_eq!(FromHexError::OddLength, Vec::from_hex(\"1\").unwrap_err());",
        "assert_eq!(\n    parse(\"x\").unwrap_err(),\n    ParseError::Empty\n);",
        r#"assert_eq!(parse("x").expect_err("must fail"), ParseError::Empty);"#,
        r#"assert_eq!((parse("x").unwrap_err()), ParseError::Empty);"#,
        r#"assert_eq!(Result::expect_err(parse("x"), "must fail"), ParseError::Empty);"#,
        r#"assert_eq!(std::result::Result::expect_err(parse("x"), "must fail"), ParseError::Empty);"#,
    ] {
        assert!(
            is_inline_unwrap_err_error_assertion(line),
            "inline error read against a named variant must be recognized: {line}"
        );
    }
}

// #12266 negative controls: nothing here names a specific error, reads the
// error side, or asserts equality.
#[test]
fn inline_unwrap_err_requires_an_equality_with_a_specific_error() {
    for line in [
        "assert_eq!(parse(\"x\").unwrap_err(), expected_error);",
        "assert_ne!(parse(\"x\").unwrap_err(), ParseError::Empty);",
        "assert_eq!(parse(\"x\").unwrap(), ParseError::Empty);",
        "assert_eq!(parse(\"x\"), ParseError::Empty);",
        "assert!(parse(\"x\").unwrap_err().is_empty());",
        "assert_eq!(parse(\"x\").unwrap_err().kind(), ParseError::Empty);",
        "assert_eq!(parse(\"x\").unwrap_err(), parse(\"y\").unwrap_err());",
        "assert_eq!(parse(\"x\").map_err(|_| ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!(parse(\"x\").and(Err(ParseError::Empty)).unwrap_err(), ParseError::Empty);",
        "assert_eq!(find(\"x\").ok_or(ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!(Result::map_err(parse(\"x\"), |_| ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!(Result::map_err::<_, _>(parse(\"x\"), |_| ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!(Result::<u8, ParseError>::map_err(parse(\"x\"), |_| ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!(parse(\"x\").map_err::<ParseError, _>(|_| ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!(std::result::Result::map_err(parse(\"x\"), |_| ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!(Result::and(parse(\"x\"), Err(ParseError::Empty)).unwrap_err(), ParseError::Empty);",
        "assert_eq!(Result::or_else(parse(\"x\"), |_| ParseError::Empty).unwrap_err(), ParseError::Empty);",
        "assert_eq!((Result::or(parse(\"x\"), Err(ParseError::Empty))).unwrap_err(), ParseError::Empty);",
        "assert_eq!(((Result::map_err(parse(\"x\"), |_| ParseError::Empty))).unwrap_err(), ParseError::Empty);",
        "assert_eq!((parse(\"x\").map_err(|_| ParseError::Empty)).unwrap_err(), ParseError::Empty);",
    ] {
        assert!(
            !is_inline_unwrap_err_error_assertion(line),
            "must not be promoted to an exact error variant: {line}"
        );
    }
}

// #20742: the call bound first, then read with `.unwrap_err()`.
#[test]
fn bound_call_result_unwrap_err_pins_the_same_error() {
    let read = |body: &str, line: &str| {
        is_bound_result_error_assertion(line, &super::super::scan::call_result_variables(body))
    };
    let line = r#"assert_eq!(actual.unwrap_err(), PairError::Mismatch("x".into(), "y".into()));"#;
    for binding in [
        r#"let actual = pair("x", "y");"#,
        r#"let actual: Result<usize, PairError> = Pair::new("x").join("y");"#,
        r#"let pair_input = "x"; let actual = pair(pair_input, "y");"#,
    ] {
        let expected = !binding.contains("Pair::new");
        assert_eq!(read(binding, line), expected, "{binding}");
    }
    assert!(read(
        "let r = pair(1);",
        "assert_eq!(PairError::Bad, r.expect_err(\"bad\"));"
    ));

    // The test built the error, replaced it, or the name is not one binding.
    for binding in [
        r#"let actual: Result<usize, PairError> = Err(PairError::Bad);"#,
        r#"let actual = Err::<usize, PairError>(PairError::Bad);"#,
        r#"let actual = keep(Err(PairError::Bad));"#,
        r#"let actual = pair("x", "y").map_err(|_| PairError::Bad);"#,
        r#"let actual = pair("x", "y"); let actual = other();"#,
        r#"let mut actual = pair("x", "y"); actual = other();"#,
        r#"let actual = pair("x", "y"); let (actual, _) = other();"#,
        r#"let other = pair("x", "y");"#,
        "",
    ] {
        assert!(
            !read(binding, "assert_eq!(actual.unwrap_err(), PairError::Bad);"),
            "{binding}"
        );
    }
    // The assertion itself must still pin a specific error.
    let body = r#"let actual = pair("x", "y");"#;
    for line in [
        "assert_eq!(actual.unwrap_err(), expected);",
        "assert_ne!(actual.unwrap_err(), PairError::Bad);",
        "assert_eq!(actual.unwrap(), PairError::Bad);",
        "assert_eq!(actual.map_err(|_| PairError::Bad).unwrap_err(), PairError::Bad);",
        "assert_eq!(actual_other.unwrap_err(), PairError::Bad);",
    ] {
        assert!(!read(body, line), "{line}");
    }
}

// Control 3 (GENERIC): generic assertion without variant token → no upgrade.
#[test]
fn is_unwrap_err_bound_error_assertion_rejects_placeholder_only_string_payload()
-> Result<(), String> {
    let bound = vars(&["err"]);
    let cases = [
        (
            "placeholder-only",
            r#"assert_eq!(err, format!("{}", id));"#,
            false,
        ),
        (
            "escaped-placeholder-only",
            r#"assert_eq!(err, format!("{{}} {}", id));"#,
            false,
        ),
        (
            "fixed-text",
            r#"assert_eq!(err, format!("duplicate allow id `{}`", id));"#,
            true,
        ),
        (
            "escaped-fixed-text",
            r#"assert_eq!(err, format!("{{duplicate}} {}", id));"#,
            true,
        ),
    ];
    for (label, assertion, expected) in cases {
        let actual = is_unwrap_err_bound_error_assertion(assertion, &bound);
        if actual != expected {
            return Err(format!("{label}: expected {expected}, got {actual}"));
        }
    }
    Ok(())
}

#[test]
fn generic_assertion_on_bound_var_not_upgraded() {
    let bound = vars(&["err"]);
    assert!(
        !is_unwrap_err_bound_error_assertion(
            "assert!(err.to_string().contains(\"error\"));",
            &bound
        ),
        "generic string-contains assertion must not be treated as ExactErrorVariant"
    );
    assert!(
        !is_unwrap_err_bound_error_assertion("assert!(result.is_err());", &bound),
        "is_err assertion must not be treated as ExactErrorVariant"
    );
}

// Empty bound_vars guard — must return false without accessing bound_vars.
#[test]
fn empty_bound_vars_returns_false() {
    let empty = vars(&[]);
    assert!(
        !is_unwrap_err_bound_error_assertion("assert_eq!(err, CalcError::Negative);", &empty),
        "empty bound_vars must short-circuit to false"
    );
}

// Variable must be referenced as a token (not a substring).
#[test]
fn variable_must_be_token_not_substring() {
    let bound = vars(&["err"]);
    // "cerr" contains "err" as a substring — must not match.
    assert!(
        !is_unwrap_err_bound_error_assertion("assert_eq!(cerr, CalcError::Negative);", &bound),
        "substring match of variable must not fire"
    );
}

#[test]
fn contains_named_enum_variant_recognizes_qualified_variant() {
    assert!(
        contains_named_enum_variant("assert_eq!(err, CalcError::Negative);"),
        "CalcError::Negative must be recognized"
    );
    assert!(
        !contains_named_enum_variant("assert!(err.to_string().contains(\"error\"));"),
        "no qualified variant — must return false"
    );
}

#[test]
fn exact_equality_ignores_string_contents_and_escapes() -> Result<(), String> {
    for (condition, expected) in [
        ("state == TerminalState::Pass", true),
        ("state != TerminalState::Pending", false),
        (r#"label.contains("==")"#, false),
        (r#"label == "a || b""#, true),
        (r#"label.contains("escaped \"!=\" text")"#, false),
        ("ready = true", false),
        // #7558: only a top-level `==` outside every `||` arm pins a value.
        ("a != b || c == d", false),
        ("a == b || c == d", false),
        ("xs.iter().position(|x| *x == 1) != None", false),
        ("f(|x| x == 1)", false),
        ("!(a == b)", false),
        ("a != b && c == d", true),
        ("(a == b) && ready", true),
        ("(a == b || c) && ready", false),
        ("total(&cart) == 42 // a || b", true),
        ("/* pinned */ (a == b) && ready", true),
        // #7822: comment brackets are not delimiters of the `==`.
        ("matches!(r, /* , ( [ /* , ) ] */ } */ Ok(3)) == true", true),
        ("matches!(r, // , ( [ ) ] }\n Ok(3)) == true", true),
        // An unpinned pattern compared with a bool still pins nothing.
        (
            "matches!(r, /* , ( [ /* , ) ] */ } */ Ok(_)) == true",
            false,
        ),
    ] {
        let actual = has_top_level_exact_equality(condition);
        if actual != expected {
            return Err(format!(
                "comparison classification mismatch for {condition}: {actual}"
            ));
        }
    }
    Ok(())
}

#[test]
fn bool_compared_matches_polarity_ignores_comment_brackets() -> Result<(), String> {
    // #7822: an unmatched `}` in a nested comment must not turn a
    // positive `== true` comparison into NotPositive.
    for (line, expected) in [
        (
            "ensure!(matches!(r, /* , ( [ /* , ) ] */ } */ Ok(3)) == true);",
            Some(PatternPolarity::Positive),
        ),
        (
            "ensure!(matches!(r, /* , ( [ /* , ) ] */ } */ Ok(_)) == true);",
            Some(PatternPolarity::Positive),
        ),
        (
            "ensure!(matches!(r, /* , ( [ /* , ) ] */ } */ Ok(3)) == false);",
            Some(PatternPolarity::NotPositive),
        ),
        (
            "assert!(true == matches!(r, /* , ( [ /* , ) ] */ } */ Ok(3)));",
            Some(PatternPolarity::Positive),
        ),
    ] {
        let actual = pattern_comparison_polarity(line);
        if actual != expected {
            return Err(format!(
                "polarity mismatch for {line}: {actual:?}, expected {expected:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn deciding_disjunctions_are_found_past_comments_and_groups() -> Result<(), String> {
    for (condition, expected) in [
        ("a || b", true),
        ("ready && (a || b)", true),
        ("ready && /* fallback */ (a || b)", true),
        ("((a == b || c))", true),
        ("ready && f(a || b)", false),
        ("xs.iter().any(|x| x == 1 || x == 2)", false),
        ("a == b // || c", false),
        (r#"a == "x || y""#, false),
    ] {
        let actual = has_deciding_disjunction(condition);
        if actual != expected {
            return Err(format!(
                "deciding disjunction mismatch for {condition}: {actual}"
            ));
        }
    }
    Ok(())
}
