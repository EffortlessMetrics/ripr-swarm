#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::{
    RUST_NESTING_BUDGET, estimate_rust_nesting, parse_clean_source_file,
    parse_clean_source_file_memoized, rust_nesting_refusal,
};

#[test]
fn memoized_parse_matches_the_direct_parse_for_clean_and_broken_text() {
    let clean = "fn a() { let x = 1; }";
    let broken = "fn a( {";
    for _ in 0..2 {
        let memo = parse_clean_source_file_memoized(clean).map(|p| p.syntax_node().to_string());
        let direct = parse_clean_source_file(clean).map(|p| p.syntax_node().to_string());
        assert_eq!(memo, direct);
        assert!(memo.is_some());
        assert!(parse_clean_source_file_memoized(broken).is_none());
    }
}

#[test]
fn a_repeated_read_of_the_same_text_reuses_one_parse() {
    let text = "fn reuse_probe() { let a = 1; }";
    let before = super::CLEAN_PARSE_MISSES.with(std::cell::Cell::get);
    for _ in 0..3 {
        assert!(parse_clean_source_file_memoized(text).is_some());
    }
    let misses = super::CLEAN_PARSE_MISSES.with(std::cell::Cell::get) - before;
    assert_eq!(misses, 1, "three reads of one text parse it once");
}

#[test]
fn same_length_different_text_is_not_confused() {
    let one = "fn probe_a() { let a = 1; }";
    let two = "fn probe_b() { let a = 1; }";
    assert_eq!(one.len(), two.len());
    let first = parse_clean_source_file_memoized(one).map(|p| p.syntax_node().to_string());
    let second = parse_clean_source_file_memoized(two).map(|p| p.syntax_node().to_string());
    assert_eq!(first.as_deref(), Some(one));
    assert_eq!(second.as_deref(), Some(two));
}

#[test]
fn oversized_text_bypasses_the_memo_but_still_parses() {
    let body = format!("fn big() {{ {} }}", "let a = 1; ".repeat(2 * 1024));
    assert!(body.len() > 16 * 1024);
    assert_eq!(
        parse_clean_source_file_memoized(&body).map(|p| p.syntax_node().to_string()),
        parse_clean_source_file(&body).map(|p| p.syntax_node().to_string()),
    );
}

/// #13494: edition 2024 reads `#"` as a two-byte error token and lexes what
/// follows as code, so a `(` run after it nests the parser although the
/// 2021 reading hides it inside a string. `ripr check` aborted on this
/// shape with a stack overflow; the larger of the two readings must win.
#[test]
fn a_guarded_string_prefix_cannot_hide_nesting_inside_a_string() {
    let hidden_in_2021 = format!(
        "pub fn f(&x#\"elf, y: u32{}) -> u64 {{\n    let r = \"x\";\n}}\n",
        "(".repeat(2 * RUST_NESTING_BUDGET)
    );
    let estimate = estimate_rust_nesting(&hidden_in_2021);
    assert!(
        estimate.depth > RUST_NESTING_BUDGET,
        "2024 reading nests the run: {estimate:?}"
    );
    assert!(rust_nesting_refusal(&hidden_in_2021).is_some());
    assert!(parse_clean_source_file(&hidden_in_2021).is_none());

    // An identifier ending in `r` still reaches the prefix branch.
    let after_identifier = format!(
        "pub fn f(bar#\"elf, y: u32{}) -> u64 {{\n    let r = \"x\";\n}}\n",
        "(".repeat(2 * RUST_NESTING_BUDGET)
    );
    assert!(rust_nesting_refusal(&after_identifier).is_some());

    // The other direction: the 2021 reading closes the string at `x"` and
    // sees the run; the 2024 reading opens a string there and hides it.
    let hidden_in_2024 = format!(
        "fn g() {{ let _ = #\"x\"{}; }}\n",
        "(".repeat(2 * RUST_NESTING_BUDGET)
    );
    assert!(rust_nesting_refusal(&hidden_in_2024).is_some());
}

/// Negative controls for the reserved-prefix reading: a raw string spelled
/// with `#"` holds its parentheses as data, and a shallow body with a stray
/// prefix or a `##` escape is not refused.
#[test]
fn guarded_prefix_readings_leave_raw_strings_and_shallow_bodies_alone() {
    let run = "(".repeat(2 * RUST_NESTING_BUDGET);
    let raw = format!("fn f() {{ let s = r#\"{run}\"#; }}\n");
    assert!(rust_nesting_refusal(&raw).is_none(), "raw string is data");
    let shallow = "fn f(&x#\"elf, y: u32) { let r = \"x\"; }\n";
    assert!(rust_nesting_refusal(shallow).is_none());
    // `##"` is the two-byte token and then a plain string in both
    // readings, so the run stays data; advancing one byte would read it as
    // code.
    let double = format!("fn f() {{ let _ = ##\"{run}\"; }}\n");
    assert!(
        rust_nesting_refusal(&double).is_none(),
        "`##` string is data"
    );
    let escaped = "fn f() { quote::quote! { ##name } }\n";
    assert!(rust_nesting_refusal(escaped).is_none());
    assert!(estimate_rust_nesting(shallow).depth < 16);
}
