#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
//! Issue #16244: a quoted method key after a modifier word, and a regex
//! literal after the `)` of a control head, mask only their own literal.

use super::classifier::ts_mask_literals_and_comments;

#[test]
fn quoted_method_key_after_a_modifier_word_masks_only_the_key() {
    for modifier in [
        "async",
        "public",
        "private",
        "protected",
        "readonly",
        "override",
        "accessor",
        "abstract",
        "declare",
    ] {
        let source =
            format!("class C {{ {modifier} 'k, \"'() {{}} }}\nconst reached = real(); // \"\n");
        let masked = ts_mask_literals_and_comments(&source);
        assert!(
            masked.contains("const reached = real();"),
            "{modifier}: {masked:?}"
        );
        assert!(!masked.contains('"'), "{modifier}: {masked:?}");
    }
    let object = "const o = { async 'k, \"'() {} }; const reached = real(); // \"";
    let masked = ts_mask_literals_and_comments(object);
    assert!(
        masked.contains("const reached = real();"),
        "object: {masked:?}"
    );
}

#[test]
fn regex_after_a_control_head_paren_masks_the_regex_body() {
    for (label, head) in [
        ("if", "if (a) /\"/.test(s);"),
        ("while", "while (a) /\"/.test(s);"),
        ("for", "for (;;) /\"/.test(s);"),
        ("nested head", "if (f(a)) /\"/.test(s);"),
        ("else if", "if (a) {} else if (b) /\"/.test(s);"),
    ] {
        let source = format!("{head} const reached = real(); // \"\n");
        let masked = ts_mask_literals_and_comments(&source);
        assert!(
            masked.contains("const reached = real();"),
            "{label}: {masked:?}"
        );
        assert!(!masked.contains('"'), "{label}: {masked:?}");
    }
}

#[test]
fn division_after_a_non_control_paren_stays_division() {
    for (label, source) in [
        (
            "grouped sum",
            "const h = (a + b) / 2; const reached = real(); const q = n / 3;",
        ),
        (
            "call result",
            "const h = f(a) / 2; const reached = real(); const q = n / 3;",
        ),
        (
            "method named if",
            "const h = o.if(a) / 2; const reached = real(); const q = n / 3;",
        ),
        (
            "after control body",
            "if (a) { x(); } const h = (a) / 2; const reached = real(); const q = n / 3;",
        ),
    ] {
        let masked = ts_mask_literals_and_comments(source);
        assert!(
            masked.contains("const reached = real();"),
            "{label}: {masked:?}"
        );
        assert!(masked.contains("const q = n / 3;"), "{label}: {masked:?}");
    }
}

#[test]
fn comments_and_whitespace_between_a_control_head_and_its_regex_keep_the_regex() {
    for (label, head) in [
        ("block comment", "if (a) /* c */ /\"/.test(s);"),
        ("line comment", "if (a) // c\n /\"/.test(s);"),
        ("spaced", "if (a)\n\n   /\"/.test(s);"),
    ] {
        let source = format!("{head} const reached = real(); // \"\n");
        let masked = ts_mask_literals_and_comments(&source);
        assert!(
            masked.contains("const reached = real();"),
            "{label}: {masked:?}"
        );
        assert!(!masked.contains('"'), "{label}: {masked:?}");
    }
}
