#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::helper_transfer"))]
use super::*;

fn parsed(source: &str) -> ra_ap_syntax::SyntaxNode {
    ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT)
        .tree()
        .syntax()
        .clone()
}

#[test]
fn a_file_that_may_rebind_the_root_refuses_it() {
    for source in [
        "use crate as tracing;",
        "use other::log;",
        "use dep::{x, y as tracing};",
        "mod tracing { macro_rules! info { () => {}; } }",
        "mod r#log;",
        "extern crate other as tracing;",
        "use dep::*;",
        "fn f() { use dep::*; }",
        "use super::*;",
        "use {super::*};",
        "generate_tracing!();",
        "mod inner { make_items!(); }",
    ] {
        let file = parsed(source);
        assert!(
            root_may_be_rebound(&file, "tracing") || root_may_be_rebound(&file, "log"),
            "{source}"
        );
    }
    for source in [
        "",
        "use tracing;",
        "use tracing::info;",
        "use log::{warn, error};",
        "extern crate tracing;",
        "fn f() { tracing::info!(\"x\"); }",
        "mod other { pub fn g() {} }",
        // A glob of this file's own module adds no binding the scan
        // does not read.
        "mod tests { use super::*; }",
        "use self::*;",
    ] {
        let file = parsed(source);
        assert!(!root_may_be_rebound(&file, "tracing"), "{source}");
        assert!(!root_may_be_rebound(&file, "log"), "{source}");
    }
}

#[test]
fn only_an_exact_audited_leaf_under_a_verified_root_is_trusted() {
    let roots = ["tracing", "anyhow", "serde_json"];
    assert!(is_verified_audited_macro(&["tracing", "info"], &roots));
    assert!(is_verified_audited_macro(&["tracing", "error"], &roots));
    assert!(is_verified_audited_macro(&["anyhow", "anyhow"], &roots));
    assert!(is_verified_audited_macro(&["serde_json", "json"], &roots));
    for segments in [
        &["log", "info"][..],
        &["tracing", "event"],
        &["tracing", "info_span"],
        &["tracing", "r#info"],
        &["info"],
        &["dep", "tracing", "info"],
        // bail! and ensure! return; a leaf audited under another root
        // is not audited here.
        &["anyhow", "bail"],
        &["anyhow", "ensure"],
        &["anyhow", "json"],
        &["serde_json", "anyhow"],
        &["serde_json", "json_internal"],
    ] {
        assert!(!is_verified_audited_macro(segments, &roots), "{segments:?}");
    }
}

#[test]
fn a_callee_in_the_arguments_is_a_mention() {
    let body = "tracing::info!(\"x\", is_bulk(qty)); tracing::info!(qty)";
    let first = body.find('(').unwrap_or_default();
    assert!(arguments_mention(body, first, "is_bulk"));
    let second = body.rfind('(').unwrap_or_default();
    assert!(!arguments_mention(body, second, "is_bulk"));
    // A longer identifier is not the callee; an unclosed list is.
    let longer = "tracing::info!(is_bulky)";
    assert!(!arguments_mention(
        longer,
        longer.find('(').unwrap_or_default(),
        "is_bulk"
    ));
    let open = "tracing::info!(qty";
    assert!(arguments_mention(
        open,
        open.find('(').unwrap_or_default(),
        "is_bulk"
    ));
}
