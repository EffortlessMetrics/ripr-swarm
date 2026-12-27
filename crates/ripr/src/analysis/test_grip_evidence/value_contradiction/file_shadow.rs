//! #14466: module-level shadowing of the owner's bare name in a related test file.

use crate::analysis::classify::{
    CallTarget, TestFileRootBinding, file_imports_foreign_callee_name_in_test_file,
    file_use_statements, integration_test_root, macro_may_define_item_named,
    owner_import_crate_names, owner_or_solo_call_identity, use_statement_binds_name,
};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

/// Whether the test's home file binds the owner's bare name at module scope to
/// something other than the owner (explicit rival import, local `fn`, `const`,
/// or `static`), while a plain own-crate glob such as `use ranges::*` does not.
pub(super) fn test_file_shadows_owner_name(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if crate::analysis::classify::test_body_glob_overrides_file_root_fn_rival(index, owner, test) {
        return false;
    }
    match root_binding(test, owner, index) {
        TestFileRootBinding::Rebound => true,
        TestFileRootBinding::Unbound => false,
        // An explicit root import of the name. The call identity reads what
        // the bare name is bound to in the test's scope: the owner (`use
        // ranges::{other, sum_to};`, or `pub use real::ready;` in the crate
        // root an inline test module globs), or another definition.
        TestFileRootBinding::Imported {
            rival_when_unsettled,
        } => match owner_or_solo_call_identity(index, owner)
            .map(|identity| identity.resolve_call(test, index, &[]))
        {
            Some(CallTarget::Owner) => false,
            Some(CallTarget::Other) => true,
            Some(CallTarget::Unsettled) | None => rival_when_unsettled,
        },
    }
}

/// The root binding of the owner's name in the test's home file, read once
/// per (file, owner) for the run: every related test of the file and every
/// assertion asks, and reading the file is counted classifier work
/// (`check_work_budget`).
fn root_binding(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> TestFileRootBinding {
    let key = (test.file.clone(), owner.id.0.clone());
    let memo = &index.call_identity_memos.test_file_root_bindings;
    if let Some(known) = memo.borrow().get(&key).copied() {
        return known;
    }
    let binding = read_root_binding(test, owner, index);
    memo.borrow().insert(key, binding);
    binding
}

fn read_root_binding(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> TestFileRootBinding {
    let Some(file) = index.files().get(&test.file) else {
        return TestFileRootBinding::Unbound;
    };
    let source = file.source.as_ref();
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        // Fail-closed: an unparseable slice must not reopen shadowed folds (#14466).
        return TestFileRootBinding::Rebound;
    };
    let root = parse.tree();
    let owner_name = owner.name.as_str();
    if root_level_fn_named_owner_shadows(&root, owner, test, source, index)
        || module_level_item_binds_owner_name(&root, owner_name)
        || macro_may_define_item_named(&root_level_non_mod_item_source(&root), owner_name)
    {
        return TestFileRootBinding::Rebound;
    }
    let root_use_source = root_level_use_source(&root);
    if !non_glob_use_binds_name(&root_use_source, owner_name) {
        return TestFileRootBinding::Unbound;
    }
    // When the call identity does not settle the import, two readings are
    // still rivals: one that binds the name by renaming another item (`use
    // fake::stub as ready;`), and one from outside the workspace. A path
    // through a module the file declares out of line (`pub use real::ready;`
    // beside `mod real;`) is local, and the root package alone is empty in a
    // virtual workspace, so the own names are the ones the test's crate
    // imports the owner's library under plus those modules.
    let (local_module_names, inline_local_module_names) = local_module_names_in_file(&root);
    let mut own_crates =
        owner_import_crate_names(index, Some(owner), &test.file, owner_name).into_owned();
    // Out-of-line modules only: an inline `mod common { .. }` stays a rival
    // for integration-test imports; `pub use real::ready` beside `mod real;`
    // is local (#14466).
    for item in root.items() {
        let ast::Item::Module(module) = item else {
            continue;
        };
        if module.item_list().is_some() {
            continue;
        }
        let Some(name) = module.name().map(|name| name.text().to_string()) else {
            continue;
        };
        own_crates.insert(name);
    }
    let library_reexport_inline_modules =
        inline_modules_library_reexport_callee(&root, owner_name, &own_crates);
    let rival_when_unsettled = root_use_renames_another_item_to(&root, owner_name) || {
        file_imports_foreign_callee_name_in_test_file(
            &root_use_source,
            owner_name,
            &own_crates,
            integration_test_root(index, &test.file),
            &local_module_names,
            &inline_local_module_names,
            &library_reexport_inline_modules,
        )
    };
    TestFileRootBinding::Imported {
        rival_when_unsettled,
    }
}

/// Whether a root `use` binds `name` as the alias of an item with another
/// name (`use fake::stub as ready;`, at any brace depth).
fn root_use_renames_another_item_to(root: &ast::SourceFile, name: &str) -> bool {
    fn tree_renames(tree: &ast::UseTree, name: &str) -> bool {
        if let Some(list) = tree.use_tree_list() {
            return list.use_trees().any(|tree| tree_renames(&tree, name));
        }
        let alias = tree
            .rename()
            .and_then(|rename| rename.name())
            .is_some_and(|alias| alias.text() == name);
        let item = tree
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|item| item.text() == name);
        alias && !item
    }
    root.items().any(|item| match item {
        ast::Item::Use(import) => import
            .use_tree()
            .is_some_and(|tree| tree_renames(&tree, name)),
        _ => false,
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
    index: &RustIndex,
) -> bool {
    let owner_name = owner.name.as_str();
    // Scanning the index's tests is counted classifier work
    // (`check_work_budget`), so it happens at most once and only for a root
    // `fn` of the name that is not the owner itself.
    let mut indexed_test_fn_lines = None;
    root.items().any(|item| {
        let ast::Item::Fn(function) = item else {
            return false;
        };
        if !function
            .name()
            .is_some_and(|declared| declared.text() == owner_name)
            || is_owner_function(function.syntax(), owner, test, source)
        {
            return false;
        }
        let lines = indexed_test_fn_lines
            .get_or_insert_with(|| indexed_test_fn_start_lines(index, test.file.as_path()));
        !is_indexed_test_function(function.syntax(), lines, source)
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

/// Top-level module items in the test-file root module only.
fn local_module_names_in_file(root: &ast::SourceFile) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut all = BTreeSet::new();
    let mut inline = BTreeSet::new();
    for item in root.items() {
        let ast::Item::Module(module) = item else {
            continue;
        };
        let Some(name) = module.name().map(|name| name.text().to_string()) else {
            continue;
        };
        all.insert(name.clone());
        if module.item_list().is_some() {
            inline.insert(name);
        }
    }
    (all, inline)
}

fn segment_names_workspace_package(segment: &str, crate_names: &BTreeSet<String>) -> bool {
    crate_names
        .iter()
        .any(|name| name == segment || name.replace('-', "_") == segment)
}

/// Inline modules that `pub use` `callee` from a workspace package and do not
/// define their own item of that name (Devin #19932 / #19892).
fn inline_modules_library_reexport_callee(
    root: &ast::SourceFile,
    callee: &str,
    crate_names: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut reexports = BTreeSet::new();
    for item in root.items() {
        let ast::Item::Module(module) = item else {
            continue;
        };
        let Some(item_list) = module.item_list() else {
            continue;
        };
        let Some(name) = module.name().map(|name| name.text().to_string()) else {
            continue;
        };
        if inline_module_defines_item_named(&item_list, callee) {
            continue;
        }
        if item_list.items().any(|item| match item {
            ast::Item::Use(import) => import.use_tree().is_some_and(|tree| {
                use_tree_pub_reexports_callee_from_library(&tree, callee, crate_names)
            }),
            _ => false,
        }) {
            reexports.insert(name);
        }
    }
    reexports
}

fn inline_module_defines_item_named(item_list: &ast::ItemList, name: &str) -> bool {
    item_list.items().any(|item| match item {
        ast::Item::Fn(function) => function
            .name()
            .is_some_and(|declared| declared.text() == name),
        ast::Item::Const(item) => item.name().is_some_and(|declared| declared.text() == name),
        ast::Item::Static(item) => item.name().is_some_and(|declared| declared.text() == name),
        _ => false,
    })
}

fn use_tree_pub_reexports_callee_from_library(
    tree: &ast::UseTree,
    callee: &str,
    crate_names: &BTreeSet<String>,
) -> bool {
    if let Some(list) = tree.use_tree_list() {
        return list
            .use_trees()
            .any(|child| use_tree_pub_reexports_callee_from_library(&child, callee, crate_names));
    }
    let Some(path) = tree.path() else {
        return false;
    };
    let segments: Vec<String> = path
        .segments()
        .flat_map(|segment| {
            segment
                .name_ref()
                .map(|name_ref| name_ref.text().to_string())
        })
        .collect();
    let Some(first) = segments.first() else {
        return false;
    };
    if !segment_names_workspace_package(first, crate_names) {
        return false;
    }
    if let Some(rename) = tree.rename().and_then(|rename| rename.name()) {
        return rename.text() == callee;
    }
    segments.last().is_some_and(|terminal| terminal == callee)
}

fn module_level_item_binds_owner_name(file: &ast::SourceFile, owner_name: &str) -> bool {
    let names_owner = |name: Option<ast::Name>| name.is_some_and(|name| name.text() == owner_name);
    file.items().any(|item| match item {
        ast::Item::Const(item) => names_owner(item.name()),
        ast::Item::Static(item) => names_owner(item.name()),
        _ => false,
    })
}
