//! #14466: module-level shadowing of the owner's bare name in a related test file.

use crate::analysis::classify::{
    CallTarget, file_imports_foreign_callee_name, file_use_statements, macro_may_define_item_named,
    shared_owner_call_identity, use_statement_binds_name,
};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName};
use std::path::Path;

use super::count_name_tokens;

/// Whether the test's home file binds the owner's bare name at module scope to
/// something other than the owner (explicit rival import, local `fn`, `const`,
/// or `static`), while a plain own-crate glob such as `use ranges::*` does not.
pub(super) fn test_file_shadows_owner_name(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let Some(file) = index.files().get(&test.file) else {
        return false;
    };
    let preamble =
        module_level_source_excluding_test_bodies(file.source.as_ref(), index, &test.file);
    if module_level_declares_same_name_fn(&preamble, owner, test) {
        return true;
    }
    if module_level_binding_shadows_imports(&preamble, &owner.name, owner, test, index) {
        return true;
    }
    false
}

fn module_level_binding_shadows_imports(
    preamble: &str,
    owner_name: &str,
    owner: &FunctionSummary,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(preamble) else {
        return false;
    };
    if module_level_item_binds_owner_name(&parse.tree(), owner_name) {
        return true;
    }
    if file_imports_foreign_callee_name(preamble, owner_name, &index.package_names)
        || macro_may_define_item_named(preamble, owner_name)
    {
        return true;
    }
    if !non_glob_use_binds_name(preamble, owner_name) {
        return false;
    }
    match shared_owner_call_identity(index, owner) {
        Some(identity) => matches!(identity.resolve_call(test, index, &[]), CallTarget::Other),
        None => true,
    }
}

fn non_glob_use_binds_name(source: &str, name: &str) -> bool {
    file_use_statements(source).iter().any(|statement| {
        let statement = format!("use {statement};");
        if !use_statement_binds_name(&statement, name) {
            return false;
        }
        !statement.contains('*') || count_name_tokens(&statement, name) > 0
    })
}

fn module_level_declares_same_name_fn(
    preamble: &str,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(preamble) else {
        return false;
    };
    let owner_name = owner.name.as_str();
    let same_file = test.file == owner.file;
    parse.tree().items().any(|item| {
        let ast::Item::Fn(function) = item else {
            return false;
        };
        if !function
            .name()
            .is_some_and(|declared| declared.text() == owner_name)
        {
            return false;
        }
        if same_file {
            let fn_start = function
                .fn_token()
                .map(|token| token.text_range().start())
                .unwrap_or_else(|| function.syntax().text_range().start());
            if line_at_offset(preamble, usize::from(fn_start)) == owner.start_line {
                return false;
            }
        }
        true
    })
}

fn line_at_offset(source: &str, offset: usize) -> usize {
    source
        .get(..offset.min(source.len()))
        .map_or(1, |prefix| prefix.matches('\n').count() + 1)
}

/// Top-level `const` / `static` items in the test-file root module only.
fn module_level_item_binds_owner_name(file: &ast::SourceFile, owner_name: &str) -> bool {
    let names_owner = |name: Option<ast::Name>| name.is_some_and(|name| name.text() == owner_name);
    file.items().any(|item| match item {
        ast::Item::Const(item) => names_owner(item.name()),
        ast::Item::Static(item) => names_owner(item.name()),
        _ => false,
    })
}

fn module_level_source_excluding_test_bodies(
    source: &str,
    index: &RustIndex,
    file: &Path,
) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let Some(first_test_line) = index
        .tests()
        .iter()
        .filter(|test| test.file.as_path() == file)
        .filter(|test| test.start_line > 0)
        .map(|test| test.start_line)
        .min()
    else {
        return source.to_string();
    };
    // Stop before the first `#[test]` / `fn` line: blanking the body but leaving
    // a trailing `#[test]` attribute makes the slice unparsable and fail-closed
    // shadowing would refuse every fold.
    let mut end = first_test_line.saturating_sub(1).min(lines.len());
    while end > 0 {
        let trimmed = lines[end - 1].trim();
        if trimmed.is_empty() {
            end -= 1;
            continue;
        }
        if trimmed.starts_with('#') {
            end -= 1;
            continue;
        }
        break;
    }
    if end == 0 {
        return String::new();
    }
    lines[..end].join("\n")
}
