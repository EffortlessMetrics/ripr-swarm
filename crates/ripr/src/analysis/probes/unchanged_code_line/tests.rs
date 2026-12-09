#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::{
    LexicalLines, is_inline_block_comment_only_change, is_trailing_line_comment_only_change,
    reads_alone_as_in_file, same_code_context,
};

#[test]
fn a_block_comment_inside_the_line_is_not_code() {
    for (after, before) in [
        (
            "    if total > 100 /* the threshold for big orders */ {",
            "    if total > 100 /* threshold */ {",
        ),
        (
            "    if total > 100 {",
            "    if total > 100 /* threshold */ {",
        ),
        ("    f(a, /* b */ c);", "    f(a, c);"),
        (
            "    let s = \"/* x */\"; /* c */",
            "    let s = \"/* x */\";",
        ),
        ("    if x /* \u{e9}t\u{e9} */ > 1 {", "    if x > 1 {"),
        // A comment beside punctuation, with no space on that side.
        ("    x = y;", "    x = y /* why */;"),
        ("    f(a);", "    f(a /* c */);"),
        ("    f(a, b);", "    f(a /* c */, b);"),
        ("    if total > 100{", "    if total > 100 /* c */{"),
    ] {
        assert!(
            is_inline_block_comment_only_change(after, before),
            "{after:?} vs {before:?}"
        );
    }
    for (after, before) in [
        // Code changed beside the comment.
        (
            "    if total >= 100 /* c */ {",
            "    if total > 100 /* c */ {",
        ),
        // The comment separated two tokens.
        ("    let v = ab;", "    let v = a/* x */b;"),
        ("    let v = a && b;", "    let v = a & /* x */ &b;"),
        ("    let v = a == b;", "    let v = a = /* x */= b;"),
        // A literal moved past a word inside a macro.
        ("    m!(x \"a\" /* c */);", "    m!(\"a\" x);"),
        // A changed string literal, comment or not.
        ("    let s = \"a  b\"; /* c */", "    let s = \"a b\";"),
        // Documentation block comments are attributes.
        ("    f(/** doc */ x);", "    f(x);"),
        ("    f(/*! doc */ x);", "    f(x);"),
        // The line ends inside a block comment or a string.
        ("    f(x); /* open", "    f(x); /* other"),
        ("    let s = \"open", "    let s = \"open /* c */"),
        // `/*` inside a line comment is comment text, and a `///` or
        // `//!` is a documentation attribute.
        ("    flag!(0 /// /* note */", "    flag!(0 // /* note */"),
        ("    flag!(0 // /* b */", "    flag!(0 // /* a */"),
        ("    f(x); //! /* c */", "    f(x); /* c */"),
        // No code, no comment, or no change.
        ("    /* a */", "    /* b */"),
        ("    f(x);", "    f( x );"),
        ("    f(x); /* c */", "    f(x); /* c */"),
    ] {
        assert!(
            !is_inline_block_comment_only_change(after, before),
            "{after:?} vs {before:?}"
        );
    }
}

#[test]
fn a_line_inside_a_multi_line_comment_or_string_does_not_read_alone() {
    let file = "fn f() {\n    /*\n    g(); /* c */\n    */\n    h(); /* c */\n    let s = \"\n    k(); /* c */\n    \";\n}\n";
    let lines = LexicalLines::of(file);
    assert!(reads_alone_as_in_file(&lines, 5, "    h(); /* c */"));
    assert!(!reads_alone_as_in_file(&lines, 3, "    g(); /* c */"));
    assert!(!reads_alone_as_in_file(&lines, 7, "    k(); /* c */"));
    assert!(!reads_alone_as_in_file(&lines, 99, "    h();"));
}

#[test]
fn documentation_comments_are_tokens_not_comments() {
    for (after, before) in [
        ("flag!(0 /// note", "flag!(0 // note"),
        ("flag!(0 // note", "flag!(0 /// note"),
        ("flag!(0 //! note", "flag!(0 // note"),
        ("flag!(0 /// b", "flag!(0 /// a"),
    ] {
        assert!(
            !is_trailing_line_comment_only_change(after, Some(8), before, Some(8)),
            "{after} vs {before}"
        );
    }
    // Four slashes are an ordinary comment.
    assert!(is_trailing_line_comment_only_change(
        "flag!(0 //// note",
        Some(8),
        "flag!(0 // note",
        Some(8)
    ));
}

#[test]
fn equal_text_under_a_moved_comment_or_string_boundary_is_not_the_same_code() {
    let same = |new: &str, new_line, old: &str, old_line| {
        same_code_context(
            &LexicalLines::of(new),
            new_line,
            None,
            &LexicalLines::of(old),
            old_line,
            None,
        )
    };
    let live = "fn f() {\r\n    // disabled\r\n    g();\r\n    //\r\n}\r\n";
    let disabled = "fn f() {\n    /* disabled\n    g();\n    */\n}\n";
    // The statement is live on one side and comment text on the other.
    assert!(!same(live, 3, disabled, 3));
    assert!(!same(disabled, 3, live, 3));
    // Lines outside the moved boundary, and a pure line-ending rewrite.
    assert!(same(live, 1, disabled, 1));
    assert!(same(live, 5, disabled, 5));
    let lf = live.replace("\r\n", "\n");
    for line in 1..=5 {
        assert!(same(live, line, &lf, line), "line {line}");
    }
    // String content on one side, comment text on the other: both mask
    // to blanks, the string columns tell them apart.
    let string = "fn f() {\n    let _s = \"\n    g();\n    \";\n}\n";
    assert!(!same(string, 3, disabled, 3));
    assert!(!same(string, 3, &lf, 3));
    // The same multi-line string on both sides is the same content.
    assert!(same(string, 3, &string.replace('\n', "\r\n"), 3));
    // A line or column outside the file.
    assert!(!same(live, 9, disabled, 3));
    assert!(!same_code_context(
        &LexicalLines::of(live),
        3,
        Some(400),
        &LexicalLines::of(disabled),
        3,
        None
    ));
}
