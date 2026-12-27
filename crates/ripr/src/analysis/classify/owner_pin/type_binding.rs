//! Whether a plain type name in a module means the workspace's own type
//! (#20447).
//!
//! `fn elapsed() -> Duration` names std's type as readily as a workspace
//! `struct Duration`, and a search for something that would make it foreign
//! misses the prelude, a glob and a parent module's private import. This asks
//! the opposite question: is the name seen to lead to the declaration?
//!
//! The declaration is the only `struct`, `enum`, `union` or `type` of its name
//! in the workspace, a direct item of a module. From the module that spells
//! the name, it is reached by:
//!
//! - being that module;
//! - the module's one import of the name, unaliased and unconditional, whose
//!   path resolves to the declaring module, or to a module whose own one such
//!   import does (`pub use version::Version;` in the library root);
//! - with no import of the name, a glob import that resolves the same way, when
//!   the glob can see the item: it is `pub`, `pub(crate)` within one crate, or
//!   the glob is of an enclosing module (`use super::*`).
//!
//! Anything else refuses: a second re-export hop, a glob of a glob, a
//! conditional import, an item or macro of the module that may take the name
//! first. A type an attribute or a dependency's macro emits stays unseen.

use super::{
    FreeOwnerBinding, OwnerPinSyntax, ScopeContext, contains_as_whole_word, partition_name_uses,
    split_binding_use, split_glob_prefix, strip_raw, workspace_type_name_count,
};
use crate::analysis::classify::reveal::{UsePath, flattened_use_paths};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasModuleItem, HasName, HasVisibility},
};
use std::path::{Path, PathBuf};

/// The one declaration of a type name in the workspace.
pub(super) struct TypeDeclaration {
    name: String,
    file: PathBuf,
    modules: Vec<String>,
    visibility: Visible,
}

/// How far an item's visibility reaches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visible {
    Everywhere,
    Crate,
    /// Private, `pub(super)`, `pub(self)` or `pub(in ..)`: only an enclosing
    /// module's glob is known to see it.
    Nearby,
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
/// `struct`, `enum` or `union` that is a direct item of a module.
pub(super) fn workspace_type_declaration(name: &str, index: &RustIndex) -> Option<TypeDeclaration> {
    if workspace_type_name_count(name, index) != 1 {
        return None;
    }
    index.files().iter().find_map(|(file, facts)| {
        if !facts.data().source.contains(name) {
            return None;
        }
        let tree = index.source_syntax.get(index, file)?.tree()?;
        tree.syntax().descendants().find_map(|node| {
            let (declared, visibility) = match ast::Item::cast(node.clone())? {
                ast::Item::Struct(item) => (item.name(), Visible::of(&item)),
                ast::Item::Enum(item) => (item.name(), Visible::of(&item)),
                ast::Item::Union(item) => (item.name(), Visible::of(&item)),
                _ => return None,
            };
            (strip_raw(declared?.text()) == name).then_some(())?;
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
    let name = declaration.name.as_str();
    let Some(scopes) = syntax.file_scopes(index, file) else {
        return false;
    };
    let mut here = scopes.scopes.iter().filter(|scope| scope.stack == modules);
    let (Some(scope), None) = (here.next(), here.next()) else {
        return false;
    };
    let (bindings, globs) = partition_name_uses(&scope.uses, name);
    if declaration.is_module(file, modules) {
        // An import of the name beside its declaration is a `cfg` twin.
        return bindings.is_empty();
    }
    if !partition_name_uses(&scope.conditional_uses, name)
        .0
        .is_empty()
    {
        return false;
    }
    let Some(source) = index
        .files()
        .get(file)
        .map(|facts| facts.data().source.as_ref())
    else {
        return false;
    };
    let context = ScopeContext {
        file,
        source,
        stack: modules,
    };
    match bindings.as_slice() {
        [import] => import_leads_to(declaration, import, context, index, syntax),
        [] => {
            !module_item_may_take(name, context, index)
                && !scope
                    .macro_args
                    .iter()
                    .map(|(_, text)| text)
                    .chain(&scope.macro_defs)
                    .any(|text| contains_as_whole_word(&mask_comments_and_strings(text), name))
                && globs
                    .iter()
                    .any(|glob| glob_leads_to(declaration, glob, context, index, syntax))
        }
        _ => false,
    }
}

impl TypeDeclaration {
    fn is_module(&self, file: &Path, modules: &[String]) -> bool {
        self.file == file && self.modules == modules
    }
}

/// The module a `use` path's leading segments name, by the shared path walk
/// rooted in the declaration's crate.
fn use_module(
    declaration: &TypeDeclaration,
    first: &str,
    middle: &[&str],
    context: ScopeContext<'_>,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<(PathBuf, Vec<String>)> {
    FreeOwnerBinding {
        doctest: false,
        name: &declaration.name,
        owner_file: &declaration.file,
        owner_start_line: 0,
    }
    .resolve_use_prefix(first, middle, context, index, syntax, 0)
}

fn import_leads_to(
    declaration: &TypeDeclaration,
    import: &UsePath,
    context: ScopeContext<'_>,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    if import.alias.is_some() {
        return false;
    }
    let Some((first, middle)) = split_binding_use(import, &declaration.name) else {
        return false;
    };
    use_module(declaration, first, &middle, context, index, syntax).is_some_and(
        |(file, modules)| {
            declaration.is_module(&file, &modules)
                || reexport_of(declaration, &file, &modules, index, syntax).is_some()
        },
    )
}

fn glob_leads_to(
    declaration: &TypeDeclaration,
    glob: &UsePath,
    context: ScopeContext<'_>,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some((first, middle)) = split_glob_prefix(&glob.path) else {
        return false;
    };
    let Some((file, modules)) = use_module(declaration, first, &middle, context, index, syntax)
    else {
        return false;
    };
    let visible = if declaration.is_module(&file, &modules) {
        declaration.visibility
    } else {
        match reexport_of(declaration, &file, &modules, index, syntax) {
            Some(visibility) => visibility,
            None => return false,
        }
    };
    let enclosing = first == "super" && middle.iter().all(|segment| *segment == "super");
    let same_crate = matches!(first, "crate" | "self" | "super");
    enclosing || visible == Visible::Everywhere || (same_crate && visible == Visible::Crate)
}

/// The visibility of the module's one import of the declaration's name, when
/// it is unconditional, unaliased and resolves to the declaring module itself.
fn reexport_of(
    declaration: &TypeDeclaration,
    file: &Path,
    modules: &[String],
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<Visible> {
    let name = declaration.name.as_str();
    let scopes = syntax.file_scopes(index, file)?;
    let mut here = scopes.scopes.iter().filter(|scope| scope.stack == modules);
    let (Some(scope), None) = (here.next(), here.next()) else {
        return None;
    };
    let (bindings, _) = partition_name_uses(&scope.uses, name);
    let [import] = bindings.as_slice() else {
        return None;
    };
    if import.alias.is_some()
        || !partition_name_uses(&scope.conditional_uses, name)
            .0
            .is_empty()
    {
        return None;
    }
    let source = index.files().get(file)?.data().source.as_ref();
    let context = ScopeContext {
        file,
        source,
        stack: modules,
    };
    let (first, middle) = split_binding_use(import, name)?;
    let (target, stack) = use_module(declaration, first, &middle, context, index, syntax)
        .or_else(|| child_module(first, &middle, context, index, syntax))?;
    if !declaration.is_module(&target, &stack) {
        return None;
    }
    module_items(file, modules, index)?
        .into_iter()
        .find_map(|item| match item {
            ast::Item::Use(item) => {
                let imports = flattened_use_paths(&item.syntax().text().to_string());
                (!partition_name_uses(&imports, name).0.is_empty()).then(|| Visible::of(&item))
            }
            _ => None,
        })
}

/// `use version::Version;` beside `mod version;`: a path that starts at a
/// child module of the importing one.
fn child_module(
    first: &str,
    middle: &[&str],
    context: ScopeContext<'_>,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> Option<(PathBuf, Vec<String>)> {
    let mut place = (context.file.to_path_buf(), context.stack.to_vec());
    for segment in std::iter::once(&first).chain(middle) {
        place = FreeOwnerBinding::local_module_child(&place.0, &place.1, segment, index, syntax)?;
    }
    Some(place)
}

/// Whether a direct item of the module that declares no type may still hold
/// the name in the type namespace (`trait`, `mod`, `extern crate`). A type
/// would be a second declaration, which the workspace count refused.
fn module_item_may_take(name: &str, context: ScopeContext<'_>, index: &RustIndex) -> bool {
    module_items(context.file, context.stack, index).is_none_or(|items| {
        items.into_iter().any(|item| match item {
            ast::Item::Trait(item) => item.name().is_some_and(|it| strip_raw(it.text()) == name),
            ast::Item::Module(item) => item.name().is_some_and(|it| strip_raw(it.text()) == name),
            ast::Item::ExternCrate(item) => {
                contains_as_whole_word(&item.syntax().text().to_string(), name)
            }
            _ => false,
        })
    })
}

/// The direct items of the inline module `modules` of `file`.
fn module_items(file: &Path, modules: &[String], index: &RustIndex) -> Option<Vec<ast::Item>> {
    let tree = index.source_syntax.get(index, file)?.tree()?;
    let mut items: Vec<ast::Item> = tree.items().collect();
    for module in modules {
        items = items.into_iter().find_map(|item| match item {
            ast::Item::Module(item)
                if item
                    .name()
                    .is_some_and(|it| strip_raw(it.text()) == *module) =>
            {
                item.item_list().map(|list| list.items().collect())
            }
            _ => None,
        })?;
    }
    Some(items)
}
