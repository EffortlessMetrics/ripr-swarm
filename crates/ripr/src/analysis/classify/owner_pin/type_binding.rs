//! Whether a plain name in a module means one known item of the workspace: a
//! type, or the function a test calls (#20447).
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
//!
//! Each module on a path is one its parent plainly declares or imports, with no
//! `cfg`. No other item, glob or macro can take the name of such a module, so
//! nothing has to be ruled out. A `cfg` twin, an alias, and a module that only
//! a glob or a macro supplies are not followed.
//!
//! Anything else refuses: a module declared twice or behind a `cfg` the
//! function does not share, and, for a glob, whatever may take the name first
//! (an item of the module, an `include!`, a macro whose text spells the name).
//! A type or import that an attribute or a dependency's macro emits stays
//! unseen, except on a path `krate::Type`, where either one refuses.

use super::factory_receiver::{derives_are_std, known_crate_aliases, known_crate_path};
use super::{
    FreeOwnerBinding, OwnerPinSyntax, ScopeContext, composed_root, contains_as_whole_word,
    has_cfg_that_may_drop, partition_name_uses, pop_super_across_files, recognized_target_root,
    split_binding_use, split_glob_prefix, strip_raw, workspace_type_name_count,
};
use crate::analysis::classify::reveal::{UsePath, flattened_use_paths};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::cfg_predicates::{
    attribute_is_plain_test_gate, attribute_preserves_entry_items, attribute_preserves_source_items,
};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, Edition, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs, HasGenericParams, HasModuleItem, HasName, HasVisibility},
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How many modules a name is followed through after the one that spells it.
/// `use super::*;` in a test module, `pub use prelude::*;` above it and
/// `pub use crate::version::Version;` in the prelude are three.
const HOPS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Type,
    Function,
}

/// The one declaration of a type name in the workspace, or a function.
#[derive(Debug)]
pub(super) struct Declaration {
    kind: Kind,
    /// A path to this type also names its unit constructor in value position.
    unit_struct: bool,
    name: String,
    file: PathBuf,
    modules: Vec<String>,
    visibility: Visible,
    /// Whether it is `pub(super)`.
    to_parent: bool,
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
        match visibility_text(item).as_str() {
            "pub" => Self::Everywhere,
            "pub(crate)" => Self::Crate,
            _ => Self::Nearby,
        }
    }
}

fn visibility_text(item: &impl HasVisibility) -> String {
    item.visibility()
        .map(|visibility| visibility.syntax().text().to_string())
        .unwrap_or_default()
        .split_whitespace()
        .collect()
}

/// The workspace's only declaration of a type named `name`, when it is a
/// `struct`, `enum` or `union` that is a direct item of a module and that no
/// `cfg` may drop.
pub(super) fn workspace_type_declaration(name: &str, index: &RustIndex) -> Option<Declaration> {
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
            Some(Declaration {
                kind: Kind::Type,
                unit_struct: ast::Struct::cast(node.clone()).is_some_and(|item| {
                    item.field_list().is_none()
                        && item.semicolon_token().is_some()
                        && item.generic_param_list().is_none()
                }),
                name: name.to_string(),
                file: file.clone(),
                modules: enclosing_modules(&node)?,
                visibility,
                to_parent: false,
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
    declaration: &Declaration,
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
        strict: false,
    };
    walk.visibility_in(walk.from, HOPS).is_some()
}

/// By name: each file with an `extern crate .. as name`, also in a macro, and
/// whether that item renames `self`. The name `$` is one a macro is given.
pub(super) type CrateAliases = BTreeMap<String, Vec<(PathBuf, bool)>>;

pub(super) fn crate_aliases(index: &RustIndex) -> CrateAliases {
    let mut aliases = CrateAliases::new();
    for (file, facts) in index.files().iter() {
        let source = facts.data().source.as_ref();
        if !source.contains("extern") || !source.contains("crate") {
            continue;
        }
        let parse = ast::SourceFile::parse(source, Edition::Edition2024);
        let tree = parse.tree();
        let tokens = tree
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .map(|token| token.text().to_string())
            .collect::<Vec<_>>();
        for (at, pair) in tokens.windows(2).enumerate() {
            if pair[0] != "extern" || pair[1] != "crate" {
                continue;
            }
            // `extern crate self as name`, `extern crate $from as $name`.
            let item = tokens[at + 2..].split(|token| token == ";").next();
            let Some((head, name)) = item.and_then(|item| {
                let renamed = item.iter().take(4).position(|token| token == "as")?;
                Some((&item[..renamed], item.get(renamed + 1)?))
            }) else {
                continue;
            };
            aliases
                .entry(strip_raw(name).to_string())
                .or_default()
                .push((file.clone(), head == ["self"]));
        }
    }
    aliases
}

/// Whether a file of the workspace holds an `extern crate .. as krate`. At a
/// crate's root that name reaches every module of the crate.
/// `extern crate self as krate` at the root of the library `library` gives the
/// library its own name.
fn crate_name_is_an_alias(krate: &str, library: &Path, index: &RustIndex) -> bool {
    let aliases = known_crate_aliases(index);
    aliases.contains_key("$")
        || aliases
            .get(krate)
            .is_some_and(|files| files.iter().any(|(file, own)| !own || file != library))
}

/// In value position, only a unit struct name supplies a constructor value.
pub(super) enum PathUse {
    Type,
    UnitValue,
}

/// Whether the path `krate::Type`, spelled in a body of `test`, means the
/// declaration. Unit values can also be spelled relative to the test.
///
/// An expression looks the crate's name up in the test's module before the
/// crates it links, so an import, an item, or a glob that may supply another
/// `krate` refuses. So does an `extern crate` that gives the name to another.
pub(super) fn crate_path_names_type(
    declaration: &Declaration,
    usage: PathUse,
    krate: &str,
    test: &TestSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let unit = matches!(usage, PathUse::UnitValue);
    if unit && !declaration.unit_struct {
        return false;
    }
    let read = || {
        if index.doctest_source(test).is_some() || !krate.is_ascii() {
            return None;
        }
        let around = syntax.item_nesting(index, &test.file, &test.name, test.start_line)?;
        let walk = NameWalk {
            declaration,
            from: Place {
                file: &test.file,
                modules: &around.modules,
            },
            index,
            syntax,
            strict: true,
        };
        // These keywords always name the current module or an ancestor.
        // Private items are visible here. Keep this answer out of the
        // library-path memo, whose callers require a public export.
        if unit && matches!(krate, "crate" | "self" | "super") {
            return Some(walk.module_reads_crate_path(krate).is_some());
        }
        let key = (
            test.file.clone(),
            around.modules.clone(),
            format!("{krate}::{}", declaration.name),
        );
        if unit && let Some(name) = krate.strip_prefix("::") {
            return Some(known_crate_path(index, key, || walk.absolute_unit(name)));
        }
        Some(
            known_crate_path(index, key, || {
                walk.module_reads_crate_path(krate) == Some(Visible::Everywhere)
            }) && walk.body_leaves_alone(krate, test, unit),
        )
    };
    read().unwrap_or(false)
}

/// Whether a bare call `name(..)` in `test` means `function`, by the names in
/// scope alone; the test's own bindings are the caller's to rule out.
pub(super) fn call_names_function(
    test: &TestSummary,
    function: &FunctionSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    call_target_visibility(test, function, index, syntax).is_some()
}

fn call_target_visibility(
    test: &TestSummary,
    function: &FunctionSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<Visible> {
    // A documentation test's imports are not the file's.
    if index.doctest_source(test).is_some() {
        return None;
    }
    let around = syntax.item_nesting(index, &test.file, &test.name, test.start_line)?;
    let nesting =
        syntax.item_nesting(index, &function.file, &function.name, function.start_line)?;
    let mut declaration = Declaration {
        kind: Kind::Function,
        unit_struct: false,
        name: strip_raw(&function.name).to_string(),
        file: function.file.clone(),
        modules: nesting.modules,
        visibility: Visible::Nearby,
        to_parent: false,
    };
    let from = Place {
        file: &test.file,
        modules: &around.modules,
    };
    let items = NameWalk {
        declaration: &declaration,
        from,
        index,
        syntax,
        strict: false,
    }
    .module_items(declaration.place())?;
    let mut named = items.iter().filter_map(|item| match item {
        ast::Item::Fn(item) => item
            .name()
            .is_some_and(|it| strip_raw(it.text()) == declaration.name)
            .then_some(item),
        _ => None,
    });
    let (Some(item), None) = (named.next(), named.next()) else {
        return None;
    };
    declaration.visibility = Visible::of(item);
    declaration.to_parent = visibility_text(item) == "pub(super)";
    let walk = NameWalk {
        declaration: &declaration,
        from,
        index,
        syntax,
        strict: false,
    };
    match walk.body_import(test)? {
        Some(import) => {
            let source = index.files().get(&test.file)?.data().source.as_ref();
            let context = ScopeContext {
                file: from.file,
                source,
                stack: from.modules,
            };
            walk.visibility_by_import(&import, context, HOPS)
        }
        None => walk.visibility_in(from, HOPS),
    }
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
    declaration: &'a Declaration,
    from: Place<'a>,
    index: &'a RustIndex,
    syntax: &'a OwnerPinSyntax,
    /// Whether a glob gives way to any macro, attribute or derive beside it
    /// that may write an item, seen to spell the name or not.
    strict: bool,
}

impl Declaration {
    fn place(&self) -> Place<'_> {
        Place {
            file: &self.file,
            modules: &self.modules,
        }
    }
}

impl NameWalk<'_> {
    /// The import of the name in the test's own body: `Some(None)` when the
    /// body imports nothing of that name, `None` when that is not certain.
    fn body_import(self, test: &TestSummary) -> Option<Option<UsePath>> {
        let name = self.declaration.name.as_str();
        let items = self.module_items(self.from)?;
        let mut named = items.iter().filter_map(|item| match item {
            ast::Item::Fn(item) => item
                .name()
                .is_some_and(|it| strip_raw(it.text()) == strip_raw(&test.name))
                .then_some(item),
            _ => None,
        });
        let (Some(item), None) = (named.next(), named.next()) else {
            // A macro makes the test.
            let masked = mask_comments_and_strings(&test.body);
            return (!contains_as_whole_word(&masked, "use")).then_some(None);
        };
        let body = item.body()?;
        let mut found = Vec::new();
        for node in body.syntax().descendants() {
            let Some(item) = ast::Use::cast(node.clone()) else {
                continue;
            };
            let paths = flattened_use_paths(&node.text().to_string());
            let (bindings, globs) = partition_name_uses(&paths, name);
            let at_top =
                node.parent().and_then(|list| list.parent()).as_ref() == Some(body.syntax());
            let unread = import_is_unread(&ast::Item::Use(item.clone()));
            if unread || !globs.is_empty() || may_be_rewritten(&item) {
                return None;
            }
            if !bindings.is_empty() && (!at_top || has_cfg_that_may_drop(&item)) {
                return None;
            }
            found.extend(bindings.into_iter().cloned());
        }
        let import = match found.as_slice() {
            [] => return Some(None),
            [import] => import,
            _ => return None,
        };
        let (first, _) = split_binding_use(import, name)?;
        // An item of the body may be what the path starts at.
        let head_bound = body.syntax().descendants().any(|node| {
            if ast::Module::can_cast(node.kind()) || ast::ExternCrate::can_cast(node.kind()) {
                return true;
            }
            ast::Use::can_cast(node.kind()) && {
                let paths = flattened_use_paths(&node.text().to_string());
                !partition_name_uses(&paths, first).0.is_empty()
            }
        });
        (!head_bound).then(|| Some(import.clone()))
    }

    /// Since Rust 2018, `::p::Unit` looks up `p` in the extern prelude.
    /// The test's local modules and imports cannot supply that name.
    fn absolute_unit(self, name: &str) -> bool {
        let crates = &self.index.member_crates;
        let root = composed_root(&self.declaration.file, self.index);
        if !self.crate_root_is_known()
            || crates.use_paths_start_at_the_root(self.from.file)
            || root == composed_root(self.from.file, self.index)
            || crates.library_links_to_no_target(&root)
            || crate_name_is_an_alias(name, &root, self.index)
        {
            return false;
        }
        let linked = if crates.has_manifest_root() {
            crates
                .test_import_names(self.from.file, &root, false)
                .iter()
                .any(|krate| krate == name)
        } else {
            self.index.package_names.contains(name)
        };
        let library = Place {
            file: &root,
            modules: &[],
        };
        linked && self.visibility_in(library, HOPS) == Some(Visible::Everywhere)
    }

    /// `Some` when `krate::Type` in the spelling module, outside of any body, is
    /// the declaration.
    fn module_reads_crate_path(self, krate: &str) -> Option<Visible> {
        let context = ScopeContext {
            file: self.from.file,
            source: self
                .index
                .files()
                .get(self.from.file)?
                .data()
                .source
                .as_ref(),
            stack: self.from.modules,
        };
        if self.may_supply(self.from, krate, HOPS) || !self.crate_root_is_known() {
            return None;
        }
        let (file, modules) = self.used_module(krate, &[], context)?;
        if self.index.member_crates.library_links_to_no_target(&file)
            || crate_name_is_an_alias(krate, &file, self.index)
        {
            return None;
        }
        let library = Place {
            file: &file,
            modules: &modules,
        };
        self.visibility_in(library, HOPS)
    }

    /// Whether nothing in the test's own body may bind the module name `name`:
    /// no glob import, module or crate item, or import of it. In value
    /// position a local type may also supply an associated constant.
    fn body_leaves_alone(self, name: &str, test: &TestSummary, unit: bool) -> bool {
        let Some(items) = self.module_items(self.from) else {
            return false;
        };
        let mut named = items.iter().filter_map(|item| match item {
            ast::Item::Fn(item) => item
                .name()
                .is_some_and(|it| strip_raw(it.text()) == strip_raw(&test.name))
                .then_some(item),
            _ => None,
        });
        let (Some(body), None) = (named.next().and_then(|item| item.body()), named.next()) else {
            return false;
        };
        !body.syntax().descendants().any(|node| {
            if self.attribute_may_emit(&node, self.from.file) {
                return true;
            }
            if let Some(item) = ast::Use::cast(node.clone()) {
                let paths = flattened_use_paths(&node.text().to_string());
                let (_, globs) = partition_name_uses(&paths, name);
                return binds_module(&paths, name)
                    || !globs.is_empty()
                    || may_be_rewritten(&item)
                    || import_is_unread(&ast::Item::Use(item));
            }
            match ast::Item::cast(node) {
                Some(ast::Item::Module(_) | ast::Item::ExternCrate(_)) => true,
                Some(ast::Item::MacroCall(call)) if unit => {
                    macro_may_bind_root(&call, name, &self.declaration.name)
                }
                Some(ast::Item::MacroCall(call)) => contains_as_whole_word(
                    &mask_comments_and_strings(&call.syntax().text().to_string()),
                    "use",
                ),
                Some(item) => {
                    unit && type_binds_root(&item, name)
                        && item.syntax().parent().is_none_or(|scope| {
                            scope_reads_path(&scope, name, &self.declaration.name)
                                && !self.independent_block(&scope, test)
                        })
                }
                None => false,
            }
        })
    }

    /// A standalone block with no assertion or outward transfer cannot
    /// bind a later receiver. Its locals stay in the block, whether dropped,
    /// borrowed or named. Keep initializers, arguments and ambiguous flow.
    fn independent_block(self, scope: &SyntaxNode, test: &TestSummary) -> bool {
        let Some(block) = scope.parent().and_then(ast::BlockExpr::cast) else {
            return false;
        };
        if !block
            .syntax()
            .parent()
            .is_some_and(|node| ast::ExprStmt::can_cast(node.kind()))
        {
            return false;
        }
        let Some(source) = self.index.source_syntax.get(self.index, &test.file) else {
            return false;
        };
        let span = scope.text_range();
        let start = source.line(span.start());
        let end = source.line(span.end());
        // A statement outside the block can share either boundary line.
        // Check the spelling inside the braces on those lines only.
        !test.assertions.iter().any(|oracle| {
            (start..=end).contains(&oracle.line)
                && ((start < oracle.line && oracle.line < end)
                    || oracle.text.lines().next().is_none_or(|first| {
                        scope
                            .text()
                            .to_string()
                            .contains(first.trim().trim_end_matches(';'))
                    }))
        }) && !scope.descendants().any(|node| {
            ast::MacroCall::can_cast(node.kind())
                || ast::ReturnExpr::can_cast(node.kind())
                || ast::BreakExpr::can_cast(node.kind())
                || ast::YieldExpr::can_cast(node.kind())
                || ast::TryExpr::can_cast(node.kind())
                || ast::BinExpr::cast(node).is_some_and(|expr| {
                    matches!(
                        expr.op_kind(),
                        Some(ast::BinaryOp::Assignment { .. }) | None
                    )
                })
        })
    }

    /// Whether an attribute of `node` may be a macro, which can write an item
    /// beside it. The standard derives, when nothing rebinds them, write only
    /// `impl`s.
    fn attribute_may_emit(self, node: &SyntaxNode, file: &Path) -> bool {
        let Some(item) = ast::AnyHasAttrs::cast(node.clone()) else {
            return false;
        };
        item.attrs().any(|attr| {
            let text = attr.syntax().text().to_string();
            let name = attr
                .path()
                .map(|path| path.syntax().text().to_string())
                .unwrap_or_default();
            if contains_as_whole_word(&text, "derive")
                && !derives_are_std(self.index, file, || root_of(node))
            {
                return true;
            }
            let plain = matches!(
                name.as_str(),
                "test"
                    | "should_panic"
                    | "ignore"
                    | "macro_export"
                    | "no_mangle"
                    | "used"
                    | "target_feature"
                    | "link_section"
            ) || name.starts_with("diagnostic::")
                || attribute_preserves_entry_items(&text)
                || attr.meta().is_some_and(|meta| !meta_may_rewrite(&meta));
            !plain
        })
    }

    /// Whether a macro call, an attribute or a derive of `item` may write
    /// another item beside it.
    fn item_may_write(self, item: &ast::Item, file: &Path) -> bool {
        matches!(item, ast::Item::MacroCall(_)) || self.attribute_may_emit(item.syntax(), file)
    }

    /// Whether the file that roots the crate of the spelling module is one that
    /// Cargo builds. A file whose parent ripr did not index, or did not see
    /// mount it, roots itself.
    fn crate_root_is_known(self) -> bool {
        let roots = self.syntax.target_roots(self.index);
        self.index
            .execution_context(self.from.file)
            .is_some_and(|context| {
                !context.roots.is_empty()
                    && context.roots.iter().all(|root| {
                        recognized_target_root(root, &roots.src_dirs)
                            || self.index.member_crates.is_custom_lib_path_root(root)
                            || self.index.member_crates.is_declared_target_entry(root)
                    })
            })
    }

    /// Whether the module `place` may hold a module or crate named `name`: by an
    /// item, an import, a macro, or a glob import of a module that may.
    fn may_supply(self, place: Place<'_>, name: &str, hops: usize) -> bool {
        let supplies = || {
            let hops = hops.checked_sub(1)?;
            let items = self.module_items(place)?;
            let named =
                |item: Option<ast::Name>| item.is_some_and(|it| strip_raw(it.text()) == name);
            let direct = items.iter().any(|item| match item {
                _ if self.item_may_write(item, place.file) => true,
                // `extern crate name;` names the crate that is linked as `name`.
                ast::Item::ExternCrate(item) => {
                    item.rename().is_some()
                        && contains_as_whole_word(&item.syntax().text().to_string(), name)
                }
                ast::Item::Module(item) => named(item.name()) || may_be_rewritten(item),
                ast::Item::Use(_) => import_is_unread(item) || import_may_be_rewritten(item),
                _ => type_binds_root(item, name),
            });
            let scopes = self.syntax.file_scopes(self.index, place.file)?;
            let scope = scopes.scope_with_stack(place.modules)?;
            let (_, globs) = partition_name_uses(&scope.uses, name);
            let context = ScopeContext {
                file: place.file,
                source: self.index.files().get(place.file)?.data().source.as_ref(),
                stack: place.modules,
            };
            let by_glob = || {
                globs.iter().any(|glob| {
                    let read = || {
                        let (first, middle) = split_glob_prefix(&glob.path)?;
                        let in_crate = matches!(first, "crate" | "self" | "super")
                            || self.child_module(place, first, hops)?.is_some();
                        if in_crate {
                            self.declared_module(first, &middle, context, hops)
                        } else {
                            self.used_module(first, &middle, context)
                        }
                    };
                    read().is_none_or(|(file, modules)| {
                        let target = Place {
                            file: &file,
                            modules: &modules,
                        };
                        self.may_supply(target, name, hops)
                    })
                })
            };
            Some(direct || binds_module(&scope.uses, name) || by_glob())
        };
        supplies().unwrap_or(true)
    }

    /// How far the name reaches through its one import `import`, before that
    /// import's own visibility.
    fn visibility_by_import(
        self,
        import: &UsePath,
        context: ScopeContext<'_>,
        hops: usize,
    ) -> Option<Visible> {
        if import.alias.is_some() {
            return None;
        }
        let (first, middle) = split_binding_use(import, &self.declaration.name)?;
        let (file, modules) = self.used_module(first, &middle, context)?;
        let target = Place {
            file: &file,
            modules: &modules,
        };
        let there = self.visibility_in(target, hops)?;
        // An item of another kind may be all it imports.
        let other = self
            .module_items(target)?
            .iter()
            .any(|item| self.names_another_kind(item));
        (!other).then_some(there)
    }

    /// Whether `file` is compiled into the test's own crate, where
    /// `#[cfg(test)]` holds. A test of another crate links a build without it.
    fn shares_the_test_build(self, file: &Path) -> bool {
        self.declaration.kind == Kind::Function
            && composed_root(file, self.index) == composed_root(self.from.file, self.index)
    }

    /// Whether nothing drops an import of the called name that a module of
    /// `file` holds, but `#[cfg(test)]` in the test's own crate.
    fn imports_hold_for_the_test(self, items: &[ast::Item], file: &Path) -> bool {
        self.declaration.kind == Kind::Function
            && items.iter().all(|item| match item {
                ast::Item::Use(item) if has_cfg_that_may_drop(item) => {
                    let paths = flattened_use_paths(&item.syntax().text().to_string());
                    let (bindings, _) = partition_name_uses(&paths, &self.declaration.name);
                    bindings.is_empty() || (self.shares_the_test_build(file) && is_test_only(item))
                }
                _ => true,
            })
    }

    /// Whether the item has the name and is not of the declaration's kind.
    fn names_another_kind(self, item: &ast::Item) -> bool {
        let function = self.declaration.kind == Kind::Function;
        let named = match item {
            ast::Item::Const(item) => item.name(),
            ast::Item::Static(item) => item.name(),
            ast::Item::Fn(item) if !function => item.name(),
            ast::Item::Module(item) => item.name(),
            ast::Item::Struct(item) if function => item.name(),
            ast::Item::Enum(item) if function => item.name(),
            ast::Item::Union(item) if function => item.name(),
            ast::Item::Trait(item) => item.name(),
            ast::Item::TypeAlias(item) => item.name(),
            _ => None,
        };
        named.is_some_and(|found| strip_raw(found.text()) == self.declaration.name)
    }

    /// How far the name reaches from the module `place`, when it means the
    /// declaration there.
    fn visibility_in(self, place: Place<'_>, hops: usize) -> Option<Visible> {
        let name = self.declaration.name.as_str();
        let items = self.module_items(place)?;
        if items.iter().any(import_is_unread) || items.iter().any(import_may_be_rewritten) {
            return None;
        }
        let scopes = self.syntax.file_scopes(self.index, place.file)?;
        let scope = scopes.scope_with_stack(place.modules)?;
        let (bindings, globs) = partition_name_uses(&scope.uses, name);
        if self.declaration.place() == place {
            // An import of the name beside its declaration is a `cfg` twin.
            return bindings.is_empty().then_some(self.declaration.visibility);
        }
        let hops = hops.checked_sub(1)?;
        let (conditional, conditional_globs) = partition_name_uses(&scope.conditional_uses, name);
        if !conditional.is_empty() && !self.imports_hold_for_the_test(&items, place.file) {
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
                self.visibility_by_import(import, context, hops)?;
                import_visibility(&items, |uses| !partition_name_uses(uses, name).0.is_empty())
            }
            [] => {
                let hidden = |item: &ast::Item| {
                    self.item_may_take_name(item)
                        || (self.strict && self.item_may_write(item, place.file))
                };
                if items.iter().any(hidden) {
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
        // `use helpers::*;` beside `mod helpers { pub(super) fn .. }`.
        let to_parent = self.declaration.to_parent
            && self.declaration.file == context.file
            && context.file == file
            && self.declaration.modules == modules
            && modules
                .split_last()
                .is_some_and(|(_, parent)| parent == context.stack);
        let seen = to_parent
            || enclosing
            || there == Visible::Everywhere
            || (same_crate && there == Visible::Crate);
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
            follow: false,
            route: Default::default(),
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
        let shared =
            walk.resolve_use_prefix(first, middle, context, self.index, self.syntax, HOPS as u8)?;
        let found = self.declared_module(first, middle, context, HOPS)?;
        (shared == found).then_some(found)
    }

    /// The module a path names, each segment a module that its parent plainly
    /// declares or imports.
    fn declared_module(
        self,
        first: &str,
        middle: &[&str],
        context: ScopeContext<'_>,
        hops: usize,
    ) -> Option<(PathBuf, Vec<String>)> {
        let root = composed_root(context.file, self.index);
        let (mut file, mut modules, rest) = match first {
            "self" | "super" => pop_super_across_files(
                self.index,
                self.syntax,
                context.file,
                context.stack,
                first,
                middle,
            )?,
            "crate" => (root, Vec::new(), middle.to_vec()),
            _ => {
                let at_root = context.file == root && context.stack.is_empty();
                // Edition 2015 starts at the root, whose names are not read here.
                if !at_root && self.index.member_crates.use_paths_start_at_the_root(&root) {
                    return None;
                }
                let here = Place {
                    file: context.file,
                    modules: context.stack,
                };
                match self.child_module(here, first, hops)? {
                    Some((file, modules)) => (file, modules, middle.to_vec()),
                    None => {
                        let library = composed_root(&self.declaration.file, self.index);
                        (library, Vec::new(), middle.to_vec())
                    }
                }
            }
        };
        for segment in rest {
            let parent = Place {
                file: &file,
                modules: &modules,
            };
            (file, modules) = self.child_module(parent, segment, hops)??;
        }
        Some((file, modules))
    }

    /// The module `segment` of the module `parent`. `Some(None)` when nothing
    /// there has the name, `None` when what has it is not certain.
    fn child_module(
        self,
        parent: Place<'_>,
        segment: &str,
        hops: usize,
    ) -> Option<Option<(PathBuf, Vec<String>)>> {
        let segment = strip_raw(segment);
        if !segment.is_ascii() {
            return None;
        }
        let items = self.module_items(parent)?;
        let mut declared = items.iter().filter_map(|item| match item {
            ast::Item::Module(item) => item
                .name()
                .is_some_and(|it| strip_raw(it.text()) == segment)
                .then_some(item),
            _ => None,
        });
        if let Some(module) = declared.next() {
            if declared.next().is_some() {
                return None;
            }
            if module.item_list().is_some() {
                let mut modules = parent.modules.to_vec();
                modules.push(segment.to_string());
                let place = Place {
                    file: parent.file,
                    modules: &modules,
                };
                self.module_items(place)?;
                return Some(Some((parent.file.to_path_buf(), modules)));
            }
            // The table holds what a file mounts at its top.
            if !parent.modules.is_empty() {
                return None;
            }
            let key = (parent.file.to_path_buf(), segment.to_string());
            let file = match self.syntax.mod_children(self.index).get(&key) {
                Some(file) => file.clone()?,
                None => self.shared_test_module(parent.file, module, segment)?,
            };
            if may_be_rewritten(module) || self.mounted_elsewhere(parent.file, segment, &file) {
                return None;
            }
            if has_cfg_that_may_drop(module) && !self.is_above(&file) && file != self.from.file {
                return None;
            }
            return Some(Some((file, Vec::new())));
        }
        let scopes = self.syntax.file_scopes(self.index, parent.file)?;
        let scope = scopes.scope_with_stack(parent.modules)?;
        let (bindings, _) = partition_name_uses(&scope.uses, segment);
        let (conditional, _) = partition_name_uses(&scope.conditional_uses, segment);
        let import = match bindings.as_slice() {
            [] if conditional.is_empty() => return Some(None),
            [import] if conditional.is_empty() && import.alias.is_none() => *import,
            _ => return None,
        };
        // `::name` is a crate, whatever module has the name.
        if import.path.starts_with("::")
            || items.iter().any(import_is_unread)
            || items.iter().any(import_may_be_rewritten)
        {
            return None;
        }
        let (first, middle) = split_binding_use(import, segment)?;
        let context = ScopeContext {
            file: parent.file,
            source: self.index.files().get(parent.file)?.data().source.as_ref(),
            stack: parent.modules,
        };
        let hops = hops.checked_sub(1)?;
        let (file, modules) = self.declared_module(first, &middle, context, hops)?;
        let target = Place {
            file: &file,
            modules: &modules,
        };
        self.child_module(target, segment, hops)?.map(Some)
    }

    /// Whether `mod segment;` of `parent` may be another file than `file`: when
    /// `parent.rs` is itself a module, its children are in `parent/`.
    fn mounted_elsewhere(self, parent: &Path, segment: &str, file: &Path) -> bool {
        let beside = parent.with_extension("");
        [
            beside.join(format!("{segment}.rs")),
            beside.join(segment).join("mod.rs"),
        ]
        .iter()
        .any(|other| other != file && self.index.files().get(other).is_some())
    }

    /// The file that `mod segment;` at the top of the crate root `root` mounts.
    /// The table keeps one parent for each file, and test files share a
    /// `tests/util/mod.rs`. A `#[path]` is not read.
    fn shared_test_module(
        self,
        root: &Path,
        module: &ast::Module,
        segment: &str,
    ) -> Option<PathBuf> {
        let moved = module
            .attrs()
            .any(|attr| contains_as_whole_word(&attr.syntax().text().to_string(), "path"));
        if moved || composed_root(root, self.index) != root {
            return None;
        }
        let directory = root.parent()?;
        let mut files = [
            directory.join(format!("{segment}.rs")),
            directory.join(segment).join("mod.rs"),
        ]
        .into_iter()
        .filter(|file| self.index.files().get(file).is_some());
        let (Some(file), None) = (files.next(), files.next()) else {
            return None;
        };
        Some(file)
    }

    /// Whether `file` is above the spelling module: compiled whenever it is.
    fn is_above(self, file: &Path) -> bool {
        self.index
            .execution_context(self.from.file)
            .is_some_and(|context| context.edges.iter().any(|it| it.parent == *file))
    }

    /// The direct items of the module `place`, or `None` when that path may
    /// name another module in some build: an inline module declared twice, or
    /// one behind a `cfg` that does not also hold the spelling module.
    fn module_items(self, place: Place<'_>) -> Option<Vec<ast::Item>> {
        let same_file = place.file == self.from.file;
        if !same_file
            && !self.is_above(place.file)
            && self.syntax.file_cfg_gated(self.index, place.file)
        {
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
            let list = module.item_list()?;
            if may_be_rewritten(&module) {
                return None;
            }
            if !shared
                && (has_cfg_that_may_drop(&module) || has_cfg_that_may_drop(&list))
                && !(self.shares_the_test_build(place.file)
                    && is_test_only(&module)
                    && !has_cfg_that_may_drop(&list))
            {
                return None;
            }
            items = list.items().collect();
        }
        Some(items)
    }

    /// Whether an item of a module may take the name from a glob import beside
    /// it. A type would be a second declaration, which the workspace count
    /// refused.
    fn item_may_take_name(self, item: &ast::Item) -> bool {
        let name = self.declaration.name.as_str();
        let spells = |text: &str| contains_as_whole_word(&mask_comments_and_strings(text), name);
        match item {
            ast::Item::Fn(item) => {
                self.declaration.kind == Kind::Function
                    && item.name().is_some_and(|it| strip_raw(it.text()) == name)
            }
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
            item => self.names_another_kind(item),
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

/// Whether every attribute of an item that may drop it is `#[cfg(test)]`,
/// which holds wherever a test is compiled.
fn is_test_only(item: &impl HasAttrs) -> bool {
    item.attrs().all(|attr| {
        let text = attr.syntax().text().to_string();
        attribute_is_plain_test_gate(&text) || attribute_preserves_source_items(&text)
    })
}

/// Whether an import of `uses` binds `name` to something else than the crate of
/// that name: `use a::name;` and `use a::name::{self};` do, `use name::{self};`
/// does not.
fn binds_module(uses: &[UsePath], name: &str) -> bool {
    uses.iter().any(|import| {
        let path = import.path.strip_suffix("::self").unwrap_or(&import.path);
        let bound = import
            .alias
            .as_deref()
            .or_else(|| path.rsplit("::").next())
            .unwrap_or(path);
        strip_raw(bound.trim()) == name && strip_raw(path.trim()) != name
    })
}

/// In `p::FLAG`, a local type can supply an associated constant.
fn type_binds_root(item: &ast::Item, name: &str) -> bool {
    let ident = match item {
        ast::Item::Struct(item) => item.name(),
        ast::Item::Enum(item) => item.name(),
        ast::Item::Union(item) => item.name(),
        ast::Item::Trait(item) => item.name(),
        ast::Item::TypeAlias(item) => item.name(),
        _ => None,
    };
    ident.is_some_and(|it| strip_raw(it.text()) == name)
}

/// A declaration in a sibling block cannot shadow a path outside that
/// block. Only look for a complete relative path when the declaration
/// matches. Neither `::p::FLAG` nor `p::OTHER` reads a local `p::FLAG`.
fn scope_reads_path(scope: &SyntaxNode, name: &str, leaf: &str) -> bool {
    let mut colons = 0;
    let mut after_root = false;
    scope
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .any(|token| {
            let word = token.text();
            // A token tree can keep the two colons as separate tokens.
            if matches!(word, ":" | "::") {
                colons += word.len();
                return false;
            }
            let found = after_root && colons == 2 && strip_raw(word) == leaf;
            after_root = colons < 2 && strip_raw(word) == name;
            colons = 0;
            found
        })
}

/// A block in an assertion macro is a token tree, not a parsed item list.
/// Ignore comments and strings, and keep unrelated declarations harmless.
fn macro_may_bind_root(call: &ast::MacroCall, name: &str, leaf: &str) -> bool {
    // A discarded stringify! input contributes only token text.
    if call
        .path()
        .and_then(|path| path.as_single_name_ref())
        .is_some_and(|it| it.text() == "stringify")
        && call
            .syntax()
            .parent()
            .and_then(|expr| expr.parent())
            .and_then(ast::LetStmt::cast)
            .is_some_and(|binding| matches!(binding.pat(), Some(ast::Pat::WildcardPat(_))))
    {
        return false;
    }
    let mut declaration = false;
    call.syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .any(|token| {
            let word = token.text();
            let binds = word == "use"
                || (declaration
                    && strip_raw(word) == name
                    && token
                        .parent()
                        .is_none_or(|scope| scope_reads_path(&scope, name, leaf)));
            declaration = matches!(word, "mod" | "struct" | "enum" | "union" | "trait" | "type");
            binds
        })
}

fn root_of(node: &SyntaxNode) -> SyntaxNode {
    node.ancestors().last().unwrap_or_else(|| node.clone())
}

/// Whether an attribute of an import or a module may be a macro, which can put
/// anything in its place.
fn may_be_rewritten(item: &impl HasAttrs) -> bool {
    item.attrs()
        .any(|attr| attr.meta().is_none_or(|meta| meta_may_rewrite(&meta)))
}

fn meta_may_rewrite(meta: &ast::Meta) -> bool {
    if let ast::Meta::CfgAttrMeta(conditional) = meta {
        return conditional.metas().any(|meta| meta_may_rewrite(&meta));
    }
    let text = meta.syntax().text().to_string();
    let name = text
        .split(['(', '=', '['])
        .next()
        .unwrap_or_default()
        .trim();
    // Built-in attributes and tool attributes, which no macro can stand for.
    let known = matches!(name, "cfg" | "path" | "macro_use" | "coverage")
        || name.starts_with("rustfmt::")
        || name.starts_with("clippy::");
    !known && !attribute_preserves_source_items(&format!("#[{text}]"))
}

fn import_may_be_rewritten(item: &ast::Item) -> bool {
    matches!(item, ast::Item::Use(item) if may_be_rewritten(item))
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
