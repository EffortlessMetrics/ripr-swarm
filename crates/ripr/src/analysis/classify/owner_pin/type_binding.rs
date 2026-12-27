//! Whether a plain type name in a module means the workspace's own type
//! (#20447).
//!
//! `fn elapsed() -> Duration` names std's type as readily as a workspace
//! `struct Duration`, and a search for something that would make it foreign
//! misses the prelude, a glob and a parent module's private import. This asks
//! the opposite question: is the name seen to lead to the declaration?
//!
//! The declaration is a `struct`, `enum` or `union`, the only type item of its
//! name in the workspace, a direct item of a module, with no `cfg` on it. The module
//! that spells the name reaches it by:
//!
//! - being that module;
//! - its one import of the name, unaliased and unconditional, whose path
//!   resolves to a module that reaches it;
//! - with no import of the name, an unconditional glob import of a module that
//!   reaches it, when the glob can see the item there: it is `pub`,
//!   `pub(crate)` within one crate, or the glob is of an enclosing module
//!   (`use super::*`).
//!
//! So a chain of re-exports is followed step by step, at most [`HOPS`] of them.
//! Anything else refuses: a module declared twice or behind a `cfg` the
//! function does not share, and, for a glob, whatever may take the name first
//! (an item of the module, an `include!`, a macro whose text spells the name).
//! A type or import that an attribute or a dependency's macro emits stays
//! unseen.

use super::{
    FreeOwnerBinding, OwnerPinSyntax, ScopeContext, composed_root, contains_as_whole_word,
    has_cfg_that_may_drop, partition_name_uses, split_binding_use, split_glob_prefix, strip_raw,
    workspace_type_name_count,
};
use crate::analysis::classify::reveal::{UsePath, flattened_use_paths};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasModuleItem, HasName, HasVisibility},
};
use std::path::{Path, PathBuf};

/// How many modules a name is followed through after the one that spells it.
/// `use super::*;` in a test module, `pub use prelude::*;` above it and
/// `pub use crate::version::Version;` in the prelude are three.
const HOPS: usize = 3;

/// The one declaration of a type name in the workspace.
#[derive(Debug)]
pub(super) struct TypeDeclaration {
    name: String,
    file: PathBuf,
    modules: Vec<String>,
    visibility: Visible,
}

/// How far an item's visibility reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Visible {
    /// Private, `pub(super)`, `pub(self)` or `pub(in ..)`: only an enclosing
    /// module's glob is known to see it.
    Nearby,
    Crate,
    Everywhere,
}

impl Visible {
    fn of(item: &impl HasVisibility) -> Self {
        let text: String = item
            .visibility()
            .map(|visibility| visibility.syntax().text().to_string())
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        match text.as_str() {
            "pub" => Self::Everywhere,
            "pub(crate)" => Self::Crate,
            _ => Self::Nearby,
        }
    }
}

/// The workspace's only declaration of a type named `name`, when it is a
/// `struct`, `enum` or `union` that is a direct item of a module and that no
/// `cfg` may drop.
pub(super) fn workspace_type_declaration(name: &str, index: &RustIndex) -> Option<TypeDeclaration> {
    // A name outside ASCII has several spellings that mean the same.
    if !name.is_ascii() || workspace_type_name_count(name, index) != 1 {
        return None;
    }
    index.files().iter().find_map(|(file, facts)| {
        if !facts.data().source.contains(name) {
            return None;
        }
        let tree = index.source_syntax.get(index, file)?.tree()?;
        tree.syntax().descendants().find_map(|node| {
            let (declared, visibility, conditional) = match ast::Item::cast(node.clone())? {
                ast::Item::Struct(item) => (
                    item.name(),
                    Visible::of(&item),
                    has_cfg_that_may_drop(&item),
                ),
                ast::Item::Enum(item) => (
                    item.name(),
                    Visible::of(&item),
                    has_cfg_that_may_drop(&item),
                ),
                ast::Item::Union(item) => (
                    item.name(),
                    Visible::of(&item),
                    has_cfg_that_may_drop(&item),
                ),
                _ => return None,
            };
            if strip_raw(declared?.text()) != name || conditional {
                return None;
            }
            Some(TypeDeclaration {
                name: name.to_string(),
                file: file.clone(),
                modules: enclosing_modules(&node)?,
                visibility,
            })
        })
    })
}

/// The inline modules around `node`, outermost first, or `None` when it sits
/// in a body or a block.
fn enclosing_modules(node: &SyntaxNode) -> Option<Vec<String>> {
    let mut modules = Vec::new();
    for ancestor in node.ancestors().skip(1) {
        if let Some(module) = ast::Module::cast(ancestor.clone()) {
            modules.push(strip_raw(module.name()?.text()).to_string());
        } else if !ast::ItemList::can_cast(ancestor.kind())
            && !ast::SourceFile::can_cast(ancestor.kind())
        {
            return None;
        }
    }
    modules.reverse();
    Some(modules)
}

/// Whether the declaration's name, spelled in the module `modules` of `file`,
/// means the declaration.
pub(super) fn declaration_bound_in_scope(
    declaration: &TypeDeclaration,
    file: &Path,
    modules: &[String],
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let walk = NameWalk {
        declaration,
        from: Place { file, modules },
        index,
        syntax,
    };
    walk.visibility_in(walk.from, HOPS).is_some()
}

/// A module: its file and the inline modules around it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Place<'a> {
    file: &'a Path,
    modules: &'a [String],
}

/// One reading of the declaration's name, from the module that spells it.
#[derive(Clone, Copy)]
struct NameWalk<'a> {
    declaration: &'a TypeDeclaration,
    from: Place<'a>,
    index: &'a RustIndex,
    syntax: &'a OwnerPinSyntax,
}

impl NameWalk<'_> {
    /// How far the name reaches from the module `place`, when it means the
    /// declaration there.
    fn visibility_in(self, place: Place<'_>, hops: usize) -> Option<Visible> {
        let name = self.declaration.name.as_str();
        let items = self.module_items(place)?;
        if items.iter().any(import_is_unread) {
            return None;
        }
        let scopes = self.syntax.file_scopes(self.index, place.file)?;
        let scope = scopes.scope_with_stack(place.modules)?;
        let (bindings, globs) = partition_name_uses(&scope.uses, name);
        if self.declaration.file == place.file && self.declaration.modules == place.modules {
            // An import of the name beside its declaration is a `cfg` twin.
            return bindings.is_empty().then_some(self.declaration.visibility);
        }
        let hops = hops.checked_sub(1)?;
        let (conditional, conditional_globs) = partition_name_uses(&scope.conditional_uses, name);
        if !conditional.is_empty() {
            return None;
        }
        let source = self.index.files().get(place.file)?.data().source.as_ref();
        let context = ScopeContext {
            file: place.file,
            source,
            stack: place.modules,
        };
        match bindings.as_slice() {
            [import] => {
                if import.alias.is_some() {
                    return None;
                }
                let (first, middle) = split_binding_use(import, name)?;
                let (file, modules) = self.used_module(first, &middle, context)?;
                let target = Place {
                    file: &file,
                    modules: &modules,
                };
                self.visibility_in(target, hops)?;
                // A constant or function of the name may be all it imports.
                if self.module_items(target)?.iter().any(|item| {
                    let named = match item {
                        ast::Item::Const(item) => item.name(),
                        ast::Item::Static(item) => item.name(),
                        ast::Item::Fn(item) => item.name(),
                        _ => None,
                    };
                    named.is_some_and(|found| strip_raw(found.text()) == name)
                }) {
                    return None;
                }
                import_visibility(&items, |uses| !partition_name_uses(uses, name).0.is_empty())
            }
            [] => {
                if items.iter().any(|item| self.item_may_take_name(item)) {
                    return None;
                }
                globs
                    .into_iter()
                    .filter(|glob| conditional_globs.iter().all(|it| it.path != glob.path))
                    .find_map(|glob| self.visibility_through(glob, &items, context, hops))
            }
            _ => None,
        }
    }

    /// How far the name reaches from a module that holds the glob import
    /// `glob`, when that import supplies the declaration.
    fn visibility_through(
        self,
        glob: &UsePath,
        items: &[ast::Item],
        context: ScopeContext<'_>,
        hops: usize,
    ) -> Option<Visible> {
        let (first, middle) = split_glob_prefix(&glob.path)?;
        let (file, modules) = self.used_module(first, &middle, context)?;
        let there = self.visibility_in(
            Place {
                file: &file,
                modules: &modules,
            },
            hops,
        )?;
        let enclosing = first == "super" && middle.iter().all(|segment| *segment == "super");
        let same_crate =
            composed_root(&file, self.index) == composed_root(context.file, self.index);
        let seen =
            enclosing || there == Visible::Everywhere || (same_crate && there == Visible::Crate);
        if !seen {
            return None;
        }
        let import = import_visibility(items, |uses| uses.iter().any(|it| it.path == glob.path))?;
        Some(import.min(there))
    }

    /// The module a `use` path's leading segments name, by the shared path walk
    /// rooted in the declaration's crate. A crate's own name is no path root
    /// inside that crate, so there it can only be a module: it refuses, as it
    /// does in another crate that has a module or an import of the name.
    fn used_module(
        self,
        first: &str,
        middle: &[&str],
        context: ScopeContext<'_>,
    ) -> Option<(PathBuf, Vec<String>)> {
        let walk = FreeOwnerBinding {
            body_binds_head: false,
            doctest: false,
            name: &self.declaration.name,
            owner_file: &self.declaration.file,
            owner_start_line: 0,
        };
        if !matches!(first, "crate" | "self" | "super")
            && walk.krate_root_names_owner_crate(first, context.file, context.source, self.index)
        {
            let root = composed_root(context.file, self.index);
            let imported = self
                .syntax
                .file_scopes(self.index, context.file)
                .is_none_or(|scopes| {
                    scopes
                        .scope_with_stack(context.stack)
                        .is_none_or(|scope| !partition_name_uses(&scope.uses, first).0.is_empty())
                });
            if imported
                || self.a_2015_root_binds(&root, first, context.file)
                || root == composed_root(&self.declaration.file, self.index)
                || FreeOwnerBinding::local_module_child(
                    context.file,
                    context.stack,
                    first,
                    self.index,
                    self.syntax,
                )
                .is_some()
            {
                return None;
            }
        }
        walk.resolve_use_prefix(first, middle, context, self.index, self.syntax, 0)
    }

    /// Whether a bare path in `file` starts at the crate root, which holds a
    /// module or an import named `first`.
    fn a_2015_root_binds(self, root: &Path, first: &str, file: &Path) -> bool {
        (FreeOwnerBinding::root_imports(root, first, self.index, self.syntax)
            || FreeOwnerBinding::local_module_child(root, &[], first, self.index, self.syntax)
                .is_some())
            && self.index.member_crates.use_paths_start_at_the_root(file)
    }

    /// The direct items of the module `place`, or `None` when that path may
    /// name another module in some build: an inline module declared twice, or
    /// one behind a `cfg` that does not also hold the spelling module.
    fn module_items(self, place: Place<'_>) -> Option<Vec<ast::Item>> {
        let same_file = place.file == self.from.file;
        // A file above the spelling module is compiled in whenever it is.
        let above = || {
            self.index
                .execution_context(self.from.file)
                .is_some_and(|context| context.edges.iter().any(|it| it.parent == place.file))
        };
        if !same_file && !above() && self.syntax.file_cfg_gated(self.index, place.file) {
            return None;
        }
        let tree = self
            .index
            .source_syntax
            .get(self.index, place.file)?
            .tree()?;
        let mut items: Vec<ast::Item> = tree.items().collect();
        for (depth, name) in place.modules.iter().enumerate() {
            let mut named = items.into_iter().filter_map(|item| match item {
                ast::Item::Module(item) => item
                    .name()
                    .is_some_and(|it| strip_raw(it.text()) == *name)
                    .then_some(item),
                _ => None,
            });
            let (Some(module), None) = (named.next(), named.next()) else {
                return None;
            };
            let shared = same_file && self.from.modules.starts_with(&place.modules[..=depth]);
            if !shared && has_cfg_that_may_drop(&module) {
                return None;
            }
            items = module.item_list()?.items().collect();
        }
        Some(items)
    }

    /// Whether an item of a module may take the name from a glob import beside
    /// it. A type would be a second declaration, which the workspace count
    /// refused.
    fn item_may_take_name(self, item: &ast::Item) -> bool {
        let name = self.declaration.name.as_str();
        let spells = |text: &str| contains_as_whole_word(&mask_comments_and_strings(text), name);
        let named = |item: Option<ast::Name>| item.is_some_and(|it| strip_raw(it.text()) == name);
        match item {
            ast::Item::Trait(item) => named(item.name()),
            ast::Item::Module(item) => named(item.name()),
            ast::Item::ExternCrate(item) => spells(&item.syntax().text().to_string()),
            ast::Item::MacroCall(call) => {
                let includes = call
                    .path()
                    .and_then(|path| path.segment()?.name_ref())
                    .is_none_or(|callee| strip_raw(callee.text().trim()) == "include");
                includes
                    || spells(&call.syntax().text().to_string())
                    || self.a_workspace_macro_spells_name()
            }
            _ => false,
        }
    }

    /// Whether any macro the workspace defines spells the name: an invocation
    /// of it may import another type under that name, and a macro may call
    /// another one.
    fn a_workspace_macro_spells_name(self) -> bool {
        let name = self.declaration.name.as_str();
        self.index.files().iter().any(|(file, facts)| {
            let source = &facts.data().source;
            if !source.contains(name) || !source.contains("macro") {
                return false;
            }
            self.index
                .source_syntax
                .get(self.index, file)
                .and_then(|syntax| syntax.tree())
                .is_none_or(|tree| {
                    tree.syntax().descendants().any(|node| {
                        (ast::MacroRules::can_cast(node.kind())
                            || ast::MacroDef::can_cast(node.kind()))
                            && contains_as_whole_word(
                                &mask_comments_and_strings(&node.text().to_string()),
                                name,
                            )
                    })
                })
        })
    }
}

/// Whether an item is a `use` without a space after the keyword
/// (`use::std::time::Duration;`), which the shared import reader skips.
pub(in crate::analysis::classify) fn import_is_unread(item: &ast::Item) -> bool {
    match item {
        ast::Item::Use(item) => !item
            .use_token()
            .and_then(|token| token.next_token())
            .is_some_and(|token| token.kind() == SyntaxKind::WHITESPACE),
        _ => false,
    }
}

/// The visibility of the first `use` item whose imports `wanted` accepts.
fn import_visibility(items: &[ast::Item], wanted: impl Fn(&[UsePath]) -> bool) -> Option<Visible> {
    items.iter().find_map(|item| match item {
        ast::Item::Use(item) => wanted(&flattened_use_paths(&item.syntax().text().to_string()))
            .then(|| Visible::of(item)),
        _ => None,
    })
}
