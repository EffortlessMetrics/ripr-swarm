#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::at_test_top_level;

#[test]
fn only_the_body_top_level_is_top_level() {
    let body = "fn t() {\n    a();\n    if x { b(); }\n    let f = || { c(); };\n    d();\n}";
    // Offset of the first `needle`; a missing one lands at the end, which
    // is the body's closing depth and fails the asserts below.
    let offset = |text: &str, needle: &str| text.split(needle).next().map_or(0, str::len);
    let at = |needle: &str| at_test_top_level(body, offset(body, needle));
    assert!(at("a()") && at("d()"));
    assert!(!at("b()") && !at("c()"));
    let gated =
        "fn t() {\n    #[cfg(any())]\n    drop(g);\n    let f = || drop(h);\n    keep(k);\n}";
    assert!(!at_test_top_level(gated, offset(gated, "drop(g")));
    assert!(!at_test_top_level(gated, offset(gated, "drop(h")));
    assert!(at_test_top_level(gated, offset(gated, "keep(k")));
    let bare = "a(); { b(); }";
    assert!(at_test_top_level(bare, 0));
    assert!(!at_test_top_level(bare, offset(bare, "b()")));
}

#[test]
fn an_earlier_exit_refuses_the_top_level() {
    let offset = |text: &str, needle: &str| text.split(needle).next().map_or(0, str::len);
    let top_level = |exit: &str| {
        let body = format!("fn t() {{\n    {exit}\n    drop(g);\n}}");
        at_test_top_level(&body, offset(&body, "drop(g"))
    };
    assert!(!top_level("if c.get() == 0 { return; }"));
    assert!(!top_level("let v = parse()?;"));
    assert!(!top_level("if c { panic!(\"no\"); }"));
    assert!(!top_level("if c { unreachable!(); }"));
    // Names that merely contain an exit word do not refuse.
    assert!(top_level("let returned = 1; let not_panic = 2;"));
    assert!(top_level("keep(k);"));
    // An exit after the point does not refuse it.
    let after = "fn t() {\n    drop(g);\n    if c { return; }\n}";
    assert!(at_test_top_level(after, offset(after, "drop(g")));
}

#[test]
fn every_exit_macro_and_only_a_whole_exit_word_refuses() {
    let offset = |text: &str, needle: &str| text.split(needle).next().map_or(0, str::len);
    let top_level = |exit: &str| {
        let body = format!("fn t() {{\n    {exit}\n    drop(g);\n}}");
        at_test_top_level(&body, offset(&body, "drop(g"))
    };
    assert!(!top_level("if c { todo!(); }"));
    assert!(!top_level("if c { unimplemented!(\"later\"); }"));
    // Whitespace may separate the macro name from its `!`.
    assert!(!top_level("if c { panic !(\"no\"); }"));
    // An exit word without `!` names something else.
    assert!(top_level("let hook = std::panic::take_hook();"));
    assert!(top_level("let todo = 1; let unreachable = 2;"));
    // `return` inside a longer name, on either side.
    assert!(top_level("let no_return = 1;"));
    assert!(top_level("let return_code = 1;"));
}

#[test]
fn the_fn_header_is_outside_the_body() {
    let offset = |text: &str, needle: &str| text.split(needle).next().map_or(0, str::len);
    // A `?` in a header bound is not an early exit.
    let generic = "fn t<T: ?Sized>() {\n    drop(g);\n}";
    assert!(at_test_top_level(generic, offset(generic, "drop(g")));
    // A point in the header is not in the body.
    assert!(!at_test_top_level(generic, 0));
    // Only the word `fn` makes the first brace the body's own: after a
    // name that merely starts with it, the brace opens a nested block.
    let block = "fnmatch(a, b); drop(g); { inner(h); }";
    assert!(at_test_top_level(block, offset(block, "drop(g")));
    assert!(!at_test_top_level(block, offset(block, "inner(h")));
}

#[test]
fn a_statement_starts_after_the_last_separator() {
    let offset = |text: &str, needle: &str| text.split(needle).next().map_or(0, str::len);
    // A block that ends without `;` still ends its statement, so its
    // `|` and its attribute do not reach the next one.
    let after_match = "fn t() {\n    match x { A | B => (), _ => () }\n    drop(g);\n}";
    assert!(at_test_top_level(
        after_match,
        offset(after_match, "drop(g")
    ));
    let after_block = "fn t() {\n    #[allow(unused)] { keep(k) }\n    drop(g);\n}";
    assert!(at_test_top_level(
        after_block,
        offset(after_block, "drop(g")
    ));
    // Inside one statement, an earlier `|` or a leading attribute refuses.
    let argument = "fn t() {\n    run(|| 1, drop(g));\n}";
    assert!(!at_test_top_level(argument, offset(argument, "drop(g")));
    let attributed = "fn t() {\n    #[cfg(any())] let n = drop(g);\n}";
    assert!(!at_test_top_level(attributed, offset(attributed, "drop(g")));
}
