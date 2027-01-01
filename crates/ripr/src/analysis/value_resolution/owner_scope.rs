//! #20577: a file's constant is the owner's only when the owner can see it.
//!
//! [`super::named_constant`] counts a name's declarations in the whole file.
//! One declaration is not yet the binding the owner reads: the owner may
//! import another constant of that name (`use limits::LIMIT;`, a multi-line
//! `use`, a glob) while the file's one declaration sits in a different
//! module. Reading that declaration's value then credits a test at a
//! boundary the owner never compares against.
//!
//! The reading holds only in three placements, where Rust makes the
//! declaration the owner's binding:
//!
//! - an item of the module that holds the owner: a named import of the same
//!   name beside it does not compile (E0255), and a glob is shadowed by it;
//! - an item of the owner's own body block;
//! - an item of another module of the file that the owner imports: by the
//!   one named import of the name (`use m::NAME;`, `use super::NAME;`,
//!   `use crate::m::NAME;`, also inside a `{..}` group), or with no named import by a
//!   glob of that module. `crate` is read in the file that is the crate's
//!   root only.
//!
//! A `use` among the owner's own statements counts before the module's. One in
//! an inner block, or a glob there that does not reach the declaration, may
//! rebind the name, so the owner then reads nothing.
//!
//! `Self::NAME` is a name of its own: only an associated constant answers to
//! it, in the owner's own `impl` or in an inherent `impl` of the same type in
//! the same module. A `trait` item is a default that an `impl` may replace, so
//! it is not read.
//!
//! Everything else (another module, another function's body,
//! an `impl` item under its bare name, a file that does not parse) answers
//! [`NamedConstant::OtherModule`], which every consumer treats like an
//! unreadable constant.

use super::{NamedConstant, named_constant};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextSize,
    ast::{self, HasName, HasVisibility},
};
use std::path::Path;

/// How the owner spells the constant it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConstantSpelling {
    /// `LIMIT`: an item in scope.
    Bare,
    /// `Self::LIMIT`: an associated constant of the owner's own type.
    ThroughSelf,
}

impl ConstantSpelling {
    /// The spelling of `name` in `text`. Text that holds the bare name too is
    /// [`Self::Bare`], which no associated constant answers to.
    pub(crate) fn of(name: &str, text: &str) -> Self {
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let mut spellings = text
            .match_indices(name)
            .filter(|(at, _)| {
                !text[..*at].ends_with(is_word) && !text[at + name.len()..].starts_with(is_word)
            })
            .map(|(at, _)| text[..at].trim_end().ends_with("Self::"))
            .peekable();
        if spellings.peek().is_some() && spellings.all(|through_self| through_self) {
            Self::ThroughSelf
        } else {
            Self::Bare
        }
    }
}

/// [`named_constant`] for the owner that starts on `owner_start_line`
/// (1-based) of `file_source`: the file's single declaration of `name`
/// counts only where that owner sees it.
pub(crate) fn owner_scoped_constant(
    file: &Path,
    file_source: &str,
    name: &str,
    owner_start_line: usize,
    spelling: ConstantSpelling,
) -> NamedConstant {
    let lookup = named_constant(file_source, name);
    if !lookup.is_declared_once() {
        return lookup;
    }
    if declaration_is_in_owner_scope(file, file_source, name, owner_start_line, spelling)
        == Some(true)
    {
        lookup
    } else {
        NamedConstant::OtherModule
    }
}

/// `None` when the file, the owner or the declaration cannot be placed.
fn declaration_is_in_owner_scope(
    file: &Path,
    file_source: &str,
    name: &str,
    owner_start_line: usize,
    spelling: ConstantSpelling,
) -> Option<bool> {
    let parse = parse_clean_source_file(file_source)?;
    let root = parse.tree().syntax().clone();
    let owner = owner_fn(&root, file_source, owner_start_line)?;
    let mut declarations = root.descendants().filter(|node| {
        ast::Const::cast(node.clone())
            .and_then(|item| item.name())
            .or_else(|| ast::Static::cast(node.clone()).and_then(|item| item.name()))
            .is_some_and(|declared| declared.text() == name)
    });
    let declaration = declarations.next()?;
    if declarations.next().is_some() {
        return None;
    }
    if spelling == ConstantSpelling::ThroughSelf {
        return Some(is_associated_with_owner(&declaration, &owner));
    }
    // An item of the owner's body block itself, which the whole body sees.
    // One in an inner block is visible in that block only.
    let holder = declaration.parent()?;
    let owner_body = ast::Fn::cast(owner.clone())
        .and_then(|function| function.body())
        .and_then(|body| body.stmt_list());
    if owner_body
        .as_ref()
        .is_some_and(|body| body.syntax() == &holder)
    {
        return Some(true);
    }
    // Otherwise an item of a module: the owner's, or one it imports from.
    let module_item = match holder.kind() {
        SyntaxKind::SOURCE_FILE => true,
        SyntaxKind::ITEM_LIST => holder
            .parent()
            .is_some_and(|parent| ast::Module::can_cast(parent.kind())),
        _ => false,
    };
    if !module_item {
        return Some(false);
    }
    let declaring_module = enclosing_module(&declaration)?;
    let owner_module = enclosing_module(&owner)?;
    let reach = Reach {
        module: &owner_module,
        declaring: &declaring_module,
        // A module sees every item of a module around it, and of another only
        // what that one lets out.
        glob_brings_it: is_public(&declaration)
            || owner_module
                .ancestors()
                .any(|around| around == declaring_module),
        is_crate_root: is_crate_root(file),
    };
    let uses: Vec<_> = owner.descendants().filter_map(ast::Use::cast).collect();
    if !uses.is_empty() {
        let own = |item: &ast::Use| {
            item.syntax().parent().as_ref() == owner_body.as_ref().map(|body| body.syntax())
        };
        let imports = Imports::of(&uses, name);
        if !uses.iter().all(own) {
            return Some(false);
        }
        if !imports.named.is_empty() || !imports.globs.is_empty() {
            return Some(reach.is_reached_by(&imports));
        }
    }
    if declaring_module == owner_module {
        return Some(true);
    }
    let uses: Vec<_> = module_items(&owner_module)
        .into_iter()
        .filter_map(ast::Use::cast)
        .collect();
    Some(reach.is_reached_by(&Imports::of(&uses, name)))
}

/// Whether `Self::NAME` in `owner` is `declaration`: an item of the owner's
/// own `impl`, or of an inherent `impl` of the same type in the same module.
fn is_associated_with_owner(declaration: &SyntaxNode, owner: &SyntaxNode) -> bool {
    let impl_of = |node: &SyntaxNode| {
        node.parent()
            .filter(|parent| parent.kind() == SyntaxKind::ASSOC_ITEM_LIST)
            .and_then(|list| list.parent())
            .and_then(ast::Impl::cast)
    };
    let (Some(declaring), Some(owning)) = (impl_of(declaration), impl_of(owner)) else {
        return false;
    };
    if declaring.syntax() == owning.syntax() {
        return true;
    }
    let self_type = |item: &ast::Impl| item.self_ty().map(|ty| ty.syntax().text().to_string());
    declaring.trait_().is_none()
        && self_type(&declaring).is_some()
        && self_type(&declaring) == self_type(&owning)
        && enclosing_module(declaring.syntax()) == enclosing_module(owning.syntax())
}

/// `lib.rs` or `main.rs` directly in `src`: the file whose top is `crate`.
fn is_crate_root(file: &Path) -> bool {
    file.ends_with("src/lib.rs") || file.ends_with("src/main.rs")
}

/// Whether another module may read the constant or static `declaration`.
fn is_public(declaration: &SyntaxNode) -> bool {
    ast::Const::cast(declaration.clone())
        .and_then(|item| item.visibility())
        .or_else(|| ast::Static::cast(declaration.clone()).and_then(|item| item.visibility()))
        .is_some_and(|visibility| visibility.syntax().text() != "pub(self)")
}

/// The module an owner stands in, and the one that declares the constant.
struct Reach<'a> {
    module: &'a SyntaxNode,
    declaring: &'a SyntaxNode,
    glob_brings_it: bool,
    is_crate_root: bool,
}

impl Reach<'_> {
    /// Whether `imports` bind the name to the declaration: by exactly one
    /// named import, or with none by a glob of its module. A second glob that
    /// brings in another item of the name leaves it ambiguous, which does not
    /// compile (E0659).
    fn is_reached_by(&self, imports: &Imports) -> bool {
        match imports.named.as_slice() {
            [Some(named)] => named
                .split_last()
                .is_some_and(|(_, path)| self.leads_there(path)),
            [] => self.glob_brings_it && imports.globs.iter().any(|path| self.leads_there(path)),
            _ => false,
        }
    }

    /// Whether `path`, written in the owner's module, names the declaring one.
    fn leads_there(&self, path: &[String]) -> bool {
        let mut at = self.module.clone();
        for (position, segment) in path.iter().enumerate() {
            let next = match segment.as_str() {
                "self" if position == 0 => Some(at),
                "super" => enclosing_module(&at),
                "crate" if position == 0 => at
                    .ancestors()
                    .last()
                    .filter(|top| self.is_crate_root && top.kind() == SyntaxKind::SOURCE_FILE),
                child => only_child_module(&at, child),
            };
            let Some(next) = next else {
                return false;
            };
            at = next;
        }
        !path.is_empty() && at == *self.declaring
    }
}

/// The inline module `name` among the items of `module`, when no other item
/// there declares a module of that name.
fn only_child_module(module: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    let mut named = module_items(module).into_iter().filter(|item| {
        ast::Module::cast(item.clone())
            .and_then(|module| module.name())
            .is_some_and(|module| module.text() == name)
    });
    match (named.next(), named.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// What the `use` items of one module or body say about one name.
#[derive(Default)]
struct Imports {
    /// The path of each named import of it, or `None` when the leaf cannot be
    /// read as a plain path (a rename to the name, a missing path).
    named: Vec<Option<Vec<String>>>,
    /// The module of each glob import.
    globs: Vec<Vec<String>>,
}

impl Imports {
    fn of(uses: &[ast::Use], name: &str) -> Self {
        let mut imports = Self::default();
        for tree in uses.iter().filter_map(|item| item.use_tree()) {
            named_imports(&tree, &mut Vec::new(), name, &mut imports);
        }
        imports
    }
}

/// The direct items of a module or of the file.
fn module_items(module: &SyntaxNode) -> Vec<SyntaxNode> {
    match ast::Module::cast(module.clone()) {
        Some(module) => module
            .item_list()
            .map(|list| list.syntax().children().collect())
            .unwrap_or_default(),
        None => module.children().collect(),
    }
}

/// Adds every leaf of `tree` that binds `name`, and every glob.
fn named_imports(tree: &ast::UseTree, prefix: &mut Vec<String>, name: &str, imports: &mut Imports) {
    let pushed = match tree.path() {
        Some(path) => {
            let segments = path
                .segments()
                .map(|segment| segment.syntax().text().to_string())
                .collect::<Vec<_>>();
            let count = segments.len();
            prefix.extend(segments);
            count
        }
        None => 0,
    };
    if let Some(list) = tree.use_tree_list() {
        for inner in list.use_trees() {
            named_imports(&inner, prefix, name, imports);
        }
    } else if tree.star_token().is_some() {
        imports.globs.push(prefix.clone());
    } else {
        match tree.rename() {
            Some(rename) => {
                if rename.name().is_some_and(|alias| alias.text() == name) {
                    imports.named.push(None);
                }
            }
            None => {
                if prefix.last().is_some_and(|last| last == name) {
                    imports.named.push(Some(prefix.clone()));
                }
            }
        }
    }
    prefix.truncate(prefix.len() - pushed);
}

/// The function that owns `line` (1-based): the outermost `fn` whose item
/// (attributes and doc comments included) has begun by that line and whose
/// `fn` keyword has not yet passed. An owner's recorded first line may be
/// either the item's first line or the keyword's.
fn owner_fn(root: &SyntaxNode, source: &str, line: usize) -> Option<SyntaxNode> {
    let line_start: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let line_text = source.get(line_start..)?.lines().next()?;
    let indent = line_text.len() - line_text.trim_start().len();
    if line_text.trim().is_empty() {
        return None;
    }
    let line_of = |offset: TextSize| {
        source
            .get(..usize::from(offset))
            .map(|before| before.matches('\n').count() + 1)
    };
    let offset = TextSize::try_from(line_start + indent).ok()?;
    let token = root.token_at_offset(offset).right_biased()?;
    token
        .parent_ancestors()
        .filter(|node| {
            ast::Fn::cast(node.clone()).is_some_and(|function| {
                let keyword = function.fn_token().map(|token| token.text_range().start());
                line_of(node.text_range().start()).is_some_and(|first| first <= line)
                    && keyword.and_then(line_of).is_some_and(|last| line <= last)
            })
        })
        .last()
}

/// The nearest `mod` item around `node`, or the file.
fn enclosing_module(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|ancestor| {
        ast::Module::can_cast(ancestor.kind()) || ancestor.kind() == SyntaxKind::SOURCE_FILE
    })
}

#[cfg(test)]
mod tests;
