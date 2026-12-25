#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
use super::{parse_sites, turbofish_names_only};
use crate::analysis::extract::mask_comments_and_strings;

fn sites(body: &str) -> usize {
    parse_sites(body, &mask_comments_and_strings(body), "Version").len()
}

#[test]
fn a_string_literal_parsed_into_the_type_is_a_site() {
    assert_eq!(sites("let v = \"1\".parse::<Version>();"), 1);
    assert_eq!(sites("let v = \"1\" . parse :: < Version > ( );"), 1);
    assert_eq!(sites("let v = r#\"1\"#.parse::<Version>();"), 1);
}

#[test]
fn other_receivers_and_targets_are_not_sites() {
    // Outside a function ripr cannot type an identifier.
    assert_eq!(sites("let v = text.parse::<Version>();"), 0);
    assert_eq!(sites("let v = \"1\".parse::<Other>();"), 0);
    assert_eq!(sites("let v = \"1\".parse::<Version<u8>>();"), 0);
    assert_eq!(sites("let v: Version = \"1\".parse().unwrap();"), 0);
    assert_eq!(sites("let v = \"1\".parse_with::<Version>();"), 0);
    assert_eq!(sites("// \"1\".parse::<Version>()"), 0);
    assert_eq!(sites("let s = \"\\\"1\\\".parse::<Version>()\";"), 0);
    assert_eq!(sites("let v = '\"'.parse::<Version>();"), 0);
    assert_eq!(sites("let v = b\"1\".parse::<Version>();"), 0);
    assert_eq!(sites("let v = br\"1\".parse::<Version>();"), 0);
    assert_eq!(sites("let v = br#\"1\"#.parse::<Version>();"), 0);
    assert_eq!(sites("let v = c\"1\".parse::<Version>();"), 0);
}

#[test]
fn the_turbofish_must_name_only_the_type() {
    assert!(turbofish_names_only("::<Version>()", "Version"));
    assert!(!turbofish_names_only("::<Version>(x)", "Version"));
    assert!(!turbofish_names_only("::<VersionReq>()", "Version"));
    assert!(!turbofish_names_only("()", "Version"));
}

#[test]
fn an_identifier_bound_once_to_a_str_is_a_site() {
    for body in [
        "fn t(text: &str) { text.parse::<Version>(); }",
        "fn t(text: &'static str) { text.parse::<Version>(); }",
        "fn t() { let text = \"1\"; text.parse::<Version>(); }",
        "fn t() { let text: &str = input(); text.parse::<Version>(); }",
    ] {
        assert_eq!(sites(body), 1, "{body}");
    }
}

#[test]
fn an_identifier_that_may_not_be_a_str_is_not_a_site() {
    for body in [
        "fn t(text: String) { text.parse::<Version>(); }",
        "fn t(text: &String) { text.parse::<Version>(); }",
        "fn t(text: &mut str) { text.parse::<Version>(); }",
        "fn t(text: &Raw) { text.parse::<Version>(); }",
        "fn t() { let text = make(); text.parse::<Version>(); }",
        "fn t(text: &str) { let text = Raw; text.parse::<Version>(); }",
        "fn t(value: &Raw) { value.text.parse::<Version>(); }",
        "fn t() { { let text = \"1\"; } text.parse::<Version>(); }",
        "fn t(rows: &[Raw]) { rows.iter().map(|text: &Raw| text.parse::<Version>()); }",
    ] {
        assert_eq!(sites(body), 0, "{body}");
    }
}
