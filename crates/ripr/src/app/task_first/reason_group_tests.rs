#![cfg(not(ripr_lib_test_skip = "app"))]
use super::{reason_hint, reason_state};

/// #12959: the state is the part before the by-hand hint, so seams in
/// one state group even when their hints differ; a reason without the
/// hint delimiter is its own state, unchanged.
#[test]
fn same_state_with_different_hints_shares_a_state() {
    let stub = "repair route not ready (missing evidence: x): write the test by hand, or run `ripr agent stub --at a:1 --kind field_construction`";
    let why = "repair route not ready (missing evidence: x): write the test by hand; ripr cannot write a fill-in skeleton here because y";
    assert_eq!(reason_state(stub), reason_state(why));
    assert_eq!(
        reason_state(stub),
        "repair route not ready (missing evidence: x)"
    );
    assert_ne!(reason_hint(stub), reason_hint(why));
    let other = "repair route not ready (missing evidence: z): write the test by hand";
    assert_ne!(reason_state(stub), reason_state(other));
    let bare = "no delimiter here";
    assert_eq!(reason_state(bare), bare);
    assert_eq!(reason_hint(bare), None);
}

/// #20589: a refusal names the missing test link once, in plain words.
#[test]
fn refusal_evidence_words_the_test_link_codes() {
    let codes = |items: &[&str]| {
        items
            .iter()
            .map(|item| item.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        super::refusal_evidence(&codes(&[
            "producer-owned test symbol",
            "direct owner relationship",
            "observable sink localization",
        ])),
        [
            "a test that calls this code directly",
            "a way to follow the changed value to something a test can check",
        ]
    );
    assert_eq!(
        super::refusal_evidence(&codes(&["producer-owned test symbol"])),
        ["an existing test of this code that ripr can build the repair on"]
    );
    assert_eq!(
        super::refusal_evidence(&codes(&["an unlisted code"])),
        ["an unlisted code"]
    );
}
