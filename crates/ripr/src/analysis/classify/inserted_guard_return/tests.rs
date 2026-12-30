use super::is_plain_text_test;

#[test]
fn only_one_text_test_with_a_literal_argument_is_read() {
    for condition in [
        "text.starts_with('-')",
        "!text.ends_with(\"kb\")",
        "text.contains(\", \")",
        "text.is_empty()",
    ] {
        assert!(is_plain_text_test(condition), "{condition}");
    }
    for condition in [
        "text.len() > 3",
        "text == \"-\"",
        "text.starts_with(prefix)",
        "text.starts_with('-') && strict",
        "text.contains(\"a\") || text.contains(\"b\")",
        "self.text.is_empty()",
        "text.trim().is_empty()",
        "is_empty(text)",
        "text.is_empty() == strict",
    ] {
        assert!(!is_plain_text_test(condition), "{condition}");
    }
}
