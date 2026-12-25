#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;
use crate::analysis::syntax::parse_clean_source_file;

/// Whether the closure in the test `t` of `source` is read as run once by a
/// function of the same file.
fn runs(source: &str) -> Result<bool, String> {
    let parse = parse_clean_source_file(source).ok_or("fixture must parse cleanly")?;
    let test = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| function.name().is_some_and(|name| name.text() == "t"))
        .ok_or("fixture must hold the test fn")?;
    let closure = test
        .syntax()
        .descendants()
        .find_map(ast::ClosureExpr::cast)
        .ok_or("fixture must hold a closure")?;
    Ok(local_runner_invocation(&closure, &test).is_some())
}

const TEST: &str = "#[test]\nfn t() { scope(|_s| { assert_eq!(g(5), 1); }); }\n";

#[test]
fn a_function_that_only_calls_its_closure_runs_it_once() -> Result<(), String> {
    for runner in [
        "fn scope<F: FnOnce(&())>(f: F) { f(&()) }",
        "pub fn scope<F: FnOnce(&())>(f: F) { f(&()); }",
        "/// Runs `f`.\nfn scope<R>(f: impl FnOnce(u8) -> R) -> R { f(7) }",
    ] {
        assert!(runs(&format!("{runner}\n{TEST}"))?, "{runner}");
        let nested = format!("{runner}\nmod tests {{\nuse super::*;\n{TEST}}}\n");
        assert!(runs(&nested)?, "{nested}");
    }
    Ok(())
}

#[test]
fn a_function_that_may_not_run_its_closure_proves_nothing() -> Result<(), String> {
    for runner in [
        "fn scope<F: FnOnce(&())>(_f: F) {}",
        "fn scope<F: FnOnce(&())>(f: F) { if ready() { f(&()) } }",
        "fn scope<F: FnOnce(&())>(f: F) { drop(f) }",
        "fn scope<F: Fn(&())>(f: F) { f(&()); f(&()); }",
        "fn scope<F: FnOnce(&())>(f: F) { return; f(&()) }",
        "fn scope<F: FnOnce(u8)>(f: F) { f(exit()) }",
        "async fn scope<F: FnOnce(&())>(f: F) { f(&()) }",
        "#[cfg(any())]\nfn scope<F: FnOnce(&())>(f: F) { f(&()) }",
        "fn scope<F: FnOnce(&())>(f: F) -> std::thread::Result<()> { std::panic::catch_unwind(|| f(&())) }",
    ] {
        assert!(!runs(&format!("{runner}\n{TEST}"))?, "{runner}");
    }
    Ok(())
}

#[test]
fn a_name_the_file_may_bind_twice_proves_nothing() -> Result<(), String> {
    let runner = "fn scope<F: FnOnce(&())>(f: F) { f(&()) }";
    for source in [
        format!("mod other {{ {runner} }}\n{TEST}"),
        format!("{runner}\nmod tests {{\nuse super::*;\nuse other::*;\n{TEST}}}\n"),
        format!("{runner}\nmod tests {{\nuse other::scope;\n{TEST}}}\n"),
        format!("{runner}\nmod tests {{\nuse super::*;\nfn scope<F>(_f: F) {{}}\n{TEST}}}\n"),
        format!("{runner}\nmod tests {{\nuse super::*;\ndeclare_scope!();\n{TEST}}}\n"),
        format!("{runner}\n{}", TEST.replace("scope(", "other::scope(")),
        format!(
            "{runner}\n{}",
            TEST.replace("{ scope(", "{ use other::*; scope(")
        ),
        format!(
            "{runner}\n{}",
            TEST.replace("{ scope(", "{ let scope = skip; scope(")
        ),
    ] {
        assert!(!runs(&source)?, "{source}");
    }
    Ok(())
}
