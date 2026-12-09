#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::*;

#[test]
fn expectations_functions_are_callable() {
    let sinks = expected_sinks("if x > 5", &ProbeFamily::Predicate);
    assert!(!sinks.is_empty());

    let oracles = required_oracles("if x > 5", &ProbeFamily::Predicate);
    assert!(!oracles.is_empty());
}

#[test]
fn expectations_functions_cover_every_probe_family() {
    let cases = [
        (ProbeFamily::Predicate, "branch result"),
        (ProbeFamily::ReturnValue, "return value"),
        (ProbeFamily::ErrorPath, "error variant"),
        (ProbeFamily::CallDeletion, "call effect"),
        (ProbeFamily::FieldConstruction, "field:status"),
        (ProbeFamily::SideEffect, "published event"),
        (ProbeFamily::MatchArm, "selected variant"),
        (ProbeFamily::StaticUnknown, "unknown sink"),
    ];

    for (family, sink) in cases {
        assert!(
            expected_sinks("status: Status::Ready", &family)
                .iter()
                .any(|candidate| candidate == sink),
            "{} did not include expected sink {sink}",
            family.as_str()
        );
        assert!(
            !required_oracles("Status::Ready", &family).is_empty(),
            "{} had no required oracle",
            family.as_str()
        );
    }
}

#[test]
fn required_oracles_preserve_family_default_strings() {
    assert_eq!(
        required_oracles("total", &ProbeFamily::ReturnValue),
        vec!["exact or property assertion on returned value"]
    );
    assert_eq!(
        required_oracles("currency", &ProbeFamily::ErrorPath),
        vec!["exact error variant assertion"]
    );
}

#[test]
fn required_oracles_preserve_uppercase_token_window_and_sorting() {
    assert_eq!(
        required_oracles("Alpha Beta Gamma Zeta", &ProbeFamily::Predicate),
        vec![
            "assertion mentioning Alpha",
            "assertion mentioning Beta",
            "assertion mentioning Gamma",
            "boundary input",
            "exact assertion on branch output",
        ]
    );
    assert_eq!(
        required_oracles("111 222 333 Zeta", &ProbeFamily::StaticUnknown),
        vec!["manual review or real mutation"]
    );
}
