#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
use super::{parse_sites, receiver_value_is_known, spells_from_str_of, turbofish_names_only};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{SharedFactSlice, TestSummary};
use std::path::PathBuf;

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

#[test]
fn from_str_is_spelled_for_the_whole_type_name_only() {
    let crates = std::collections::BTreeSet::from(["app".to_string()]);
    for text in [
        "Size::from_str(\"1\")",
        "Size :: from_str (\"1\")",
        "r#Size::from_str(\"1\")",
        "app::Size::from_str(\"1\")",
        "crate::units::Size::from_str(\"1\")",
        "<Size>::from_str(\"1\")",
        "<Size as FromStr>::from_str(\"1\")",
        "<app::Size as std::str::FromStr>::from_str(\"1\")",
        "< Size  as  ::core::str::FromStr >:: from_str(\"1\")",
        "Ok::<_, ()>(Size::from_str(\"1\"))",
    ] {
        assert!(spells_from_str_of(text, "Size", &crates), "{text}");
    }
    for text in [
        "BigSize::from_str(\"1\")",
        "SizeBig::from_str(\"1\")",
        "Size::Big::from_str(\"1\")",
        "other::Size::from_str(\"1\")",
        "<BigSize as FromStr>::from_str(\"1\")",
        "<Size as Parse>::from_str(\"1\")",
        "<Vec<Size> as FromStr>::from_str(\"1\")",
        "<Big as Has>::Size::from_str(\"1\")",
        "Size::from_string(\"1\")",
        "load(\"Size::from_str\")",
    ] {
        assert!(!spells_from_str_of(text, "Size", &crates), "{text}");
    }
}

fn body_of(name: &str, start_line: usize, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/sizes.rs"),
        start_line,
        end_line: start_line + body.lines().count(),
        body: body.into(),
        calls: SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: SharedFactSlice::empty(),
        attrs: SharedFactSlice::empty(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn a_closure_parameter_is_never_a_known_receiver() {
    let test = body_of("t", 20, "fn t() { check(\"7\"); }");
    let own = body_of("check", 1, "fn check(s: &str) { s.parse::<Version>(); }");
    let closure = body_of(
        "check",
        1,
        "fn check(a: &str) { let f = |s: &str| s.parse::<Version>(); }",
    );
    assert!(receiver_value_is_known(&test, &own, "s"));
    assert!(!receiver_value_is_known(&test, &closure, "s"));
}
