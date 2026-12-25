#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{digest_prints_next_step, take_next_step_line};

#[test]
fn takes_the_next_step_line_and_leaves_every_other_line() {
    let mut digest =
        "  File: ./src/lib.rs:2\n  Next step: Add an exact assertion\n  Evidence: reach yes\n"
            .to_string();
    assert_eq!(
        take_next_step_line(&mut digest).as_deref(),
        Some("  Next step: Add an exact assertion\n")
    );
    assert_eq!(digest, "  File: ./src/lib.rs:2\n  Evidence: reach yes\n");
}

#[test]
fn takes_the_labelled_form_too() {
    let mut digest =
        "  Next step — Static limit: inspect the helper\n  Evidence: reach yes\n".to_string();
    assert_eq!(
        take_next_step_line(&mut digest).as_deref(),
        Some("  Next step — Static limit: inspect the helper\n")
    );
    assert_eq!(digest, "  Evidence: reach yes\n");
}

#[test]
fn a_last_line_without_a_newline_comes_back_terminated() {
    let mut digest = "  File: ./src/lib.rs:2\n  Next step: Add an exact assertion".to_string();
    assert_eq!(
        take_next_step_line(&mut digest).as_deref(),
        Some("  Next step: Add an exact assertion\n")
    );
    assert_eq!(digest, "  File: ./src/lib.rs:2\n");
}

/// Negative control: a digest with no `Next step` line is left as written,
/// and a mention of the words inside another line is not the line itself.
#[test]
fn a_digest_without_a_next_step_line_is_untouched() {
    for text in [
        "  File: ./src/lib.rs:2\n  Related test: tests/a.rs:4 t\n  Evidence: reach yes\n",
        "  no repair start offered: follow the Next step above\n",
        "    Next step: an indented detail line\n  Evidence: reach yes\n",
    ] {
        let mut digest = text.to_string();
        assert_eq!(take_next_step_line(&mut digest), None, "{text}");
        assert_eq!(digest, text);
        assert!(!digest_prints_next_step(text), "{text}");
    }
}

#[test]
fn only_the_first_next_step_line_is_taken() {
    let mut digest = "  Next step: first\n  Next step: second\n".to_string();
    assert_eq!(
        take_next_step_line(&mut digest).as_deref(),
        Some("  Next step: first\n")
    );
    assert_eq!(digest, "  Next step: second\n");
    assert!(digest_prints_next_step(&digest));
}

/// A step too long for one line is wrapped by the digest; the continuation
/// lines move with it and the next field stays.
#[test]
fn a_wrapped_next_step_moves_with_its_continuation_lines() {
    let mut digest =
        "  File: ./src/lib.rs:2\n  Next step: Add an exact\n    assertion for\n    the changed value\n  Evidence: reach yes\n    - reach yes: detail\n"
            .to_string();
    assert_eq!(
        take_next_step_line(&mut digest).as_deref(),
        Some("  Next step: Add an exact\n    assertion for\n    the changed value\n")
    );
    assert_eq!(
        digest,
        "  File: ./src/lib.rs:2\n  Evidence: reach yes\n    - reach yes: detail\n"
    );
}
