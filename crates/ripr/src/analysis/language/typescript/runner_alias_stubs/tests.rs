#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::AliasPattern;

fn regex_target(regex: &str, specifier: &str, target: &str) -> Option<String> {
    AliasPattern::regex(regex)?.substituted(specifier, target)
}

#[test]
fn a_string_key_matches_the_specifier_or_a_path_below_it() {
    let alias = |key: &str, specifier: &str| {
        AliasPattern::Prefix(key.to_string()).substituted(specifier, "./stub")
    };
    assert_eq!(alias("@scope/a", "@scope/a").as_deref(), Some("./stub"));
    assert_eq!(
        alias("@scope/a", "@scope/a/sub").as_deref(),
        Some("./stub/sub")
    );
    assert_eq!(alias("@/", "@/api").as_deref(), Some("./stubapi"));
    assert_eq!(alias("@scope/a", "@scope/ab"), None);
}

#[test]
fn a_regex_key_honours_its_anchors_and_single_group() {
    let target = "<rootDir>/stub";
    assert!(regex_target("^@scope\\/a$", "@scope/a", target).is_some());
    assert!(regex_target("^@scope/a$", "@scope/a/sub", target).is_none());
    assert!(regex_target("^scope/a$", "@scope/a", target).is_none());
    assert!(regex_target("scope/a", "@scope/a/sub", target).is_some());
    assert_eq!(
        regex_target("^@/(.*)$", "@/api/client", "<rootDir>/src/$1").as_deref(),
        Some("<rootDir>/src/api/client")
    );
    assert_eq!(
        regex_target("^@/(.+)\\.js$", "@/api.js", "<rootDir>/src/$1").as_deref(),
        Some("<rootDir>/src/api")
    );
    assert!(regex_target("^@/(.+)\\.js$", "@/api.ts", target).is_none());
}

#[test]
fn a_regex_beyond_the_modeled_shapes_is_not_read() {
    for regex in [
        "\\.(css|less)$",
        "^@scope/[ab]$",
        "^(.*)$",
        "^@/(.*)/(.*)$",
        "^\\w+$",
    ] {
        assert_eq!(AliasPattern::regex(regex), None, "{regex}");
    }
}
