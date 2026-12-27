#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
use super::{dead_flags_of, live_body};

fn live(body: &str) -> String {
    live_body(body)
}

#[test]
fn straight_line_code_is_untouched() {
    let body = "let m = Merge { n: 1 };\nassert_eq!(m.to_string(), \"x\");";
    assert_eq!(live(body), body);
}

#[test]
fn conditional_and_loop_bodies_with_unknown_conditions_stay_live() {
    for body in [
        "if cond { m.to_string(); }",
        "const OFF: bool = false; if OFF { m.to_string(); }",
        "for _ in 0..0 { m.to_string(); }",
        "if false || cond { m.to_string(); }",
        "if cfg!(any()) { m.to_string(); }",
        "let f = || m.to_string(); f();",
        "fn go() -> String { m.to_string() } go();",
        "if c { return; } m.to_string();",
        "let f = || return 1; f(); m.to_string();",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
}

#[test]
fn a_literal_false_block_is_dead_but_its_else_is_live() {
    let out = live("if false { a.to_string(); } else { b.to_string(); }");
    assert!(!out.contains("a.to_string"), "{out}");
    assert!(out.contains("b.to_string"), "{out}");
    assert!(!live("while false { m.to_string(); }").contains("to_string"));
    assert!(!live("if x { } else if false { m.to_string(); }").contains("to_string"));
}

#[test]
fn disabled_cfg_statements_are_dead() {
    assert!(!live("#[cfg(any())]\n{ m.to_string(); }").contains("to_string"));
    assert!(!live("#[cfg(false)] m.to_string();").contains("to_string"));
    let kept = live("#[cfg(any())] a.to_string(); b.to_string();");
    assert!(
        !kept.contains("a.to_string") && kept.contains("b.to_string"),
        "{kept}"
    );
    assert!(live("#[cfg(unix)] m.to_string();").contains("to_string"));
}

#[test]
fn an_unmentioned_nested_fn_or_closure_is_dead() {
    assert!(!live("a(); fn unused() -> String { m.to_string() }").contains("m.to_string"));
    assert!(!live("let _f = || m.to_string();").contains("to_string"));
    assert!(!live("let _ = move || { m.to_string() };").contains("to_string"));
    assert!(live("let f = || m.to_string(); let s = f();").contains("to_string"));
    assert!(live("fn used() -> String { m.to_string() } used();").contains("to_string"));
}

#[test]
fn statements_after_a_top_level_return_are_dead() {
    let out = live("a.to_string(); return; b.to_string();");
    assert!(
        out.contains("a.to_string") && !out.contains("b.to_string"),
        "{out}"
    );
    let wrapped = live("{ a.to_string(); return; b.to_string(); }");
    assert!(
        wrapped.contains("a.to_string") && !wrapped.contains("b.to_string"),
        "{wrapped}"
    );
    assert_eq!(
        live("{ if c { return; } a.to_string(); }"),
        "{ if c { return; } a.to_string(); }"
    );
}

#[test]
fn the_tests_own_fn_wrapper_is_not_a_nested_fn() {
    for body in [
        "#[test]\nfn straight() {\n    assert_eq!(m.to_string(), \"x\");\n}",
        "fn straight() { m.to_string(); }",
        "pub async fn straight() { m.to_string(); }",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    let out = live("#[test]\nfn t() {\n    a.to_string();\n    return;\n    b.to_string();\n}");
    assert!(
        out.contains("a.to_string") && !out.contains("b.to_string"),
        "{out}"
    );
    let nested =
        live("#[test]\nfn t() {\n    fn unused() { m.to_string(); }\n    a.to_string();\n}");
    assert!(
        !nested.contains("m.to_string") && nested.contains("a.to_string"),
        "{nested}"
    );
}

#[test]
fn methods_of_a_local_impl_or_trait_are_implicitly_called_and_stay_live() {
    for body in [
        "a(); impl Drop for Guard { fn drop(&mut self) { m.to_string(); } }",
        "a(); unsafe impl Send for Guard { fn poke(&self) { m.to_string(); } }",
        "a(); impl<T> From<T> for Guard { fn from(t: T) -> Self { m.to_string(); Guard } }",
        "a(); trait Tr { fn go(&self) { m.to_string(); } }",
        "a(); pub(crate) trait Tr { fn go(&self) { m.to_string(); } }",
        "#[test]\nfn t() {\n    a();\n    impl Drop for Guard { fn drop(&mut self) { m.to_string(); } }\n}",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    // A free nested fn next to an impl is still judged, and an
    // `-> impl Trait` return type is not an item impl.
    let out = live("a(); impl Drop for G { fn drop(&mut self) {} } fn unused() { m.to_string(); }");
    assert!(!out.contains("m.to_string"), "{out}");
    let out = live("a(); fn unused() -> impl Fn() { fn inner() { m.to_string(); } || {} }");
    assert!(!out.contains("m.to_string"), "{out}");
}

#[test]
fn a_test_fn_with_any_modifier_is_the_wrapper_not_a_nested_fn() {
    for body in [
        "pub(crate) fn t() { m.to_string(); }",
        "pub(in crate::a) fn t() { m.to_string(); }",
        "const fn t() { m.to_string(); }",
        "extern \"C\" fn t() { m.to_string(); }",
        "#[test]\npub const unsafe extern \"C\" fn t() { m.to_string(); }",
        "#[test]\npub(crate) async fn t() { m.to_string(); }",
        // A leading header this reader cannot parse judges no nested fn.
        "const X: u32 = 1; fn unused() { m.to_string(); }",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    // The same wrapper still has its own dead code judged.
    let out = live("pub(crate) fn t() { a.to_string(); return; b.to_string(); }");
    assert!(
        out.contains("a.to_string") && !out.contains("b.to_string"),
        "{out}"
    );
}

#[test]
fn impl_headers_with_brackets_or_const_braces_still_shield_their_methods() {
    for body in [
        "a(); impl Drop for G<[u8; 4]> { fn drop(&mut self) { m.to_string(); } }",
        "a(); impl Iterator for S where X: Y<[u8; 2]> { fn next(&mut self) -> Option<u8> { m.to_string(); None } }",
        "a(); impl Foo<{ 1 }> for G { fn go(&self) { m.to_string(); } }",
        "a(); impl<const N: usize> Foo<{ N }> for G { fn go(&self) { m.to_string(); } }",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    let out = live("a(); impl Foo<{ 1 }> for G { fn go(&self) {} } fn unused() { m.to_string(); }");
    assert!(!out.contains("m.to_string"), "{out}");
}

#[test]
fn items_after_a_return_are_hoisted_and_stay_live() {
    for body in [
        "let s = helper(); return; fn helper() -> String { m.to_string() }",
        "a(); return; impl Drop for G { fn drop(&mut self) { m.to_string(); } }",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    let out = live("helper(); return; b.to_string(); fn helper() { c.to_string(); }");
    assert!(
        !out.contains("b.to_string") && out.contains("c.to_string"),
        "{out}"
    );
    let out = live("a(); return; #[derive(Debug)] struct S; b.to_string();");
    assert!(
        out.contains("struct S") && !out.contains("b.to_string"),
        "{out}"
    );
}

#[test]
fn hoisted_items_with_const_generic_braces_after_a_return_stay_live() {
    for body in [
        "a(); return; impl Drop for G<{ N }> { fn drop(&mut self) { m.to_string(); } }",
        "let s = h(); return; fn h() -> Foo<{ 3 }> { m.to_string() }",
        "a(); return; impl<const N: usize> Tr<{ N }, [u8; 2]> for G { fn go(&self) { m.to_string(); } }",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    let out = live("a(); return; b.to_string(); impl Foo<{ 1 }> for G {}");
    assert!(
        out.contains("impl Foo") && !out.contains("b.to_string"),
        "{out}"
    );
}

#[test]
fn rustfmt_where_clauses_with_trailing_commas_do_not_hide_the_body() {
    for body in [
        "a(); impl<T> Drop for G<T>\nwhere\n    T: Clone,\n{\n    fn drop(&mut self) { m.to_string(); }\n}",
        "a(); trait Tr<T>\nwhere\n    T: Clone,\n{\n    fn go(&self) { m.to_string(); }\n}",
        "a(); impl<F> Run for G<F>\nwhere\n    F: Fn() -> u8,\n{\n    fn run(&self) { m.to_string(); }\n}",
        "a(); return; impl<T> Drop for G<T>\nwhere\n    T: Clone,\n{\n    fn drop(&mut self) { m.to_string(); }\n}",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    let out = live(
        "a(); impl<T> Drop for G<T>\nwhere\n    T: Clone,\n{\n    fn drop(&mut self) {}\n}\nfn unused() { m.to_string(); }",
    );
    assert!(!out.contains("m.to_string"), "{out}");
}

#[test]
fn a_nested_fn_named_only_in_a_string_or_comment_stays_live() {
    for body in [
        "#[serde(default = \"make_default\")] struct S; fn make_default() { m.to_string(); }",
        "a(); // keep make_default\nfn make_default() { m.to_string(); }",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
    let out = live("a(); fn unmentioned() { m.to_string(); }");
    assert!(!out.contains("m.to_string"), "{out}");
}

#[test]
fn trailing_items_after_the_test_fn_judge_no_nested_fn() {
    let body = "#[test] fn t() { m.to_string(); } fn other() { c.to_string(); }";
    assert_eq!(live(body), body);
}

#[test]
fn a_nested_mod_is_not_judged() {
    let body = "a(); mod tests { #[test] fn t() { m.to_string(); } }";
    assert_eq!(live(body), body);
}

#[test]
fn length_and_lines_are_preserved() {
    let body = "a.to_string();\nif false {\n  é.to_string();\n}\nb.to_string();";
    let out = live(body);
    assert_eq!(out.len(), body.len());
    assert_eq!(out.matches('\n').count(), body.matches('\n').count());
}

#[test]
fn dead_flags_mark_only_lines_made_wholly_of_dead_code() {
    let body =
        "fn fmt() {\n    if false {\n        write!(f, \"a\")?;\n    }\n    write!(f, \"b\")\n}";
    let flags = dead_flags_of(body);
    // The block's inner statement is dead; the live write and the
    // function frame are not.
    assert_eq!(flags.get(2), Some(&true), "{flags:?}");
    assert_eq!(flags.get(4), Some(&false), "{flags:?}");
    assert_eq!(flags.first(), Some(&false), "{flags:?}");
}

#[test]
fn a_line_with_any_live_code_is_not_dead() {
    // One row holding both a dead block and its live else.
    let body = "fn fmt() {\n    if false { a(); } else { b(); }\n}";
    let flags = dead_flags_of(body);
    assert_eq!(flags.get(1), Some(&false), "{flags:?}");
}

#[test]
fn blank_and_comment_only_lines_are_not_dead_code() {
    let body = "fn fmt() {\n    if false {\n\n        // note\n        a();\n    }\n}";
    let flags = dead_flags_of(body);
    assert_eq!(flags.get(2), Some(&false), "blank line: {flags:?}");
    assert_eq!(flags.get(3), Some(&false), "comment line: {flags:?}");
    assert_eq!(flags.get(4), Some(&true), "dead statement: {flags:?}");
}

#[test]
fn dead_flags_mark_statements_after_a_top_level_return() {
    let body = "fn fmt() {\n    return Ok(());\n    write!(f, \"x\")\n}";
    let flags = dead_flags_of(body);
    assert_eq!(flags.get(1), Some(&false), "{flags:?}");
    assert_eq!(flags.get(2), Some(&true), "{flags:?}");
}

#[test]
fn an_unknown_condition_leaves_every_line_live() {
    let body = "fn fmt() {\n    if cond {\n        a();\n    }\n}";
    assert!(dead_flags_of(body).iter().all(|dead| !dead));
}

#[test]
fn dead_flags_judge_a_body_with_a_multi_byte_character() {
    // Masking keeps byte offsets, so a multi-byte character does not
    // shift the line judgment.
    let body = "fn fmt() {\n    if false {\n        é();\n    }\n}";
    assert_eq!(live_body(body).len(), body.len());
    let flags = dead_flags_of(body);
    assert_eq!(
        flags.get(2),
        Some(&true),
        "aligned bodies still judge: {flags:?}"
    );
}

#[test]
fn a_live_line_closing_a_multi_line_string_is_not_dead() {
    // The second row ends the string literal and then calls `bump`: it is
    // code. Masking each line alone would read its leading quote as the
    // start of a string and call the whole row dead.
    let body = "fn fmt() {\n    write!(f, \"total:\n{}\n\", bump(self.n))\n}";
    let flags = dead_flags_of(body);
    assert!(flags.iter().all(|dead| !dead), "{flags:?}");
}

#[test]
fn a_dead_line_inside_a_multi_line_string_context_still_judges() {
    // A dead block after a live multi-line string: the dead statement is
    // dead, the string rows and the closing code row are not.
    let body = "fn fmt() {\n    let s = \"a\n\";\n    if false {\n        b();\n    }\n}";
    let flags = dead_flags_of(body);
    assert_eq!(flags.get(2), Some(&false), "string close row: {flags:?}");
    assert_eq!(flags.get(4), Some(&true), "dead statement: {flags:?}");
}

#[test]
fn a_cfg_false_statement_is_dead() {
    let body = "fn fmt() {\n    #[cfg(any())]\n    a();\n    b();\n}";
    let flags = dead_flags_of(body);
    assert_eq!(flags.get(2), Some(&true), "{flags:?}");
    assert_eq!(flags.get(3), Some(&false), "{flags:?}");
}

#[test]
fn a_never_called_closure_and_an_unmentioned_nested_fn_are_dead() {
    let body = "fn fmt() {\n    let unused = || a();\n    fn orphan() { b(); }\n    c();\n}";
    let flags = dead_flags_of(body);
    assert_eq!(flags.get(1), Some(&true), "closure: {flags:?}");
    assert_eq!(flags.get(2), Some(&true), "nested fn: {flags:?}");
    assert_eq!(flags.get(3), Some(&false), "live call: {flags:?}");
}

#[test]
fn a_called_closure_and_a_mentioned_nested_fn_stay_live() {
    let body = "fn fmt() {\n    let used = || a();\n    used();\n    fn helper() { b(); }\n    helper();\n}";
    let flags = dead_flags_of(body);
    assert!(flags.iter().all(|dead| !dead), "{flags:?}");
}

#[test]
fn a_stringify_argument_is_dead() {
    for body in [
        "let _ = stringify!(m.to_string());",
        "let _ = stringify![format!(\"{}\", m)];",
        "let _ = stringify! { m.to_string() };",
        "let _ = std::stringify!(m.to_string());",
        "let _ = ::core::stringify!(m.to_string());",
    ] {
        assert!(
            !live(body).contains("to_string") && !live(body).contains("format"),
            "{body}"
        );
        assert_eq!(live(body).len(), body.len(), "{body}");
    }
    // Code beside the macro, and the macro name itself, stay live.
    let out = live("let _ = (stringify!(a.to_string()), b.to_string());");
    assert!(
        !out.contains("a.to_string") && out.contains("b.to_string"),
        "{out}"
    );
}

#[test]
fn a_stringify_from_another_path_or_in_a_string_stays_live() {
    for body in [
        "let _ = my::stringify!(m.to_string());",
        "let _ = a::std::stringify!(m.to_string());",
        "let _ = mystringify!(m.to_string());",
        "let s = \"stringify!(\"; m.to_string();",
    ] {
        assert_eq!(live(body), body, "{body}");
    }
}

#[test]
fn a_changed_fmt_line_inside_stringify_is_dead() {
    let body = "fn fmt() {\n    let _ = stringify!(\n        a()\n    );\n    b();\n}";
    let flags = dead_flags_of(body);
    assert_eq!(flags.get(2), Some(&true), "{flags:?}");
    assert_eq!(flags.get(4), Some(&false), "{flags:?}");
}
