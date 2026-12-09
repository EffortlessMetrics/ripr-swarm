#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::{
    NESTING_REFUSAL_ESTIMATES, PARSE_CACHE_ENTRIES, RUST_NESTING_BUDGET, nesting_parse_calls,
    parse_clean_source_file, parse_source_file_checked, rust_nesting_refusal,
};

fn estimates() -> usize {
    NESTING_REFUSAL_ESTIMATES.with(std::cell::Cell::get)
}

/// #15396: a clean text the parse memo holds is estimated once, however
/// often it is asked for, and every answer is the parse a fresh call gives.
#[test]
fn a_memoized_clean_text_skips_the_nesting_estimate_on_later_calls() {
    let text = "fn nesting_memo_probe_15396() { if a { b } else if c { d } }\n";
    let before = estimates();
    for _ in 0..5 {
        let parse = parse_clean_source_file(text).map(|p| p.syntax_node().to_string());
        assert_eq!(parse.as_deref(), Some(text));
    }
    assert_eq!(
        estimates() - before,
        1,
        "a memoized clean text was re-estimated"
    );
}

/// A text parsed without the budget check (straight through
/// `parse_source_file_checked`) is not marked, so the first clean ask
/// still estimates it; a text over the budget is refused and estimated on
/// every call because it is never marked.
#[test]
fn only_a_text_that_passed_the_estimate_is_marked() {
    let unchecked = "fn nesting_memo_unchecked_15396() { let x = 1; }\n";
    let calls = nesting_parse_calls();
    for _ in 0..2 {
        assert_eq!(parse_source_file_checked(unchecked).1, 0);
    }
    assert_eq!(
        nesting_parse_calls() - calls,
        2,
        "count the direct cache hit too"
    );
    let before = estimates();
    assert!(parse_clean_source_file(unchecked).is_some());
    assert!(parse_clean_source_file(unchecked).is_some());
    assert_eq!(
        estimates() - before,
        1,
        "an unchecked memo entry skipped the estimate"
    );

    let deep = format!(
        "fn nesting_memo_deep_15396() {{ let _ = {}1{}; }}\n",
        "(".repeat(RUST_NESTING_BUDGET + 8),
        ")".repeat(RUST_NESTING_BUDGET + 8)
    );
    assert!(
        rust_nesting_refusal(&deep).is_some(),
        "fixture must exceed the budget"
    );
    let before = estimates();
    let calls = nesting_parse_calls();
    for _ in 0..3 {
        assert!(parse_clean_source_file(&deep).is_none());
    }
    assert_eq!(
        nesting_parse_calls(),
        calls,
        "refused text reached the parser"
    );
    assert_eq!(
        estimates() - before,
        3,
        "a refused text was served from the memo"
    );
}

/// A marked text pushed out of the memo is estimated again on its next ask.
#[test]
fn an_evicted_text_is_estimated_again() {
    let target = "fn nesting_memo_evicted_15396() {}\n";
    assert!(parse_clean_source_file(target).is_some());
    for n in 0..PARSE_CACHE_ENTRIES {
        let filler = format!("fn nesting_memo_filler_15396_{n}() {{}}\n");
        assert!(parse_clean_source_file(&filler).is_some());
    }
    let before = estimates();
    assert!(parse_clean_source_file(target).is_some());
    assert_eq!(
        estimates() - before,
        1,
        "an evicted text skipped the estimate"
    );
}
