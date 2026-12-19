#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{CALL_ROW_TEXT_LIMIT, call_line_text};

#[test]
fn indentation_only_cut_emits_no_leading_marker() {
    let body = format!("{}price(1) {}", " ".repeat(70), "x".repeat(250));
    let text = call_line_text(&body, 70, "price(1)".len());
    assert!(text.starts_with("price(1)"), "{text}");
    assert!(text.ends_with("..."), "{text}");
}

#[test]
fn cut_content_still_emits_leading_marker() {
    let body = format!("{} price(1) {}", "y".repeat(100), "x".repeat(250));
    let text = call_line_text(&body, 101, "price(1)".len());
    assert!(text.starts_with("..."), "{text}");
}

#[test]
fn multibyte_start_keeps_the_whole_call() {
    // The lead lands inside a 3-byte char; a 238-byte call must still end
    // with its closing parenthesis.
    let call = format!("price({})", "a".repeat(238 - "price()".len()));
    assert_eq!(call.len(), 238);
    for pad in 0..4 {
        let body = format!(
            "{}{}{call} {}",
            "x".repeat(pad),
            "\u{20ac}".repeat(30),
            "z".repeat(50)
        );
        let offset = body.find("price").unwrap_or(0);
        let text = call_line_text(&body, offset, call.len());
        assert!(text.contains(&call), "pad {pad}: {text}");
    }
}

#[test]
fn exact_limit_line_is_whole_and_one_over_is_cut() {
    let call = "price(1)";
    let whole = format!("{call}{}", "x".repeat(CALL_ROW_TEXT_LIMIT - call.len()));
    assert_eq!(whole.len(), CALL_ROW_TEXT_LIMIT);
    assert_eq!(call_line_text(&whole, 0, call.len()), whole);
    let over = format!("{whole}x");
    let cut = call_line_text(&over, 0, call.len());
    assert!(cut.starts_with(call) && cut.ends_with("..."), "{cut}");
    assert!(!cut.contains(&over));
}

#[test]
fn exact_call_length_with_space_before_paren_keeps_the_closing_paren() {
    let spaces = " ".repeat(30);
    let argument = "a".repeat(200);
    let body = format!(
        "{}price{spaces}({argument}) tail {}",
        "p".repeat(80),
        "t".repeat(60)
    );
    let offset = body.find("price").unwrap_or(0);
    let call_len = "price".len() + spaces.len() + argument.len() + 2;
    let text = call_line_text(&body, offset, call_len);
    assert!(text.contains(&format!("({argument})")), "{text}");
}

#[test]
fn ambiguous_call_locations_are_never_boundary_witnesses() {
    let mut calls = super::ObservedCalls::default();
    let file = std::path::Path::new("test_limits.py");
    assert!(!calls.has_locations());
    calls.record(file, 7, None);
    assert!(calls.has_locations());
    assert_eq!(calls.iter().count(), 0);
    calls.record(file, 8, Some("assert eligible(10)"));
    assert_eq!(
        calls.iter().map(|(_, line, _)| *line).collect::<Vec<_>>(),
        [8]
    );
}
