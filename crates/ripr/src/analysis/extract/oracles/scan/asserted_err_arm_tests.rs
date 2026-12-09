#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::guarded_result_match_scan;
use crate::analysis::facts::OracleFact;
use crate::domain::{OracleKind, OracleStrength};

fn scan_one(arms: &str) -> Vec<OracleFact> {
    let body =
        format!("#[test]\nfn routes() {{\n    match withdraw(10, 20) {{\n{arms}\n    }}\n}}\n");
    guarded_result_match_scan(&body, 1).oracles
}

#[test]
fn diverging_ok_arm_and_assert_eq_err_arm_pin_the_variant() {
    let oracles = scan_one(
        "        Ok(left) => panic!(\"overdraw left {left}\"),\n        Err(e) => assert_eq!(e, PayError::Insufficient),",
    );
    assert_eq!(oracles.len(), 1, "{oracles:?}");
    assert_eq!(oracles[0].kind, OracleKind::GuardedResultMatch);
    assert_eq!(oracles[0].strength, OracleStrength::Strong);
    assert_eq!(
        oracles[0].text,
        "match withdraw(..) { Ok(..) => .., Err(..) => PayError::Insufficient }"
    );
}

#[test]
fn mirrored_operands_braced_bodies_and_matches_form_also_pin() {
    let mirrored = scan_one(
        "        Ok(_) => { unreachable!(); }\n        Err(error) => { assert_eq!(PayError::Limit, error, \"wrong error\"); }",
    );
    assert_eq!(mirrored.len(), 1, "{mirrored:?}");
    assert!(mirrored[0].text.ends_with("Err(..) => PayError::Limit }"));
    let matches_form = scan_one(
        "        Ok(v) => panic!(\"{v}\"),\n        Err(e) => assert!(matches!(e, PayError::Wrap(_))),",
    );
    assert_eq!(matches_form.len(), 1, "{matches_form:?}");
    assert!(
        matches_form[0]
            .text
            .ends_with("Err(..) => PayError::Wrap(_) }"),
        "{}",
        matches_form[0].text
    );
}

#[test]
fn quiet_or_guarded_ok_arms_never_pin() {
    for arms in [
        // A quiet Ok arm accepts success: the error is not required.
        "        Ok(_) => {}\n        Err(e) => assert_eq!(e, PayError::Insufficient),",
        // An Ok arm that asserts its payload does not diverge.
        "        Ok(left) => assert_eq!(left, 0),\n        Err(e) => assert_eq!(e, PayError::Insufficient),",
        // A guarded Ok arm is not the whole success side.
        "        Ok(left) if left > 0 => panic!(\"left\"),\n        Ok(_) => {}\n        Err(e) => assert_eq!(e, PayError::Insufficient),",
    ] {
        assert!(scan_one(arms).is_empty(), "must not pin: {arms}");
    }
}

#[test]
fn catch_all_guards_and_loose_err_bodies_never_pin() {
    for arms in [
        // A quiet catch-all swallows whatever it matches.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) => assert_eq!(e, PayError::Insufficient),\n        _ => {}",
        // A catch-all in place of the Ok arm.
        "        Err(e) => assert_eq!(e, PayError::Insufficient),\n        _ => {}",
        // A guarded Err arm.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) if flag => assert_eq!(e, PayError::Insufficient),",
        // The assertion compares another value.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) => assert_eq!(other, PayError::Insufficient),",
        // assert_ne! does not pin.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) => assert_ne!(e, PayError::Insufficient),",
        // A second statement in the Err arm.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) => { log(&e); assert_eq!(e, PayError::Insufficient); }",
        // matches! alternation and guards are not one exact variant.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) => assert!(matches!(e, PayError::Limit | PayError::Insufficient)),",
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) => assert!(matches!(e, PayError::Wrap(n) if n > 1)),",
        // A wildcard Err binding has nothing to compare.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(_) => assert_eq!(e, PayError::Insufficient),",
        // A payload variant compared by value is not a unit-variant pin.
        "        Ok(left) => panic!(\"{left}\"),\n        Err(e) => assert_eq!(e, PayError::Wrap(1)),",
    ] {
        assert!(scan_one(arms).is_empty(), "must not pin: {arms}");
    }
}
