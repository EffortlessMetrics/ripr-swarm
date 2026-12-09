#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::{literal_parse_sites, turbofish_names_only};
use crate::analysis::extract::mask_comments_and_strings;

fn sites(body: &str) -> usize {
    literal_parse_sites(body, &mask_comments_and_strings(body), "Version").len()
}

#[test]
fn a_string_literal_parsed_into_the_type_is_a_site() {
    assert_eq!(sites("let v = \"1\".parse::<Version>();"), 1);
    assert_eq!(sites("let v = \"1\" . parse :: < Version > ( );"), 1);
    assert_eq!(sites("let v = r#\"1\"#.parse::<Version>();"), 1);
}

#[test]
fn other_receivers_and_targets_are_not_sites() {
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
