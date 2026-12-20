//! #14466: module-level shadowing of the owner's bare name in a related test file.

use crate::analysis::classify::{
    CallTarget, file_imports_foreign_callee_name, file_use_statements, macro_may_define_item_named,
    owner_import_crate_names, shared_owner_call_identity, use_statement_binds_name,
};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName};
use std::collections::HashSet;
use std::path::Path;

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
    let source = file.source.as_ref();
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        // Fail-closed: an unparseable slice must not reopen shadowed folds (#14466).
        return true;
    };
    let root = parse.tree();
    let indexed_test_fn_lines = indexed_test_fn_start_lines(index, test.file.as_path());
    root_level_fn_named_owner_shadows(&root, owner, test, source, &indexed_test_fn_lines) || {
        let root_use_source = root_level_use_source(&root);
        let root_non_mod_source = root_level_non_mod_item_source(&root);
        root_level_binding_shadows_imports(
            &root,
            root_use_source.as_str(),
            root_non_mod_source.as_str(),
            &owner.name,
            owner,
            test,
            index,
        )
    }
}

fn root_level_binding_shadows_imports(
    root: &ast::SourceFile,
    root_use_source: &str,
    root_non_mod_source: &str,
    owner_name: &str,
    owner: &FunctionSummary,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    if module_level_item_binds_owner_name(root, owner_name) {
        return true;
    }
    // The names the test's crate imports the owner's library under: the root
    // package alone is empty in a virtual workspace, where every
    // `use member::owner;` would read as foreign.
    let own_crates = owner_import_crate_names(index, Some(owner), &test.file, owner_name);
    if file_imports_foreign_callee_name(root_use_source, owner_name, &own_crates)
        || macro_may_define_item_named(root_non_mod_source, owner_name)
    {
        return true;
    }
    if !non_glob_use_binds_name(root_use_source, owner_name) {
        return false;
    }
    // An explicit root import of the name from this workspace. It shadows the
    // owner only when the call identity settles the bare name on another
    // definition. No identity means the owner has no same-named rival in its
    // crate (or the layout is not classifiable): the import can only name the
    // owner, as in `use ranges::{other, sum_to};`, and the prior reading
    // stands.
    shared_owner_call_identity(index, owner).is_some_and(|identity| {
        matches!(identity.resolve_call(test, index, &[]), CallTarget::Other)
    })
}

/// Whether a root `use` binds `name` explicitly, in a plain path or a brace
/// list. `file_use_statements` keeps each statement's `use` keyword.
fn non_glob_use_binds_name(source: &str, name: &str) -> bool {
    file_use_statements(source)
        .iter()
        .any(|statement| use_statement_binds_name(statement, name))
}

fn root_level_fn_named_owner_shadows(
    root: &ast::SourceFile,
    owner: &FunctionSummary,
    test: &TestSummary,
    source: &str,
    indexed_test_fn_lines: &HashSet<usize>,
) -> bool {
    let owner_name = owner.name.as_str();
    root.items().any(|item| {
        let ast::Item::Fn(function) = item else {
            return false;
        };
        if !function
            .name()
            .is_some_and(|declared| declared.text() == owner_name)
        {
            return false;
        }
        if is_indexed_test_function(function.syntax(), indexed_test_fn_lines, source) {
            return false;
        }
        if is_owner_function(function.syntax(), owner, test, source) {
            return false;
        }
        true
    })
}

fn is_owner_function(
    function: &ra_ap_syntax::SyntaxNode,
    owner: &FunctionSummary,
    test: &TestSummary,
    source: &str,
) -> bool {
    if test.file != owner.file {
        return false;
    }
    let Some(function) = ast::Fn::cast(function.clone()) else {
        return false;
    };
    fn_start_line(&function, source) == Some(owner.start_line)
}

fn is_indexed_test_function(
    function: &ra_ap_syntax::SyntaxNode,
    indexed_test_fn_lines: &HashSet<usize>,
    source: &str,
) -> bool {
    let Some(function) = ast::Fn::cast(function.clone()) else {
        return false;
    };
    fn_start_line(&function, source).is_some_and(|line| indexed_test_fn_lines.contains(&line))
}

fn fn_start_line(function: &ast::Fn, source: &str) -> Option<usize> {
    let fn_start = function
        .fn_token()
        .map(|token| token.text_range().start())
        .unwrap_or_else(|| function.syntax().text_range().start());
    Some(line_at_offset(source, usize::from(fn_start)))
}

fn line_at_offset(source: &str, offset: usize) -> usize {
    source
        .get(..offset.min(source.len()))
        .map_or(1, |prefix| prefix.matches('\n').count() + 1)
}

fn indexed_test_fn_start_lines(index: &RustIndex, file: &Path) -> HashSet<usize> {
    index
        .tests()
        .iter()
        .filter(|test| test.file.as_path() == file)
        .filter(|test| test.start_line > 0)
        .map(|test| test.start_line)
        .collect()
}

fn root_level_use_source(root: &ast::SourceFile) -> String {
    root.items()
        .filter_map(|item| match item {
            ast::Item::Use(import) => Some(import.syntax().text().to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Root-module items excluding nested `mod { ... }` bodies (tests often live
/// there); used for macro-site scans that must not depend on truncated slices.
fn root_level_non_mod_item_source(root: &ast::SourceFile) -> String {
    root.items()
        .filter(|item| !matches!(item, ast::Item::Module(_)))
        .map(|item| item.syntax().text().to_string())
        .collect::<Vec<_>>()
        .join("\n")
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
