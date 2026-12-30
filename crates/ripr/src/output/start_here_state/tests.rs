#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

#[test]
fn normalizes_no_output_and_fail_closed_states() {
    for (raw, expected) in [
        ("empty_diff", START_HERE_CLEAN),
        ("no_action", START_HERE_NO_ACTIONABLE_GAP),
        ("missing_artifact", START_HERE_MISSING_ARTIFACTS),
        ("blocked_artifact", START_HERE_MISSING_ARTIFACTS),
        ("stale_artifact", START_HERE_STALE_EVIDENCE),
        ("wrong_root", START_HERE_WRONG_ROOT),
        ("disabled_language", START_HERE_LANGUAGE_DISABLED),
        ("adapter_unavailable", START_HERE_ADAPTER_UNAVAILABLE),
        ("preview_disabled", START_HERE_PREVIEW_DISABLED),
        ("preview_limited", START_HERE_PREVIEW_LIMITED),
        ("malformed_artifact", START_HERE_MALFORMED_ARTIFACT),
        ("timeout", START_HERE_TIMEOUT_PARTIAL),
        ("server_missing", START_HERE_SERVER_UNAVAILABLE),
        ("unsupported_schema", START_HERE_UNSUPPORTED_SCHEMA),
        ("unsafe_path", START_HERE_UNSAFE_PATH),
        ("unsafe_command", START_HERE_UNSAFE_COMMAND),
        ("manual_review", START_HERE_MANUAL_REVIEW_NEEDED),
    ] {
        assert_eq!(normalize_start_here_output_state(raw), expected);
        assert!(start_here_output_state_is_known(expected));
    }
}
