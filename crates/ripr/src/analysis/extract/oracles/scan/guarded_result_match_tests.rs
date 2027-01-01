#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::{
    downcast_invocations, downcast_statement_is_observed, guarded_result_match_scan,
    mask_comments_and_strings, matches_guard_patterns, statement_window_start,
};
use crate::domain::{OracleKind, OracleStrength};

/// The byte offset of the first downcast invocation in a (masked)
/// body, the way the scanner locates one, so the unit tests below bind
/// through the same position-aware rule the production path uses.
fn first_downcast(body: &str) -> Result<(usize, String), String> {
    downcast_invocations(body)
        .into_iter()
        .next()
        .ok_or_else(|| "test body must contain a downcast invocation".to_string())
}

const POSITIVE: &str = r#"
#[test]
fn validates_ready_response() {
    let mut cursor = std::io::Cursor::new("ready");
    match expect_response(&mut cursor, "ready") {
        Ok(response) => {
            assert_eq!(response.id, "ready");
            assert_eq!(response.body, "payload");
        }
        Err(error) => {
            if !matches!(
                error.downcast_ref::<ParseError>(),
                Some(ParseError::InvalidData { .. })
            ) {
                panic!("unexpected error variant: {error}");
            }
        }
    }
}
"#;

#[test]
fn positive_shape_credits_strong_variant_pin_with_callee_binding() {
    let scan = guarded_result_match_scan(POSITIVE, 1);
    assert_eq!(scan.oracles.len(), 1, "got {:?}", scan.oracles);
    let fact = &scan.oracles[0];
    assert_eq!(fact.kind, OracleKind::GuardedResultMatch);
    assert_eq!(fact.strength, OracleStrength::Strong);
    assert_eq!(fact.line, 5, "the match statement's own line");
    assert!(
        fact.text.contains("match expect_response(..)"),
        "the scrutinee callee is the binding token: {}",
        fact.text
    );
    assert!(
        fact.text.contains("Some(ParseError::InvalidData{..})")
            || fact.text.contains("Some(ParseError::InvalidData { .. })"),
        "the Err-arm variant pin is named: {}",
        fact.text
    );
    assert!(
        scan.match_start_lines.contains(&5),
        "the match start line is suppressed for the generic joiners"
    );
    // RIPR-SPEC-0175: the Ok arm asserts the unwrapped response, so the
    // fact reports the success value as observed.
    assert_eq!(fact.ok_value_observed, Some(true));
}

#[test]
fn downcast_without_variant_credits_medium_type_pin() {
    let body = r#"
#[test]
fn checks_error_type() {
    match parse(input) {
        Ok(value) => { assert_eq!(value, 1); }
        Err(error) => {
            if error.downcast_ref::<ParseError>().is_none() {
                panic!("wrong error type: {error}");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "got {:?}", scan.oracles);
    assert_eq!(scan.oracles[0].kind, OracleKind::GuardedResultMatch);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Medium);
    assert!(scan.oracles[0].text.contains(".downcast_ref::<ParseError>"));
}

// #3731 review round 3 (devin): a downcast whose result is discarded
// computes without discriminating — the arm must OBSERVE the cast for
// it to pin. Pre-fix, `let _ = ..downcast::<T>()..;` granted the pin
// and the arm's terminating panic produced a Medium oracle.
#[test]
fn discarded_downcast_does_not_pin() {
    let body = r#"
#[test]
fn swallows_with_discarded_cast() {
    match parse(input) {
        Ok(value) => { assert_eq!(value, 1); }
        Err(error) => {
            let _ = error.downcast_ref::<ParseError>();
            panic!("any error surfaced: {error}");
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a discarded downcast must not pin: {:?}",
        scan.oracles
    );
}

#[test]
fn err_pattern_pin_credits_without_matches_macro() {
    let body = r#"
#[test]
fn pattern_pin() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData { .. }) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "got {:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
}

#[test]
fn wildcard_or_noop_err_arms_never_credit() {
    let wildcard = r#"
#[test]
fn swallows_wildcard() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(_) => panic!("failed"),
    }
}
"#;
    let scan = guarded_result_match_scan(wildcard, 1);
    assert!(
        scan.oracles.is_empty(),
        "a wildcard Err arm has no discriminator: {:?}",
        scan.oracles
    );
    let noop = r#"
#[test]
fn swallows_error() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            let _typed = error.downcast_ref::<ParseError>();
        }
    }
}
"#;
    let scan = guarded_result_match_scan(noop, 1);
    assert!(
        scan.oracles.is_empty(),
        "a non-terminal Err arm never credits: {:?}",
        scan.oracles
    );
    // The shape is still owned by the scanner (suppressed), even without a fact.
    assert!(!scan.match_start_lines.is_empty());
}

#[test]
fn wrong_error_predicate_and_message_only_diagnostics_do_not_pin() {
    let opaque = r#"
#[test]
fn opaque_predicate() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if !error.to_string().contains("ParseError::InvalidData") {
                panic!("bad error");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(opaque, 1);
    assert!(
        scan.oracles.is_empty(),
        "a message-only variant mention never pins: {:?}",
        scan.oracles
    );
}

#[test]
fn non_direct_scrutinees_are_not_guarded_result_matches() {
    let let_binding = r#"
#[test]
fn different_result_binding() {
    let result = expect_response(&mut cursor, "ready");
    match result {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => panic!("bad error"),
    }
}
"#;
    let scan = guarded_result_match_scan(let_binding, 1);
    assert!(
        scan.oracles.is_empty() && scan.match_start_lines.is_empty(),
        "a variable scrutinee is not a direct callee result: {:?}",
        scan.oracles
    );
    let method_call = r#"
#[test]
fn method_scrutinee() {
    match client.expect_response(&mut cursor) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => panic!("bad error"),
    }
}
"#;
    let scan = guarded_result_match_scan(method_call, 1);
    assert!(scan.oracles.is_empty(), "{:?}", scan.oracles);
    let bare_question = r#"
#[test]
fn propagation_scrutinee() -> Result<(), Box<dyn std::error::Error>> {
    match expect_response(&mut cursor, "ready")? {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => panic!("bad error"),
    }
}
"#;
    let scan = guarded_result_match_scan(bare_question, 1);
    assert!(scan.oracles.is_empty(), "{:?}", scan.oracles);
    let chained = r#"
#[test]
fn chained_scrutinee() {
    match expect_response(&mut cursor).map(into_response) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => panic!("bad error"),
    }
}
"#;
    let scan = guarded_result_match_scan(chained, 1);
    assert!(scan.oracles.is_empty(), "{:?}", scan.oracles);
}

#[test]
fn shadowed_callee_does_not_credit() {
    let body = r#"
#[test]
fn local_shadow() {
    fn expect_response(reader: &mut Cursor, id: &str) -> Result<u32, ParseError> {
        Ok(1)
    }
    match expect_response(&mut cursor, "ready") {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => panic!("{}", error),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a local fn shadowing the callee must not credit: {:?}",
        scan.oracles
    );
    let let_shadow = r#"
#[test]
fn let_shadow() {
    let expect_response = read_only_expect_response;
    match expect_response(&mut cursor, "ready") {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => panic!("{}", error),
    }
}
"#;
    let scan = guarded_result_match_scan(let_shadow, 1);
    assert!(
        scan.oracles.is_empty(),
        "a let binding shadowing the callee must not credit: {:?}",
        scan.oracles
    );
}

#[test]
fn option_and_single_arm_matches_are_not_guarded_result_matches() {
    let option_match = r#"
#[test]
fn option_match() {
    match parse(input) {
        Some(value) => assert_eq!(value, 1),
        None => panic!("none"),
    }
}
"#;
    let scan = guarded_result_match_scan(option_match, 1);
    assert!(scan.oracles.is_empty() && scan.match_start_lines.is_empty());
}

#[test]
fn commented_out_match_and_string_mentions_never_credit() {
    let commented = r#"
#[test]
fn commented_out() {
    // match expect_response(&mut cursor) {
    //     Ok(v) => assert_eq!(v, 1),
    //     Err(e) => panic!("{}", e),
    // }
    let note = "match expect_response(x) { Ok(..) => .., Err(..) => panic!(x) }";
    assert_eq!(parse(input), 1);
}
"#;
    let scan = guarded_result_match_scan(commented, 1);
    assert!(
        scan.oracles.is_empty(),
        "comment/string mentions never become evidence: {:?}",
        scan.oracles
    );
}

#[test]
fn qualified_path_scrutinee_binds_the_final_segment() {
    let body = r#"
#[test]
fn qualified_path() {
    match helpers::expect_response(&mut cursor, "ready") {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert!(
        scan.oracles[0]
            .text
            .contains("match helpers::expect_response(..)")
    );
}

// The historical `expect_response` harness shape (#13162/#3709): a
// guarded accept arm routes to a loud catch-all; there is no `Ok` arm.
#[test]
fn guarded_routing_form_without_ok_arm_credits_strong() {
    let body = r#"
#[test]
fn fixture_requires_exact_response_identity() {
    match expect_response(&invalid, &id, "workspace/configuration") {
        Err(error)
            if error.kind() == io::ErrorKind::InvalidData
                && error.to_string().contains("workspace/configuration") => {}
        result => bail!(
            "fixture accepted an invalid response or lost method context: {result:?}"
        ),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    let fact = &scan.oracles[0];
    assert_eq!(fact.kind, OracleKind::GuardedResultMatch);
    assert_eq!(fact.strength, OracleStrength::Strong);
    assert!(
        fact.text.contains("io::ErrorKind::InvalidData"),
        "the guard equality pin is named: {}",
        fact.text
    );
    assert!(
        fact.text.contains("_ => .."),
        "the routing form is disclosed without a fabricated Ok arm: {}",
        fact.text
    );
    assert!(
        scan.match_start_lines.contains(&4),
        "the routing match start line is suppressed for the generic joiners"
    );
    // RIPR-SPEC-0175 observation authority: with no Ok arm the success
    // value flows into the catch-all unobserved, so the fact reports
    // the decision the reveal/repo gates read for return-value seams.
    assert_eq!(
        fact.ok_value_observed,
        Some(false),
        "a routing form never observes the success value"
    );
}

// --- #3731 observation authority (RIPR-SPEC-0175): Ok-arm observation ---

/// A payload-ignoring Ok arm (`Ok(_) => {}`) still lets the oracle
/// exist (the Err guard is the error-side discriminator), but the fact
/// reports the success value as unobserved: a test that never looks at
/// the Ok payload cannot discriminate a change to it.
#[test]
fn payload_ignoring_ok_arm_reports_unobserved_ok_value() {
    let body = r#"
#[test]
fn accepts_any_payload() {
    match parse(input) {
        Ok(_) => {}
        Err(ParseError::InvalidData { .. }) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "got {:?}", scan.oracles);
    assert_eq!(scan.oracles[0].kind, OracleKind::GuardedResultMatch);
    assert_eq!(
        scan.oracles[0].ok_value_observed,
        Some(false),
        "an Ok arm that ignores the payload observes nothing"
    );
}

/// An Ok arm asserting the unwrapped value reports the observation.
#[test]
fn observing_ok_arm_reports_observed_ok_value() {
    let body = r#"
#[test]
fn asserts_the_payload() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 3),
        Err(ParseError::InvalidData { .. }) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "got {:?}", scan.oracles);
    assert_eq!(scan.oracles[0].ok_value_observed, Some(true));
}

/// The observation decision reads the MASKED arm bodies: an assertion
/// marker inside a string or comment never counts as observing.
#[test]
fn string_or_comment_markers_never_observe_the_ok_value() {
    let string_marker = r#"
#[test]
fn mentions_but_never_observes() {
    match parse(input) {
        Ok(value) => {
            let label = "assert nothing";
            let _ = (value, label);
        }
        Err(ParseError::InvalidData { .. }) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(string_marker, 1);
    assert_eq!(scan.oracles.len(), 1, "got {:?}", scan.oracles);
    assert_eq!(
        scan.oracles[0].ok_value_observed,
        Some(false),
        "a string-embedded marker is not an observation"
    );
}

/// Bounded-grammar residual, pinned so the boundary stays visible: the
/// decision reads ONLY the Ok-arm bodies, so a payload that flows out
/// through an assignment and is asserted AFTER the match is not
/// credited here (under-credit residual; parser-backed arm observation
/// rides #3727).
#[test]
fn observation_after_the_match_is_outside_the_bounded_grammar() {
    let body = r#"
#[test]
fn observes_outside_the_arm() {
    let parsed;
    match parse(input) {
        Ok(value) => parsed = value,
        Err(ParseError::InvalidData { .. }) => panic!("invalid data"),
    }
    assert_eq!(parsed, 3);
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "got {:?}", scan.oracles);
    assert_eq!(
        scan.oracles[0].ok_value_observed,
        Some(false),
        "an assertion after the match is invisible to the arm-body rule"
    );
}

#[test]
fn routing_form_falsifiers_stay_non_crediting() {
    // A silent catch-all cannot observe a guard miss: routing to it
    // swallows the failure.
    let silent_catch_all = r#"
#[test]
fn routes_to_silence() {
    match expect_response(&invalid, &id, "m") {
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
        result => {
            eprintln!("ignored: {result:?}");
        }
    }
}
"#;
    let scan = guarded_result_match_scan(silent_catch_all, 1);
    assert!(
        scan.oracles.is_empty(),
        "a silent catch-all routing target never credits: {:?}",
        scan.oracles
    );
    // A trivial Err body without a guard does not route (the arm ends
    // the match) — the swallowed error is never observed.
    let unguarded_trivial = r#"
#[test]
fn unguarded_trivial() {
    match expect_response(&invalid, &id, "m") {
        Err(error) => {}
        result => bail!("unexpected result: {result:?}"),
    }
}
"#;
    let scan = guarded_result_match_scan(unguarded_trivial, 1);
    assert!(
        scan.oracles.is_empty(),
        "an unguarded trivial Err arm never credits: {:?}",
        scan.oracles
    );
    // A guard equality against a message token (masked) or a plain
    // binding never pins, even when the shape is otherwise loud.
    let message_equality = r#"
#[test]
fn message_only_equality() {
    match expect_response(&invalid, &id, "m") {
        Err(error) if error.to_string() == "ParseError::InvalidData" => {}
        result => bail!("unexpected result: {result:?}"),
    }
}
"#;
    let scan = guarded_result_match_scan(message_equality, 1);
    assert!(
        scan.oracles.is_empty(),
        "an equality against a string literal never pins: {:?}",
        scan.oracles
    );
}

#[test]
fn loud_body_err_arm_with_neighbor_pollution_stays_honest() {
    // The loud catch-all text belongs to the catch-all arm only: a
    // silent Err arm must not inherit its `bail!` as a failure action.
    let silent_err_loud_neighbor = r#"
#[test]
fn silent_err_loud_neighbor() {
    match expect_response(&invalid, &id, "m") {
        Err(error) => {
            log_failure(error);
        }
        result => bail!("unexpected result: {result:?}"),
    }
}
"#;
    let scan = guarded_result_match_scan(silent_err_loud_neighbor, 1);
    assert!(
        scan.oracles.is_empty(),
        "a silent Err arm next to a loud catch-all never credits: {:?}",
        scan.oracles
    );
}

#[test]
fn multi_err_arm_requires_every_arm_pinned_and_terminal() {
    let mixed = r#"
#[test]
fn one_pin_one_wildcard() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => panic!("invalid data"),
        Err(other) => panic!("other: {other}"),
    }
}
"#;
    // The wildcard arm is loud but unpinned: the shape stays
    // unrecognized (every Err arm must pin), fail-closed.
    let scan = guarded_result_match_scan(mixed, 1);
    assert!(
        scan.oracles.is_empty(),
        "an unpinned (wildcard-headed) Err arm blocks the oracle: {:?}",
        scan.oracles
    );
}

// --- #3731 review: first top-level comma ends the matches! scrutinee ---

/// F1: `assert_matches!(expr, Pattern, "message")` — the pattern slice
/// must start at the FIRST post-comma argument, not the message. (The
/// scanner double-scans the `matches!(` substring inside
/// `assert_matches!(`, so both candidates carry the pattern; every
/// slice must start at the pattern, never at the message.)
#[test]
fn assert_matches_pattern_slice_starts_after_the_first_top_level_comma() {
    let body = r#"assert_matches!(expr, ParseError::InvalidData, "custom message")"#;
    let masked = mask_comments_and_strings(body);
    let patterns = matches_guard_patterns(&masked);
    assert!(!patterns.is_empty(), "{patterns:?}");
    for pattern in &patterns {
        assert!(
            pattern.starts_with("ParseError::InvalidData"),
            "the pattern slice must start at the pattern, not the message: {patterns:?}"
        );
    }
}

/// F1 end-to-end: a three-argument `assert_matches!` in the Err body
/// still pins the variant and credits the strong oracle.
#[test]
fn three_argument_assert_matches_body_still_pins_the_variant() {
    let body = r#"
#[test]
fn three_arg_body() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if !assert_matches!(
                error.downcast_ref::<ParseError>(),
                Some(ParseError::InvalidData),
                "custom message"
            ) {
                panic!("invalid data");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
    assert!(
        scan.oracles[0].text.contains("ParseError::InvalidData"),
        "the variant pin survives the extra message argument: {}",
        scan.oracles[0].text
    );
}

// --- #3731 review: bounded depth-0 terminal-statement grammar ---

/// F4: a `panic!` nested behind an unrelated condition never makes the
/// arm terminal — even a pinned arm stays unrecognized (fail-closed).
#[test]
fn conditional_panic_err_arm_is_not_terminal() {
    let body = r#"
#[test]
fn conditional_panic() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {
            if diagnostics_enabled() {
                panic!("debug");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a conditional panic swallows the error when diagnostics are off: {:?}",
        scan.oracles
    );
}

/// F4: a conditional `return` is equally non-terminal.
#[test]
fn conditional_return_err_arm_is_not_terminal() {
    let body = r#"
#[test]
fn conditional_return() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {
            if retriable() {
                return;
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a conditional return lets the arm fall through: {:?}",
        scan.oracles
    );
}

/// F4: an `.unwrap()` on an unrelated value is not a failure action.
#[test]
fn unrelated_unwrap_err_arm_is_not_terminal() {
    let body = r#"
#[test]
fn unrelated_unwrap() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {
            config.unwrap();
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "an unrelated unwrap must not read as a loud failure: {:?}",
        scan.oracles
    );
}

/// F4: a `panic!` inside a nested closure block is not a depth-0
/// failure action.
#[test]
fn nested_closure_panic_err_arm_is_not_terminal() {
    let body = r#"
#[test]
fn nested_closure() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {
            let loud = || panic!("x");
            loud();
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "closure-nested panic markers never terminate the arm: {:?}",
        scan.oracles
    );
}

/// F4: an expression statement that IS the diverging macro terminates;
/// a trailing `;` and sibling statements change nothing.
#[test]
fn unconditional_failure_statements_terminate() {
    let bare_panic = r#"
#[test]
fn bare_panic() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(bare_panic, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    let semicolon_panic = r#"
#[test]
fn semicolon_panic() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => panic!("invalid data");
    }
}
"#;
    let scan = guarded_result_match_scan(semicolon_panic, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    let bail_after_log = r#"
#[test]
fn bail_after_log() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {
            log(err);
            bail!("bad")
        }
    }
}
"#;
    let scan = guarded_result_match_scan(bail_after_log, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    let process_exit = r#"
#[test]
fn exits_process() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => std::process::exit(1),
    }
}
"#;
    let scan = guarded_result_match_scan(process_exit, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
}

/// F4: the body-predicate failure form with a `!matches!` condition
/// stays terminal — the negated pin condition IS the discriminator
/// (the fixture-positive shape, also credited through the body
/// `matches!` pin).
#[test]
fn negated_matches_condition_with_panic_body_stays_terminal() {
    let body = r#"
#[test]
fn pin_conditioned_panic() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if !matches!(
                error.downcast_ref::<ParseError>(),
                Some(ParseError::InvalidData)
            ) {
                panic!("unexpected error: {error}");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
}

/// F4 residual (fail-closed under-credit, documented): a bare
/// `if error != Type::Variant { panic!(..) }` body terminates under
/// the depth-0 grammar, but the pin authority reads only the arm
/// pattern, `matches!`-family patterns, arm-guard equalities, and
/// downcasts as exact pins — a body inequality is not one, so the
/// shape stays unrecognized rather than guessing an exact variant
/// from an inequality. Extending the pin authority to body
/// inequality forms is future work, not part of this fix.
#[test]
fn bare_inequality_condition_terminates_but_does_not_pin() {
    let body = r#"
#[test]
fn inequality_conditioned_panic() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if error.kind() != io::ErrorKind::InvalidData {
                panic!("unexpected kind: {error}");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a body inequality never establishes an exact variant pin: {:?}",
        scan.oracles
    );
    assert!(
        !scan.match_start_lines.is_empty(),
        "the shape is still owned (suppressed) by the scanner"
    );
}

// --- #3731 review: the shadow defeat applies only to bare scrutinees ---

/// F7: a qualified scrutinee is not shadowed by a same-named local
/// binding — `let parse = ..` never shadows `real_helpers::parse`.
#[test]
fn qualified_scrutinee_with_same_named_local_binding_still_credits() {
    let body = r#"
#[test]
fn qualified_not_shadowed() {
    let parse = fake_parse;
    match real_helpers::parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(
        scan.oracles.len(),
        1,
        "a local binding cannot shadow a qualified path: {:?}",
        scan.oracles
    );
    assert!(
        scan.oracles[0]
            .text
            .contains("match real_helpers::parse(..)")
    );
}

/// F7 control: the same local binding still defeats a BARE scrutinee.
#[test]
fn bare_scrutinee_with_same_named_local_binding_is_defeated() {
    let body = r#"
#[test]
fn bare_shadowed() {
    let parse = fake_parse;
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a bare scrutinee named by a local binding stays defeated: {:?}",
        scan.oracles
    );
}

// --- #3731 review round 4: successful exits are not loud failures ---

/// F9: a bare `return`, a successful `return Ok(())`, and
/// `process::exit(0)` end the arm without failing the test, so a
/// pinned arm built on them stays unrecognized. Pre-fix these shapes
/// credited Strong.
#[test]
fn successful_exits_are_not_terminal() {
    let cases = [
        "return Ok(())",
        "return",
        "return ()",
        "std::process::exit(0)",
        "::std::process::exit(0)",
        "process::exit(0)",
        "std::process::exit(code)",
    ];
    for failure_action in cases {
        let body = format!(
            r#"
#[test]
fn swallows_through_successful_exit() {{
    match parse(input) {{
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {failure_action},
    }}
}}
"#
        );
        let scan = guarded_result_match_scan(&body, 1);
        assert!(
            scan.oracles.is_empty(),
            "a successful exit is not a loud failure: {failure_action:?} -> {:?}",
            scan.oracles
        );
    }
}

/// F9 positive controls: `return Err(..)` fails a Result-returning
/// test and a nonzero `process::exit` literal is a loud failure —
/// both keep crediting the pinned arm.
#[test]
fn failure_returns_and_nonzero_exits_stay_terminal() {
    let return_err = r#"
#[test]
fn fails_the_result_test() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => return Err(anyhow!("mismatch")),
    }
}
"#;
    let scan = guarded_result_match_scan(return_err, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
    let exit_two = r#"
#[test]
fn exits_failing() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => std::process::exit(2),
    }
}
"#;
    let scan = guarded_result_match_scan(exit_two, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
}

/// F21 (#3731 review): the arm's outcome is decided by its FIRST
/// control transfer in depth-0 statement order. A successful
/// `return Ok(())` ahead of a later `panic!` ends the arm without
/// failing the test, so the arm does not terminate even though a
/// diverging statement follows it.
#[test]
fn successful_return_ahead_of_a_later_panic_is_not_terminal() {
    let body = r#"
#[test]
fn returns_ok_then_panics() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {
            return Ok(());
            panic!("unreachable after the successful return");
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a successful first transfer swallows the later panic: {:?}",
        scan.oracles
    );
}

/// F21 ordering control: when the diverging statement comes FIRST, the
/// arm still terminates (the first transfer diverges).
#[test]
fn panic_ahead_of_a_later_return_stays_terminal() {
    let body = r#"
#[test]
fn panics_then_returns() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => {
            panic!("invalid data");
            return Ok(());
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(
        scan.oracles.len(),
        1,
        "the first transfer diverges, so the arm terminates: {:?}",
        scan.oracles
    );
}

// --- #3731 review (F19): guard equalities must reference the binding ---

/// F19: a guard equality on an UNRELATED value
/// (`config.mode == ParseError::Bad`) never pins the matched error —
/// neither operand is rooted at the arm's error binding, so the
/// otherwise-loud routing shape stays unrecognized.
#[test]
fn guard_equality_on_an_unrelated_value_does_not_pin() {
    let body = r#"
#[test]
fn unrelated_guard_equality() {
    match parse(input) {
        Err(other) if config.mode == ParseError::Bad => {}
        result => bail!("unexpected result: {result:?}"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "an equality against an unrelated value must not pin: {:?}",
        scan.oracles
    );
}

/// F19 positive: the guard equality compares a value rooted at the
/// arm's error binding (`e`) with the variant path — an exact pin.
#[test]
fn guard_equality_on_the_error_binding_pins() {
    let direct = r#"
#[test]
fn binding_equality() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(e) if e == ParseError::InvalidData => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(direct, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
    let mirrored = r#"
#[test]
fn mirrored_binding_equality() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(e) if ParseError::InvalidData == e => panic!("invalid data"),
    }
}
"#;
    let scan = guarded_result_match_scan(mirrored, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
}

// --- #3731 review (F24): every Err arm's pin is collected ---

/// F24: two Err arms pinning two variants carry BOTH pins in the
/// synthesized text, so either variant's seam can confirm. Pre-fix the
/// second arm's pin disappeared behind the first arm's.
#[test]
fn every_err_arm_pin_is_collected() {
    let body = r#"
#[test]
fn two_variant_arms() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidData) => panic!("invalid data"),
        Err(ParseError::UnexpectedEof) => panic!("unexpected eof"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
    assert!(
        scan.oracles[0].text.contains("ParseError::InvalidData"),
        "the first arm's pin is named: {}",
        scan.oracles[0].text
    );
    assert!(
        scan.oracles[0].text.contains("ParseError::UnexpectedEof"),
        "the later arm's pin must not disappear: {}",
        scan.oracles[0].text
    );
}

/// F24 control: an unpinned Err arm beside a pinned one still blocks
/// the oracle (every arm must pin) — collection does not weaken the
/// fail-closed gate. (`multi_err_arm_requires_every_arm_pinned_and_
/// terminal` pins the classic form; this pins the routing form.)
#[test]
fn unpinned_second_arm_still_blocks_collection() {
    let body = r#"
#[test]
fn pinned_then_wildcard() {
    match parse(input) {
        Err(ParseError::InvalidData) => panic!("invalid data"),
        Err(other) => bail!("other: {other}"),
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "an unpinned Err arm blocks the oracle regardless of collection: {:?}",
        scan.oracles
    );
}

// --- #3731 review round 4: every downcast invocation participates ---

/// F12: a discarded first cast must not hide a later OBSERVED one —
/// the match still pins Medium, with the observed cast's type text.
#[test]
fn later_observed_downcast_pins_after_a_discarded_first_cast() {
    let body = r#"
#[test]
fn discards_then_observes() {
    match parse(input) {
        Ok(value) => { assert_eq!(value, 1); }
        Err(error) => {
            let _ = error.downcast_ref::<Alpha>();
            if error.downcast_ref::<Beta>().is_none() {
                panic!("wrong error type: {error}");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Medium);
    assert!(
        scan.oracles[0].text.contains(".downcast_ref::<Beta>"),
        "the pin text is the observed cast, not the discarded one: {}",
        scan.oracles[0].text
    );
    assert!(
        !scan.oracles[0].text.contains("Alpha"),
        "the discarded cast contributes no pin text: {}",
        scan.oracles[0].text
    );
}

// --- #3731 review round 4: expect/unwrap observe the cast ---

/// F13: `.expect(` on the downcast panics on the wrong type, so it
/// observes the cast and pins Medium. The terminal grammar is
/// unchanged: the arm terminates through the negated `is_none`
/// predicate, not through the expect.
#[test]
fn expected_downcast_observes_and_pins_medium() {
    let body = r#"
#[test]
fn expects_the_parse_error_type() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if error.downcast_ref::<ParseError>().is_none() {
                panic!("expected a parse error: {error}");
            }
            let parse_error = error.downcast_ref::<ParseError>().expect("parse error");
            assert_eq!(parse_error.kind, 1);
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Medium);
    assert!(
        scan.oracles[0].text.contains(".downcast_ref::<ParseError>"),
        "{}",
        scan.oracles[0].text
    );
}

// --- #3731 review round 4: the observer binds to the invocation ---

/// F8: an observer for ANOTHER value does not pin the cast. The
/// `debug_assert!` records `other`, while the downcast result is only
/// formatted into the message and discarded.
#[test]
fn observer_for_another_value_does_not_pin_the_cast() -> Result<(), String> {
    let body = r#"debug_assert!(other.is_ok(), "{:?}", e.downcast::<T>());"#;
    let masked = mask_comments_and_strings(body);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "an observer of another value must not pin this cast"
    );
    Ok(())
}

/// F8 positive control: the same shape observing the CAST's own result
/// does pin.
#[test]
fn observer_of_the_cast_result_pins() -> Result<(), String> {
    let body = r#"assert!(e.downcast::<T>().is_ok(), "wrong type");"#;
    let masked = mask_comments_and_strings(body);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(downcast_statement_is_observed(&masked, start, &invocation));
    Ok(())
}

/// F8: `matches!`/`assert*!` wrappers observe only as whole words —
/// `debug_assert!(` is not `assert!(`, and `assert_matches!(` is not
/// `matches!(`.
#[test]
fn wrapper_prefix_names_do_not_count_as_wrappers() -> Result<(), String> {
    let debug_assert = r#"debug_assert!(ready, "{:?}", e.downcast::<T>());"#;
    let masked = mask_comments_and_strings(debug_assert);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "debug_assert! must not read as an assert! wrapper"
    );
    let assert_matches = r#"if !assert_matches!(e.downcast::<T>(), Ok(_)) { }"#;
    let masked = mask_comments_and_strings(assert_matches);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "assert_matches! is not a whole-word matches! wrapper (its pattern \
             pinning goes through the matches-guard authority instead)"
    );
    Ok(())
}

/// F8: `.map(`/`.map_err(` convert the cast result without inspecting
/// it, so they do not observe; a discard binding observes nothing even
/// when a boolean inspection follows the invocation.
#[test]
fn conversions_and_discard_bindings_do_not_observe() -> Result<(), String> {
    let map_err = r#"let _ = e.downcast::<T>().map_err(|x| x.to_string())?;"#;
    let masked = mask_comments_and_strings(map_err);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "map_err converts, it does not observe"
    );
    let map = r#"let width = e.downcast::<T>().map(|x| x.len()).unwrap_or(0);"#;
    let masked = mask_comments_and_strings(map);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "map converts the cast; the later unwrap_or observes a WIDTH, not \
             the cast result"
    );
    let discarded_boolean = r#"let _ = e.downcast::<T>().is_ok();"#;
    let masked = mask_comments_and_strings(discarded_boolean);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "a discard binding observes nothing, even with .is_ok() appended"
    );
    Ok(())
}

/// F14: a downcast nested inside a closure argument keeps its own
/// statement window — the observer after the call close still pins,
/// and an unobserved closure result does not.
#[test]
fn closure_argument_windows_do_not_mis_slice() -> Result<(), String> {
    let observed = r#"with_default(|| e.downcast::<T>().is_ok(), fallback);"#;
    let masked = mask_comments_and_strings(observed);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(downcast_statement_is_observed(&masked, start, &invocation));
    let unobserved = r#"with_default(|| e.downcast::<T>(), fallback);"#;
    let masked = mask_comments_and_strings(unobserved);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "the closure result is passed on, not inspected"
    );
    Ok(())
}

/// F14: brackets and nested calls before the invocation must not
/// mis-slice the window — and a PRECEDING statement's observer must
/// not leak into this statement's.
#[test]
fn nested_brackets_before_the_invocation_keep_the_window_honest() -> Result<(), String> {
    let nested = r#"results[config.index].push(format!("{}", e.downcast::<T>().is_ok()));"#;
    let masked = mask_comments_and_strings(nested);
    let (start, invocation) = first_downcast(&masked)?;
    assert!(downcast_statement_is_observed(&masked, start, &invocation));
    // The statement window starts after the previous statement's `;`,
    // so the earlier `assert!(` cannot wrap this invocation.
    let leak = r#"assert!(ready); sink(e.downcast::<T>());"#;
    let masked = mask_comments_and_strings(leak);
    let (start, invocation) = first_downcast(&masked)?;
    let window_start = statement_window_start(&masked, start);
    assert!(
        !masked[window_start..start].contains("assert!("),
        "the previous statement's observer must be outside the window"
    );
    assert!(
        !downcast_statement_is_observed(&masked, start, &invocation),
        "a preceding statement's assert! must not wrap this invocation"
    );
    Ok(())
}

/// F14: a string literal containing `; .is_ok()` hides no real
/// statement boundary — masked string content cannot mis-slice the
/// window, and the cast's own observer still pins.
#[test]
fn string_literal_observer_text_before_the_cast_does_not_mis_slice() -> Result<(), String> {
    let body = r#"log("x; .is_ok()"); e.downcast::<T>().is_ok();"#;
    let masked = mask_comments_and_strings(body);
    let (start, invocation) = first_downcast(&masked)?;
    let window_start = statement_window_start(&masked, start);
    assert!(
        !masked[window_start..start].contains(".is_ok()"),
        "the masked string's observer text must not leak into the window: {}",
        &masked[window_start..start]
    );
    assert!(downcast_statement_is_observed(&masked, start, &invocation));
    Ok(())
}

// --- #3731 review (G2): a body pin must participate in the divergence ---

/// G2 falsifier: a `matches!` pin computed into an unconsumed `let`
/// binding does not gate the unconditional panic — the arm diverges
/// regardless of the changed variant, so the pin must not credit.
/// Pre-fix this shape credited Strong.
#[test]
fn computed_but_unconsumed_matches_pin_does_not_pin() {
    let body = r#"
#[test]
fn computed_then_any_panic() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            let matched = matches!(error, ParseError::InvalidData);
            panic!("any error surfaced: {error}");
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a computed-but-unconsumed pin must not credit: {:?}",
        scan.oracles
    );
}

/// G2 falsifier (downcast family): an observed cast computed into an
/// unconsumed binding is dead computation, not a pin. Pre-fix this
/// shape credited Medium.
#[test]
fn computed_but_unconsumed_downcast_does_not_pin() {
    let body = r#"
#[test]
fn observed_then_discarded_binding() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            let is_parse = error.downcast_ref::<ParseError>().is_ok();
            panic!("any error surfaced: {error}");
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "an unconsumed observed cast must not pin: {:?}",
        scan.oracles
    );
}

/// G2 clause (b) control: when the arm's FIRST control transfer — the
/// statement deciding the arm's outcome — references the pin's binding
/// variable in its own (non-string) code, the computed pin
/// participates. The reference must sit outside a string literal:
/// masked string content is erased before the scan.
#[test]
fn computed_pin_consumed_by_the_decisive_statement_pins() {
    let body = r#"
#[test]
fn computed_and_consumed() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            let matched = matches!(error, ParseError::InvalidData);
            panic!("{}", matched);
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(
        scan.oracles.len(),
        1,
        "a pin the decisive statement consumes participates: {:?}",
        scan.oracles
    );
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
}

/// G2 positive control (clause a): the computed pin feeding a
/// body-predicate `if` condition through the same pattern stays
/// credited — the diverging if's condition carries the pin.
#[test]
fn computed_pin_also_in_a_diverging_if_condition_pins() {
    let body = r#"
#[test]
fn computed_and_conditioned() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            let matched = matches!(error, ParseError::InvalidData);
            if !matches!(error, ParseError::InvalidData) {
                panic!("unexpected variant: {error}");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
}

// --- #3731 review (G3): successful returns inside the if-form ---

/// G3 falsifier (negated form): a successful `return Ok(())` beside the
/// panic inside the body-predicate `if` is an escape path — the first
/// depth-0 statement does not diverge, so the form is not terminal.
/// Pre-fix the block's `.any()` rule credited the later panic.
#[test]
fn successful_return_beside_the_panic_disqualifies_the_if_form() {
    let body = r#"
#[test]
fn escapes_through_the_branch() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if !matches!(error, ParseError::InvalidData) {
                return Ok(());
                panic!("unreachable after the successful return");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a successful return inside the if-form swallows the error: {:?}",
        scan.oracles
    );
}

/// G3 falsifier (the finding's shape): a pin-conditioned `if` whose
/// branch returns successfully swallows the matched variant; the
/// condition's pin must not credit even though a trailing unconditional
/// panic terminates the arm.
#[test]
fn successful_return_in_branch_blocks_the_condition_pin() {
    let body = r#"
#[test]
fn branch_returns_ok_then_any_panic() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if matches!(error, ParseError::InvalidData) {
                return Ok(());
            }
            panic!("any error surfaced: {error}");
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert!(
        scan.oracles.is_empty(),
        "a branch that returns successfully must not credit its pin: {:?}",
        scan.oracles
    );
}

/// G3 positive control: a negated body-predicate form whose block holds
/// only diverging statements stays terminal.
#[test]
fn all_diverging_branch_keeps_the_if_form_terminal() {
    let body = r#"
#[test]
fn loud_branch() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(error) => {
            if !matches!(error, ParseError::InvalidData) {
                panic!("wrong variant");
                unreachable!("never reached");
            }
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(
        scan.oracles.len(),
        1,
        "an all-diverging branch terminates: {:?}",
        scan.oracles
    );
    assert_eq!(scan.oracles[0].strength, OracleStrength::Strong);
}

// --- #3731 review (G4): per-pin truncation ---

/// G4 falsifier: two long variant pins whose JOIN exceeds the pre-fix
/// 120-character overall cap both survive into the synthesized text
/// whole — each pin is capped individually and the join is not
/// truncated — so a changed seam matching either variant still finds
/// its pin in the text reveal and repo grading parse. (Confirmation
/// through any collected pin is pinned by
/// `every_err_arm_pin_is_collected` on the reveal side.)
#[test]
fn two_long_pins_both_survive_into_the_oracle_text() {
    let body = r#"
#[test]
fn two_long_variant_arms() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidPayloadChecksumDetectedInResponseBodyPayload) => {
            panic!("checksum")
        }
        Err(ParseError::UnexpectedEofDetectedInResponseBodyPayloadSection) => {
            panic!("eof")
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    let text = &scan.oracles[0].text;
    assert!(
        text.contains("Err(ParseError::InvalidPayloadChecksumDetectedInResponseBodyPayload)"),
        "the first long pin survives whole: {text}"
    );
    assert!(
        text.contains("Err(ParseError::UnexpectedEofDetectedInResponseBodyPayloadSection)"),
        "the later long pin must not disappear behind an overall cap: {text}"
    );
    assert!(!text.contains("..."), "no overall truncation: {text}");
}

/// G4 control: a single pin over the documented per-pin cap is
/// truncated at that boundary, so one pathological pin stays bounded.
#[test]
fn a_single_pin_over_the_per_pin_cap_truncates_alone() {
    let body = r#"
#[test]
fn one_pathological_variant_arm() {
    match parse(input) {
        Ok(value) => assert_eq!(value, 1),
        Err(ParseError::InvalidPayloadChecksumDetectedInResponseBodyPayloadSectionMarker) => {
            panic!("checksum")
        }
    }
}
"#;
    let scan = guarded_result_match_scan(body, 1);
    assert_eq!(scan.oracles.len(), 1, "{:?}", scan.oracles);
    let text = &scan.oracles[0].text;
    // The pin (81 chars) caps at the 80-character per-pin boundary: the
    // truncated slice plus the marker appears, the closed whole pin
    // does not.
    assert!(
        text.contains(
            "Err(ParseError::InvalidPayloadChecksumDetectedInResponseBodyPayloadSectionMarker..."
        ),
        "the pin is truncated at the per-pin cap: {text}"
    );
    assert!(
        !text.contains("SectionMarker)"),
        "the over-cap pin carries the truncation marker, not its closed \
             form: {text}"
    );
}

/// A run of blank or comment lines above a match is walked once, and every
/// line of it still answers with the match below, as a scan from that line
/// did.
#[test]
fn next_code_offsets_match_a_scan_from_every_line() {
    for text in [
        "",
        "\n",
        "\n\n  \nmatch x {\n\n}\n  ",
        "a\n   b\n\n\n\u{a0}c\n",
        "   ",
    ] {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect::<Vec<_>>();
        let scanned = starts
            .iter()
            .map(|&start| text.len() - text[start..].trim_start().len())
            .collect::<Vec<_>>();
        assert_eq!(super::next_code_offsets(text, &starts), scanned, "{text:?}");
    }
}
