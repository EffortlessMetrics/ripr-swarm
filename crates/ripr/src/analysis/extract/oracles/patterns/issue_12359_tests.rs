#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::is_exact_error_variant_assertion;

#[test]
fn an_err_constructor_compared_or_matched_still_pins_an_error_variant() {
    for line in [
        r#"assert_eq!(parse("x"), Err(ParseError::Empty));"#,
        r#"assert_eq!(Err(ParseError::Empty), parse("x"));"#,
        r#"assert_eq!(parse("x"), Err(ParseError::Empty), "message");"#,
        r#"assert!(matches!(parse("x"), Err(ParseError::Empty)));"#,
        r#"assert_eq!(Some(r), Some(Err(E::Bad)));"#,
        r#"assert_eq!(r, (Err(E::Bad)));"#,
        r#"assert_eq!(café(r), Err(E::Bad));"#,
        r#"assert_eq!(Result::eq(&r, &Err(E::Bad)), true);"#,
    ] {
        assert!(is_exact_error_variant_assertion(line), "{line}");
    }
}

/// Calls that wrap the whole assertion never touch the `Err(..)` value, so
/// the walk ends at the assertion macro (#12474 review R1).
#[test]
fn a_call_wrapping_the_whole_assertion_keeps_credit() {
    for line in [
        r#"cases.iter().for_each(|c| assert_eq!(parse(c), Err(E::Bad)));"#,
        r#"rt.block_on(async { assert_eq!(parse("x").await, Err(E::Bad)); });"#,
        r#"with_ctx(|ctx| assert_eq!(parse(ctx), Err(E::Bad)));"#,
        r#"std::thread::spawn(|| assert_eq!(parse("x"), Err(E::Bad)));"#,
        r#"check(|| { assert_eq!(parse("x"), Err(E::Bad)) });"#,
        r#"Box::new(|| assert_eq!(parse("x"), Err(E::Bad)))();"#,
    ] {
        assert!(is_exact_error_variant_assertion(line), "{line}");
    }
}

/// A wrapper between the `Err(..)` and the macro still refuses, even when
/// the assertion itself sits inside another call.
#[test]
fn a_wrapper_inside_the_assertion_still_refuses_when_the_assertion_is_wrapped() {
    for line in [
        r#"cases.iter().for_each(|c| assert_eq!(id(Err(E::Bad)).unwrap_err(), E::Bad));"#,
        r#"check(|| assert_eq!(parse("x").or(Err(E::Bad)).unwrap_err(), E::Bad));"#,
    ] {
        assert!(!is_exact_error_variant_assertion(line), "{line}");
    }
}

#[test]
fn an_err_handed_to_a_value_supplying_adapter_pins_nothing() {
    for line in [
        r#"assert_eq!(Result::or(parse("x"), Err(ParseError::Empty)).unwrap_err(), ParseError::Empty);"#,
        r#"assert_eq!((Result::or(parse("x"), Err(ParseError::Empty))).unwrap_err(), ParseError::Empty);"#,
        r#"assert_eq!(parse("x").or(Err(ParseError::Empty)).unwrap_err(), ParseError::Empty);"#,
        r#"assert_eq!(parse("x").or(Err(ParseError::Empty)), Err(ParseError::Empty));"#,
        r#"assert_eq!(Result::or::<u8, E>(parse("x"), Err(ParseError::Empty)), Err(ParseError::Empty));"#,
        r#"assert_eq!(find("x").ok_or(Err(ParseError::Empty)), Err(ParseError::Empty));"#,
        r#"assert_eq!(parse("x").or((Err(ParseError::Empty))).unwrap_err(), ParseError::Empty);"#,
        r#"assert_eq!(parse("x").or(Err (ParseError::Empty)), Err(ParseError::Empty));"#,
        r#"assert_eq!(parse("x").or(Err/* c */(ParseError::Empty)).unwrap_err(), ParseError::Empty);"#,
        "assert_eq!(parse(\"x\").or(Err\n(ParseError::Empty)), Err(ParseError::Empty));",
        r#"assert_eq!(parse("x").or /* c */ (Err(ParseError::Empty)).unwrap_err(), ParseError::Empty);"#,
        r#"assert_eq!(parse("x").or(((Err(ParseError::Empty)))).unwrap_err(), ParseError::Empty);"#,
        r#"assert_eq!(parse("x"), Err(_));"#,
        // Positive-rule refusals (#12474).
        r#"assert_eq!(parse("x").or(Some(Err(E::Bad))).unwrap_err(), E::Bad);"#,
        r#"assert_eq!(Result::or(parse("x"), id(Err(E::Bad))).unwrap_err(), E::Bad);"#,
        r#"assert_eq!(std::mem::replace(&mut parse("x"), Err(E::Bad)), Err(E::Bad));"#,
        r#"assert_eq!(Err(E::Bad).unwrap_err(), E::Bad);"#,
        r#"assert_eq!(Some(Err(E::Bad)).unwrap().unwrap_err(), E::Bad);"#,
    ] {
        assert!(!is_exact_error_variant_assertion(line), "{line}");
    }
}
