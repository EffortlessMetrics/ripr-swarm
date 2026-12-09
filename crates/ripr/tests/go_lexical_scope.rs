//! Exercise the private syntax and lexical projections independently of adapter dispatch.
#![cfg(feature = "lang-go")]
use ripr::config;
#[expect(
    dead_code,
    reason = "The independent lexical harness omits production dispatch and workspace consumers."
)]
#[path = "../src/analysis/language/go"]
mod go {
    mod build_context;
    mod build_expression;
    mod imports;
    mod parser;
    mod role;
    mod role_tests;
    mod scope;
    mod scope_tests;
    mod syntax_adapter;
    mod tests;
    use syntax_adapter::GoAdapter;
}
