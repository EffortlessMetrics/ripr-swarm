#![cfg(not(ripr_lib_test_skip = "analysis::classify::helper_transfer"))]
//! #19913: a single-site helper hop must not treat a shadowed bare call as
//! reaching the workspace callee.

use super::*;
use crate::analysis::facts::OwnedRustIndex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn index_of(source: &str) -> Result<RustIndex, String> {
    let facts =
        crate::analysis::syntax::ra::summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    let mut by_file = BTreeMap::new();
    by_file.insert(PathBuf::from("src/lib.rs"), facts.clone());
    Ok(RustIndex::from_owned(OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: by_file,
        ..Default::default()
    }))
}

fn chain_for(entry: &str) -> Result<HelperChain, String> {
    let source = format!("fn score(x: i32) -> i32 {{\n    x + 100\n}}\n{entry}");
    Ok(resolve_chain("score", &index_of(&source)?, true, &[]))
}

fn body_calling_total_with_closure() -> &'static str {
    "pub fn total(x: i32) -> i32 {\n    let score = |n: i32| n + 7;\n    score(x)\n}\n"
}

#[test]
fn a_single_site_closure_shadow_does_not_build_a_hop_to_score() -> Result<(), String> {
    let chain = chain_for(body_calling_total_with_closure())?;
    assert!(
        chain.hops.is_empty(),
        "closure shadow must not reach `score`: {chain:?}"
    );
    Ok(())
}

#[test]
fn an_unshadowed_wrapper_still_reaches_score() -> Result<(), String> {
    let chain = chain_for("pub fn entry(x: i32) -> i32 {\n    score(x)\n}\n")?;
    assert_eq!(chain.hops.len(), 1, "{chain:?}");
    assert_eq!(chain.hops[0].caller.name, "entry");
    Ok(())
}

#[test]
fn a_call_before_the_closure_binding_still_reaches_score() -> Result<(), String> {
    let chain = chain_for(
        "pub fn mixed(x: i32) -> i32 {\n    let before = score(x);\n    let score = |n: i32| n;\n    before + score(0)\n}\n",
    )?;
    assert_eq!(chain.hops.len(), 1, "{chain:?}");
    assert_eq!(chain.hops[0].caller.name, "mixed");
    Ok(())
}

#[test]
fn a_nested_function_shadowing_the_callee_does_not_reach_it() -> Result<(), String> {
    let chain = chain_for(
        "pub fn wrap(x: i32) -> i32 {\n    fn score(n: i32) -> i32 { n + 1 }\n    score(x)\n}\n",
    )?;
    assert!(
        chain.hops.is_empty(),
        "nested fn shadow must not reach the free function: {chain:?}"
    );
    Ok(())
}

#[test]
fn a_call_inside_the_let_initializer_still_reaches_score() -> Result<(), String> {
    let chain =
        chain_for("pub fn init(x: i32) -> i32 {\n    let score = score(x);\n    score\n}\n")?;
    assert_eq!(chain.hops.len(), 1, "{chain:?}");
    assert_eq!(chain.hops[0].caller.name, "init");
    Ok(())
}

#[test]
fn a_struct_field_label_does_not_shadow_the_workspace_callee() -> Result<(), String> {
    let chain = chain_for(
        "struct Config { score: i32 }\nfn load() -> Config { Config { score: 0 } }\npub fn uses(x: i32) -> i32 {\n    let Config { score: value } = load();\n    score(value)\n}\n",
    )?;
    assert_eq!(chain.hops.len(), 1, "{chain:?}");
    assert_eq!(chain.hops[0].caller.name, "uses");
    Ok(())
}

#[test]
fn a_slice_pattern_binding_does_shadow_score() -> Result<(), String> {
    let chain =
        chain_for("pub fn bound(x: i32) -> i32 {\n    let [score] = [x];\n    score(1)\n}\n")?;
    assert!(
        chain.hops.is_empty(),
        "slice pattern binding must shadow the workspace callee: {chain:?}"
    );
    Ok(())
}

#[test]
fn a_paren_pattern_binding_does_shadow_score() -> Result<(), String> {
    let chain =
        chain_for("pub fn bound(x: i32) -> i32 {\n    let (score) = x;\n    score(1)\n}\n")?;
    assert!(
        chain.hops.is_empty(),
        "paren pattern binding must shadow the workspace callee: {chain:?}"
    );
    Ok(())
}

#[test]
fn a_struct_field_shorthand_binding_does_shadow_score() -> Result<(), String> {
    let chain = chain_for(
        "struct Config { score: i32 }\nfn load() -> Config { Config { score: 0 } }\npub fn bound(x: i32) -> i32 {\n    let Config { score } = load();\n    score(1)\n}\n",
    )?;
    assert!(
        chain.hops.is_empty(),
        "field shorthand `score` must shadow the workspace callee: {chain:?}"
    );
    Ok(())
}

#[test]
fn a_call_after_a_block_scoped_closure_stays_conservative() -> Result<(), String> {
    // Parser-fact shadowing is whole-body: an inner-block `let score` still
    // refuses the tail call (#3727; under-credit only).
    let source = "fn score(x: i32) -> i32 {\n    x + 1\n}\npub fn later(x: i32) -> i32 {\n    {\n        let score = |n: i32| n;\n        let _ = score(x);\n    }\n    score(x)\n}\n";
    let chain = resolve_chain("score", &index_of(source)?, true, &[]);
    assert!(
        chain.hops.is_empty(),
        "block-scoped closure shadow stays conservative: {chain:?}"
    );
    Ok(())
}
