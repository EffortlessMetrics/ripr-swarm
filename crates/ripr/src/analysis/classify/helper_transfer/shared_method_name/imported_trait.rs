//! Whether a test's file can bring a trait of an unread package into scope.
//!
//! A trait's method answers a method call only where the trait is in scope, so
//! a trait that a file outside a narrowed index declares needs a `use` in the
//! test's own file. A file whose every `use` is read rules it out, whatever
//! the left-out files hold.

use ra_ap_syntax::{AstNode, SyntaxNode, ast};

use crate::analysis::classify::owner_pin::workspace_type_name_count;
use crate::analysis::facts::{RustIndex, TestSummary, is_standard_macro};
use crate::analysis::syntax::parse_clean_source_file;

/// `false` when each `use` of the test's file names an item the index holds or
/// one of the standard library, and no macro call can expand to another `use`.
pub(super) fn may_import_an_unread_trait(index: &RustIndex, test: &TestSummary) -> bool {
    let Some(facts) = index.files().get(&test.file) else {
        return true;
    };
    let Some(parse) = parse_clean_source_file(&facts.source) else {
        return true;
    };
    parse.tree().syntax().descendants().any(|node| {
        if ast::ExternCrate::can_cast(node.kind()) {
            return true;
        }
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            return stands_for_items(&call) && !is_standard(&call);
        }
        ast::Use::cast(node).is_some_and(|item| {
            let inline_modules = item
                .syntax()
                .ancestors()
                .filter(|above| ast::Module::can_cast(above.kind()))
                .count();
            item.use_tree()
                .is_none_or(|tree| !is_read(&tree, &[], inline_modules, index))
        })
    })
}

/// Whether the expansion of `call` stands where a `use` may.
fn stands_for_items(call: &ast::MacroCall) -> bool {
    let holds_items = |node: &SyntaxNode| {
        ast::SourceFile::can_cast(node.kind())
            || ast::ItemList::can_cast(node.kind())
            || ast::StmtList::can_cast(node.kind())
            || ast::MacroItems::can_cast(node.kind())
            || ast::ExprStmt::can_cast(node.kind())
    };
    call.syntax().parent().is_none_or(|parent| {
        holds_items(&parent)
            || ast::MacroExpr::can_cast(parent.kind())
                && parent.parent().is_none_or(|above| holds_items(&above))
    })
}

fn is_standard(call: &ast::MacroCall) -> bool {
    call.path()
        .is_some_and(|path| is_standard_macro(&path.syntax().text().to_string()))
}

/// Whether every name `tree` imports under `prefix` is of the standard library
/// or one the index declares as a type or a function.
fn is_read(
    tree: &ast::UseTree,
    prefix: &[String],
    inline_modules: usize,
    index: &RustIndex,
) -> bool {
    let mut path = prefix.to_vec();
    if let Some(spelled) = tree.path() {
        path.extend(
            spelled
                .segments()
                .map(|segment| segment.syntax().text().to_string())
                .map(|segment| segment.trim_start_matches("r#").to_string()),
        );
    }
    // A member may be imported under the name `core`.
    if path.first().is_some_and(|root| {
        matches!(root.as_str(), "std" | "core" | "alloc")
            && !index.workspace_member_crates().contains(root)
    }) {
        return true;
    }
    if let Some(list) = tree.use_tree_list() {
        return list
            .use_trees()
            .all(|inner| is_read(&inner, &path, inline_modules, index));
    }
    if tree.star_token().is_some() {
        // `super::*` of an inline module: the same file, read here too.
        return !path.is_empty()
            && path.len() <= inline_modules
            && path.iter().all(|segment| segment == "super");
    }
    path.last().is_some_and(|name| {
        workspace_type_name_count(name, index) > 0
            || index
                .functions()
                .iter()
                .any(|function| function.name.trim_start_matches("r#") == name)
    })
}
