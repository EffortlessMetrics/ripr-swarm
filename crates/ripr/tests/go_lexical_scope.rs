//! Exercise the private syntax and lexical projections independently of
//! adapter dispatch. The library suite runs them with the full adapter.
#![cfg(feature = "lang-go")]
use ripr::{analysis, config};
#[path = "../src/analysis/language/go"]
mod go {
    mod build_context;
    mod build_expression;
    mod declaration_tests;
    mod declarations;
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
