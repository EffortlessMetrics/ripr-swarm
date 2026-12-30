#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    DRAFTED_ASSERTION_NOTE, FILL_IN_NOTE, assertion_note, fill_in_note_line, has_placeholders,
    push_drafted_terminal_assertion, push_fill_in_note, push_terminal_assertion,
};

#[test]
fn placeholder_shape_is_labelled_a_shape_with_a_fill_in_note() {
    let mut out = String::new();
    push_terminal_assertion(
        &mut out,
        "  ",
        "assert_eq!(total(/* boundary input where a >= b */), /* expected */)",
    );
    assert_eq!(
        out,
        "  assertion shape: assert_eq!(total(/* boundary input where a >= b */), /* expected */)\n    (replace each /* ... */ comment with a real value from your test before using it; the expected value is what the change is meant to produce; if the code produces something else, report it instead of asserting it)\n"
    );
}

#[test]
fn drafted_concrete_assertion_keeps_the_shape_label_and_the_drafted_note() {
    let mut out = String::new();
    push_drafted_terminal_assertion(&mut out, "  ", "assert_eq!(total(100), 90)", true);
    assert_eq!(
        out,
        "  assertion shape: assert_eq!(total(100), 90)\n    (drafted from the current behavior; ripr has not run or verified anything; if the change is not meant to give this value, stop and report it)\n"
    );
}

#[test]
fn drafted_placeholder_shape_keeps_both_notes() {
    let mut out = String::new();
    push_drafted_terminal_assertion(
        &mut out,
        "  ",
        "assert_eq!(total(100), /* expected */)",
        true,
    );
    assert!(out.contains(FILL_IN_NOTE), "{out}");
    assert!(out.contains(DRAFTED_ASSERTION_NOTE), "{out}");
}

#[test]
fn non_drafted_shape_keeps_the_plain_terminal_form() {
    let mut out = String::new();
    push_drafted_terminal_assertion(
        &mut out,
        "  ",
        "assert!(quote.total > Money::zero())",
        false,
    );
    assert_eq!(
        out,
        "  assertion: assert!(quote.total > Money::zero())
"
    );
}

#[test]
fn concrete_assertion_keeps_its_label_and_gets_no_note() {
    let mut out = String::new();
    push_terminal_assertion(&mut out, "  ", "assert!(quote.total > Money::zero())");
    assert_eq!(out, "  assertion: assert!(quote.total > Money::zero())\n");
    assert!(!has_placeholders("assert!(quote.total > Money::zero())"));
    assert!(fill_in_note_line("  ", "assert_eq!(total(1), 2)").is_none());
}

#[test]
fn empty_and_not_applicable_text_are_not_placeholders() {
    assert!(!has_placeholders(""));
    assert!(!has_placeholders("not_applicable"));
    assert!(!has_placeholders("assert the exact returned value"));
    let mut out = String::new();
    push_fill_in_note(&mut out, "  ", "not_applicable");
    assert!(out.is_empty(), "{out}");
}

#[test]
fn block_comment_pair_triggers_placeholder_wording() {
    assert!(has_placeholders("assert_eq!(f(/* input */), 1)"));
    assert_eq!(
        fill_in_note_line("- ", "assert_eq!(f(/* input */), 1)").as_deref(),
        Some(format!("- ({FILL_IN_NOTE})").as_str())
    );
}

#[test]
fn division_by_dereference_is_not_a_placeholder_shape() {
    assert!(!has_placeholders("assert_eq!(numerator / *denominator, 1)"));
    assert!(!has_placeholders("x / *y"));
}

#[test]
fn assertion_note_covers_a_placeholder_and_a_drafted_literal_only() {
    let shape = "assert_eq!(total(/* input */), /* expected */)";
    let literal = "assert_eq!(total(100), 90)";
    assert_eq!(assertion_note(shape, true), Some(FILL_IN_NOTE));
    assert_eq!(assertion_note(shape, false), Some(FILL_IN_NOTE));
    assert_eq!(assertion_note(literal, true), Some(DRAFTED_ASSERTION_NOTE));
    assert_eq!(assertion_note(literal, false), None);
}
