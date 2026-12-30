#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::source_rebinds;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::AstNode;

fn rebinds(source: &str) -> Option<bool> {
    parse_clean_source_file(source).map(|parse| source_rebinds(parse.tree().syntax(), "tokio"))
}

#[test]
fn a_source_that_only_uses_the_crate_leaves_its_name_alone() {
    for source in [
        "use tokio::sync::mpsc;",
        "use ::tokio;",
        "extern crate tokio;",
        "use tokio::{self, spawn};",
        "async fn f() { tokio::spawn(async {}).await; }",
        "async fn f() { tokio::select! { _ = tokio::time::sleep(d) => {} } }",
        "macro_rules! go { ($f:expr) => { tokio :: spawn($f) } }",
        "macro_rules! go { () => { use tokio::{spawn, select}; } }",
        "fn f() { let tokio = 1; g(tokio); }",
        "struct S { tokio: u32 }",
        "enum Runtime { tokio }",
        "#[cfg(feature = \"tokio\")]\nmod runtime { /* tokio */ }",
        "mod tokio_runtime {}",
    ] {
        assert_eq!(rebinds(source), Some(false), "{source}");
    }
}

#[test]
fn a_source_that_may_name_something_else_takes_it() {
    for source in [
        "mod tokio {}",
        "mod r#tokio;",
        "fn f() { mod tokio {} }",
        "struct tokio;",
        "type tokio = ();",
        "fn rstest() {} fn tokio() {}",
        "use fake as tokio;",
        "use fake::tokio;",
        "pub use fake::{a, tokio};",
        "use fake::tokio::{self};",
        "extern crate fake as tokio;",
        "macro_rules! m { () => { pub mod tokio {} } }",
        "macro_rules! m { () => { use fake as tokio; } }",
        "macro_rules! m { () => { use fake::tokio::{self}; } }",
        "named!(tokio);",
        "named!(tokio: u32);",
    ] {
        assert_eq!(rebinds(source), Some(true), "{source}");
    }
}
