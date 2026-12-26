#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::classify_assertion;
use crate::domain::{OracleKind, OracleStrength};

#[test]
fn an_err_the_test_hands_to_a_value_adapter_pins_no_value_either() -> Result<(), String> {
    // `parse_masked(1).or(Err(..))` returns the test's own `Err` whatever
    // `parse_masked` does (#12610).
    for line in [
        r#"assert_eq!(parse_masked(1).or(Err(Fault::Odd)).unwrap_err(), Fault::Odd);"#,
        r#"assert_eq!(parse("x").or(Err(ParseError::Empty)), Err(ParseError::Empty));"#,
        r#"assert_eq!(Result::or(parse("x"), Err(ParseError::Empty)).unwrap_err(), ParseError::Empty);"#,
    ] {
        require_classification(line, OracleKind::RelationalCheck, OracleStrength::Weak)?;
    }
    // Controls: the owner's own error, compared to an `Err(..)` literal.
    for line in [
        r#"assert_eq!(parse("x"), Err(ParseError::Empty));"#,
        r#"assert_matches!(parse("x"), Err(ParseError::Empty));"#,
    ] {
        require_classification(line, OracleKind::ExactErrorVariant, OracleStrength::Strong)?;
    }
    Ok(())
}

/// #12610: an error read through an adapter that replaces the owner's
/// error compares the test's own value, so it pins nothing exact. Ported
/// with the `.or(Err(..))` cases from the #12691 candidate.
#[test]
fn an_error_read_through_a_replacing_adapter_pins_no_value() -> Result<(), String> {
    for line in [
        r#"assert_eq!(parse_remapped(1).map_err(|_| Fault::Odd).unwrap_err(), Fault::Odd);"#,
        r#"assert_eq!((parse_remapped(1).map_err(|_| Fault::Odd).unwrap_err()), Fault::Odd);"#,
        r#"assert_eq!(Fault::Odd, parse_remapped(1).map_err(|_| Fault::Odd).unwrap_err());"#,
        r#"assert_eq!(parse_remapped(1).map_err(|_| Fault::Odd).expect_err("odd"), Fault::Odd);"#,
        r#"assert_eq!(Result::unwrap_err(parse_remapped(1).map_err(|_| Fault::Odd)), Fault::Odd);"#,
        r#"assert_eq!(Result::expect_err(parse_remapped(1).map_err(|_| Fault::Odd), "odd"), Fault::Odd);"#,
        r#"assert_eq!(Result::<u8, Fault>::unwrap_err(parse_remapped(1).map_err(|_| Fault::Odd)), Fault::Odd);"#,
        r#"assert_eq!(parse("1").or(Err(Fault::Odd)), Err(Fault::Odd));"#,
        r#"assert_eq!(parse_masked(1).or(Err(Fault::Odd)).unwrap_err(), Fault::Odd);"#,
    ] {
        require_classification(line, OracleKind::RelationalCheck, OracleStrength::Weak)?;
    }
    // Controls: the owner's own error, read directly or through `map`,
    // which leaves the error untouched, keeps an exact kind.
    for line in [
        r#"assert_eq!(parse("1").unwrap_err(), Fault::Odd);"#,
        r#"assert_eq!(parse("1").map(|v| v + 1).unwrap_err(), Fault::Odd);"#,
        r#"assert_eq!(Result::unwrap_err(parse("1")), Fault::Odd);"#,
        // A diagnostic argument only prints on failure; it cannot replace
        // the compared error.
        r#"assert_eq!(parse("1").unwrap_err(), Fault::Odd, "{:?}", other().or(Err(Fault::Even)));"#,
        r#"assert_eq!(parse("1").unwrap_err(), Fault::Odd, "{:?}", other().map_err(|_| Fault::Even).unwrap_err());"#,
    ] {
        let actual = classify_assertion(line);
        if actual.kind == OracleKind::RelationalCheck || actual.strength != OracleStrength::Strong {
            return Err(format!(
                "{line}: expected a strong exact kind, got {actual:?}"
            ));
        }
    }
    Ok(())
}

fn require_classification(
    text: &str,
    expected_kind: OracleKind,
    expected_strength: OracleStrength,
) -> Result<(), String> {
    let actual = classify_assertion(text);
    if actual.kind != expected_kind || actual.strength != expected_strength {
        return Err(format!(
            "oracle classification mismatch for {text}: got {actual:?}, want {expected_kind:?}/{expected_strength:?}"
        ));
    }
    Ok(())
}

#[test]
fn exact_membership_any_assertion_admits_exact_equality() -> Result<(), String> {
    for text in [
        // Issue #6991 repro: exact membership over a captured log buffer.
        r#"assert!(lines.iter().any(|l| l == "audited 42"), "{lines:?}");"#,
        "assert!(xs.iter().any(|x| x == Config::LIMIT));",
        "assert!(xs.iter().any(|x| x == None));",
        "assert!(counts.into_iter().any(|n| n == 42));",
        "debug_assert!(buf.iter_mut().any(|b| *b == 0xFF));",
        "assert!(vals.iter().any(|v| v == 0x1E));",
        "assert!(chars.iter().any(|c| c == 'a'));",
        // Operator-lookalikes inside the literal must not defeat the shape.
        r#"assert!(xs.iter().any(|x| x == "a>b"));"#,
        r#"assert!(xs.iter().any(|x| x == "a|b"));"#,
        r##"assert!(xs.iter().any(|x| x == r#"raw"#));"##,
        "assert!(rows.iter().any(|r| r.total == 33));",
        "assert!(xs.iter().any(|x| x == -1));",
        "assert!(xs.iter().any(|x| x == 1e-3));",
        "assert!(xs.iter().any(|x| x == 1.5E+6));",
        r#"assert!(lines.iter().any(|l: &String| l == "audited 42"));"#,
        // A comma nested in the type ascription is not a second parameter.
        "assert!(pairs.iter().any(|pair: &(u32, u32)| pair.0 == 7));",
    ] {
        require_classification(text, OracleKind::ExactValue, OracleStrength::Strong)?;
    }
    Ok(())
}

#[test]
fn exact_membership_any_assertion_rejects_non_exact_shapes() -> Result<(), String> {
    for text in [
        "assert!(xs.iter().any(|x| x > 1));",
        "assert!(xs.iter().any(|x| x != 1));",
        "assert!(!xs.iter().any(|x| x == 1));",
        "assert!(ready && xs.iter().any(|x| x == 1));",
        "assert!(xs.iter().any(|x| x == 1 || x == 2));",
        "assert!(xs.iter().any(|x| x == 1 && ready));",
        "assert!(xs.iter().any(|x| x == expected()));",
        "assert!(xs.iter().any(|x| x == other));",
        "assert!(ready.any(|x| x == 1));",
        "assert!(xs.any(|x| x == 1));",
        "assert!(xs.iter().any(|x| x.len() == 1));",
        "assert!(xs.iter().all(|x| x == 1));",
        // Rule 12 keeps `.contains()` weak; out of scope for #6991.
        "assert!(lines.contains(&expected));",
        // The shape inside a string literal is not an assertion shape.
        r#"assert!(x == ".any(|l| l == 1");"#,
        // Constructor calls stay weak: only literals and const paths pin.
        "assert!(xs.iter().any(|x| x == Some(1)));",
        // Bare uppercase names may be locals (`let EXPECTED = xs[0]`),
        // so only `::` paths and `None` pin.
        "assert!(ids.iter().any(|id| id == EXPECTED_ID));",
        "assert!(xs.iter().any(|x| x == Some));",
        // Malformed exponents never pin.
        "assert!(xs.iter().any(|x| x == 1e));",
        // Angle-nested commas stay rejected (fail-closed residual).
        "assert!(pairs.iter().any(|pair: Pair<u32, u32>| pair.0 == 7));",
        // A comment inside the operand stays weak (fail-closed residual).
        "assert!(xs.iter().any(|x| x == /* budget */ 7));",
        "assert!(xs.iter().any(|a, b| a == b));",
        "assert!(xs.iter().any(move |x| x == 1));",
        "assert!(xs.iter().any(|x| { x == 1 }));",
        "assert!(a.any(b).iter().any(|x| x == 1));",
    ] {
        require_classification(text, OracleKind::RelationalCheck, OracleStrength::Weak)?;
    }
    Ok(())
}

#[test]
fn closure_body_equality_that_pins_the_matched_item_is_exact() -> Result<(), String> {
    // Top-level equivalent already pins (#7726 residual is the wrapper).
    require_classification(
        "assert!(matches!(r, Ok(_)) && *r == Ok(3));",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    )?;
    // Nested matches! field-guard from the landed #8433 half.
    require_classification(
        "assert!(xs.iter().any(|x| matches!(x, Some(v) if v.id == 3)));",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    )?;
    for text in [
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.iter().any(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.iter().all(|r| *r == Ok(3) && matches!(r, Ok(_))));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) && Ok(3) == *r));",
        "debug_assert!(xs.iter_mut().all(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.into_iter().all(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.iter().all(|v| matches!(v, Some(_)) && v.id == 3));",
        "assert!(xs.iter().all(|v| matches!(v, Some(_)) && (*v).id == 3));",
        "assert!(xs.iter().all(|v| matches!(v, Some(_)) && v.0 == 3));",
        "ensure!(xs.iter().all(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!((xs.iter().all(|r| matches!(r, Ok(_)) && *r == Ok(3))));",
        "assert!(xs.iter().all(|r: &i32| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) && *r == /* pin */ Ok(3)));",
    ] {
        require_classification(text, OracleKind::ExactValue, OracleStrength::Strong)?;
    }
    Ok(())
}

#[test]
fn closure_body_equality_rejects_shapes_that_do_not_pin_the_item() -> Result<(), String> {
    for text in [
        // SPEC-0231 example 29: `.all()` membership without matches! stays weak.
        "assert!(xs.iter().all(|x| x == 1));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_))));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) && *r == *r));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) || *r == Ok(3)));",
        "assert!(f(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.iter().position(|r| matches!(r, Ok(_)) && *r == Ok(3)) != None);",
        "assert!(ready && xs.iter().all(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(!xs.iter().all(|r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.iter().all(move |r| matches!(r, Ok(_)) && *r == Ok(3)));",
        "assert!(xs.iter().all(|r| { matches!(r, Ok(_)) && *r == Ok(3) }));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) && other == Ok(3)));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) && r.len() == 3));",
        "assert!(xs.iter().all(|r| matches!(r, Ok(_)) && r.a == r.b));",
        "assert!(xs.iter().all(|w| matches!(r, Ok(_)) && *r == Ok(3)));",
        // Angle-nested commas stay rejected, matching rule 7.
        "assert!(xs.iter().all(|r: &Result<i32, ()>| matches!(r, Ok(_)) && *r == Ok(3)));",
        // A `matches!` named only in the message is not an invocation.
        r#"assert!(xs.iter().all(|r| *r == Ok(3)), "matches!");"#,
    ] {
        require_classification(text, OracleKind::RelationalCheck, OracleStrength::Weak)?;
    }
    Ok(())
}

#[test]
fn exact_fallible_oracle_requires_an_explicit_value_comparison() -> Result<(), String> {
    let exact =
        classify_assertion("ensure!(state == TerminalState::Pass, \"message mentions is_err\");");
    if exact.kind != OracleKind::ExactValue || exact.strength != OracleStrength::Strong {
        return Err(format!("exact ensure condition was not strong: {exact:?}"));
    }

    for (text, expected_kind, expected_strength) in [
        (
            "ensure!(matches!(result, Err(AuthError::Denied)), \"exact error\");",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        ),
        (
            "ensure!(matches!(value, Some(7)), \"exact option\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        ),
        (
            "ensure!(result.is_err(), \"expected failure\");",
            OracleKind::BroadError,
            OracleStrength::Weak,
        ),
        (
            "ensure!(result.is_ok(), \"expected success\");",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
        (
            "ensure!(result.is_some(), \"expected value\");",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
        (
            "ensure!(result.is_none(), \"expected absence\");",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
        (
            "ensure!(result.unwrap(), \"expected unwrap\");",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
        (
            "ensure!(result.expect(\"value\"), \"expected value\");",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
        (
            "ensure!(state != TerminalState::Pending, \"not pending\");",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        ),
        (
            "ensure!(ready, \"expected == ready\");",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        ),
        (
            "ensure!(rendered == rendered, \"self comparison\");",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "fallible oracle classification mismatch for {text}: {actual:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn spec_0231_rule_1_inequality_is_never_exact() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, ExactValue, RelationalCheck, WholeObjectEquality};
    use OracleStrength::{Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        // Acceptance examples 1, 2, 11, 13, 14, 19, 20 and 26.
        ("assert_ne!(score(2), 0);", RelationalCheck, Weak),
        ("assert_ne!(check(20), Ok(20));", RelationalCheck, Weak),
        ("assert_not_equal(score(2), 0);", RelationalCheck, Weak),
        ("ensure!(score(2) != 0);", RelationalCheck, Weak),
        (
            "assert_ne!(build(3), Config { retries: 9 });",
            WholeObjectEquality,
            Weak,
        ),
        (
            "assert!(!matches!(check(20), Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        ("assert_ne!(check(20), Err(E::Bad));", RelationalCheck, Weak),
        (
            "assert!(!matches!(check(5), Ok(_)));",
            RelationalCheck,
            Weak,
        ),
        // The other macro and helper spellings of the same inequality.
        ("debug_assert_ne!(score(2), 0);", RelationalCheck, Weak),
        ("std::assert_ne!(score(2), 0);", RelationalCheck, Weak),
        ("core::assert_ne!(score(2), 0);", RelationalCheck, Weak),
        (
            "pretty_assertions::assert_ne!(score(2), 0);",
            RelationalCheck,
            Weak,
        ),
        (
            "debug_assert_ne!(build(3), Config { retries: 9 });",
            WholeObjectEquality,
            Weak,
        ),
        (
            "assert!((!matches!(check(20), Err(E::Bad))));",
            RelationalCheck,
            Weak,
        ),
        (
            "ensure!(matches!(check(20), Err(E::Bad)) != true);",
            RelationalCheck,
            Weak,
        ),
        (
            "ensure!(score(2) != 0 /* == placeholder */);",
            RelationalCheck,
            Weak,
        ),
        (
            "debug_assert!(!matches!(check(20), Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        (
            "ensure!(!matches!(check(20), Err(E::Bad)), \"bad\");",
            RelationalCheck,
            Weak,
        ),
        ("ensure!(check(20) != Err(E::Bad));", RelationalCheck, Weak),
        ("assert_ne_eq(score(2), 0);", RelationalCheck, Weak),
        (
            "helpers::assert_neq_matches(score(2), 0);",
            RelationalCheck,
            Weak,
        ),
        // A closure or block operand is not a struct literal.
        (
            "assert_ne!(apply(|x| { x + 1 }), 3);",
            RelationalCheck,
            Weak,
        ),
        ("assert_ne!(score(2), { 0 });", RelationalCheck, Weak),
        // Controls: equality and positive patterns keep their readings.
        ("assert_eq!(score(2), 4);", ExactValue, Strong),
        (
            "assert_eq!(build(3), Config { retries: 3 });",
            WholeObjectEquality,
            Strong,
        ),
        ("assert!(matches!(check(5), Ok(5)));", ExactValue, Strong),
        (
            "assert!(matches!(check(20), Err(E::Bad)));",
            ExactErrorVariant,
            Strong,
        ),
        ("assert_json_eq(actual, expected);", ExactValue, Strong),
        ("ensure!(score(2) == 4);", ExactValue, Strong),
        (
            "ensure!(score(2) == 4 && score(0) != 1);",
            ExactValue,
            Strong,
        ),
        (
            "assert!(score(2) != 0, \"not {}\", \"assert_eq!\");",
            RelationalCheck,
            Weak,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #6670 review: an inequality-named helper is recognized before the
/// exact-kind steps, so a `matches!(.., Err(..))` argument cannot lend
/// it `exact_error_variant` / strong.
#[test]
fn spec_0231_rule_1_inequality_helper_precedes_exact_kinds() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, RelationalCheck, Unknown};
    use OracleStrength::{Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        (
            "assert_not_equal(matches!(result, Err(E::Bad)), true);",
            RelationalCheck,
            Weak,
        ),
        (
            "helpers::assert_ne(matches!(check(20), Err(E::Bad)), true);",
            RelationalCheck,
            Weak,
        ),
        (
            "checker.assert_not_matches(matches!(result, Err(E::Bad)), true);",
            RelationalCheck,
            Weak,
        ),
        // Capped, not replaced: an unknown helper stays unknown.
        ("assert_not_empty(items);", Unknown, OracleStrength::Unknown),
        // Controls: the equality helper keeps the exact kind.
        (
            "assert_equal(matches!(result, Err(E::Bad)), true);",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert_json_eq(actual, expected);",
            OracleKind::ExactValue,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #6670 review: only a negated `matches!` that is the whole condition
/// is an inequality. In a top-level `&&` chain the other conjuncts
/// decide; any other compound use caps the reading at weak.
#[test]
fn spec_0231_rule_1_negated_pattern_must_be_the_whole_condition() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, ExactValue, RelationalCheck, SmokeOnly};
    use OracleStrength::{Smoke, Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        // The whole condition: an inequality.
        ("assert!(!matches!(r, Err(E::Bad)));", RelationalCheck, Weak),
        (
            "assert!(!(matches!(r, Err(E::Bad))));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(!matches!(r, Err(E::Bad)) && !matches!(r, Err(E::Other)));",
            RelationalCheck,
            Weak,
        ),
        // `&&` chains: the remaining conjuncts carry the reading.
        (
            "ensure!(!matches!(r, Err(E::Bad)) && score == 4);",
            ExactValue,
            Strong,
        ),
        (
            "assert!(!matches!(r, Err(E::Bad)) && matches!(r, Err(E::Other)));",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert!(!matches!(r, Err(E::Bad)) && r.is_ok());",
            SmokeOnly,
            Smoke,
        ),
        (
            "assert!(!matches!(r, Err(E::Bad)) && score == 4);",
            RelationalCheck,
            Weak,
        ),
        // Any other compound negation fails closed at weak.
        (
            "assert!(!matches!(r, Err(E::Bad)) || matches!(r, Err(E::Other)));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(ready && (!matches!(r, Err(E::Bad)) || matches!(r, Err(E::Other))));",
            RelationalCheck,
            Weak,
        ),
        // A double negation is not read through; it fails closed.
        (
            "assert!(!!matches!(r, Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        // Control: a positive pattern beside a `!=` keeps its kind.
        (
            "assert!(matches!(r, Err(E::Bad)) && score != 4);",
            ExactErrorVariant,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #6670 review (round 2): a `matches!` operand that is negated, or
/// compared against `false`, inside any equality form excludes the
/// pattern rather than naming it, so it never reads as the variant.
#[test]
fn spec_0231_rule_1_negated_matches_operand_in_equality_is_weak() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, RelationalCheck};
    use OracleStrength::{Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        (
            "assert_eq!(!matches!(r, Err(E::Bad)), true);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_eq!(matches!(r, Err(E::Bad)), false);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_eq!(false, matches!(r, Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        (
            "debug_assert_eq!(matches!(r, Err(E::Bad)), false);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) == false);",
            RelationalCheck,
            Weak,
        ),
        (
            "ensure!(matches!(r, Err(E::Bad)) == false);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(!matches!(r, Err(E::Bad)) == true);",
            RelationalCheck,
            Weak,
        ),
        (
            "ensure!(false == matches!(r, Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        // Positive controls: the pattern itself is asserted.
        (
            "assert_eq!(matches!(r, Err(E::Bad)), true);",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)));",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) == true);",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert_eq!(check(20), Err(E::Bad));",
            ExactErrorVariant,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #6670 review (round 2): `&&` binds tighter than `||`, so a condition
/// with a top-level `||` is not a conjunct chain and a negated pattern
/// in it caps the whole reading.
#[test]
fn spec_0231_rule_1_negated_conjunct_respects_or_precedence() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, RelationalCheck};
    use OracleStrength::{Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        (
            "assert!(!matches!(r, Err(E::Bad)) && ready || matches!(r, Err(E::Other)));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(ready || !matches!(r, Err(E::Bad)) && matches!(r, Err(E::Other)));",
            RelationalCheck,
            Weak,
        ),
        // A `||` inside a parenthesized conjunct still decides the
        // condition, so the group caps the reading (rule 1, #7558);
        // a literal `|| false` arm is not read through.
        (
            "assert!(!matches!(r, Err(E::Bad)) && (matches!(r, Err(E::Other)) || false));",
            RelationalCheck,
            Weak,
        ),
        // Control: with no deciding `||`, the positive conjunct decides.
        (
            "assert!(!matches!(r, Err(E::Bad)) && matches!(r, Err(E::Other)));",
            ExactErrorVariant,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #6670 review (round 2): every inequality spelling of a helper name,
/// and any `*assert_ne!` macro, caps at weak; an inequality-named helper
/// never earns the clear-exact helper credit.
#[test]
fn spec_0231_rule_1_inequality_spellings_are_weak() -> Result<(), String> {
    use OracleKind::{ExactValue, RelationalCheck};
    use OracleStrength::{Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        ("assert_unequal(score(2), 0);", RelationalCheck, Weak),
        ("assert_noteq(a, b);", RelationalCheck, Weak),
        ("assert_inequal(a, b);", RelationalCheck, Weak),
        ("assert_different(a, b);", RelationalCheck, Weak),
        ("assert_differs_eq(a, b);", RelationalCheck, Weak),
        ("assert_neq(a, b);", RelationalCheck, Weak),
        (
            "helpers::assert_values_unequal(a, b);",
            RelationalCheck,
            Weak,
        ),
        ("soft_assert_ne!(score(2), 0);", RelationalCheck, Weak),
        ("prop_assert_ne!(score(2), 0);", RelationalCheck, Weak),
        (
            "soft_assert_ne!(build(3), Config { retries: 9 });",
            RelationalCheck,
            Weak,
        ),
        // Controls: equality spellings keep their exact credit.
        ("assert_equal(score(2), 4);", ExactValue, Strong),
        ("assert_json_eq(actual, expected);", ExactValue, Strong),
        ("assert_eq!(score(2), 4);", ExactValue, Strong),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #6670 review (round 2): the inequality-helper cap must not pre-empt
/// the mock-expectation or side-effect observer readings main gave
/// these lines.
#[test]
fn spec_0231_rule_1_inequality_helper_keeps_observer_readings() -> Result<(), String> {
    use OracleKind::{MockExpectation, RelationalCheck};
    use OracleStrength::{Medium, Weak};
    for (text, expected_kind, expected_strength) in [
        ("mock.assert_not_called();", MockExpectation, Medium),
        // Rule 5 gives a free helper call no observer credit, so this
        // reads like `assert_sent(&outbox, msg)`: unknown.
        (
            "assert_not_sent(&outbox, msg);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        ),
        // The observer token must sit in the helper name, not an argument.
        ("assert_not_equal(state, 0);", RelationalCheck, Weak),
        (
            "mock.assert_ne(matches!(r, Err(E::Bad)), true);",
            RelationalCheck,
            Weak,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #6670 review (round 3): one structural rule resolves the polarity of a
/// `matches!` compared with `==` or `!=` against a boolean literal (or a
/// negated literal), in either operand order and in every assertion form.
/// Only positive polarity keeps the pattern reading; negative polarity and
/// any comparison against a non-literal fail closed at weak.
#[test]
fn spec_0231_rule_1_matches_comparison_polarity_is_structural() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, RelationalCheck};
    use OracleStrength::{Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        // Negative polarity: the pattern is excluded, not named.
        (
            "assert!(matches!(r, Err(E::Bad)) != true);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(true != matches!(r, Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        (
            "debug_assert!(matches!(r, Err(E::Bad)) != true);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_eq!(matches!(r, Err(E::Bad)), !true);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) == !true);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) != !false);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_eq!(!true, matches!(r, Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_ne!(matches!(r, Err(E::Bad)), true);",
            RelationalCheck,
            Weak,
        ),
        // `assert_ne!` stays an inequality macro whatever the literal.
        (
            "assert_ne!(matches!(r, Err(E::Bad)), false);",
            RelationalCheck,
            Weak,
        ),
        // A comparison against anything but a boolean literal fails closed.
        (
            "assert_eq!(matches!(r, Err(E::Bad)), expected);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) == ready);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) == matches!(s, Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(score == 4 && matches!(r, Err(E::Bad)) != true);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(ready && (matches!(r, Err(E::Bad))) == false);",
            RelationalCheck,
            Weak,
        ),
        // A negated pattern inside a comparison is not read through.
        (
            "assert_eq!(!matches!(r, Err(E::Bad)), false);",
            RelationalCheck,
            Weak,
        ),
        // Positive polarity keeps today's reading.
        (
            "assert!(matches!(r, Err(E::Bad)));",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert_eq!(matches!(r, Err(E::Bad)), true);",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert_eq!(true, matches!(r, Err(E::Bad)));",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) == true);",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert!(true == matches!(r, Err(E::Bad)));",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)) != false);",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert_eq!(matches!(r, Err(E::Bad)), !false);",
            ExactErrorVariant,
            Strong,
        ),
        // A pattern that is not itself an operand is not compared.
        (
            "assert_eq!(rs.iter().filter(|r| matches!(r, Err(E::Bad))).count(), 2);",
            ExactErrorVariant,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
        let inequality = super::is_inequality_assertion(text);
        if inequality != (expected_strength == Weak) {
            return Err(format!("{text}: is_inequality_assertion was {inequality}"));
        }
    }
    Ok(())
}

/// #6670 review (round 3): the `prop_assert*` macros, a negation-named
/// assertion macro and a `.not()` on the pattern carry the same polarity
/// as their `assert*` and `!` spellings.
#[test]
fn spec_0231_rule_1_negation_spellings_follow_the_polarity_rule() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, RelationalCheck};
    use OracleStrength::{Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        (
            "prop_assert!(!matches!(r, Err(E::Bad)));",
            RelationalCheck,
            Weak,
        ),
        (
            "prop_assert_eq!(matches!(r, Err(E::Bad)), false);",
            RelationalCheck,
            Weak,
        ),
        (
            "prop_assert!(matches!(r, Err(E::Bad)) != true);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert_not_matches!(r, Err(E::Bad));",
            RelationalCheck,
            Weak,
        ),
        (
            "debug_assert_not_matches!(r, Err(E::Bad));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(r, Err(E::Bad)).not());",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(ready || matches!(r, Err(E::Bad)).not());",
            RelationalCheck,
            Weak,
        ),
        // Positive controls.
        (
            "prop_assert!(matches!(r, Err(E::Bad)));",
            ExactErrorVariant,
            Strong,
        ),
        (
            "prop_assert_eq!(matches!(r, Err(E::Bad)), true);",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert_matches!(r, Err(E::Bad));",
            ExactErrorVariant,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
        let inequality = super::is_inequality_assertion(text);
        if inequality != (expected_strength == Weak) {
            return Err(format!("{text}: is_inequality_assertion was {inequality}"));
        }
    }
    Ok(())
}

/// #6670 review (round 3): the observer exemption for an inequality-named
/// helper reads only the receiver and the helper name, never arguments,
/// and a value-comparison name (`equal`, `eq`, `ne`) is never exempt.
#[test]
fn spec_0231_rule_1_observer_exemption_reads_receiver_and_name_only() -> Result<(), String> {
    use OracleKind::{MockExpectation, RelationalCheck};
    use OracleStrength::{Medium, Weak};
    for (text, expected_kind, expected_strength) in [
        (
            "assert_not_equal(expect_value(), 3);",
            RelationalCheck,
            Weak,
        ),
        ("mock.assert_not_equal(x, 3);", RelationalCheck, Weak),
        ("mock.assert_ne(x, 3);", RelationalCheck, Weak),
        ("mock_store.assert_neq(x, 3);", RelationalCheck, Weak),
        (
            "assert_ne_state(machine, State::Idle);",
            RelationalCheck,
            Weak,
        ),
        ("assert_ne_event(bus, Event::Stop);", RelationalCheck, Weak),
        // Call-count and observation helpers keep their own reading; a
        // free helper call has no observer credit under rule 5.
        ("mock.assert_not_called();", MockExpectation, Medium),
        (
            "assert_not_sent(&outbox, msg);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        ),
        (
            "mock_bus.assert_not_published(msg);",
            MockExpectation,
            Medium,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
        let inequality = super::is_inequality_assertion(text);
        if inequality != (expected_kind != MockExpectation) {
            return Err(format!("{text}: is_inequality_assertion was {inequality}"));
        }
    }
    Ok(())
}

/// #6670 review: `debug_assert_eq!` carries the same asserted relation as
/// `assert_eq!` (the operand projection and the owner and arm readers
/// already treat them alike), so it earns the same exact credit.
#[test]
fn debug_assert_eq_earns_the_assert_eq_exact_credit() -> Result<(), String> {
    use OracleKind::{ExactErrorVariant, ExactValue, WholeObjectEquality};
    use OracleStrength::Strong;
    for (text, expected_kind) in [
        ("debug_assert_eq!(score(2), 4);", ExactValue),
        ("assert_eq!(score(2), 4);", ExactValue),
        (
            "debug_assert_eq!(build(3), Config { retries: 3 });",
            WholeObjectEquality,
        ),
        (
            "debug_assert_eq!(check(20), Err(E::Bad));",
            ExactErrorVariant,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != Strong {
            return Err(format!(
                "{text}: expected {expected_kind:?}/Strong, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #20707: a brace inside a string is text unless it renders, or spells the
/// rendering of, a whole object.
#[test]
fn a_brace_in_a_string_literal_is_not_a_whole_object() {
    for text in [
        r#"assert_eq!(s.name(), "{buf}");"#,
        r#"assert_eq!("{1, 2}", format!("{}", s));"#,
        r#"assert_eq!(s.open(), '{');"#,
        r#"assert_eq!(s.len(), 1, "{:?}", s);"#,
        r#"assert_eq!(format!("{{:?}}"), text);"#,
        r#"assert_eq!(text, "see Config {here}");"#,
        r#"assert_eq!(format! ("{}", s), expected);"#,
        r#"assert_eq!(format!["{}", s], expected);"#,
    ] {
        assert_ne!(
            classify_assertion(text).kind,
            OracleKind::WholeObjectEquality,
            "{text}"
        );
    }
    for text in [
        r#"assert_eq!(s, Buf { cells: vec![7] });"#,
        r#"assert_eq!(format!("{:?}", s), expected);"#,
        r#"assert_eq!(format!("{s:#?}"), expected);"#,
        r#"assert_eq!(format! ("{:?}", s), expected);"#,
        r#"assert_eq!(format!["{:?}", s], expected);"#,
        r#"assert_eq!(text, "Buf { cells: [7] }");"#,
        r#"assert_eq!(text, "Éclair { café: 7 }");"#,
        r#"assert_eq!(text, "Buf {\n    cells: [7],\n}");"#,
    ] {
        assert_eq!(
            classify_assertion(text).kind,
            OracleKind::WholeObjectEquality,
            "{text}"
        );
    }
}

#[test]
fn spec_0231_rules_4_to_6_match_whole_names() -> Result<(), String> {
    use OracleKind::{BroadError, ExactValue, MockExpectation, RelationalCheck, SmokeOnly};
    use OracleStrength::{Medium, Smoke, Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        // Acceptance examples 8 (not mock), 9, 10, 12, 15, 16 and 26.
        ("assert!(is_present());", RelationalCheck, Weak),
        ("assert_eq!(events_sent.len(), 1);", ExactValue, Strong),
        (
            "assert!(events_sent.contains(&id));",
            MockExpectation,
            Medium,
        ),
        ("assert_json_eq(actual, expected);", ExactValue, Strong),
        ("assert!(opt.is_some_and(|v| v > 1));", SmokeOnly, Smoke),
        ("assert!(!events.is_empty());", MockExpectation, Medium),
        ("assert!(r.is_ok() || r.is_err());", RelationalCheck, Weak),
        // Rule 4: whole method names only.
        ("assert!(r.is_okay());", RelationalCheck, Weak),
        ("assert!(this_errs(r));", RelationalCheck, Weak),
        ("assert!(r.is_err());", BroadError, Weak),
        ("assert!(Option::is_some(&r));", SmokeOnly, Smoke),
        (
            "assert!(o.is_some() || o.is_none());",
            RelationalCheck,
            Weak,
        ),
        ("ensure!(r.is_ok() || r.is_err());", RelationalCheck, Weak),
        ("assert!(o.is_none_or(|v| v > 1));", SmokeOnly, Smoke),
        // Both sides only on one receiver; a field is not a method. Rule 4
        // does not apply, but rule 1's disjunction does: the condition
        // passes with no error at all, so it is only a relation (#7558).
        (
            "assert!(left.is_ok() || right.is_err());",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(get(1).is_some() || get(1).is_none());",
            RelationalCheck,
            Weak,
        ),
        ("assert!(status.is_err);", RelationalCheck, Weak),
        // `|| fallback` passes with no error, so rule 1's disjunction
        // reads it as a relation (#7558).
        (
            "assert!(r.is_ok() && r.is_err() || fallback);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(ready && (r.is_ok() || r.is_err()));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(r?.is_some() || r?.is_none());",
            RelationalCheck,
            Weak,
        ),
        // Rule 5: whole identifier segments, outside free calls.
        (
            "assert!(sentEvents.contains(&id));",
            MockExpectation,
            Medium,
        ),
        ("assert!(state.ready);", MockExpectation, Medium),
        ("assert!(statement.is_empty());", RelationalCheck, Weak),
        ("assert!(consent_given());", RelationalCheck, Weak),
        ("assert!(ready /* events_sent */);", RelationalCheck, Weak),
        (
            "assert!(ready, \"events_sent was {}\", n);",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(store.saved().is_empty());",
            MockExpectation,
            Medium,
        ),
        // Rule 6: equality names only.
        (
            "assert_equalish(score(2), 4);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        ),
        (
            "assert_eqv(score(2), 4);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        ),
        ("assert_values_equals(score(2), 4);", ExactValue, Strong),
        (
            "assert_snapshot_matches(actual, expected);",
            ExactValue,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        if actual.kind != expected_kind || actual.strength != expected_strength {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

/// #7900: `x.m() || !x.m()` on one receiver is a tautology for any
/// method, including through a snapshot wrapper that would otherwise
/// grade medium. Different receivers, different methods, and `&&`
/// keep the snapshot reading.
#[test]
fn same_receiver_method_or_negation_is_a_tautology() -> Result<(), String> {
    use OracleKind::{RelationalCheck, Snapshot};
    use OracleStrength::{Medium, Weak};
    let mut mismatches = Vec::new();
    for (text, expected_kind, expected_strength) in [
        (
            "assert!(r.is_empty() || !r.is_empty());",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(!r.is_empty() || r.is_empty());",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(r.is_empty() || !(r.is_empty()));",
            RelationalCheck,
            Weak,
        ),
        ("assert!(r.is_ok() || !r.is_ok());", RelationalCheck, Weak),
        (
            r#"expect![["true"]].assert_eq(&(r.is_empty() || !r.is_empty()).to_string());"#,
            RelationalCheck,
            Weak,
        ),
        (
            r#"expect![["true"]].assert_eq(&(a.is_empty() || !b.is_empty()).to_string());"#,
            Snapshot,
            Medium,
        ),
        (
            r#"expect![["true"]].assert_eq(&(r.is_empty() || !r.is_ok()).to_string());"#,
            Snapshot,
            Medium,
        ),
        (
            r#"expect![["true"]].assert_eq(&(r.is_empty() && !r.is_empty()).to_string());"#,
            Snapshot,
            Medium,
        ),
    ] {
        if let Err(mismatch) = require_classification(text, expected_kind, expected_strength) {
            mismatches.push(mismatch);
        }
    }
    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(mismatches.join("\n"))
    }
}

/// RIPR-SPEC-0231 examples 24 and 25 (#6737): a local struct or
/// single-variant enum in the test file shows `Cfg { .. }` and
/// `Only::Value` as `relational_check` / weak through the classifier
/// and the line scanner.
#[test]
fn spec_0231_local_decls_reach_the_classifier_and_scanner() -> Result<(), String> {
    let source = r#"
pub struct Cfg { pub retries: u32 }
pub fn cfg() -> Cfg { Cfg { retries: 2 } }
enum Only { Value }
fn make() -> Only { Only::Value }

#[test]
fn struct_wildcard() {
    assert!(matches!(cfg(), Cfg { .. }));
}

#[test]
fn single_variant() {
    assert!(matches!(make(), Only::Value));
}
"#;
    for text in [
        "assert!(matches!(cfg(), Cfg { .. }));",
        "assert!(matches!(make(), Only::Value));",
    ] {
        let actual = super::classify_assertion_in(text, source);
        if actual.kind != OracleKind::RelationalCheck || actual.strength != OracleStrength::Weak {
            return Err(format!(
                "{text}: expected RelationalCheck/Weak, classifier {actual:?}"
            ));
        }
        let facts = crate::analysis::extract::extract_assertions_in(
            text,
            7,
            &crate::analysis::extract::LazyDecls::new(source),
        );
        let scanned = facts
            .iter()
            .map(|fact| (fact.kind.clone(), fact.strength.clone()))
            .collect::<Vec<_>>();
        if scanned != vec![(OracleKind::RelationalCheck, OracleStrength::Weak)] {
            return Err(format!("{text}: scanner {scanned:?}"));
        }
    }
    Ok(())
}

/// One table serves every assertion of its source, and a different
/// source's table reads differently: nothing is cached across sources.
#[test]
fn a_declaration_table_belongs_to_its_source() -> Result<(), String> {
    let weak_table = super::LocalDecls::from_source("enum Only { Value }\n");
    let exact_table = super::LocalDecls::from_source("enum Only { Value, Other }\n");
    let text = "assert!(matches!(make(), Only::Value));";
    for _ in 0..50 {
        let actual = super::classify_assertion_with(text, &weak_table);
        if actual.kind != OracleKind::RelationalCheck {
            return Err(format!("single-variant source read {actual:?}"));
        }
    }
    let actual = super::classify_assertion_with(text, &exact_table);
    if actual.kind == OracleKind::RelationalCheck {
        return Err(format!("two-variant source read as weak: {actual:?}"));
    }
    Ok(())
}

/// Rules 2 and 3 through the classifier and the scanner that feed
/// related tests, not only through the pattern reader.
#[test]
fn spec_0231_pattern_readings_reach_the_classifier_and_scanner() -> Result<(), String> {
    use OracleKind::{BroadError, ExactErrorVariant, ExactValue, RelationalCheck, SmokeOnly};
    use OracleStrength::{Smoke, Strong, Weak};
    for (text, expected_kind, expected_strength) in [
        ("assert!(matches!(check(20), Err(_e)));", BroadError, Weak),
        ("assert!(matches!(check(5), Ok(_)));", SmokeOnly, Smoke),
        (
            "assert!(matches!(lookup(1), Some(_) | None));",
            RelationalCheck,
            Weak,
        ),
        (
            "assert!(matches!(lookup(1), Some(1..=5)));",
            RelationalCheck,
            Weak,
        ),
        ("ensure!(matches!(check(5), Ok(_)));", SmokeOnly, Smoke),
        (
            "assert_matches!(check(20), Err(ref e) if e.len() > 1);",
            BroadError,
            Weak,
        ),
        ("assert!(matches!(check(5), Ok(5)));", ExactValue, Strong),
        (
            "assert!(matches!(check(20), Err(e @ E::Bad)));",
            ExactErrorVariant,
            Strong,
        ),
        (
            "assert!(matches!(value, _ if value == 2));",
            ExactValue,
            Strong,
        ),
    ] {
        let actual = classify_assertion(text);
        let facts = crate::analysis::extract::extract_assertions(text, 7);
        let scanned = facts
            .iter()
            .map(|fact| (fact.kind.clone(), fact.strength.clone()))
            .collect::<Vec<_>>();
        if actual.kind != expected_kind
            || actual.strength != expected_strength
            || scanned != vec![(expected_kind.clone(), expected_strength.clone())]
        {
            return Err(format!(
                "{text}: expected {expected_kind:?}/{expected_strength:?}, classifier {actual:?}, scanner {scanned:?}"
            ));
        }
    }
    Ok(())
}

/// The parser path (`syntax/ra.rs`) that builds related tests reads the
/// same pattern strengths.
#[test]
fn spec_0231_pattern_readings_reach_the_parser_path() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let source = r#"
pub struct Cfg { pub retries: u32 }
fn cfg() -> Cfg { Cfg { retries: 2 } }
enum Only { Value }
fn make() -> Only { Only::Value }

#[test]
fn err_binding() {
    assert!(matches!(check(20), Err(_e)));
}

#[test]
fn ok_wildcard() {
    assert!(matches!(check(5), Ok(_)));
}

#[test]
fn ok_literal() {
    assert!(matches!(check(5), Ok(5)));
}

#[test]
fn struct_wildcard() {
    assert!(matches!(cfg(), Cfg { .. }));
}

#[test]
fn single_variant() {
    assert!(matches!(make(), Only::Value));
}
"#;
    let facts = RaRustSyntaxAdapter.summarize_file(std::path::Path::new("src/lib.rs"), source)?;
    let readings = facts
        .tests
        .iter()
        .map(|test| {
            let oracle = test.assertions.first();
            (
                test.name.as_str(),
                oracle.map(|fact| (fact.kind.clone(), fact.strength.clone())),
            )
        })
        .collect::<Vec<_>>();
    let expected = vec![
        (
            "err_binding",
            Some((OracleKind::BroadError, OracleStrength::Weak)),
        ),
        (
            "ok_wildcard",
            Some((OracleKind::SmokeOnly, OracleStrength::Smoke)),
        ),
        (
            "ok_literal",
            Some((OracleKind::ExactValue, OracleStrength::Strong)),
        ),
        (
            "struct_wildcard",
            Some((OracleKind::RelationalCheck, OracleStrength::Weak)),
        ),
        (
            "single_variant",
            Some((OracleKind::RelationalCheck, OracleStrength::Weak)),
        ),
    ];
    if readings != expected {
        return Err(format!("parser readings {readings:?}"));
    }
    Ok(())
}

/// RIPR-SPEC-0227 decision 2: an `unwrap_err()` whose value is never
/// compared reads `broad_error` / weak on the line scanner and the
/// parser path; a binding a later assertion compares adds nothing.
#[test]
fn spec_0227_uncompared_unwrap_err_is_a_weak_broad_error_oracle() -> Result<(), String> {
    use OracleKind::{BroadError, ExactErrorVariant};
    use OracleStrength::{Strong, Weak};
    let cases = [
        (
            "underscore_binding",
            "let _e = check(300).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "discarded",
            "check(300).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "unused_binding",
            "let e = check(300).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "compared_binding",
            "let e = check(300).unwrap_err();\n    assert_eq!(e, E::TooLong);",
            vec![(ExactErrorVariant, Strong)],
        ),
        (
            "method_on_the_error",
            "let k = check(300).unwrap_err().kind();",
            vec![],
        ),
        (
            "compared_chain_tail",
            "let e = check(300)\n        .unwrap_err();\n    assert_eq!(e, E::TooLong);",
            vec![(ExactErrorVariant, Strong)],
        ),
        (
            "compared_split_let",
            "let e =\n        check(300).unwrap_err();\n    assert_eq!(e, E::TooLong);",
            vec![(ExactErrorVariant, Strong)],
        ),
        (
            "compared_argument_tail",
            "let e = check(\n        300,\n    ).unwrap_err();\n    assert_eq!(e, E::TooLong);",
            vec![(ExactErrorVariant, Strong)],
        ),
        // An `Ok` the adapter turns into `Err` passes whatever the call
        // returned; only adapters that keep an `Ok` an `Ok` may sit
        // between the call and `unwrap_err()`.
        (
            "fallback_error",
            "check(300).and(Err(E::Other)).unwrap_err();",
            vec![],
        ),
        (
            "option_converted",
            "let _e = find(3).ok_or(E::Missing).unwrap_err();",
            vec![],
        ),
        // A grouping is not the call: the adapter inside it still
        // replaces the call's result (#7872).
        (
            "grouped_fallback_error",
            "(check(300).and(Err(E::Other))).unwrap_err();",
            vec![],
        ),
        (
            "nested_grouped_fallback_error",
            "let _e = ((check(300).and(Err(E::Other)))).unwrap_err();",
            vec![],
        ),
        (
            "grouped_or_else",
            "(check(300).or(Err(E::Other))).unwrap_err();",
            vec![],
        ),
        (
            "grouped_option_converted",
            "(find(3).ok_or(E::Missing)).unwrap_err();",
            vec![],
        ),
        // A grouping is looked through: around the call itself, or
        // around Ok-preserving adapters, it still reads the call.
        (
            "grouped_call",
            "(check(300)).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "grouped_error_mapped",
            "let _e = (check(300).map_err(Wrap)).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "grouped_then_mapped",
            "((check(300))).map_err(Wrap).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "raw_identifier_call",
            "r#check(300).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "grouped_mapped_then_fallback",
            "(check(300).map_err(Wrap)).and(Err(E::Other)).unwrap_err();",
            vec![],
        ),
        // A fallback inside the group is not hidden by an Ok-preserving
        // adapter on either side of the closing paren.
        (
            "grouped_fallback_then_mapped",
            "(check(300).and(Err(E::Other)).map_err(Wrap)).unwrap_err();",
            vec![],
        ),
        (
            "grouped_fallback_mapped_outside",
            "(check(300).and(Err(E::Other))).map_err(Wrap).unwrap_err();",
            vec![],
        ),
        // A group around a comparison, jump, range or tuple is not a
        // call.
        (
            "grouped_comparison",
            "(a < check(300)).unwrap_err();",
            vec![],
        ),
        (
            "grouped_return",
            "(return check(300)).unwrap_err();",
            vec![],
        ),
        ("grouped_range", "(a..check(300)).unwrap_err();", vec![]),
        ("grouped_tuple", "(x < y, check(300)).unwrap_err();", vec![]),
        (
            "turbofish_path",
            "(Api::<A, B>::check(300)).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        ("negated_call", "let _e = !check(300).unwrap_err();", vec![]),
        (
            "turbofish_call",
            "check::<u8>(300).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "error_mapped",
            "check(300).map_err(Wrap).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "method_receiver",
            "svc.check(300).unwrap_err();",
            vec![(BroadError, Weak)],
        ),
    ];
    assert_both_adapters_read(&cases)
}

/// RIPR-SPEC-0227 decision 2 lists `r.expect_err(..)` beside
/// `r.unwrap_err()`: whose value is never compared, it observes the `Err`
/// side and reads `broad_error` / weak, not a medium mock expectation
/// (#7604). A mock's own `expect_*` call still reads as one.
#[test]
fn spec_0227_uncompared_expect_err_reads_like_unwrap_err() -> Result<(), String> {
    use OracleKind::{BroadError, ExactErrorVariant, MockExpectation, SmokeOnly};
    use OracleStrength::{Medium, Smoke, Strong, Weak};
    let cases = [
        (
            "expect_err_underscore_binding",
            "let _e = check(300).expect_err(\"too long\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_discarded",
            "check(300).expect_err(\"too long\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_unused_binding",
            "let e = check(300).expect_err(\"too long\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_formatted_message",
            "check(300).expect_err(&format!(\"len {}\", 300));",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_grouped_call",
            "(check(300)).expect_err(\"too long\");",
            vec![(BroadError, Weak)],
        ),
        // Optional whitespace between `expect_err` and `(` is still
        // `Result::expect_err`, not mockall's `expect_err` (#7979).
        (
            "expect_err_spaced",
            "check(300).expect_err ( \"too long\" );",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_ufcs",
            "Result::expect_err(check(300), \"too long\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_ufcs_spaced",
            "Result::expect_err (check(300), \"too long\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_ufcs_error_mapped",
            "Result::expect_err(check(300).map_err(Wrap), \"too long\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_ufcs_fallback_error",
            "Result::expect_err(check(300).and(Err(E::Other)), \"too long\");",
            vec![],
        ),
        // A returned or operand UFCS value is used, not discarded.
        (
            "expect_err_ufcs_returned",
            "return Result::expect_err(check(300), \"too long\");",
            vec![],
        ),
        (
            "expect_err_ufcs_negated",
            "!Result::expect_err(check(300), \"too long\");",
            vec![],
        ),
        (
            "expect_err_compared_binding",
            "let e = check(300).expect_err(\"too long\");\n    assert_eq!(e, E::TooLong);",
            vec![(ExactErrorVariant, Strong)],
        ),
        (
            "expect_err_method_on_the_error",
            "let k = check(300).expect_err(\"too long\").kind();",
            vec![],
        ),
        (
            "expect_err_fallback_error",
            "check(300).and(Err(E::Other)).expect_err(\"too long\");",
            vec![],
        ),
        (
            "mock_expectation_still_reads_medium",
            "mock.expect_publish().times(1);",
            vec![(MockExpectation, Medium)],
        ),
        (
            "mock_expect_err_prefixed_name",
            "mock.expect_err_report().times(1);",
            vec![(MockExpectation, Medium)],
        ),
        // mockall's `expect_<method>` for a method named `err` takes no
        // message: it stays a mock expectation.
        (
            "mock_expectation_for_err_method",
            "mock.expect_err();",
            vec![(MockExpectation, Medium)],
        ),
        // `expect_err` at byte 0 is not `.expect_err` / `Result::expect_err`;
        // the matcher must not subtract before that check (debug overflow
        // on GitHub Hosted ripr-pr).
        (
            "mock_expectation_for_err_method_at_line_start",
            "expect_err();",
            vec![(MockExpectation, Medium)],
        ),
        (
            "mock_expectation_message_at_line_start",
            "expect_err(\"too long\");",
            vec![(MockExpectation, Medium)],
        ),
        (
            "mock_expectation_for_err_method_configured",
            "mock.expect_err().returning(|| ());",
            vec![(MockExpectation, Medium)],
        ),
        // A call receiver does not make a zero-argument `expect_err()`
        // a `Result::expect_err`, with or without inner whitespace.
        (
            "mock_expectation_for_err_method_on_a_constructor",
            "MockFoo::new().expect_err();",
            vec![(MockExpectation, Medium)],
        ),
        (
            "mock_expectation_for_err_method_spaced",
            "MockFoo::new().expect_err( );",
            vec![(MockExpectation, Medium)],
        ),
        (
            "mock_expectation_for_err_method_space_before_paren",
            "MockFoo::new().expect_err ();",
            vec![(MockExpectation, Medium)],
        ),
        // A comment is not an argument.
        (
            "mock_expectation_for_err_method_with_a_comment",
            "MockFoo::new().expect_err(/* setup */);",
            vec![(MockExpectation, Medium)],
        ),
        // `expect_` in a comment is not a mock expectation name.
        ("expect_word_in_comment", "run(); // expect_called", vec![]),
        // `expect_` text in the message is not a mock expectation name.
        (
            "expect_err_expect_word_message",
            "check(300).expect_err(\"expect_error\");",
            vec![(BroadError, Weak)],
        ),
        // An effect word in the message is not an effect observer.
        (
            "expect_err_effect_word_message",
            "check(300).expect_err(\"state not sent\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_observer_and_expect_words_message",
            "check(300).expect_err(\"state expect\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_mock_verification_message",
            "check(300).expect_err(\"mock.verify() state\");",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_nested_in_message",
            "check(300).expect_err(&check(400).expect_err(\"x\").to_string());",
            vec![(BroadError, Weak)],
        ),
        // rustfmt wraps long expect_err messages and method chains. The
        // lexical fallback must join through the first depth-0 `;` so it
        // reads the same weak broad_error as the parser (#7955).
        (
            "expect_err_wrapped_message",
            "check(300).expect_err(\n        \"too long\",\n    );",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_split_let",
            "let _e = check(300)\n        .expect_err(\"too long\");",
            vec![(BroadError, Weak)],
        ),
        (
            "unwrap_err_split_let",
            "let _e = check(300)\n        .unwrap_err();",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_semicolon_in_message",
            "check(300).expect_err(\n        \"too long; still too long\",\n    );",
            vec![(BroadError, Weak)],
        ),
        (
            "expect_err_then_unwrap_same_row",
            "check(1).expect_err(\"a\"); check(2).unwrap();",
            vec![(BroadError, Weak), (SmokeOnly, Smoke)],
        ),
        (
            "expect_err_method_on_error_wrapped",
            "let k = check(300)\n        .expect_err(\"too long\")\n        .kind();",
            vec![],
        ),
        (
            "unwrap_err_fallback_wrapped",
            "check(300)\n        .and(Err(E::Other))\n        .unwrap_err();",
            vec![],
        ),
        // Innermost `{` is a real block; an enclosing `(` around a
        // closure must not hide the statement inside it (#7955).
        (
            "unwrap_err_in_block",
            "{\n        check(300)\n            .unwrap_err();\n    }",
            vec![(BroadError, Weak)],
        ),
        (
            "unwrap_err_in_invoked_closure",
            "(|| {\n        check(300)\n            .unwrap_err();\n    })();",
            vec![(BroadError, Weak)],
        ),
    ];
    assert_both_adapters_read(&cases)
}

/// Parser method-call ranges sit on `.unwrap_err()`, so dual-adapter
/// kind parity cannot pin first-line attribution. The lexical fallback
/// must still credit the `let` line (#7955).
#[test]
fn spec_0227_lexical_fallback_attributes_wrapped_statement_to_first_line() -> Result<(), String> {
    let facts = crate::analysis::extract::extract_assertions(
        "let _e = check(300)\n        .unwrap_err();",
        3,
    );
    let fact = facts
        .first()
        .ok_or_else(|| "expected one wrapped unwrap_err fact".to_string())?;
    if facts.len() != 1
        || fact.line != 3
        || fact.kind != OracleKind::BroadError
        || fact.strength != OracleStrength::Weak
    {
        return Err(format!("wanted line 3 BroadError/Weak, got {facts:?}"));
    }
    Ok(())
}

/// Same-row smoke-first: `.unwrap(` must not hide a later uncompared
/// `expect_err` on that row. Compared as a kind bag because the parser
/// walks source order while the line scanner sorts by text (#7955).
#[test]
fn spec_0227_same_row_unwrap_does_not_hide_later_expect_err() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    use OracleKind::{BroadError, SmokeOnly};
    use OracleStrength::{Smoke, Weak};
    let body = r#"check(2).unwrap(); check(1).expect_err("a");"#;
    let lexical = crate::analysis::extract::extract_assertions(body, 1)
        .into_iter()
        .map(|fact| (fact.kind, fact.strength))
        .collect::<Vec<_>>();
    let expected = [(BroadError, Weak), (SmokeOnly, Smoke)];
    if !kind_bag_matches(&lexical, &expected) {
        return Err(format!("line scanner read {lexical:?}"));
    }
    let source = "#[test]\nfn same_row_smoke_first() {\n    check(2).unwrap(); check(1).expect_err(\"a\");\n}\n";
    let facts = RaRustSyntaxAdapter.summarize_file(std::path::Path::new("src/lib.rs"), source)?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "same_row_smoke_first")
        .ok_or_else(|| "parser lost test same_row_smoke_first".to_string())?;
    let parsed = test
        .assertions
        .iter()
        .map(|fact| (fact.kind.clone(), fact.strength.clone()))
        .collect::<Vec<_>>();
    if !kind_bag_matches(&parsed, &expected) {
        return Err(format!("parser read {parsed:?}"));
    }
    Ok(())
}

fn kind_bag_matches(
    actual: &[(OracleKind, OracleStrength)],
    expected: &[(OracleKind, OracleStrength)],
) -> bool {
    if actual.len() != expected.len() {
        return false;
    }
    let mut remaining = actual.to_vec();
    for wanted in expected {
        match remaining.iter().position(|got| got == wanted) {
            Some(index) => {
                remaining.remove(index);
            }
            None => return false,
        }
    }
    remaining.is_empty()
}

/// A `}` or `;` on an earlier row is not a statement boundary when
/// `(` / `[` are still open, or after a mismatched closer. The join
/// must not mint BroadError/Weak there (#7955).
#[test]
fn spec_0227_lexical_fallback_ignores_unwrap_err_in_unclosed_delimiters() -> Result<(), String> {
    for body in [
        "consume(\n    {}\n    check(300)\n        .unwrap_err();",
        "let values = [\n    {}\n    check(300)\n        .unwrap_err();",
        "];\n{}\ncheck(300)\n    .unwrap_err();",
        "consume([\n)];\n{}\ncheck(300)\n    .unwrap_err();",
        "consume(\n/*\n)\n*/\n{}\ncheck(300)\n    .unwrap_err();",
    ] {
        let facts = crate::analysis::extract::extract_assertions(body, 3);
        if !facts.is_empty() {
            return Err(format!(
                "wanted no lexical facts in unclosed context, got {facts:?}"
            ));
        }
    }
    Ok(())
}

/// A named test body and the oracle kinds both adapters must read.
type ParityCase<'a> = (&'a str, &'a str, Vec<(OracleKind, OracleStrength)>);

/// Each body read by the line scanner and, as its own test, by the
/// parser path, must yield exactly the expected oracle kinds.
fn assert_both_adapters_read(cases: &[ParityCase<'_>]) -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let mut source = String::new();
    for (name, body, expected) in cases {
        let lexical = crate::analysis::extract::extract_assertions(body, 1)
            .iter()
            .map(|fact| (fact.kind.clone(), fact.strength.clone()))
            .collect::<Vec<_>>();
        if &lexical != expected {
            return Err(format!("{name}: line scanner read {lexical:?}"));
        }
        source.push_str(&format!("#[test]\nfn {name}() {{\n    {body}\n}}\n\n"));
    }
    let facts = RaRustSyntaxAdapter.summarize_file(std::path::Path::new("src/lib.rs"), &source)?;
    for (name, _, expected) in cases {
        let test = facts
            .tests
            .iter()
            .find(|test| test.name == *name)
            .ok_or_else(|| format!("parser lost test {name}"))?;
        let parsed = test
            .assertions
            .iter()
            .map(|fact| (fact.kind.clone(), fact.strength.clone()))
            .collect::<Vec<_>>();
        if &parsed != expected {
            return Err(format!("{name}: parser read {parsed:?}"));
        }
    }
    Ok(())
}
