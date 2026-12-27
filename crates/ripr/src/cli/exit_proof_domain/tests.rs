#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

#[test]
fn command_error_domain_is_nonempty_and_unique() {
    fn check(cases: &[(CommandError, i32)]) {
        assert!(!cases.is_empty());
        for (index, (error, _)) in cases.iter().enumerate() {
            assert!(
                !cases[..index].iter().any(|(prior, _)| prior == error),
                "duplicate constructor: {error:?}"
            );
            assert!(error.message().is_empty());
        }
    }
    check(COMMAND_ERROR_CASES);
}

#[test]
fn every_command_error_matches_the_documented_exit_code() {
    for (error, expected) in COMMAND_ERROR_CASES {
        let code = error.exit_code();
        assert_eq!(code, *expected, "{error:?}");
        assert_ne!(code, 0, "an error cannot report completion: {error:?}");
    }
}
