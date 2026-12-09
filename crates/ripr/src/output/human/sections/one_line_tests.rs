#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::{LINE_BUDGET, one_line};

#[test]
fn one_line_closes_a_long_open_code_span_instead_of_dropping_it() {
    // #4411 review: cutting before a long span's backtick reduced
    // "see `xxxx…` then" to "see…".
    let text = format!("see `{}` then", "x".repeat(200));
    let rendered = one_line(&text);
    assert!(rendered.starts_with("see `xxxx"), "{rendered}");
    assert!(rendered.ends_with("…`"), "{rendered}");
    assert_eq!(rendered.matches('`').count() % 2, 0, "{rendered}");
}

#[test]
fn one_line_truncates_at_a_word_boundary() {
    // Rewalk W4: the Python digest cut "places amount" to "places amo…".
    let text = format!("{} places amount at the boundary", "word ".repeat(34));
    let rendered = one_line(&text);
    assert!(rendered.ends_with("places…"), "{rendered}");
    assert!(rendered.chars().count() <= LINE_BUDGET + 1);
}

#[test]
fn one_line_never_leaves_a_code_span_open() {
    // Rewalk (TypeScript): the safe-next-action reason ended
    // "the observed call input `discountedTotal(…" with an open span.
    let text = format!(
        "{}missing discriminator `amount == DISCOUNT_THRESHOLD` is absent",
        "word ".repeat(29)
    );
    let rendered = one_line(&text);
    assert_eq!(rendered.matches('`').count() % 2, 0, "{rendered}");
    assert!(rendered.ends_with("missing discriminator…"), "{rendered}");
}

#[test]
fn one_line_cuts_an_unbroken_token_hard() {
    let rendered = one_line(&"x".repeat(LINE_BUDGET + 20));
    assert_eq!(rendered.chars().count(), LINE_BUDGET + 1);
    assert!(rendered.ends_with('…'));
}
