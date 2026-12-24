#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use serde_json::json;

#[test]
fn recorded_head_needs_the_producer_identity_and_a_commit() {
    let complete = json!({"artifact": {"kind": "repo_exposure", "repository": {"head": "abc123"}}});
    assert_eq!(recorded_head(&complete), Some("abc123"));
    for report in [
        json!({}),
        json!({"artifact": "repo_exposure"}),
        json!({"artifact": {"kind": "repo_exposure"}}),
        json!({"artifact": {"repository": {}}}),
        json!({"artifact": {"repository": {"head": ""}}}),
        json!({"artifact": {"repository": {"head": 7}}}),
        json!({"repository": {"head": "abc123"}}),
    ] {
        assert_eq!(recorded_head(&report), None, "{report}");
    }
}
