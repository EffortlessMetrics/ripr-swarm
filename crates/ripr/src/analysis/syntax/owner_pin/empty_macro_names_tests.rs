use super::*;
use crate::analysis::syntax::nesting_parse_calls;

const EMPTY_MACRO: &str = "macro_rules! discard { ($($t:tt)*) => {}; }\nfn f() { discard!(1); }\n";

/// #18913: only a `macro_rules!` item can be an empty catch-all, so a source
/// that never spells the keyword is answered from its text without a parse.
#[test]
fn a_source_without_macro_rules_names_no_empty_macro_and_is_not_parsed() {
    let plain = "fn f() -> usize { 1 }\n#[test]\nfn t() { assert_eq!(f(), 1); }\n";
    let before = nesting_parse_calls();
    assert_eq!(local_empty_macro_names(plain), BTreeSet::new());
    assert_eq!(nesting_parse_calls(), before);
}

/// The control: a source that spells the keyword is still parsed and its
/// empty catch-all is still named.
#[test]
fn a_source_with_an_empty_macro_rules_is_parsed_and_named() {
    let before = nesting_parse_calls();
    assert_eq!(
        local_empty_macro_names(EMPTY_MACRO),
        BTreeSet::from(["discard".to_string()])
    );
    assert_eq!(nesting_parse_calls(), before + 1);
}

/// A raw-identifier spelling still holds the keyword text, so the text check
/// hands it to the parser like any other spelling.
#[test]
fn a_raw_spelling_of_the_keyword_still_reaches_the_parser() {
    let raw = "fn r#macro_rules() {}\n";
    let before = nesting_parse_calls();
    assert_eq!(local_empty_macro_names(raw), BTreeSet::new());
    assert_eq!(nesting_parse_calls(), before + 1);
}
