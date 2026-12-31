//! Lexical name scopes around one function (#6292, #6537, #6544): which
//! `use` items, globs, module declarations and item definitions could bind
//! a name at that function, innermost scope first.
//!
//! This is syntax, not name resolution. The caller decides what the facts
//! mean and fails closed when they do not settle a single definition.
//!
//! A function body records only the items directly in its statement list.
//! An item inside a nested block (`{ use crate::b::render; .. }`, a closure
//! body, an `if` arm) binds its name only in that block; the scan does not
//! track which calls sit in that block, so it records the name as
//! block-bound and the caller treats every call of it in the function as
//! unsettled. An item inside a nested `fn` (or a module nested in the body)
//! is block-bound the same way.

use super::nesting::parse_clean_source_file;
use super::ra::LineIndex;
use crate::analysis::facts::MacroGeneratedOrigin;
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange, TextSize,
    ast::{self, HasAttrs, HasGenericArgs, HasGenericParams, HasModuleItem, HasName},
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

#[cfg(test)]
mod index_tests;
mod local_binding;

pub(crate) use local_binding::{
    every_mention_bound_locally_in_fragment, every_mention_bound_locally_in_tree,
};

/// The scopes around one function, innermost first: the function body (and
/// any enclosing function bodies), then each enclosing inline module, then
/// the file. A module or file scope is shared, not copied, between the
/// functions of one file that a [`TreeScopeIndex`] answers for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NameScopes {
    pub(crate) scopes: Vec<Arc<NameScope>>,
}

/// One local pattern binding site: its earliest file-absolute line, and the
/// last file-absolute line it shadows when bounded (`None` shadows to the
/// end of the enclosing function). For a closure parameter with an ascribed
/// `fn`-pointer type, that type's parameter count (`None` otherwise): only a
/// declared arity can prove a shadowed call is not the owner, so the veto
/// exemption reads this and fails closed without it (#10046).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalBindingSite {
    pub(crate) line: usize,
    pub(crate) end_line: Option<usize>,
    pub(crate) closure_fn_arity: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NameScope {
    /// Inline module names from the file root down to this scope.
    pub(crate) modules: Vec<String>,
    /// A function body rather than a module.
    pub(crate) fn_body: bool,
    /// Local pattern binding sites by name. A closure parameter shadows only
    /// calls inside its own closure body, so a shadowed call in one closure
    /// never vetoes the outer real calls; every other binding shadows to the
    /// end of the enclosing function, conservatively covering nested blocks
    /// as the old earliest-line map always has.
    pub(crate) local_bindings: BTreeMap<String, Vec<LocalBindingSite>>,
    /// `use` and `extern crate` leaves in this scope, by the name each binds.
    pub(crate) imports: Vec<UseImport>,
    /// Path prefixes of glob imports (`use a::b::*` records `[a, b]`);
    /// `None` for a prefix the scan cannot read.
    pub(crate) globs: Vec<Option<Vec<String>>>,
    /// Names of non-module items declared directly in this scope (`fn`,
    /// `const`, `static`, types, traits).
    pub(crate) defines: BTreeSet<String>,
    /// The subset of `defines` that binds a callable value which is not a
    /// function: a `const`, a `static` or a tuple `struct` (its constructor).
    /// A bare call of such a name runs that item, never a same-named `fn`
    /// a glob or an enclosing scope would otherwise supply.
    pub(crate) value_items: BTreeSet<String>,
    /// Names of `mod` items declared directly in this scope.
    pub(crate) child_modules: BTreeSet<String>,
    /// Names an item inside a nested block of this function body binds.
    pub(crate) block_bindings: BTreeSet<String>,
    /// Names whose every unqualified mention in this function body is bound
    /// by a `const`, `static` or tuple `struct` of that name declared in a
    /// nested block around it (#14087): the innermost block on the way out
    /// that declares the name declares it as such a value item. A bare call
    /// of such a name runs that item, never a same-named `fn` an enclosing
    /// scope or a glob would supply. Read only for the innermost function.
    pub(crate) block_value_bound: BTreeSet<String>,
    /// A nested block of this function body holds a glob import, which
    /// may bind any name there.
    pub(crate) block_globs: bool,
    /// Original names a renaming `use` inside a nested block of this
    /// function body imports under another name (`use a::render as fast;`
    /// records `render`).
    pub(crate) block_rename_targets: BTreeSet<String>,
    /// Names an item-position macro invocation in this scope may emit or
    /// import (#14087 shape C): a name spelled where a macro body or its
    /// input declares or imports it. Their expansion is not read, so a bare
    /// call of such a name is unsettled.
    pub(crate) macro_binds: BTreeSet<String>,
    /// An item-position macro invocation whose expansion may bind any name:
    /// a glob import in its tokens, an `include!`, or a macro whose
    /// definition is not in this file and whose input is empty.
    pub(crate) macro_binds_any: bool,
}

impl NameScope {
    /// The `use` bindings of `name` in this scope.
    pub(crate) fn imports_of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a UseBinding> {
        self.imports
            .iter()
            .filter(move |import| import.bound == name)
            .map(|import| &import.binding)
    }

    /// Whether a nested block of this function body may bind `name`.
    pub(crate) fn block_binds(&self, name: &str) -> bool {
        self.block_globs || self.block_bindings.contains(name)
    }

    /// Whether an item-position macro invocation in this scope may emit or
    /// import `name` (#14087 shape C). Deliberately separate from
    /// [`Self::block_binds`], whose many consumers (insta recognition, poll
    /// helpers, crate-name rebinding) must not be unsettled by an unrelated
    /// `include!` or `use x::*` inside a macro. Used only where a bare call
    /// of the owner's name is resolved. A scope that itself declares `name`
    /// cannot also receive it from a macro (a duplicate definition does not
    /// compile), so the macro is no rival there.
    pub(crate) fn macro_may_bind(&self, name: &str) -> bool {
        !self.defines.contains(name) && (self.macro_binds_any || self.macro_binds.contains(name))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UseImport {
    /// The name the leaf binds in its scope.
    pub(crate) bound: String,
    pub(crate) binding: UseBinding,
    /// A leading `::` bypasses local crate-name shadows. Readers without
    /// dependency-root resolution still see an opaque binding.
    pub(crate) absolute_path: Option<Vec<String>>,
    /// The item carries `cfg` or `cfg_attr`, so it may be compiled out and
    /// leave the name to whatever an enclosing scope binds (#16078).
    pub(crate) conditional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UseBinding {
    /// The imported path, its last segment the bound name itself.
    Path(Vec<String>),
    /// `use x::other as name;`: the imported path, whose last segment is
    /// not the bound name.
    Renamed(Vec<String>),
    /// A binding whose path the scan cannot read (an `extern crate` with a
    /// rename or an attribute, a leading
    /// `::`, an unreadable segment).
    Opaque,
}

/// Whether a bare call at `offset` can be intercepted by a local binding.
/// This bounded query reads only a direct function-body let initializer.
/// Items/imports are hoisted; lets bind only after their statement. Other
/// call scopes or opaque statement/item expansions return `None`.
pub(crate) fn fn_call_has_local_binding(source: &str, offset: usize, name: &str) -> Option<bool> {
    let parse = parse_clean_source_file(source)?;
    let tree = parse.tree();
    let function = tree.syntax().descendants().find_map(ast::Fn::cast)?;
    let body = function.body()?.stmt_list()?;
    let call = function.syntax().descendants().find_map(|node| {
        let call = ast::CallExpr::cast(node)?;
        (usize::from(call.syntax().text_range().start()) == offset).then_some(call)
    })?;
    let binding = ast::LetStmt::cast(call.syntax().parent()?)?;
    if binding.syntax().parent().as_ref() != Some(body.syntax()) {
        return None;
    }
    let same_name = |text: &str| text.trim_start_matches("r#") == name.trim_start_matches("r#");
    let binds_name = |node: &SyntaxNode| {
        node.descendants()
            .filter_map(ast::IdentPat::cast)
            .filter_map(|pattern| pattern.name())
            .any(|bound| same_name(bound.text()))
    };
    if binds_name(function.param_list()?.syntax()) {
        return Some(true);
    }
    let mut scope = NameScope::default();
    for node in body.syntax().children() {
        if let Some(item) = ast::Item::cast(node.clone()) {
            // An item macro after the call may still emit a hoisted item.
            if matches!(item, ast::Item::MacroCall(_)) {
                return None;
            }
            record_item(&item, &mut scope);
        } else if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            if statement.syntax().text_range().end() <= call.syntax().text_range().start()
                && binds_name(statement.pat()?.syntax())
            {
                return Some(true);
            }
        } else if node
            .descendants()
            .any(|inner| ast::MacroCall::can_cast(inner.kind()))
        {
            // A statement macro may create names invisible to the syntax tree.
            return None;
        }
    }
    Some(
        !scope.globs.is_empty()
            || scope.imports.iter().any(|import| same_name(&import.bound))
            || scope.defines.iter().any(|defined| same_name(defined)),
    )
}

/// Declared type-parameter names share the type/module path namespace. This
/// records names only; it does not resolve their bounds or inferred arguments.
pub(crate) fn function_type_param_names(function: &ast::Fn) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Some(parameters) = function.generic_param_list() {
        for parameter in parameters.generic_params() {
            if let ast::GenericParam::TypeParam(parameter) = parameter
                && let Some(name) = parameter.name()
            {
                names.insert(name.text().trim_start_matches("r#").to_string());
            }
        }
    }
    names
}

/// The name scopes of the function named `fn_name` whose `fn` keyword sits
/// on `fn_line`. `None` when the source does not parse cleanly or holds no
/// such function, so a caller fails closed.
pub(crate) fn name_scopes_for_fn(
    source: &str,
    fn_line: usize,
    fn_name: &str,
) -> Option<NameScopes> {
    function_with_name_scopes(source, fn_line, fn_name).map(|(_, scopes)| scopes)
}

/// The exact function that supplied the scopes, for callers that also need
/// to inspect syntax not represented by the scope index.
pub(crate) fn function_with_name_scopes(
    source: &str,
    fn_line: usize,
    fn_name: &str,
) -> Option<(ast::Fn, NameScopes)> {
    let tree = parse_clean_source_file(source)?.tree();
    scoped_function_in_tree(&tree, &LineIndex::new(source), fn_line, fn_name)
}

pub(super) fn name_scopes_in_tree(
    tree: &ast::SourceFile,
    line_index: &LineIndex,
    fn_line: usize,
    fn_name: &str,
) -> Option<NameScopes> {
    scoped_function_in_tree(tree, line_index, fn_line, fn_name).map(|(_, scopes)| scopes)
}

fn scoped_function_in_tree(
    tree: &ast::SourceFile,
    line_index: &LineIndex,
    fn_line: usize,
    fn_name: &str,
) -> Option<(ast::Fn, NameScopes)> {
    crate::analysis::work_counts::record_rust_text_read(usize::from(
        tree.syntax().text_range().len(),
    ));
    let mut functions = tree.syntax().descendants().filter_map(|node| {
        let function = ast::Fn::cast(node)?;
        let token = function.fn_token()?;
        let named = function.name().is_some_and(|ident| ident.text() == fn_name);
        (named && line_index.line(token.text_range().start()) == fn_line).then_some(function)
    });
    let function = functions.next()?;
    // A function summary's name/line cannot identify one of two same-named
    // declarations on that line. Never borrow the first declaration's scope.
    if functions.next().is_some() {
        return None;
    }
    let scopes = scopes_around_fn(&function, line_index, |node| item_scope(node).map(Arc::new));
    Some((function, scopes))
}

/// For the authored function `fn_name` declared at `fn_line`: when every bare
/// mention of `name` in its body sits inside a nested block whose own `use`
/// items bind `name` only by renaming another path (`{ use super::other as
/// discount; discount(1); }`, #14069), the renamed paths those blocks spell,
/// one per binding. A path prefix (`name::item`), a method call and a field
/// access are not mentions. The innermost block that binds `name` decides
/// each mention; the function body's own items are the body scope's question, not
/// this one.
///
/// `None` (the caller keeps its prior reading) when no mention exists, when
/// any mention is qualified (`a::name`), reaches the body block without a
/// binding block, or meets a deciding block that also declares the name, has
/// only a glob that may bind it, or binds it by a plain or unreadable path;
/// when the name is itself an imported leaf or a declared name anywhere in
/// the body (`use super::name as alias;`, a nested `fn name`); and for a
/// mention inside a `mod` declared in the body, which does not see the
/// blocks around it; for a mention inside any macro other than a bare std
/// expression macro (its expansion may add imports), or inside such a macro
/// when the file redefines or imports its name or holds a glob that may
/// bring in a same-named macro; and for a block whose item
/// under `cfg`/`cfg_attr` may bind the name.
///
/// `ancestors` are the files of the modules that enclose this file, nearest
/// first, each declaring the next one's module at its top level (`mod
/// tests;`). Their `macro_rules!` definitions and `#[macro_use]` items count
/// like this file's; a `super` glob that leaves this file is followed into
/// them, reading the top-level imports and globs of each file it reaches
/// (#16277). A glob that climbs past the last ancestor may bring in a macro.
/// `None` when the module chain up to the crate root is not known: a macro
/// defined in an unread enclosing module may then reach the mention, so a
/// mention inside any macro keeps the prior reading.
pub(crate) fn nested_block_renames_in_tree(
    tree: &ast::SourceFile,
    ancestors: Option<&[ast::SourceFile]>,
    line_index: &LineIndex,
    fn_line: usize,
    fn_name: &str,
    name: &str,
) -> Option<Vec<Vec<String>>> {
    let mut functions = tree.syntax().descendants().filter_map(|node| {
        let function = ast::Fn::cast(node)?;
        let token = function.fn_token()?;
        let named = function.name().is_some_and(|ident| ident.text() == fn_name);
        (named && line_index.line(token.text_range().start()) == fn_line).then_some(function)
    });
    let function = functions.next()?;
    if functions.next().is_some() {
        return None;
    }
    let body = function.body()?;
    let mut paths: Vec<Vec<String>> = Vec::new();
    let mut mentions = 0usize;
    let mut macro_reach: Option<Option<usize>> = None;
    for token in body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
    {
        if token.kind() != ra_ap_syntax::SyntaxKind::IDENT || unraw(token.text()) != name {
            continue;
        }
        let parent = token.parent()?;
        if parent
            .ancestors()
            .any(|node| ast::Rename::can_cast(node.kind()))
        {
            // The bound name of a renaming leaf, not a mention.
            continue;
        }
        if parent
            .ancestors()
            .any(|node| ast::Use::can_cast(node.kind()))
            || ast::Name::can_cast(parent.kind())
        {
            return None;
        }
        let previous = std::iter::successors(token.prev_token(), |token| token.prev_token())
            .find(|token| !token.kind().is_trivia());
        match previous.as_ref().map(|token| token.kind()) {
            // A method call or field access never names a free function.
            Some(ra_ap_syntax::T![.]) => continue,
            Some(ra_ap_syntax::T![::]) => return None,
            _ => {}
        }
        // A path prefix (`name::item`) names a module or type, never the
        // function; a turbofish (`name::<T>(..)`) still calls it.
        let mut following = std::iter::successors(token.next_token(), |token| token.next_token())
            .filter(|token| !token.kind().is_trivia());
        if following.next().map(|token| token.kind()) == Some(ra_ap_syntax::T![::])
            && following.next().map(|token| token.kind()) != Some(ra_ap_syntax::T![<])
        {
            continue;
        }
        mentions += 1;
        // A `mod` declared inside the body opens a fresh item scope that
        // does not see the blocks around it. A macro other than a bare std
        // expression macro may wrap its input in a block with its own
        // imports, so only those std macros keep the written scopes; a
        // `macro_rules!` or import reusing such a name in the file voids that.
        let mut macro_names = Vec::new();
        for node in parent.ancestors().take_while(|node| node != body.syntax()) {
            if ast::Module::can_cast(node.kind()) || opaque_macro_call(&node) {
                return None;
            }
            if let Some(name) = ast::MacroCall::cast(node)
                .and_then(|call| call.path())
                .and_then(|path| path.segment())
            {
                macro_names.push(name.to_string());
            }
        }
        if !macro_names.is_empty() {
            let reach = (*macro_reach.get_or_insert_with(|| {
                ancestors.and_then(|ancestors| macro_chain_reach(tree, ancestors))
            }))?;
            if macro_names.iter().any(|macro_name| {
                file_imports_name(tree, macro_name)
                    || ancestors
                        .into_iter()
                        .flatten()
                        .take(reach)
                        .any(|file| top_level_imports_name(file, macro_name))
            }) {
                return None;
            }
        }
        let mut decided = false;
        for block in parent.ancestors().filter_map(ast::BlockExpr::cast) {
            if block.syntax() == body.syntax() {
                break;
            }
            let Some(list) = block.stmt_list() else {
                continue;
            };
            let items: Vec<ast::Item> = list
                .statements()
                .filter_map(|statement| match statement {
                    ast::Stmt::Item(item) => Some(item),
                    _ => None,
                })
                .collect();
            if items.is_empty() {
                continue;
            }
            // An item under `cfg` or `cfg_attr` may be absent from the
            // compiled block, so a binding it may supply is not settled.
            if items.iter().any(|item| {
                super::source_snapshot::has_cfg_attr(item) && {
                    let gated = name_scope_for_items(std::slice::from_ref(item));
                    gated.imports_of(name).next().is_some()
                        || gated.defines.contains(name)
                        || gated.child_modules.contains(name)
                        || !gated.globs.is_empty()
                }
            }) {
                return None;
            }
            let scope = name_scope_for_items(&items);
            let imports: Vec<&UseBinding> = scope.imports_of(name).collect();
            if scope.defines.contains(name) || scope.child_modules.contains(name) {
                return None;
            }
            if imports.is_empty() {
                if !scope.globs.is_empty() {
                    return None;
                }
                continue;
            }
            for binding in imports {
                let UseBinding::Renamed(path) = binding else {
                    return None;
                };
                if !paths.contains(path) {
                    paths.push(path.clone());
                }
            }
            decided = true;
            break;
        }
        if !decided {
            return None;
        }
    }
    (mentions > 0).then_some(paths)
}

/// How many enclosing module files the macro scope of `tree` reaches through
/// glob imports, or `None` when a macro this scan cannot see may shadow a std
/// expression macro. Any file of the chain (the test file and `ancestors`)
/// that defines a `macro_rules!` of such a name or carries `#[macro_use]`
/// answers `None`: textual macro scope needs no glob. Globs are then followed
/// from the test file upward, each enclosing file read only when a glob
/// climbs into it, and only its top-level `use` items, which are what a
/// `super::*` of it imports (#16277).
fn macro_chain_reach(tree: &ast::SourceFile, ancestors: &[ast::SourceFile]) -> Option<usize> {
    if std::iter::once(tree)
        .chain(ancestors)
        .any(|file| file_rebinds_a_std_macro(file) || file_has_macro_use(file))
    {
        return None;
    }
    // A `std` root rebound anywhere in the chain (`use self::shim as std;`
    // under `no_std`) can reach the test file through a `super` glob, so
    // a `std` glob is trusted only when no chain file binds that name.
    let std_trusted = !std::iter::once(tree)
        .chain(ancestors)
        .any(|file| file_may_bind_name(file, STD_CRATE_ROOT));
    let mut reach = glob_levels_above(
        std_trusted,
        tree.syntax().descendants().filter_map(ast::Use::cast),
    )?;
    let mut level = 0;
    while level < reach {
        let file = ancestors.get(level)?;
        level += 1;
        reach = reach.max(level + glob_levels_above(std_trusted, top_level_uses(file))?);
    }
    Some(reach)
}

/// How many module files above their own the globs of `uses` climb, or
/// `None` when one may bring in a macro this scan cannot see. A glob of `std`
/// brings std's own macros when `std_trusted` (no chain file rebinds that
/// root; `core` and
/// `alloc` are refused, as for `STD_CRATE_ROOT`: a renamed Cargo dependency
/// can stand in for either); a glob of only `super` segments climbs past the
/// file's inline modules by the segments left over. Any other glob, or one
/// the scan cannot read, answers `None`.
fn glob_levels_above(std_trusted: bool, uses: impl Iterator<Item = ast::Use>) -> Option<usize> {
    let mut levels = 0;
    for item in uses {
        let depth = item
            .syntax()
            .ancestors()
            .filter_map(ast::Module::cast)
            .filter(|module| module.item_list().is_some())
            .count();
        let scope = name_scope_for_items(&[ast::Item::Use(item)]);
        for glob in &scope.globs {
            let path = glob.as_ref()?;
            if std_trusted && path.first().is_some_and(|root| root == STD_CRATE_ROOT) {
                continue;
            }
            if path.is_empty() || !path.iter().all(|segment| segment == "super") {
                return None;
            }
            levels = levels.max(path.len().saturating_sub(depth));
        }
    }
    Some(levels)
}

/// The `use` items at the top level of `tree`.
fn top_level_uses(tree: &ast::SourceFile) -> impl Iterator<Item = ast::Use> {
    tree.items().filter_map(|item| match item {
        ast::Item::Use(item) => Some(item),
        _ => None,
    })
}

/// Whether a top-level `use` of `tree` binds `name`, by its own leaf or a
/// rename.
fn top_level_imports_name(tree: &ast::SourceFile, name: &str) -> bool {
    let items: Vec<ast::Item> = top_level_uses(tree).map(ast::Item::Use).collect();
    name_scope_for_items(&items)
        .imports_of(name)
        .next()
        .is_some()
}

/// Whether any item of the file carries `#[macro_use]`, which brings in
/// macros from a module or crate this scan does not read.
fn file_has_macro_use(tree: &ast::SourceFile) -> bool {
    tree.syntax()
        .descendants()
        .filter_map(ast::Attr::cast)
        .any(|attr| attribute_may_be(&attr, "macro_use"))
}

/// Whether the attribute is `name`, or a `cfg_attr` that spells `name`
/// among the attributes it may add (`#[cfg_attr(test, macro_use)]`).
fn attribute_may_be(attr: &ast::Attr, name: &str) -> bool {
    match super::module_ancestors::attribute_name(attr).as_str() {
        "cfg_attr" => attr.syntax().text().to_string().contains(name),
        attribute => attribute == name,
    }
}

/// Whether the file defines a `#[macro_export]` macro under the name of a
/// std macro the bare-name exemption trusts. Such a macro is placed at the
/// crate root, where a `use super::*;` glob can bring it into a test file
/// from a file the module chain never reads.
pub(crate) fn file_exports_a_std_macro(tree: &ast::SourceFile) -> bool {
    tree.syntax()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .filter(|rules| {
            rules.name().is_some_and(|name| {
                NAME_FREE_STD_MACROS.contains(&name.text().trim_start_matches("r#"))
            })
        })
        .any(|rules| {
            rules
                .attrs()
                .any(|attr| attribute_may_be(&attr, "macro_export"))
        })
}

/// Whether any `use` leaf in the file binds `name`, by its own leaf or a
/// rename. Read conservatively: an import of std's own item counts too.
fn file_imports_name(tree: &ast::SourceFile, name: &str) -> bool {
    tree.syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .any(|item| {
            let scope = name_scope_for_items(&[ast::Item::Use(item)]);
            scope.imports_of(name).next().is_some()
        })
}

/// The module or file scope `node` opens, read from its items; `None` for any
/// other node.
fn item_scope(node: &SyntaxNode) -> Option<NameScope> {
    if let Some(module) = ast::Module::cast(node.clone()) {
        let mut scope = NameScope {
            modules: modules_of(node),
            ..NameScope::default()
        };
        // `modules_of` walks from the node itself, so the module's own
        // name is already the last segment.
        if let Some(items) = module.item_list() {
            for item in items.items() {
                record_item(&item, &mut scope);
            }
        }
        Some(scope)
    } else {
        ast::SourceFile::cast(node.clone()).map(|file| name_scope_for_file(&file))
    }
}

/// Inline module names from the file root down to `node`, `node` included.
fn modules_of(node: &SyntaxNode) -> Vec<String> {
    let mut modules: Vec<String> = node
        .ancestors()
        .filter_map(ast::Module::cast)
        .filter_map(|module| module.name().map(|ident| unraw(ident.text())))
        .collect();
    modules.reverse();
    modules
}

/// Per-file facts that every function asking for its scopes shares (#15185):
/// where each named `fn` sits, and the scope of each module and of the file.
/// Built in one walk, so answering for every test in a file with `n` tests
/// reads the file once instead of `n` times; each answer equals
/// [`name_scopes_in_tree`]'s.
pub(crate) struct TreeScopeIndex {
    /// `fn` nodes by name and the line of their `fn` keyword.
    functions: HashMap<(String, usize), Vec<TextRange>>,
    /// Module scopes by the module node's range.
    modules: HashMap<TextRange, Arc<NameScope>>,
    file: Arc<NameScope>,
    /// How many macro invocations start on each line.
    invocations: HashMap<usize, usize>,
    /// Whether the file defines a macro of an exempt std name.
    rebinds_a_std_macro: bool,
}

impl TreeScopeIndex {
    pub(crate) fn new(tree: &ast::SourceFile, line_index: &LineIndex) -> Self {
        crate::analysis::work_counts::record_rust_text_read(usize::from(
            tree.syntax().text_range().len(),
        ));
        let mut functions: HashMap<(String, usize), Vec<TextRange>> = HashMap::new();
        let mut modules = HashMap::new();
        let mut invocations: HashMap<usize, usize> = HashMap::new();
        for node in tree.syntax().descendants() {
            if let Some(function) = ast::Fn::cast(node.clone()) {
                if let (Some(token), Some(name)) = (function.fn_token(), function.name()) {
                    let line = line_index.line(token.text_range().start());
                    functions
                        .entry((name.text().to_string(), line))
                        .or_default()
                        .push(node.text_range());
                }
            } else if ast::Module::can_cast(node.kind())
                && let Some(scope) = item_scope(&node)
            {
                modules.insert(node.text_range(), Arc::new(scope));
            } else if ast::MacroCall::can_cast(node.kind()) {
                *invocations
                    .entry(line_index.line(node.text_range().start()))
                    .or_default() += 1;
            }
        }
        Self {
            functions,
            modules,
            file: Arc::new(name_scope_for_file(tree)),
            invocations,
            rebinds_a_std_macro: file_rebinds_a_std_macro(tree),
        }
    }

    /// The shared scope `node`, a module or the file, opens.
    fn scope_opened_by(&self, node: &SyntaxNode) -> Option<Arc<NameScope>> {
        if ast::SourceFile::can_cast(node.kind()) {
            Some(Arc::clone(&self.file))
        } else if ast::Module::can_cast(node.kind()) {
            self.modules.get(&node.text_range()).cloned()
        } else {
            None
        }
    }

    /// [`name_scopes_in_tree`] for the tree this index was built from.
    pub(crate) fn scopes_for(
        &self,
        tree: &ast::SourceFile,
        line_index: &LineIndex,
        fn_line: usize,
        fn_name: &str,
    ) -> Option<NameScopes> {
        // Never borrow one of two same-named declarations' scopes.
        let [range] = self
            .functions
            .get(&(fn_name.to_string(), fn_line))?
            .as_slice()
        else {
            return None;
        };
        let function = match tree.syntax().covering_element(*range) {
            ra_ap_syntax::NodeOrToken::Node(node) => node,
            ra_ap_syntax::NodeOrToken::Token(token) => token.parent()?,
        }
        .ancestors()
        .filter(|node| node.text_range() == *range)
        .find_map(ast::Fn::cast)?;
        Some(scopes_around_fn(&function, line_index, |node| {
            self.scope_opened_by(node)
        }))
    }
}

impl TreeScopeIndex {
    /// The scopes around `function`, a function of the tree this index was
    /// built from, with the module and file scopes shared.
    pub(super) fn scopes_of_fn(&self, function: &ast::Fn, line_index: &LineIndex) -> NameScopes {
        scopes_around_fn(function, line_index, |node| self.scope_opened_by(node))
    }
}

/// The scopes around `function`, innermost first. `item_scope` supplies the
/// scope of each enclosing module and of the file.
fn scopes_around_fn(
    function: &ast::Fn,
    line_index: &LineIndex,
    item_scope: impl Fn(&SyntaxNode) -> Option<Arc<NameScope>>,
) -> NameScopes {
    let mut scopes = Vec::new();
    for ancestor in function.syntax().ancestors() {
        if let Some(enclosing_fn) = ast::Fn::cast(ancestor.clone()) {
            let mut scope = NameScope {
                modules: modules_of(&ancestor),
                fn_body: true,
                defines: function_type_param_names(&enclosing_fn),
                ..NameScope::default()
            };
            for pattern in enclosing_fn
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
            {
                if let Some(name) = pattern.name() {
                    let line = line_index.line(pattern.syntax().text_range().start());
                    // A closure parameter shadows only its own closure body;
                    // every other binding shadows to the end of the function.
                    let end_line =
                        closure_param_body_end(&pattern, line_index).filter(|end| *end >= line);
                    // A `let` binding is in scope only after its statement:
                    // `let owner = owner(..);` still calls the function in
                    // its initializer (#20199).
                    let line = end_line
                        .is_none()
                        .then(|| let_binding_scope_start(&pattern, line_index))
                        .flatten()
                        .unwrap_or(line);
                    let closure_fn_arity = end_line
                        .is_some()
                        .then(|| closure_param_fn_arity(&pattern))
                        .flatten();
                    let site = LocalBindingSite {
                        line,
                        end_line,
                        closure_fn_arity,
                    };
                    scope
                        .local_bindings
                        .entry(name.text().trim_start_matches("r#").to_string())
                        .or_default()
                        .push(site);
                }
            }
            if let Some(body) = enclosing_fn.body() {
                let top_level = body.stmt_list().map(|list| list.syntax().clone());
                let inner = (ancestor != *function.syntax()).then(|| function.syntax());
                for node in body.syntax().descendants() {
                    let Some(item) = ast::Item::cast(node.clone()) else {
                        continue;
                    };
                    if nearest_item_scope(&node).as_ref() == Some(&ancestor) {
                        if node.parent() == top_level {
                            record_item(&item, &mut scope);
                        } else {
                            record_block_item(&item, &mut scope);
                        }
                    } else if !inner
                        .is_some_and(|inner| inner.text_range().contains_range(node.text_range()))
                    {
                        // An item inside a nested fn (or a module nested in
                        // the body) binds only there, but the caller scans
                        // the whole body's calls: it is block-bound. The
                        // test fn's own items belong to its inner scope.
                        record_block_item(&item, &mut scope);
                    }
                }
            }
            if ancestor == *function.syntax() && !scope.block_bindings.is_empty() {
                scope.block_value_bound = scope
                    .block_bindings
                    .iter()
                    .filter(|name| block_value_items_bind_every_mention(function, name))
                    .cloned()
                    .collect();
            }
            scopes.push(Arc::new(scope));
        } else if let Some(scope) = item_scope(&ancestor) {
            scopes.push(scope);
        }
        // An `impl` or `trait` binds nothing a path call could name; an
        // associated fn's scope continues at its enclosing module.
    }
    NameScopes { scopes }
}

/// Whether a macro expansion declares anything beyond top-level functions:
/// a `use`, a nested `fn`, a type or a constant. Any of them can rebind a
/// name the invocation-site scopes would resolve, so a test generated from
/// such an expansion must not borrow those scopes (#12320). An unparseable
/// expansion is treated as declaring.
pub(crate) fn expansion_declares_items(text: &str) -> bool {
    let Some(parse) = parse_clean_source_file(text) else {
        return true;
    };
    let tree = parse.tree();
    let uses = std::cell::LazyCell::new(|| uses_beside_a_receiver(tree.syntax()));
    tree.syntax().descendants().any(|node| {
        let top_level_fn = ast::Fn::can_cast(node.kind())
            && node
                .parent()
                .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()));
        let item = ast::Item::can_cast(node.kind())
            && !top_level_fn
            && !ast::MacroCall::can_cast(node.kind());
        item || opaque_macro_call(&node)
            || (binds_outside_a_let(&node) && !is_only_a_closures_receiver(&node, &uses))
    })
}

/// How often each name of the expansion stands anywhere but before a `.`,
/// tokens of a macro included.
fn uses_beside_a_receiver(root: &SyntaxNode) -> HashMap<String, usize> {
    let mut uses = HashMap::new();
    let mut tokens = root
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .peekable();
    while let Some(token) = tokens.next() {
        if tokens.peek().is_none_or(|next| next.text() != ".") {
            *uses
                .entry(token.text().trim_start_matches("r#").to_string())
                .or_default() += 1;
        }
    }
    uses
}

/// Whether `pattern` is a closure's parameter that the expansion only calls
/// methods on. `.map(|uri| uri.to_string())` binds a name no call or path
/// resolves through, so it rebinds nothing (#21380). The binder itself is the
/// one entry `uses` may hold for the name.
fn is_only_a_closures_receiver(pattern: &SyntaxNode, uses: &HashMap<String, usize>) -> bool {
    let in_closure = pattern
        .ancestors()
        .find_map(ast::ParamList::cast)
        .and_then(|list| list.syntax().parent())
        .is_some_and(|parent| ast::ClosureExpr::can_cast(parent.kind()));
    in_closure
        && ast::IdentPat::cast(pattern.clone())
            .and_then(|pattern| pattern.name())
            .is_some_and(|name| uses.get(name.text().trim_start_matches("r#")).copied() == Some(1))
}

/// Single-segment std macros that expand to expressions and bind no names.
const NAME_FREE_STD_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "matches",
    "format",
    "vec",
    "println",
    "eprintln",
    "print",
    "eprint",
    "panic",
    "write",
    "writeln",
    "dbg",
    "unreachable",
    "unimplemented",
    "todo",
];

/// A macro call in the generated body whose expansion cannot be seen: an
/// external macro such as `helpers::bind!()` may expand to a `use` that
/// rebinds a callee. Only the std expression macros above are exempt, and only
/// as a bare name; a path call or any other name is treated as a possible
/// declaration so the test borrows no invocation scopes (#12320).
fn opaque_macro_call(node: &SyntaxNode) -> bool {
    let Some(call) = ast::MacroCall::cast(node.clone()) else {
        return false;
    };
    let Some(path) = call.path() else {
        return true;
    };
    let single = path.qualifier().is_none();
    let name = path.segment().map(|segment| segment.to_string());
    !(single && name.is_some_and(|name| NAME_FREE_STD_MACROS.contains(&name.as_str())))
}

/// A binding pattern whose owner is not a plain `let` statement: a closure or
/// function parameter, a `for` pattern, an `if let`/`while let` condition or a
/// `match` arm. `let` bindings are tracked by the test fact's shadow lines;
/// these are not, so they could rebind a callee invisibly (#12320).
fn binds_outside_a_let(node: &SyntaxNode) -> bool {
    if !ast::IdentPat::can_cast(node.kind()) {
        return false;
    }
    node.ancestors()
        .skip(1)
        .find(|ancestor| !ast::Pat::can_cast(ancestor.kind()))
        .is_some_and(|owner| !ast::LetStmt::can_cast(owner.kind()))
}

/// Name scopes for a test summary. An authored test resolves through its own
/// function body. A macro-generated test is pinned to its invocation line,
/// where no `fn` exists, so it borrows the module scopes visible at the
/// invocation instead (#12320) unless its expanded body declares its own
/// `use` or item: those can rebind a callee that the invocation-site scopes
/// would resolve to a different owner, so such a test gets no scopes.
/// Provenance, not a line lookup, selects the path: a same-name `fn` on the
/// invocation line is never consulted for a generated test.
///
/// `index`, when given, was built from `tree` and answers an authored test
/// without reading the whole file again.
pub(crate) fn name_scopes_for_test_caller(
    tree: &ast::SourceFile,
    line_index: &LineIndex,
    index: Option<&TreeScopeIndex>,
    fn_line: usize,
    fn_name: &str,
    generated: Option<MacroGeneratedOrigin>,
) -> Option<NameScopes> {
    match generated {
        None => match index {
            Some(index) => index.scopes_for(tree, line_index, fn_line, fn_name),
            None => name_scopes_in_tree(tree, line_index, fn_line, fn_name),
        },
        Some(origin) if origin.body_declares_items => None,
        Some(_) => {
            let built = index
                .is_none()
                .then(|| TreeScopeIndex::new(tree, line_index));
            let index = index.or(built.as_ref())?;
            if index.rebinds_a_std_macro {
                return None;
            }
            name_scopes_at_line(tree, line_index, index, fn_line)
                .filter(|scopes| !scopes_import_a_std_macro_name(tree, scopes))
        }
    }
}

/// A `macro_rules!` anywhere in the file that reuses an exempt std macro name.
/// Textual macro scope is positional, so any definition counts: the exemption
/// reads a bare name, and a local definition may expand to a rebinding `use`
/// (#12852). Macros defined in another file are not seen.
fn file_rebinds_a_std_macro(tree: &ast::SourceFile) -> bool {
    tree.syntax()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .filter_map(|rules| rules.name())
        .any(|name| NAME_FREE_STD_MACROS.contains(&name.text().trim_start_matches("r#")))
}

/// An explicit import at the invocation site that binds an exempt std macro
/// name (`use other::assert_eq;`). Glob imports are not read (#12852).
/// An import of the real std item of that name is not a rebinding
/// (`use std::panic;`, `use std::fmt::write;`; #12876).
fn scopes_import_a_std_macro_name(tree: &ast::SourceFile, scopes: &NameScopes) -> bool {
    scopes.scopes.iter().any(|scope| {
        scope.imports.iter().any(|import| {
            NAME_FREE_STD_MACROS.contains(&import.bound.trim_start_matches("r#"))
                && !imports_from_the_std_crate(tree, scope, import)
        })
    })
}

/// The crate root whose identity the scan checks from one file. `std` is the
/// crate the bare-name exemption above already trusts: replacing it through
/// Cargo would replace the std prelude too. `core` and `alloc` are refused,
/// because a Cargo dependency renamed to either can stand in for that path
/// alone, unseen by a syntax scan.
const STD_CRATE_ROOT: &str = "std";

/// `use std::panic;`-style: the path starts at `std` and ends in the bound
/// name, so it imports std's own item (a module, function or the std macro
/// itself), none of which binds names. The root must mean the real crate, so
/// a `no_std` attribute in the file, a local module, rename, `extern crate ..
/// as`, use leaf or macro-token use of `std` other than as a path root
/// anywhere in the file, or a glob in the importing scope, keeps the refusal
/// (#12876). A crate-root rebinding in another file is not seen, like a macro
/// defined there.
fn imports_from_the_std_crate(
    tree: &ast::SourceFile,
    scope: &NameScope,
    import: &UseImport,
) -> bool {
    let UseBinding::Path(path) = &import.binding else {
        return false;
    };
    path.len() >= 2
        && path.first().is_some_and(|root| root == STD_CRATE_ROOT)
        && scope.globs.is_empty()
        && !file_may_bind_name(tree, STD_CRATE_ROOT)
}

/// Any declaration in the file that may bind `name` or make it unavailable: a
/// named item, rename or pattern, a `use` leaf, an attribute naming
/// `no_std`, or macro tokens (a `macro_rules!` body or an invocation's input)
/// that carry `name` anywhere but as the root of a path. A macro argument can
/// become a binding (`rename!(std)` for `use b as $alias;`).
fn file_may_bind_name(tree: &ast::SourceFile, name: &str) -> bool {
    tree.syntax().descendants().any(|node| {
        if let Some(declared) = ast::Name::cast(node.clone()) {
            return declared.text().trim_start_matches("r#") == name;
        }
        if let Some(item_use) = ast::Use::cast(node.clone()) {
            return use_item_bindings(&item_use)
                .imports
                .iter()
                .any(|import| import.bound == name);
        }
        if let Some(attribute) = ast::Attr::cast(node.clone()) {
            return attribute
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| token.text() == "no_std");
        }
        let outermost_tokens = ast::TokenTree::can_cast(node.kind())
            && !node
                .parent()
                .is_some_and(|parent| ast::TokenTree::can_cast(parent.kind()));
        outermost_tokens && token_tree_mentions_off_root(&node, name)
    })
}

/// `name` in a macro token sequence anywhere except as a path root: followed
/// by `::` and not itself after `segment ::`. `std::x` and `::std::x` pass;
/// `as std`, `mod std`, `rename!(std)` and `a::std::x` do not.
fn token_tree_mentions_off_root(body: &SyntaxNode, name: &str) -> bool {
    let mut tokens: Vec<String> = Vec::new();
    for token in body
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
    {
        let text = token.text().trim_start_matches("r#");
        // A token tree may lex `::` as one token or as two `:` tokens.
        if text == ":" && tokens.last().is_some_and(|last| last == ":") {
            if let Some(last) = tokens.last_mut() {
                *last = "::".to_string();
            }
        } else {
            tokens.push(text.to_string());
        }
    }
    let is_segment = |text: &str| {
        text.chars()
            .next()
            .is_some_and(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
    };
    let separator_at = |at: usize| tokens.get(at).is_some_and(|text| text == "::");
    tokens.iter().enumerate().any(|(at, text)| {
        if text != name {
            return false;
        }
        let qualified = at >= 2
            && separator_at(at - 1)
            && tokens.get(at - 2).is_some_and(|before| is_segment(before));
        let root_position = separator_at(at + 1) && !qualified;
        !root_position
    })
}

fn name_scopes_at_line(
    tree: &ast::SourceFile,
    line_index: &LineIndex,
    index: &TreeScopeIndex,
    line: usize,
) -> Option<NameScopes> {
    let start = line_index.line_start(line)?;
    let offset = TextSize::try_from(start).ok()?;
    // An indented invocation's first byte sits inside a whitespace token that
    // began on the previous line; step past trivia to the first real token.
    let mut token = tree.syntax().token_at_offset(offset).right_biased()?;
    while token.kind().is_trivia() {
        token = token.next_token()?;
    }
    if line_index.line(token.text_range().start()) != line {
        return None;
    }
    // The line must open an item-position macro invocation; anything else
    // (a closing brace, a one-line `mod a { gen!(..) }`) is not the pinned
    // invocation, so fail closed.
    let invocation = token.parent()?.ancestors().find_map(ast::MacroCall::cast)?;
    if line_index.line(invocation.syntax().text_range().start()) != line {
        return None;
    }
    // Generated tests are pinned to a line, not an offset: when several
    // invocations start there, which one a test came from is unknown.
    if index.invocations.get(&line) != Some(&1) {
        return None;
    }
    let mut scopes = Vec::new();
    for ancestor in invocation.syntax().ancestors() {
        if ast::Fn::can_cast(ancestor.kind()) {
            // Macro-generated tests are pinned to an item-position invocation;
            // an invocation inside a function body is refused by the expander.
            return None;
        }
        scopes.extend(index.scope_opened_by(&ancestor));
    }
    (!scopes.is_empty()).then_some(NameScopes { scopes })
}

/// End line of the closure body when `pattern` is a parameter of a closure
/// expression, else `None`. Only a closure parameter's shadow is bounded,
/// so a shadowed call in one closure never vetoes the outer real calls.
fn closure_param_body_end(pattern: &ast::IdentPat, line_index: &LineIndex) -> Option<usize> {
    let param = pattern.syntax().ancestors().find_map(ast::Param::cast)?;
    // The pattern must be the parameter's own binding, not a name inside
    // its type ascription.
    if !param.pat().is_some_and(|pat| {
        pat.syntax()
            .text_range()
            .contains_range(pattern.syntax().text_range())
    }) {
        return None;
    }
    let list = param
        .syntax()
        .parent()
        .filter(|parent| ast::ParamList::can_cast(parent.kind()))?;
    let closure = ast::ClosureExpr::cast(list.parent()?)?;
    let body = closure.body()?;
    Some(line_index.line(body.syntax().text_range().end()))
}

/// First line a `let` statement's own binding `pattern` can shadow a call
/// on: the line after the statement's `;` when nothing but whitespace or a
/// comment follows it there, else the `;` line itself, so a call written
/// after the `;` on the same line stays shadowed (#20199). `None` for any
/// pattern that is not the binding of a `let` statement with a `;` (a
/// closure parameter, `if let`, a match arm), which keeps its own line.
fn let_binding_scope_start(pattern: &ast::IdentPat, line_index: &LineIndex) -> Option<usize> {
    use ra_ap_syntax::SyntaxKind;
    let stmt = pattern.syntax().ancestors().find_map(ast::LetStmt::cast)?;
    if !stmt.pat().is_some_and(|pat| {
        pat.syntax()
            .text_range()
            .contains_range(pattern.syntax().text_range())
    }) {
        return None;
    }
    let semicolon = stmt.semicolon_token()?;
    let line = line_index.line(semicolon.text_range().start());
    let mut next = semicolon.next_token();
    while let Some(token) = next {
        match token.kind() {
            SyntaxKind::WHITESPACE if token.text().contains('\n') => {
                return Some(line + 1);
            }
            SyntaxKind::WHITESPACE => {}
            SyntaxKind::COMMENT => {
                if line_index.line_for_range_end(token.text_range().end()) > line {
                    return Some(line);
                }
            }
            _ => return Some(line),
        }
        next = token.next_token();
    }
    Some(line + 1)
}

/// Declared `fn`-pointer arity of `pattern`'s type ascription when `pattern`
/// is a closure parameter (`|thr: fn(i32) -> bool|` declares one), else
/// `None`. Only a plain `fn`-pointer ascription counts; any other shape
/// (no ascription, a non-function type, an `unsafe`/`extern`/`async` pointer)
/// fails closed, so the veto exemption never reads an arity it cannot see.
fn closure_param_fn_arity(pattern: &ast::IdentPat) -> Option<usize> {
    let param = pattern.syntax().ancestors().find_map(ast::Param::cast)?;
    // The pattern must be the parameter's own binding, not a name inside
    // its type ascription.
    if !param.pat().is_some_and(|pat| {
        pat.syntax()
            .text_range()
            .contains_range(pattern.syntax().text_range())
    }) {
        return None;
    }
    let ast::Type::FnPtrType(pointer) = param.ty()? else {
        return None;
    };
    if pointer.unsafe_token().is_some()
        || pointer.abi().is_some()
        || pointer.async_token().is_some()
        || pointer.const_token().is_some()
    {
        return None;
    }
    Some(pointer.param_list()?.params().count())
}

/// Direct file bindings, using the same collector as function scopes.
pub(crate) fn name_scope_for_file(file: &ast::SourceFile) -> NameScope {
    let mut scope = NameScope::default();
    for item in file.items() {
        record_item(&item, &mut scope);
    }
    scope
}

/// Record an item that binds its name only in a nested block or nested fn
/// of the function body `scope`: block-bound, never the body's own import.
fn record_block_item(item: &ast::Item, scope: &mut NameScope) {
    let mut block = NameScope::default();
    record_item(item, &mut block);
    scope.block_globs |= !block.globs.is_empty();
    for import in block.imports {
        if let UseBinding::Renamed(path) = &import.binding
            && let Some(original) = path.last()
        {
            scope.block_rename_targets.insert(original.clone());
        }
        scope.block_bindings.insert(import.bound);
    }
    scope.block_bindings.extend(block.defines);
    scope.block_bindings.extend(block.child_modules);
    scope.macro_binds.extend(block.macro_binds);
    scope.macro_binds_any |= block.macro_binds_any;
}

/// Whether every unqualified mention of `name` in `function`'s body is bound
/// by a `const`, `static` or tuple `struct` of that name in a block around it
/// (#14087). Items in a block are visible throughout that block, so a mention
/// binds the item of the innermost enclosing block that declares the name.
/// That block must declare it as such a value item, and no macro there may
/// emit or import the name. Fails closed (`false`) on anything else: no
/// mention, a mention outside every such block, a local pattern, parameter
/// or `fn` of the name, a module in the body, a glob in a nearer block.
/// Qualified (`a::name`), method (`x.name`) and macro (`name!`) spellings
/// are not bare mentions; the call identity reads qualified calls itself.
/// Items written inside an expression macro's arguments are tokens and are
/// not read.
fn block_value_items_bind_every_mention(function: &ast::Fn, name: &str) -> bool {
    use ra_ap_syntax::{Direction, SyntaxKind, SyntaxToken};
    let Some(body) = function.body() else {
        return false;
    };
    let neighbour = |token: &SyntaxToken, direction: Direction| {
        let step = |next: &SyntaxToken| match direction {
            Direction::Prev => next.prev_token(),
            Direction::Next => next.next_token(),
        };
        std::iter::successors(step(token), step).find(|next| !next.kind().is_trivia())
    };
    let mut block_scopes: HashMap<TextRange, NameScope> = HashMap::new();
    let mut mentions = 0usize;
    for token in body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
    {
        if token.kind() != SyntaxKind::IDENT || unraw(token.text()) != name {
            continue;
        }
        // A path segment after `::` (one `COLON2` in parsed code, two
        // `COLON`s in a macro's token tree) is qualified; a single `:`
        // (`S { f: render(2) }`) is not, so that call is a bare mention.
        let prev = neighbour(&token, Direction::Prev);
        let qualified = prev.as_ref().is_some_and(|prev| match prev.kind() {
            SyntaxKind::COLON2 | SyntaxKind::DOT => true,
            SyntaxKind::COLON => neighbour(prev, Direction::Prev).is_some_and(|before| {
                before.kind() == SyntaxKind::COLON
                    && before.text_range().end() == prev.text_range().start()
            }),
            _ => false,
        });
        if qualified
            || neighbour(&token, Direction::Next)
                .is_some_and(|next| next.kind() == SyntaxKind::BANG)
        {
            continue;
        }
        let Some(parent) = token.parent() else {
            return false;
        };
        if ast::Name::can_cast(parent.kind()) {
            let value_item = parent.parent().is_some_and(|item| {
                ast::Const::can_cast(item.kind())
                    || ast::Static::can_cast(item.kind())
                    || ast::Struct::can_cast(item.kind())
            });
            if value_item {
                continue;
            }
            return false;
        }
        mentions += 1;
        let mut bound = false;
        for ancestor in parent.ancestors() {
            if ancestor == *function.syntax() || ast::Module::can_cast(ancestor.kind()) {
                break;
            }
            if !ast::BlockExpr::can_cast(ancestor.kind()) {
                continue;
            }
            let scope = block_scopes
                .entry(ancestor.text_range())
                .or_insert_with(|| block_item_scope(&ancestor));
            let declares = scope.defines.contains(name)
                || scope.child_modules.contains(name)
                || scope.imports.iter().any(|import| import.bound == name);
            if declares || scope.macro_binds_any || scope.macro_binds.contains(name) {
                bound = scope.value_items.contains(name)
                    && !scope.macro_binds_any
                    && !scope.macro_binds.contains(name)
                    && !scope.child_modules.contains(name)
                    && !scope.imports.iter().any(|import| import.bound == name);
                break;
            }
            if !scope.globs.is_empty() {
                // A glob of a block nearer the mention than any item of
                // the name may supply it (`{ use super::*; render(1) }`).
                break;
            }
        }
        if !bound {
            return false;
        }
    }
    mentions > 0
}

/// The items declared directly in `block` (its statements, and macro
/// invocations whose nearest enclosing block it is), as one scope. An item
/// of an `impl` or `trait` in the block is associated, not in lexical scope,
/// so it is not the block's. A `const`, `static` or `struct` under `cfg` may
/// be compiled out: it is recorded as a name a macro may bind, which leaves
/// a mention it would bind unsettled.
fn block_item_scope(block: &SyntaxNode) -> NameScope {
    let mut scope = NameScope::default();
    for node in block.descendants().skip(1) {
        let Some(item) = ast::Item::cast(node.clone()) else {
            continue;
        };
        let nearest = node.ancestors().skip(1).find(|ancestor| {
            ast::BlockExpr::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
                || ast::Module::can_cast(ancestor.kind())
                || ast::Impl::can_cast(ancestor.kind())
                || ast::Trait::can_cast(ancestor.kind())
        });
        if nearest.as_ref() != Some(block) {
            continue;
        }
        let conditional_value = match &item {
            ast::Item::Const(item) => {
                super::source_snapshot::has_cfg_attr(item).then(|| item.name())
            }
            ast::Item::Static(item) => {
                super::source_snapshot::has_cfg_attr(item).then(|| item.name())
            }
            ast::Item::Struct(item) => {
                super::source_snapshot::has_cfg_attr(item).then(|| item.name())
            }
            _ => None,
        };
        match conditional_value {
            Some(Some(name)) => {
                scope.macro_binds.insert(unraw(name.text()));
            }
            Some(None) => {}
            None => record_item(&item, &mut scope),
        }
    }
    scope
}

/// The nearest enclosing fn or module of `node`, excluding `node` itself.
fn nearest_item_scope(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|ancestor| {
        ast::Fn::can_cast(ancestor.kind()) || ast::Module::can_cast(ancestor.kind())
    })
}

fn record_item(item: &ast::Item, scope: &mut NameScope) {
    let mut define = |name: Option<ast::Name>, value_item: bool| {
        if let Some(name) = name {
            if value_item {
                scope.value_items.insert(unraw(name.text()));
            }
            scope.defines.insert(unraw(name.text()));
        }
    };
    match item {
        ast::Item::Use(item_use) => {
            if let Some(tree) = item_use.use_tree() {
                let first = scope.imports.len();
                flatten_use_tree(&tree, Some(Vec::new()), false, scope);
                if super::source_snapshot::has_cfg_attr(item_use) {
                    for import in &mut scope.imports[first..] {
                        import.conditional = true;
                    }
                }
            }
        }
        ast::Item::ExternCrate(item) => {
            let target = item.name_ref().map(|name| unraw(name.text()));
            let bound = match item.rename() {
                Some(rename) => rename.name().map(|ident| unraw(ident.text())),
                None => target.clone(),
            };
            if let Some(bound) = bound {
                // #20440: a plain `extern crate demo;` binds `demo` to the
                // crate `demo`, as `use demo;` does, so it reads as that
                // path. A rename (`extern crate other as demo;`), `self`,
                // or any attribute (`#[macro_use]`) stays opaque.
                let plain = target.as_deref() == Some(bound.as_str())
                    && bound != "self"
                    && item.attrs().next().is_none();
                scope.imports.push(UseImport {
                    binding: if plain {
                        UseBinding::Path(vec![bound.clone()])
                    } else {
                        UseBinding::Opaque
                    },
                    bound,
                    absolute_path: None,
                    conditional: super::source_snapshot::has_cfg_attr(item),
                });
            }
        }
        ast::Item::Module(module) => {
            if let Some(name) = module.name() {
                scope.child_modules.insert(unraw(name.text()));
            }
        }
        ast::Item::Fn(item) => define(item.name(), false),
        ast::Item::Const(item) => define(item.name(), true),
        ast::Item::Static(item) => define(item.name(), true),
        ast::Item::Struct(item) => {
            let tuple = matches!(item.field_list(), Some(ast::FieldList::TupleFieldList(_)));
            define(item.name(), tuple);
        }
        ast::Item::Enum(item) => define(item.name(), false),
        ast::Item::Union(item) => define(item.name(), false),
        ast::Item::Trait(item) => define(item.name(), false),
        ast::Item::TypeAlias(item) => define(item.name(), false),
        ast::Item::MacroCall(call) => record_macro_call(call, scope),
        ast::Item::MacroRules(_) => {
            // A definition binds nothing until invoked; the invocation reads it.
        }
        _ => {}
    }
}

/// Keywords after which a macro token is the name of a declared item (or the
/// new name of a rename).
const ITEM_KEYWORDS: &[&str] = &[
    "fn", "const", "static", "struct", "enum", "union", "trait", "type", "mod", "as",
];

/// Record what an item-position macro invocation may bind (#14087 shape C).
/// The expansion is not read, so a bare call whose name a macro may have
/// emitted (`fn render` in a `macro_rules!` body, `use b::render;`, or
/// `def!(render)` handing the name over) is unsettled instead of binding the
/// glob or the enclosing scope's definition.
///
/// * A `macro_rules!` of that name in the same file: its definition tokens
///   (and those of any local macro it invokes) and the invocation's tokens.
/// * A std expression macro (`assert_eq!`, `vec!`, ..) not redefined in the
///   file: nothing; it cannot declare an item.
/// * `include!`: any name.
/// * Another macro: the invocation's tokens; an empty input is a macro whose
///   fixed expansion is unseen, so any name. A third-party macro that emits an
///   item the invocation does not spell (`paste!`) is a documented residual.
fn record_macro_call(call: &ast::MacroCall, scope: &mut NameScope) {
    if !in_statement_or_item_position(call.syntax()) {
        return;
    }
    let Some(path) = call.path() else {
        scope.macro_binds_any = true;
        return;
    };
    let last = path.segment().map(|segment| unraw(&segment.to_string()));
    let Some(last) = last else {
        scope.macro_binds_any = true;
        return;
    };
    let invocation = call.token_tree().map(|tree| macro_tokens(tree.syntax()));
    let mut found = MacroBinds::default();
    let defined = local_macro_tokens(call.syntax(), &last);
    if !defined.is_empty() {
        let mut seen = BTreeSet::from([last.clone()]);
        for tokens in &defined {
            found.scan_definition(call.syntax(), tokens, &mut seen);
        }
        found.scan(invocation.as_deref().unwrap_or(&[]), false);
    } else if path.qualifier().is_none() && NAME_FREE_STD_MACROS.contains(&last.as_str()) {
        // Cannot declare an item.
    } else if last == "include" {
        found.any = true;
    } else {
        match invocation.as_deref() {
            Some(tokens) if !tokens.is_empty() => found.scan(tokens, false),
            _ => found.any = true,
        }
    }
    scope.macro_binds.extend(found.names);
    scope.macro_binds_any |= found.any;
}

/// Whether a macro call stands as an item or a statement, the positions an
/// expansion may declare items in. A call used as an expression (a `let`
/// initializer, an argument) cannot.
fn in_statement_or_item_position(call: &SyntaxNode) -> bool {
    use ra_ap_syntax::SyntaxKind::{
        EXPR_STMT, ITEM_LIST, MACRO_EXPR, MACRO_ITEMS, MACRO_STMTS, SOURCE_FILE, STMT_LIST,
    };
    let Some(parent) = call.parent() else {
        return true;
    };
    match parent.kind() {
        SOURCE_FILE | ITEM_LIST | STMT_LIST | EXPR_STMT | MACRO_ITEMS | MACRO_STMTS => true,
        MACRO_EXPR => parent
            .parent()
            .is_none_or(|grand| matches!(grand.kind(), EXPR_STMT | STMT_LIST)),
        _ => false,
    }
}

#[derive(Default)]
struct MacroBinds {
    names: BTreeSet<String>,
    any: bool,
}

impl MacroBinds {
    /// A definition's tokens, then those of each local macro it invokes.
    fn scan_definition(&mut self, at: &SyntaxNode, tokens: &[String], seen: &mut BTreeSet<String>) {
        self.scan(tokens, true);
        for pair in tokens.windows(2) {
            if pair[1] == "!" && seen.insert(pair[0].clone()) {
                for inner in local_macro_tokens(at, &pair[0]) {
                    self.scan_definition(at, &inner, seen);
                }
            }
        }
    }

    /// Names a token sequence declares or imports. A definition's body names
    /// an item by keyword (`fn render`) or in a `use`; an invocation's input
    /// may also hand the name over as a sole argument (`def!(render)`).
    fn scan(&mut self, tokens: &[String], definition: bool) {
        let is_name = |text: &str| {
            text.chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
        };
        let mut in_use = false;
        // A definition's `fn` bodies: items declared there are local to the
        // generated function and cannot bind at the invocation (#18240).
        // `pending` is the group level of a `fn` whose body brace has not
        // opened yet; `angle` counts its signature's open generic brackets.
        // Inside a token tree each punctuation character is its own token, so
        // `->` and `=>` arrive as `-` `>` and `=` `>`.
        let mut body_depth = 0usize;
        let mut groups: Vec<bool> = Vec::new();
        let mut pending: Option<usize> = None;
        let mut angle = 0usize;
        for (at, text) in tokens.iter().enumerate() {
            if definition {
                let level = groups.len();
                let previous = at.checked_sub(1).map(|at| tokens[at].as_str());
                match text.as_str() {
                    // A signature's parameter list or array type keeps the
                    // pending `fn`; the next brace at its level is its body.
                    "(" | "[" => {
                        groups.push(false);
                        continue;
                    }
                    ")" | "]" => {
                        groups.pop();
                        // A `fn` inside the closed group (a matcher fragment,
                        // a `fn` pointer parameter) has no body here.
                        if pending.is_some_and(|pending| pending > groups.len()) {
                            pending = None;
                        }
                        continue;
                    }
                    "{" => {
                        // `use a::{b, c}` is a group, never a body.
                        let body = pending == Some(level) && previous != Some(":");
                        groups.push(body);
                        if body {
                            body_depth += 1;
                            pending = None;
                        }
                        continue;
                    }
                    "}" => {
                        if groups.pop() == Some(true) {
                            body_depth -= 1;
                        }
                        if pending.is_some_and(|pending| pending >= level) {
                            pending = None;
                        }
                        continue;
                    }
                    "<" if pending.is_some() => angle += 1,
                    // `->` is not a closing bracket; `=>` starts a transcriber.
                    ">" if previous == Some("=") => pending = None,
                    ">" if pending.is_some() && previous != Some("-") => {
                        angle = angle.saturating_sub(1);
                    }
                    // A `fn` pointer type ends at its item's `;` or before an
                    // initializer; an `Item = u8` binding or a `[u8; 3]`
                    // length inside the signature does not end it.
                    ";" | "=" if pending == Some(level) && angle == 0 => pending = None,
                    // `$fn` is a metavariable, not the keyword. (An `r#fn`
                    // identifier reads as `fn` here and only over-records.)
                    "fn" if previous != Some("$") => {
                        pending = Some(level);
                        angle = 0;
                    }
                    _ => {}
                }
                if body_depth > 0 {
                    continue;
                }
            }
            if text == "use" {
                in_use = true;
            } else if in_use && text == ";" {
                in_use = false;
            } else if in_use {
                if text == "*" {
                    self.any = true;
                } else if is_name(text) {
                    self.names.insert(text.clone());
                }
            } else if is_name(text) {
                let before = at.checked_sub(1).map(|at| tokens[at].as_str());
                let after = tokens.get(at + 1).map(String::as_str);
                let declared = before.is_some_and(|before| ITEM_KEYWORDS.contains(&before));
                // The delimiters of the invocation itself are stripped, so a
                // sole argument has no neighbours.
                let handed_over = !definition
                    && matches!(before, None | Some("(" | "{" | "[" | ","))
                    && matches!(after, None | Some(")" | "}" | "]" | ","));
                if declared || handed_over {
                    self.names.insert(text.clone());
                }
            }
        }
    }
}

/// The non-trivia tokens of a token tree, raw prefixes dropped.
fn macro_tokens(tree: &SyntaxNode) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    for token in tree
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
    {
        tokens.push(token.text().trim_start_matches("r#").to_string());
    }
    // The enclosing delimiters carry no meaning.
    if tokens.len() >= 2 {
        tokens.remove(0);
        tokens.pop();
    }
    tokens
}

/// Token sequences of every `macro_rules! name` in the file of `at`; macro
/// scope is positional, so any definition counts. The file's definitions are
/// collected once per tree and reused, so a file with many macro calls is
/// scanned once, not once per call.
fn local_macro_tokens(at: &SyntaxNode, name: &str) -> Vec<Vec<String>> {
    let Some(root) = at.ancestors().last() else {
        return Vec::new();
    };
    FILE_MACRO_RULES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let fresh = cache.as_ref().is_none_or(|(cached, _)| *cached != root);
        if fresh {
            *cache = Some((root.clone(), file_macro_rules(&root)));
        }
        cache
            .as_ref()
            .and_then(|(_, rules)| rules.get(name).cloned())
            .unwrap_or_default()
    })
}

type MacroRulesByName = std::collections::BTreeMap<String, Vec<Vec<String>>>;

thread_local! {
    /// The last tree's `macro_rules!` token sequences, by name.
    static FILE_MACRO_RULES: std::cell::RefCell<Option<(SyntaxNode, MacroRulesByName)>> =
        const { std::cell::RefCell::new(None) };
}

fn file_macro_rules(root: &SyntaxNode) -> MacroRulesByName {
    let mut rules = MacroRulesByName::new();
    for definition in root.descendants().filter_map(ast::MacroRules::cast) {
        let Some(name) = definition.name() else {
            continue;
        };
        let tokens = definition
            .token_tree()
            .map(|tree| macro_tokens(tree.syntax()))
            .unwrap_or_default();
        rules.entry(unraw(name.text())).or_default().push(tokens);
    }
    rules
}

/// Reuse the scope producer for a consumer's already-selected item scope.
/// Definitions retain their existing coarse namespace; consumers needing a
/// type binding must inspect the declaration kind separately.
pub(crate) fn name_scope_for_items(items: &[ast::Item]) -> NameScope {
    let mut scope = NameScope::default();
    for item in items {
        record_item(item, &mut scope);
    }
    scope
}

/// The path's segments through the syntax tree, outermost first. `None`
/// for a path the scan cannot read as plain module segments: a leading
/// `::`, a generic argument list, a `<T as Tr>` anchor, or a segment with
/// no name.
pub(crate) fn path_segments(path: &ast::Path) -> Option<Vec<String>> {
    if path.segments().next()?.coloncolon_token().is_some() {
        return None;
    }
    plain_segments(path)
}

fn plain_segments(path: &ast::Path) -> Option<Vec<String>> {
    let mut segments = Vec::new();
    for segment in path.segments() {
        if segment.generic_arg_list().is_some() || segment.type_anchor().is_some() {
            return None;
        }
        segments.push(unraw(segment.name_ref()?.text()));
    }
    (!segments.is_empty()).then_some(segments)
}

/// An identifier's name without the raw prefix: `r#render` and `render` are
/// one name to the compiler, so scopes record and compare the plain spelling.
fn unraw(text: &str) -> String {
    text.strip_prefix("r#").unwrap_or(text).to_string()
}

/// Import leaves of one use item, sharing the same grouped-path reading as
/// function name scopes. The caller supplies the item's lexical scope.
pub(crate) fn use_item_bindings(item: &ast::Use) -> NameScope {
    let mut scope = NameScope::default();
    if let Some(tree) = item.use_tree() {
        flatten_use_tree(&tree, Some(Vec::new()), false, &mut scope);
    }
    scope
}

/// `prefix` is `None` once an enclosing tree's path could not be read: its
/// leaves still bind their names, but opaquely.
fn flatten_use_tree(
    tree: &ast::UseTree,
    prefix: Option<Vec<String>>,
    mut absolute: bool,
    scope: &mut NameScope,
) {
    let mut full = prefix;
    let mut last_text = None;
    if let Some(path) = tree.path() {
        last_text = path
            .segment()
            .and_then(|segment| segment.name_ref())
            .map(|name| unraw(name.text()));
        absolute |= path
            .segments()
            .next()
            .is_some_and(|s| s.coloncolon_token().is_some());
        full = match (full, plain_segments(&path)) {
            (Some(mut full), Some(segments)) => {
                full.extend(segments);
                Some(full)
            }
            _ => None,
        };
    } else {
        absolute |= tree.coloncolon_token().is_some();
    }
    if let Some(list) = tree.use_tree_list() {
        for child in list.use_trees() {
            flatten_use_tree(&child, full.clone(), absolute, scope);
        }
        return;
    }
    if tree.star_token().is_some() {
        scope.globs.push(if absolute { None } else { full });
        return;
    }
    // `a::{self}` binds `a`.
    if let Some(path) = full.as_mut()
        && path.last().is_some_and(|segment| segment == "self")
    {
        path.pop();
        last_text = path.last().cloned();
    }
    let renamed_to = tree
        .rename()
        .map(|rename| rename.name().map(|ident| unraw(ident.text())));
    let bound = match &renamed_to {
        // `use x as _;` binds no name.
        Some(name) => name.clone(),
        None => last_text.clone(),
    };
    let Some(bound) = bound else {
        return;
    };
    let absolute_path = if absolute { full.take() } else { None };
    let binding = match full {
        Some(path) if path.last() == Some(&bound) => UseBinding::Path(path),
        Some(path) if !path.is_empty() => UseBinding::Renamed(path),
        _ => UseBinding::Opaque,
    };
    scope.imports.push(UseImport {
        bound,
        binding,
        absolute_path,
        conditional: false,
    });
}

#[cfg(test)]
mod tests;
