//! #21161: `use enc::f;` beside `mod enc;` names the sibling module.
//!
//! In a library file `enc::f` and `self::enc::f` are one path, and the import
//! gate accepts only the second. This reader spells the first as the second.
//! It reads a file under `src/` only: `mod common; use common::f;` in
//! `tests/it.rs` names an item of the test crate, not the function under test.

use super::file_use_statements;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasModuleItem, HasName},
};
use std::path::{Component, Path};

/// [`file_use_statements`], with a top-level `use enc::..` written
/// `use self::enc::..` when `enc` is a top-level module of the same file.
pub(in crate::analysis::classify) fn use_statements_of(file: &Path, source: &str) -> Vec<String> {
    let mut statements = file_use_statements(source);
    if !file
        .components()
        .any(|part| part == Component::Normal("src".as_ref()))
    {
        return statements;
    }
    // Most files import no module they declare; the text shows that unparsed.
    let imports_a_module = statements.iter().any(|statement| {
        let path = statement.strip_prefix("use").unwrap_or_default();
        path.split_once("::").is_some_and(|(first, _)| {
            let first = first.trim();
            !first.is_empty()
                && source
                    .match_indices(first)
                    .any(|(at, _)| source[..at].trim_end().ends_with("mod"))
        })
    });
    if !imports_a_module {
        return statements;
    }
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return statements;
    };
    let items: Vec<ast::Item> = parse.tree().items().collect();
    let modules: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            ast::Item::Module(module) => Some(module.name()?.text().to_string()),
            _ => None,
        })
        .collect();
    let siblings: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            ast::Item::Use(import) => Some(import.use_tree()?.syntax().text().to_string()),
            _ => None,
        })
        .filter(|path| {
            modules
                .iter()
                .any(|module| starts_with_module(path, module))
        })
        .collect();
    for statement in &mut statements {
        let Some(path) = statement.strip_prefix("use").map(str::trim_start) else {
            continue;
        };
        if siblings.iter().any(|sibling| sibling == path) {
            *statement = format!("use self::{path}");
        }
    }
    statements
}

/// Whether `path` is `module::..`.
fn starts_with_module(path: &str, module: &str) -> bool {
    path.strip_prefix(module)
        .is_some_and(|rest| rest.trim_start().starts_with("::"))
}
