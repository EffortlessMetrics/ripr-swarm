#![cfg(not(ripr_lib_test_skip = "analysis::classify::helper_transfer"))]
//! Method-call receiver shapes the helper chain binds (#15301): `self` after
//! any non-path character, and a constructed receiver on earlier lines of a
//! rustfmt-chained call.

use super::*;
use crate::analysis::facts::OwnedRustIndex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn index_of(files: &[(&str, &str)]) -> Result<RustIndex, String> {
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    let mut by_file = BTreeMap::new();
    for (path, source) in files {
        let facts =
            crate::analysis::syntax::ra::summarize_file_with_parser(Path::new(path), source)?;
        functions.extend(facts.functions.clone());
        tests.extend(facts.tests.clone());
        by_file.insert(PathBuf::from(path), facts);
    }
    Ok(RustIndex::from_owned(OwnedRustIndex {
        functions,
        tests,
        files: by_file,
        ..Default::default()
    }))
}

const TYPE: &str = "pub struct P { s: u64 }\n";

/// The callers resolved above `unit`, nearest first, and the chain.
fn hops_above_unit(files: &[(&str, &str)]) -> Result<(Vec<String>, HelperChain), String> {
    let chain = resolve_chain("unit", &index_of(files)?, true, &[]);
    let names = chain
        .hops
        .iter()
        .map(|hop| hop.caller.name.clone())
        .collect();
    Ok((names, chain))
}

fn lib(go_body: &str, top_body: &str) -> String {
    format!(
        "{TYPE}impl P {{\n    fn go(&self) -> u64 {{\n{go_body}\n    }}\n    fn unit(&self) -> u64 {{ self.s * 2 }}\n}}\npub fn top(n: u64) -> u64 {{\n{top_body}\n}}\n"
    )
}

const ONE_LINE_TOP: &str = "    P { s: n }.go()";

fn expect_chain(source: &str, label: &str) -> Result<(), String> {
    let (names, chain) = hops_above_unit(&[("src/lib.rs", source)])?;
    assert_eq!(names, ["go", "top"], "{label}: {chain:?}");
    assert!(
        chain.hops.iter().all(|hop| hop.receiver.is_none()),
        "{label}"
    );
    Ok(())
}

fn expect_stop_at_go(source: &str, label: &str) -> Result<(), String> {
    let (names, chain) = hops_above_unit(&[("src/lib.rs", source)])?;
    assert_eq!(names, ["go"], "{label}: {chain:?}");
    Ok(())
}

#[test]
fn self_receiver_binds_after_any_non_path_character() -> Result<(), String> {
    for go_body in [
        "        let r = self.unit();\n        r",
        "        let r=self.unit();\n        r",
        "        let r=self.unit()?;\n        r",
        "        {self.unit()}",
        "        f(1,self.unit())",
        "        !self.unit()",
        "        (self.unit())",
        "        &self.unit()",
        "        self.unit()",
    ] {
        expect_chain(&lib(go_body, ONE_LINE_TOP), go_body)?;
    }
    Ok(())
}

#[test]
fn self_as_part_of_a_path_or_identifier_does_not_bind() {
    for (text, binds) in [
        ("let r=self.unit();", true),
        ("{self.unit()}", true),
        ("self.field.unit()", false),
        ("myself.unit()", false),
        ("x.self.unit()", false),
        ("Self::unit()", false),
        ("my_self.unit()", false),
        ("\u{e9}self.unit()", false),
        ("\u{915}\u{94d}self.unit()", false),
        ("a::self.unit()", false),
        ("$self.unit()", false),
    ] {
        assert_eq!(
            matches!(
                method_call_site(text, "unit"),
                Some((_, MethodReceiver::SelfReceiver))
            ),
            binds,
            "{text}"
        );
    }
}

#[test]
fn self_field_receiver_keeps_today_s_decline() -> Result<(), String> {
    // `self.inner` may be another type's value, so `go` is not linked as
    // a caller of `unit` at all.
    let source = lib("        self.inner.unit()", ONE_LINE_TOP);
    let (names, chain) = hops_above_unit(&[("src/lib.rs", &source)])?;
    assert!(names.is_empty(), "self.field.unit(): {chain:?}");
    Ok(())
}

#[test]
fn own_line_constructed_receivers_bind() -> Result<(), String> {
    for (label, top_body) in [
        (
            "struct literal",
            "    Parser {\n        s: n,\n    }\n    .go()",
        ),
        (
            "type path call",
            "    P::new(\n        n,\n    )\n    .go()",
        ),
        ("one-line constructor", "    P::new(n)\n        .go()"),
        (
            "comment before the call line",
            "    P {\n        s: n,\n    } // built\n    .go()",
        ),
    ] {
        let source = lib("        self.unit()", top_body)
            .replace("Parser {", "P {")
            .replace("impl P {", "impl P {\n    fn new(s: u64) -> P { P { s } }");
        expect_chain(&source, label)?;
    }
    Ok(())
}

/// #21301: a local that holds a value the caller builds relates the caller's
/// tests, and lends no argument and no receiver.
#[test]
fn a_local_holding_a_built_value_carries_reach_and_no_value() -> Result<(), String> {
    for (label, top_body) in [
        (
            "variable on its own line",
            "    let p = P { s: n };\n    p\n    .go()",
        ),
        ("variable call line", "    let p = P { s: n };\n    p.go()"),
    ] {
        let source = lib("        self.unit()", top_body);
        expect_chain(&source, label)?;
        let (_, chain) = hops_above_unit(&[("src/lib.rs", &source)])?;
        assert!(
            chain
                .hops
                .last()
                .is_some_and(|hop| hop.reach_only() && hop.arguments.is_empty()),
            "{label}: {chain:?}"
        );
    }
    Ok(())
}

#[test]
fn own_line_receiver_that_is_not_a_constructed_local_type_stays_unbound() -> Result<(), String> {
    for (label, top_body) in [
        ("call result", "    make()\n    .go()"),
        (
            "lowercase path call",
            "    build::new(\n        n,\n    )\n    .go()",
        ),
        ("method result", "    P { s: n }.wrap()\n    .go()"),
        ("other type", "    Q { s: n }\n    .go()"),
        ("argument not receiver", "    check(P { s: n })\n    .go()"),
        ("wrapped in a variant", "    Some(P { s: n })\n    .go()"),
        ("block result", "    unsafe { P { s: n } }\n    .go()"),
        ("macro result", "    vec![P { s: n }]\n    .go()"),
    ] {
        expect_stop_at_go(&lib("        self.unit()", top_body), label)?;
    }
    Ok(())
}

#[test]
fn imported_type_on_an_own_line_receiver_stays_unbound() -> Result<(), String> {
    let model = format!(
        "{TYPE}impl P {{\n    pub fn go(&self) -> u64 {{ self.unit() }}\n    fn unit(&self) -> u64 {{ self.s * 2 }}\n}}\n"
    );
    let chained = "pub fn top(n: u64) -> u64 {\n    P {\n        s: n,\n    }\n    .go()\n}\n";
    let local = format!("{model}{chained}");
    let (names, _) = hops_above_unit(&[("src/lib.rs", &local)])?;
    assert_eq!(names, ["go", "top"]);
    // The same caller in a file that imports `P` may mean another module's
    // type, so it never binds by bare name.
    let imported = format!("use other::P;\n{chained}");
    let (names, _) = hops_above_unit(&[("src/lib.rs", &model), ("src/top.rs", &imported)])?;
    assert_eq!(names, ["go"]);
    Ok(())
}

#[test]
fn same_named_methods_on_two_impls_stay_unbound() -> Result<(), String> {
    let source = format!(
        "{TYPE}pub struct Q {{ s: u64 }}\nimpl P {{\n    fn go(&self) -> u64 {{ self.unit() }}\n    fn unit(&self) -> u64 {{ self.s * 2 }}\n}}\nimpl Q {{\n    fn go(&self) -> u64 {{ 0 }}\n    fn unit(&self) -> u64 {{ self.s }}\n}}\npub fn top(n: u64) -> u64 {{\n    P {{\n        s: n,\n    }}\n    .go()\n}}\n"
    );
    let (names, chain) = hops_above_unit(&[("src/lib.rs", &source)])?;
    assert!(names.is_empty(), "{chain:?}");
    Ok(())
}

#[test]
fn own_line_receiver_carries_reach_and_no_forwarding() -> Result<(), String> {
    let source = lib(
        "        self.unit()",
        "    P {\n        s: n,\n    }\n    .go()",
    );
    let (_, chain) = hops_above_unit(&[("src/lib.rs", &source)])?;
    let top = chain
        .hops
        .iter()
        .find(|hop| hop.caller.name == "top")
        .ok_or("top hop")?;
    // The recorded call text is the `.go()` line alone: it is not a
    // constructed-receiver method site, so no result is forwarded through it.
    assert_eq!(top.call_text.trim(), ".go()");
    assert!(method_call_site(&top.call_text, "go").is_none());
    assert!(!chain_forwards_owner_result("unit", &chain));
    Ok(())
}

/// A library whose `go` calls `unit` with the given call text, and `top`
/// calls `go` on a constructed receiver (#18009).
fn args_lib(go_call: &str, extra: &str) -> String {
    format!(
        "{TYPE}impl P {{\n    fn go(&self) -> u64 {{\n{go_call}\n    }}\n    fn unit(&self, a: u64, b: u64) -> u64 {{ self.s * a + b }}\n}}\npub fn top(n: u64) -> u64 {{\n{ONE_LINE_TOP}\n}}\n{extra}"
    )
}

const ONE_LINE_UNIT_CALL: &str = "        self.unit(1, 2)";
const WRAPPED_UNIT_CALL: &str = "        self.unit(\n            1,\n            2,\n        )";

#[test]
fn wrapped_method_call_arguments_link_like_the_one_line_spelling() -> Result<(), String> {
    expect_chain(&args_lib(ONE_LINE_UNIT_CALL, ""), "one-line control")?;
    expect_chain(&args_lib(WRAPPED_UNIT_CALL, ""), "wrapped arguments")?;
    // One hop: the wrapped call links `go` and carries its arguments.
    let (_, chain) = hops_above_unit(&[("src/lib.rs", &args_lib(WRAPPED_UNIT_CALL, ""))])?;
    let go = chain
        .hops
        .iter()
        .find(|hop| hop.caller.name == "go")
        .ok_or("go hop")?;
    assert_eq!(go.arguments, ["1", "2"]);
    Ok(())
}

#[test]
fn wrapped_direct_call_arguments_link_like_the_one_line_spelling() -> Result<(), String> {
    let source = |call: &str| {
        format!(
            "pub fn unit(a: u64, b: u64) -> u64 {{ a + b }}\npub fn go() -> u64 {{\n{call}\n}}\npub fn top(n: u64) -> u64 {{\n    go() + n\n}}\n"
        )
    };
    for (label, call) in [
        ("one-line", "    unit(1, 2)"),
        ("wrapped", "    unit(\n        1,\n        2,\n    )"),
    ] {
        let (names, chain) = hops_above_unit(&[("src/lib.rs", &source(call))])?;
        assert_eq!(names, ["go", "top"], "{label}: {chain:?}");
    }
    Ok(())
}

/// `go` calls the free `unit` with the given call text; `top` calls `go`.
fn free_chain(call: &str) -> String {
    format!(
        "pub fn unit(a: u64, b: u64) -> u64 {{ a + b }}\npub fn go() -> u64 {{\n{call}\n}}\npub fn top(n: u64) -> u64 {{\n    go() + n\n}}\n"
    )
}

#[test]
fn comment_paren_in_a_wrapped_list_does_not_close_it_early() -> Result<(), String> {
    // `)` and `,` inside comments must neither close nor split the list.
    let call = "    unit(\n        1, // see unit(1)\n        2, /* a, b) */\n    )";
    let (names, chain) = hops_above_unit(&[("src/lib.rs", &free_chain(call))])?;
    assert_eq!(names, ["go", "top"], "{chain:?}");
    let go = chain.hops.first().ok_or("go hop")?;
    assert_eq!(go.arguments, ["1", "2"], "{chain:?}");
    // The method form shares the list reader.
    let method = "        self.unit(\n            1, // see foo)\n            2,\n        )";
    let (_, chain) = hops_above_unit(&[("src/lib.rs", &args_lib(method, ""))])?;
    let go = chain
        .hops
        .iter()
        .find(|hop| hop.caller.name == "go")
        .ok_or("go hop")?;
    assert_eq!(go.arguments, ["1", "2"], "{chain:?}");
    Ok(())
}

#[test]
fn deref_and_comment_led_arguments_keep_their_positions() -> Result<(), String> {
    // A deref (`*a`) or a comment-led argument is code, not a comment, so
    // no argument is dropped and none shifts position (a shift would bind
    // the wrong parameter). One-line and wrapped spellings read the same.
    for call in [
        "    let a = &1;\n    unit(*a, /* c */ 2)",
        "    let a = &1;\n    unit(\n        *a,\n        /* c */ 2,\n    )",
        "    unit(\n        \"x // y\".len() as u64,\n        2, // tail\n    )",
    ] {
        let (names, chain) = hops_above_unit(&[("src/lib.rs", &free_chain(call))])?;
        assert_eq!(names, ["go", "top"], "{call}: {chain:?}");
        let go = chain.hops.first().ok_or("go hop")?;
        assert_eq!(go.arguments.len(), 2, "{call}: {chain:?}");
        assert_eq!(
            go.arguments.get(1).map(String::as_str),
            Some("2"),
            "{call}: {chain:?}"
        );
    }
    let (_, chain) = hops_above_unit(&[(
        "src/lib.rs",
        &free_chain("    let a = &1;\n    unit(*a, /* c */ 2)"),
    )])?;
    let go = chain.hops.first().ok_or("go hop")?;
    assert_eq!(go.arguments, ["*a", "2"], "{chain:?}");
    Ok(())
}

#[test]
fn wrapped_chain_links_two_hops_above_the_callee() -> Result<(), String> {
    let source = "pub fn unit(a: u64, b: u64) -> u64 { a + b }\npub fn mid(x: u64) -> u64 {\n    unit(\n        x,\n        2,\n    )\n}\npub fn go(y: u64) -> u64 {\n    mid(\n        y,\n    )\n}\npub fn top(n: u64) -> u64 {\n    go(\n        n,\n    )\n}\n";
    let (names, chain) = hops_above_unit(&[("src/lib.rs", source)])?;
    assert_eq!(names, ["mid", "go", "top"], "{chain:?}");
    Ok(())
}

#[test]
fn wrapped_list_still_open_past_the_line_bound_is_not_a_call_site() -> Result<(), String> {
    // Reaches `call_sites`: `unit` is the only function of that name. The
    // list closes only after more lines than `MAX_CALL_ARGUMENT_LINES`
    // completes, so the reader fails closed instead of binding truncated
    // text. (An unclosed list cannot be indexed at all: the parser refuses
    // the file.)
    let long = format!(
        "    unit(\n{}    )",
        "        1,\n".repeat(super::MAX_CALL_ARGUMENT_LINES)
    );
    let (names, chain) = hops_above_unit(&[("src/lib.rs", &free_chain(&long))])?;
    assert!(!names.contains(&"go".to_string()), "{chain:?}");
    // Control: the same list one line inside the bound binds.
    let inside = format!(
        "    unit(\n{}    )",
        "        1,\n".repeat(super::MAX_CALL_ARGUMENT_LINES - 1)
    );
    let (names, chain) = hops_above_unit(&[("src/lib.rs", &free_chain(&inside))])?;
    assert_eq!(names, ["go", "top"], "{chain:?}");
    Ok(())
}

#[test]
fn argument_count_is_not_checked_when_binding_a_wrapped_call() -> Result<(), String> {
    // Documented limit: a call site's arity is never compared with the
    // callee's parameter count (rustc rejects a mismatch), so the wrapped
    // spelling binds like the one-line spelling and carries what it wrote.
    for call in ["    unit(1)", "    unit(\n        1,\n    )"] {
        let (names, chain) = hops_above_unit(&[("src/lib.rs", &free_chain(call))])?;
        assert_eq!(names, ["go", "top"], "{call}: {chain:?}");
        assert_eq!(chain.hops[0].arguments, ["1"], "{call}");
    }
    Ok(())
}

#[test]
fn call_arguments_completes_wrapped_lists_for_every_hop_kind() -> Result<(), String> {
    // `qualified_hop`, `cross_crate_hop` and `own_crate_test_hop` read their
    // call's list through the same `call_arguments` (#18009).
    let source = free_chain("    unit(\n        1,\n        2,\n    )");
    let index = index_of(&[("src/lib.rs", &source)])?;
    let go = index
        .functions()
        .iter()
        .find(|function| function.name == "go")
        .ok_or("go")?;
    let call = go.calls.iter().find(|c| c.name == "unit").ok_or("call")?;
    let paren = call.text.find('(').ok_or("paren")?;
    assert_eq!(
        call_arguments(go, call, paren),
        Some(vec!["1".into(), "2".into()])
    );
    Ok(())
}
