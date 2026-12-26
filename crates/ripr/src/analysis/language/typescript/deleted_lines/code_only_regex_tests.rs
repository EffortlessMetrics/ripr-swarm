#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{code_only, paren_delta};

#[test]
fn regex_literal_parens_do_not_count() {
    assert_eq!(paren_delta(&code_only(r"const re = /\(/;")), 0);
    assert_eq!(paren_delta(&code_only("const re = /[(]/;")), 0);
    assert!(
        !code_only(r"const re = /\(/;").contains('('),
        "escaped paren inside /\\\\(/ must not remain in code: {:?}",
        code_only(r"const re = /\(/;")
    );
    assert!(
        !code_only("const re = /[(]/;").contains('('),
        "class paren inside /[(]/ must not remain in code: {:?}",
        code_only("const re = /[(]/;")
    );
}

#[test]
fn division_parens_stay_in_code() {
    let code = code_only("total = (a + b) / (c);");
    assert_eq!(code, "total = (a + b) / (c);");
    assert_eq!(paren_delta(&code), 0);
    let after_paren = code_only("total = (a + b) / 2;");
    assert_eq!(after_paren, "total = (a + b) / 2;");
}

#[test]
fn regex_inside_a_string_is_not_stripped_as_a_literal() {
    let code = code_only(r#"const msg = "/(/";"#);
    assert_eq!(code, r#"const msg = "";"#);
    assert_eq!(paren_delta(&code), 0);
    assert!(
        code.ends_with(r#"";"#),
        "string close and semicolon must survive: {code:?}"
    );
}

#[test]
fn keyword_before_slash_opens_a_regex() {
    assert_eq!(paren_delta(&code_only("return /(/;")), 0);
    assert_eq!(paren_delta(&code_only("typeof /(/;")), 0);
}

#[test]
fn a_standalone_regex_keeps_a_token_while_comments_stay_empty() {
    use super::should_ignore_typescript_changed_line as ignored;

    for regex in ["/[a-z]{2,}$/;", r"/[/(]a\//;", "/x/ // comment"] {
        assert!(!ignored(&code_only(regex)), "{regex}");
        assert_eq!(paren_delta(&code_only(regex)), 0, "{regex}");
    }
    for comment in ["// /fake/", "/* /fake/ */", ";"] {
        assert!(ignored(&code_only(comment)), "{comment}");
    }
}
