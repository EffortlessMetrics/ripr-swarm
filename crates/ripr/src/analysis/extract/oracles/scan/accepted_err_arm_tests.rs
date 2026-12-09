#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::guarded_result_match_scan;
use crate::analysis::facts::OracleFact;
use crate::domain::{OracleKind, OracleStrength};

fn scan_one(arms: &str) -> Vec<OracleFact> {
    let body = format!(
        "#[test]\nfn overdraws() {{\n    match withdraw(&mut wallet, 20) {{\n{arms}\n    }}\n}}\n"
    );
    guarded_result_match_scan(&body, 1).oracles
}

#[test]
fn quiet_variant_arm_beside_loud_arms_pins_the_variant() {
    let oracles = scan_one(
        "        Ok(_) => panic!(\"overdraw succeeded\"),\n        Err(PayError::Insufficient) => {}\n        Err(other) => panic!(\"wrong error {other:?}\"),",
    );
    assert_eq!(oracles.len(), 1, "{oracles:?}");
    assert_eq!(oracles[0].kind, OracleKind::GuardedResultMatch);
    assert_eq!(oracles[0].strength, OracleStrength::Strong);
    assert_eq!(
        oracles[0].text,
        "match withdraw(..) { Ok(..) => .., Err(..) => PayError::Insufficient }"
    );
    assert_eq!(oracles[0].ok_value_observed, Some(false));
}

#[test]
fn arm_order_catch_all_and_braced_bodies_also_pin() {
    for arms in [
        // The accept arm first, a loud catch-all in place of `Err(other)`.
        "        Err(PayError::Insufficient) => {}\n        Ok(left) => { panic!(\"left {left}\"); }\n        _ => unreachable!(),",
        // No Ok arm: a loud catch-all routes success and other errors.
        "        Err(PayError::Insufficient) => {}\n        other => panic!(\"{other:?}\"),",
    ] {
        let oracles = scan_one(arms);
        assert_eq!(oracles.len(), 1, "must pin: {arms}");
        assert!(
            oracles[0].text.contains("=> PayError::Insufficient"),
            "{}",
            oracles[0].text
        );
    }
}

#[test]
fn a_second_quiet_arm_or_a_loose_accept_arm_never_pins() {
    for arms in [
        // A quiet Ok arm lets success pass.
        "        Ok(_) => {}\n        Err(PayError::Insufficient) => {}\n        Err(other) => panic!(\"{other:?}\"),",
        // A quiet second error lets the sibling variant pass.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        Err(PayError::Limit) => {}\n        Err(other) => panic!(\"{other:?}\"),",
        // A quiet catch-all swallows whatever reaches it.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        _ => {}",
        // A binding or wildcard accept arm names no variant.
        "        Ok(_) => panic!(\"ok\"),\n        Err(e) => {}",
        "        Ok(_) => panic!(\"ok\"),\n        Err(_) => {}",
        // A guarded accept arm belongs to the routing form, not this one.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) if strict => {}\n        Err(other) => panic!(\"{other:?}\"),",
        // A payload pattern is not a unit-variant pin.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Wrap(_)) => {}\n        Err(other) => panic!(\"{other:?}\"),",
        // An accept arm that acts is not trivial.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => log(\"fine\"),\n        Err(other) => panic!(\"{other:?}\"),",
        // A catch-all whose failure is conditional can return quietly.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        Err(other) => { if strict { panic!(\"{other:?}\"); } }",
        // A pinned-predicate arm is quiet when its own pin hits: a
        // `Limit` error or an `Ok(Balance::Empty)` would pass the test.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        Err(other) => if !matches!(other, PayError::Limit) { panic!(\"{other:?}\") },",
        "        Ok(state) => { if state != Balance::Empty { panic!(\"ok\"); } }\n        Err(PayError::Insufficient) => {}\n        Err(other) => panic!(\"{other:?}\"),",
        "        Err(PayError::Insufficient) => {}\n        other => { if !matches!(other, Err(PayError::Limit)) { panic!(\"{other:?}\"); } }",
        // An earlier conditional exit ends the arm before its failure.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        Err(other) => { if skip { return Ok(()); } panic!(\"{other:?}\") }",
        "        Ok(_) => { if skip { return Ok(()); } panic!(\"ok\"); }\n        Err(PayError::Insufficient) => {}\n        Err(other) => panic!(\"{other:?}\"),",
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        Err(_) => { if skip { return Ok(()); }; panic!(\"wrong\") }",
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        Err(_) => { let _ = skip.then(|| ()); panic!(\"wrong\") }",
        // A nested block hides the same early exit behind one statement.
        "        Ok(_) => panic!(\"ok\"),\n        Err(PayError::Insufficient) => {}\n        Err(_) => { { if skip { return Ok(()); } panic!(\"wrong\") } }",
        "        Ok(_) => { { if skip { return Ok(()); }; panic!(\"ok\"); } }\n        Err(PayError::Insufficient) => {}\n        Err(other) => panic!(\"{other:?}\"),",
    ] {
        assert!(scan_one(arms).is_empty(), "must not pin: {arms}");
    }
}

#[test]
fn nested_block_holding_one_failure_still_pins() {
    let arms = "        Ok(_) => { { panic!(\"ok\"); } }\n        Err(PayError::Insufficient) => {}\n        Err(other) => { { panic!(\"{other:?}\") } }";
    assert_eq!(scan_one(arms).len(), 1, "must pin: {arms}");
}
