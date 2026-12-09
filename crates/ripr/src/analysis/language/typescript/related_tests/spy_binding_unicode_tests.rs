#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

/// A non-ASCII identifier run before `.spyOn(` is measured in bytes, not
/// chars; a char count used to slice inside the multibyte letter.
#[test]
fn a_non_ascii_qualifier_before_the_spy_call_does_not_split_a_char() {
    let name = |qualifier: &str| {
        let body = format!("const spy = {qualifier}.spyOn(mod, 'owner');");
        let start = body.find("spyOn").unwrap_or(0);
        spy_bound_variable_name(&body, start)
    };
    // Must not panic, and must read the same as the ASCII spelling.
    assert_eq!(name("évi"), name("evi"));
}
