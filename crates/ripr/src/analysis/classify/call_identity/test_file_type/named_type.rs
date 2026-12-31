//! Which file's type a type name means in a test.
//!
//! Two files of a crate may each declare a `State`. This module answers, for
//! one method, whether the type name written in a test is the type declared
//! beside that method's own `impl`. Only a positive reading answers `true`:
//! an alias, a rename, a second binding, two globs, a `cfg` on the way, a
//! spliced item and an unread path all answer `false`. A name imported from
//! the crate root is followed through one `use` in the root file (#23219).

use super::{
    Binders, Context, FileFacts, Reading, attributes_are_inert, binders_in, declared_in,
    enclosing_items_are_inert, is_module_scope, parent_module_scope, resolve_name, scope_chain,
};
use crate::analysis::classify::call_identity::{
    anchored_rest, module_path_of, owner_module_chain_is_ungated, package_remaps_owner_module_paths,
};
use crate::analysis::classify::owner_pin::target_root;
use crate::analysis::classify::transitive_reach::indexed_declaration;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{AstNode, SyntaxNode, ast};
use std::collections::BTreeSet;
use std::path::Path;

/// How many `use super::*` steps an import is followed through.
const MAX_PARENTS: usize = 4;

/// Types that need no import. A glob of a module whose own type of the name is
/// private leaves the name to these.
const PRELUDE_TYPES: &[&str] = &["Box", "Option", "Result", "String", "Vec"];

/// The `struct`, `enum` or `union` named `type_name` that sits in the same
/// module as the `impl` block holding `method`.
pub(in crate::analysis::classify) fn type_declared_beside(
    index: &RustIndex,
    method: &FunctionSummary,
    type_name: &str,
) -> Option<ast::Adt> {
    if !file_is_read(index, &method.file) {
        return None;
    }
    let declaration = indexed_declaration(index, method)?;
    let block = declaration.syntax().ancestors().find_map(ast::Impl::cast)?;
    let scope = block.syntax().parent()?;
    // `impl crate::lamp::State` is about a type of another module.
    if block
        .self_ty()
        .is_none_or(|own| own.syntax().text().contains_char(':'))
        || !attributes_are_inert(block.syntax())
        // `#![cfg(..)]` inside the braces.
        || block
            .assoc_item_list()
            .is_some_and(|items| !attributes_are_inert(items.syntax()))
        || !attributes_are_inert(declaration.syntax())
        || !enclosing_items_are_inert(block.syntax())
        || !matches!(declared_in(&scope, type_name), Reading::TestFile(found) if found.adt)
    {
        return None;
    }
    binders_in(&scope, type_name)
        .decls
        .into_iter()
        .find_map(ast::Adt::cast)
}

/// Whether `spelling`, a type's name or a path to it (`State`, `lamp::State`)
/// written in the body of `test`, is the type declared beside `method`'s
/// `impl` ([`type_declared_beside`]).
pub(in crate::analysis::classify) fn test_names_type_beside(
    index: &RustIndex,
    test: &TestSummary,
    method: &FunctionSummary,
    spelling: &str,
) -> bool {
    let (written_module, type_name) = match spelling.rsplit_once("::") {
        Some((module, name)) => (Some(module), name),
        None => (None, spelling),
    };
    if test.generated.is_some()
        || index.doctest_source(test).is_some()
        || !file_is_read(index, &test.file)
    {
        return false;
    }
    let Some(declared) = type_declared_beside(index, method, type_name) else {
        return false;
    };
    let Some(function) = test_function(index, test) else {
        return false;
    };
    let Some(body) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    // An item in the body may bind the name again where the call sits.
    if body
        .syntax()
        .descendants()
        .any(|node| ast::Item::can_cast(node.kind()) && !ast::MacroCall::can_cast(node.kind()))
    {
        return false;
    }
    let chain = scope_chain(function.syntax().ancestors().skip(1));
    if test.file == method.file && written_module.is_none() {
        let Some(root) = function.syntax().ancestors().last() else {
            return false;
        };
        let facts = FileFacts::ineligible();
        let context = Context {
            root,
            facts: &facts,
        };
        return matches!(
            resolve_name(&context, &chain, type_name, 0),
            Reading::TestFile(found)
                if found.scope == declared.syntax().parent().map(|scope| scope.text_range())
        );
    }
    let path = match written_module {
        Some(module) => full_path(&chain, module, type_name),
        None => imported_path(&chain, type_name, 0),
    };
    let Some(path) = path else {
        return false;
    };
    let Some((last, module)) = path.split_last() else {
        return false;
    };
    let Some(first) = module.first() else {
        return false;
    };
    last == type_name
        && !chain
            .iter()
            .any(|scope| binders_in(scope, first).count() > 0)
        && !package_remaps_owner_module_paths(index, method)
        && owner_module_chain_is_ungated(index, &method.file)
        && module_path_of(method, true).is_some_and(|found| {
            anchored_rest(index, method, test, module).is_some_and(|rest| {
                rest == found.as_slice()
                    || (rest.is_empty()
                        && root_import_module(index, method, type_name).as_ref() == Some(&found))
            })
        })
}

/// The full path of `module::name` written in the module of `chain`: the
/// module's first segment is imported there, or nothing binds it and it is
/// `crate` or a crate's name. The caller checks which crate.
fn full_path(chain: &[SyntaxNode], module: &str, name: &str) -> Option<Vec<String>> {
    let segments: Vec<&str> = module.split("::").collect();
    let (first, rest) = segments.split_first()?;
    if ["", "super", "self", "Self"].contains(first) {
        return None;
    }
    let mut path = match imported_path(chain, first, 0) {
        // A glob names no crate, so it says nothing about where `first` is.
        Some(path)
            if chain
                .iter()
                .any(|scope| binders_in(scope, first).count() > 0) =>
        {
            path
        }
        _ => vec![first.to_string()],
    };
    path.extend(
        rest.iter()
            .chain([&name])
            .map(|segment| segment.to_string()),
    );
    Some(path)
}

/// The module that the crate root of `method` imports `name` from, by the one
/// item of the root file that binds it (`pub use lamp::State;`).
fn root_import_module(
    index: &RustIndex,
    method: &FunctionSummary,
    name: &str,
) -> Option<Vec<String>> {
    let root = target_root(&method.file, index, &BTreeSet::new())?;
    if !file_is_read(index, &root) {
        return None;
    }
    let snapshot = index.source_syntax.get(index, &root)?;
    let found = binders_in(snapshot.tree()?.syntax(), name);
    // An item that binds the name wins over every glob.
    let (false, 1, Some(leaf)) = (found.unreadable, found.count(), found.imports.first()) else {
        return None;
    };
    let path = match leaf.path.split_first()? {
        (first, rest) if first == "crate" || first == "self" => rest,
        _ => leaf.path.as_slice(),
    };
    let (last, module) = path.split_last()?;
    (!leaf.renamed && last == name && !module.is_empty()).then(|| module.to_vec())
}

/// Whether the items of `file` are all written in it: no macro that may
/// build items, no `include!` and no `#[path]`.
fn file_is_read(index: &RustIndex, file: &Path) -> bool {
    index.files().get(file).is_some_and(|facts| {
        !super::source_may_splice_items(&facts.source, true)
            && !super::has_path_attribute(&facts.source)
            && !facts.source.contains("extern crate")
    })
}

fn test_function(index: &RustIndex, test: &TestSummary) -> Option<ast::Fn> {
    use ast::HasName;
    let snapshot = index.source_syntax.get(index, &test.file)?;
    let tree = snapshot.tree()?;
    // Only the nodes around the test's line: a file may hold thousands of
    // tests, and this is asked for each of their assertions.
    let around_the_line = |node: &SyntaxNode| {
        let range = node.text_range();
        (snapshot.line(range.start())..=snapshot.line(range.end())).contains(&test.start_line)
    };
    let mut open = vec![tree.syntax().clone()];
    let mut found: Option<ast::Fn> = None;
    while let Some(node) = open.pop() {
        open.extend(node.children().filter(around_the_line));
        let Some(item) = ast::Fn::cast(node) else {
            continue;
        };
        if item.name().is_some_and(|name| name.text() == test.name)
            && item.fn_token().is_some_and(|token| {
                let first = snapshot.line(item.syntax().text_range().start());
                (first..=snapshot.line(token.text_range().start())).contains(&test.start_line)
            })
            && found.replace(item).is_some()
        {
            return None;
        }
    }
    found
}

/// The full path of the one `use` that binds `name` in the module of
/// `chain`, read through `use super::*` and `use super::name`. A lone glob
/// `use demo::lamp::*` reads as an import of the name from there.
fn imported_path(chain: &[SyntaxNode], name: &str, depth: usize) -> Option<Vec<String>> {
    if depth > MAX_PARENTS {
        return None;
    }
    let scope = chain.iter().find(|scope| is_module_scope(scope))?;
    let found: Binders = binders_in(scope, name);
    if found.unreadable {
        return None;
    }
    let through_parent = || {
        let parent = parent_module_scope(scope)?;
        imported_path(&[parent], name, depth + 1)
    };
    match (found.count(), found.imports.first()) {
        (0, _) => {
            // One glob of another module is all that can bind the name, but
            // for the names Rust itself brings into every module.
            if let [glob] = found.globs.as_slice()
                && glob
                    .first()
                    .is_some_and(|first| first != "super" && first != "self")
                && !PRELUDE_TYPES.contains(&name)
            {
                return Some(glob.iter().cloned().chain([name.to_string()]).collect());
            }
            let only_parent =
                |glob: &Vec<String>| matches!(glob.as_slice(), [one] if one == "super");
            (!found.globs.is_empty() && found.globs.iter().all(only_parent))
                .then(through_parent)
                .flatten()
        }
        (1, Some(leaf)) if !leaf.renamed => match leaf.path.as_slice() {
            [parent, last] if parent == "super" && last == name => through_parent(),
            [first, ..] if first == "super" || first == "self" => None,
            path => Some(path.to_vec()),
        },
        _ => None,
    }
}
