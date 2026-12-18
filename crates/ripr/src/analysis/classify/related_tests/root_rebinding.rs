//! #17874: names the test file's own root (or any of its scopes) rebinds.
//!
//! The receiver readers resolve a bare free-function head (`let s =
//! sender();`, `let (s, r) = channel();`) and an annotation's type name
//! (`let s: Sender<u32> = ..`) by spelling. The module-chain check
//! ([`super::enclosing_module_binds`]) reads only inline `mod` ancestors, so
//! a `use` at the file root, where an integration test keeps its imports, was
//! never consulted. Two root shapes make the spelling name another item:
//!
//! - a rename (`use chan::alt::make_rx as sender;`) binds the name to an item
//!   declared under another name;
//! - an import or glob rooted outside the workspace (`use std::iter::*;`)
//!   may supply the name when nothing of the workspace is imported under it.
//!
//! A type alias in a scope that reaches the test (`type Sender<T> =
//! Receiver<T>;` at module level or in the test's own body, not in a sibling
//! test, #19509), or a rename to the type's name anywhere in the file,
//! likewise makes an annotation spell another type. That check applies to annotations only: a factory call's declared
//! return type is the workspace type whatever the test file aliases (#8917).
//! Both readings fail closed: a refusal only withholds the receiver
//! relation.

use crate::analysis::rust_index::{RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs, HasName},
};
use std::path::Path;

/// An annotation check travels through the shared `factory` probe as its
/// type argument, the way a tuple-element request does: it asks whether the
/// test file leaves the type name given as the probe's name argument alone
/// ([`file_respells_type`]). A real type spelling never starts with `(`.
pub(super) const ANNOTATION_REQUEST: &str = "(annotation";

/// One flattened root import: its bound name, its last path segment and
/// whether its first segment names a crate outside the workspace.
struct RootImport {
    bound: String,
    last: String,
    foreign: bool,
}

fn unraw(text: &str) -> &str {
    text.trim_start_matches("r#")
}

fn root_imports(index: &RustIndex, root: &SyntaxNode) -> Vec<RootImport> {
    let members = index.workspace_member_crates();
    let local_modules: Vec<String> = root
        .children()
        .filter_map(ast::Module::cast)
        .filter_map(|module| module.name())
        .map(|name| name.text().trim_start_matches("r#").to_string())
        .collect();
    // #19509: a root `use` a test build drops (`#[cfg(not(test))]`) binds
    // nothing there. An attribute whose test-build availability is unknown
    // (a feature or target atom) keeps the import, so it still refuses.
    let imports: Vec<_> = root
        .children()
        .filter_map(ast::Use::cast)
        .filter(|item| {
            !item.attrs().any(|attr| {
                crate::analysis::facts::cfg_predicates::attribute_test_build_availability(
                    &attr.syntax().text().to_string(),
                ) == Some(false)
            })
        })
        .flat_map(|item| {
            crate::analysis::classify::reveal::flattened_use_paths(
                &item.syntax().text().to_string(),
            )
        })
        .collect();
    fn first_segment(path: &str) -> &str {
        unraw(
            path.trim_start_matches("::")
                .split("::")
                .next()
                .unwrap_or(""),
        )
    }
    let workspace_root = |first: &str, aliases: &[String]| {
        matches!(first, "crate" | "self" | "super" | "")
            || local_modules.iter().any(|module| module == first)
            || members
                .iter()
                .any(|member| member.replace('-', "_") == first)
            || aliases.iter().any(|alias| alias == first)
    };
    // #19509: `use chan as sut;` (or `use chan::inner as sut;`) makes `sut`
    // a path root inside the workspace, so `use sut::sender;` is not
    // foreign. Only a rename of a non-glob path rooted in the workspace
    // counts.
    let aliases: Vec<String> = imports
        .iter()
        .filter(|import| !import.path.ends_with('*'))
        .filter_map(|import| {
            let alias = unraw(import.alias.as_deref()?);
            (alias != "_" && workspace_root(first_segment(&import.path), &[]))
                .then(|| alias.to_string())
        })
        .collect();
    imports
        .into_iter()
        .map(|import| {
            let last = unraw(import.path.rsplit("::").next().unwrap_or("")).to_string();
            let bound = import
                .alias
                .as_deref()
                .map_or_else(|| last.clone(), |alias| unraw(alias).to_string());
            // With no manifest in the index the workspace's own crate names
            // are unknown, so no root can be called foreign.
            let foreign =
                !members.is_empty() && !workspace_root(first_segment(&import.path), &aliases);
            RootImport {
                bound,
                last,
                foreign,
            }
        })
        .collect()
}

/// Whether the root of `file` binds the bare value name `name` to something
/// other than the workspace free function spelled `name`.
pub(super) fn file_root_rebinds_free_function(index: &RustIndex, file: &Path, name: &str) -> bool {
    let Some(tree) = index.source_syntax.get(index, file).and_then(|s| s.tree()) else {
        return true;
    };
    let root = tree.syntax();
    let name = unraw(name);
    // A function or struct the root itself declares wins over every glob:
    // `Money(1)` beside `use std::ops::*;` is the root's own tuple struct.
    let declared = |bound: Option<ast::Name>| {
        bound.is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
    };
    if root.children().any(|item| {
        ast::Fn::cast(item.clone()).is_some_and(|function| declared(function.name()))
            || ast::Struct::cast(item).is_some_and(|item| declared(item.name()))
    }) {
        return false;
    }
    let imports = root_imports(index, root);
    let mut workspace_source = false;
    let mut foreign_glob = false;
    for import in &imports {
        if import.last == "*" {
            if import.foreign {
                foreign_glob = true;
            } else {
                workspace_source = true;
            }
        } else if import.bound == name {
            if import.last != name || import.foreign {
                return true;
            }
            workspace_source = true;
        }
    }
    foreign_glob && !workspace_source
}

/// Whether `file` declares a type alias named `ty` outside an `impl`/`trait`
/// body in a scope that can reach `test`, or renames another item to `ty`
/// anywhere in the file. A file the index does not
/// hold has nothing to read and respells nothing.
///
/// #19509: a type alias inside a function body is block-scoped, so one
/// inside a sibling test (a test-attributed function wholly outside this
/// test's lines, which this test's body does not name) cannot reach this
/// test. Module-level aliases count wherever they are, and so do aliases in
/// any other function, since a helper's annotations can be read with the
/// helper's own lines, and every alias for a macro-generated test, whose
/// lines are the invocation's. Renames are read file-wide as before: other
/// receiver readers refuse a `use .. as` in a sibling body too.
pub(super) fn file_respells_type(
    index: &RustIndex,
    file: &Path,
    ty: &str,
    test: &TestSummary,
) -> bool {
    let Some(source) = index
        .files()
        .get(file)
        .map(|facts| facts.data().source.as_ref())
    else {
        return false;
    };
    let ty = unraw(ty);
    if !source.contains(ty) || !(source.contains("type") || source.contains(" as ")) {
        return false;
    }
    let Some(tree) = index.source_syntax.get(index, file).and_then(|s| s.tree()) else {
        return false;
    };
    let line_of = |offset: usize| {
        source
            .get(..offset)
            .map_or(0, |before| before.matches('\n').count() + 1)
    };
    // The alias's nearest enclosing function is another test, wholly
    // outside this one and not called by it, so its block scope cannot hold
    // the annotation this test reads.
    let test_lines = test
        .generated
        .is_none()
        .then_some((test.start_line, test.end_line));
    let out_of_reach = |node: &SyntaxNode| {
        test_lines.is_some_and(|(first, last)| {
            node.ancestors()
                .find_map(ast::Fn::cast)
                .is_some_and(|function| {
                    let range = function.syntax().text_range();
                    let (start, end) = (
                        line_of(usize::from(range.start())),
                        line_of(usize::from(range.end())),
                    );
                    (end < first || start > last)
                        && crate::analysis::syntax::ra::has_test_attribute(&function)
                        && function.name().is_some_and(|name| {
                            !test
                                .body
                                .as_str()
                                .contains(name.text().trim_start_matches("r#"))
                        })
                })
        })
    };
    tree.syntax().descendants().any(|node| {
        if let Some(alias) = ast::TypeAlias::cast(node.clone()) {
            return alias
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == ty)
                && !alias
                    .syntax()
                    .parent()
                    .is_some_and(|parent| ast::AssocItemList::can_cast(parent.kind()))
                && !out_of_reach(&node);
        }
        ast::Use::cast(node).is_some_and(|item| {
            crate::analysis::classify::reveal::flattened_use_paths(
                &item.syntax().text().to_string(),
            )
            .iter()
            .any(|import| {
                import.alias.as_deref().map(unraw) == Some(ty)
                    && unraw(import.path.rsplit("::").next().unwrap_or("")) != ty
            })
        })
    })
}
