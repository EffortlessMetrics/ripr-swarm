//! #20378: a receiver that is a `const` or `static` item.
//!
//! `CROCKFORD.encode(4)` names an item, and an item always declares its type,
//! so the declaration types the receiver with the authority a
//! `let e: Encoding = CROCKFORD;` annotation has. The item is found by
//! resolving the path from the test's own module, inside the test's file only:
//!
//! - a bare `NAME` is an item of the test's module, or an item of a parent
//!   module that the test's module brings in with `use super::NAME;` or
//!   `use super::*;`;
//! - `self::NAME` and `super::NAME` start at the module they name, and
//!   `crate::NAME` at the file root when the file is the crate root.
//!
//! Everything else reads as no item: a name the test binds itself, an import
//! of the name from anywhere else, two items of the name, an item behind an
//! attribute that may remove or rewrite it, a module whose item list holds a
//! macro call that may declare the name nearer, and a declared type that is
//! more than one plain name behind at most one borrow. The type's name is
//! spelled in the item's module and compared with the owner's by the readers'
//! existing rules, which look from the test, so a module between the two that
//! binds the same type name also refuses.

use crate::analysis::facts::TestSummary;
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, T,
    ast::{self, HasAttrs, HasGenericArgs, HasName},
};
use std::path::Path;

use super::parent_tuple_import::test_function_node;

/// An item-receiver request travels through the shared `factory` probe as its
/// type argument, the way a tuple-element request does: `"(item f"` asks
/// whether the path given as the probe's name argument, read in the test
/// function `f`, names an item of the owner's type. A real type spelling
/// never starts with `(`.
const ITEM_REQUEST: &str = "(item ";

/// The deepest `use super::NAME;` / `use super::*;` chain that is followed.
const MAX_PARENT_HOPS: usize = 8;

/// The request for a receiver called inside `call`'s enclosing function.
pub(super) fn item_request(call: &SyntaxNode) -> Option<String> {
    let function = call.ancestors().find_map(ast::Fn::cast)?;
    Some(format!("{ITEM_REQUEST}{}", function.name()?.text()))
}

/// The function name an [`item_request`] carries, if `ty` is one.
pub(super) fn parse_item_request(ty: &str) -> Option<&str> {
    ty.strip_prefix(ITEM_REQUEST)
}

/// A `const` or `static` item a test's receiver path names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::classify) struct ItemReceiver {
    /// The declared type's name.
    pub(in crate::analysis::classify) type_name: String,
    /// The initializer's text, for an item whose value cannot change.
    pub(in crate::analysis::classify) initializer: Option<String>,
}

/// The leading `self` / `super` / `crate` segments of an item path and the
/// item's name, or `None` for any other spelling.
fn split_item_path(path: &str) -> Option<(Vec<&str>, &str)> {
    let mut segments: Vec<&str> = path.trim().split("::").map(str::trim).collect();
    let name = segments.pop()?;
    let plain = !name.is_empty()
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !matches!(name, "self" | "super" | "crate" | "Self" | "_");
    let anchored = segments.iter().enumerate().all(|(at, segment)| {
        *segment == "super" || (at == 0 && matches!(*segment, "self" | "crate"))
    }) && !(segments.len() > 1 && segments.first() == Some(&"crate"));
    (plain && anchored).then_some((segments, name))
}

/// Whether `path` is a module-anchored item path (`super::NAME`,
/// `self::NAME`, `crate::NAME`).
pub(in crate::analysis::classify) fn is_anchored_item_path(path: &str) -> bool {
    split_item_path(path).is_some_and(|(anchors, _)| !anchors.is_empty())
}

/// The `const` or `static` item `path` names inside `test`'s own function.
pub(in crate::analysis::classify) fn item_receiver(
    index: &RustIndex,
    test: &TestSummary,
    path: &str,
) -> Option<ItemReceiver> {
    let (anchors, name) = split_item_path(path)?;
    // Every receiver a test spells is asked, so refuse from the text first.
    let source = index.files().get(&test.file)?.data().source.clone();
    if !["const ", "static ", "static mut "]
        .iter()
        .any(|keyword| source.contains(&format!("{keyword}{name}")))
    {
        return None;
    }
    let function = test_function_node(index, test).ok()??;
    let home = enclosing_module(function.syntax())?;
    let mut module = home.clone();
    for anchor in &anchors {
        match *anchor {
            "super" => module = enclosing_module(module_item(&module)?.syntax())?,
            "crate" if is_crate_root_file(&test.file) => module = file_root(&module)?,
            "self" => {}
            _ => return None,
        }
    }
    if anchors.is_empty() && function_may_bind(&function, name) {
        return None;
    }
    let (declared_in, item) = resolve(module, name, MAX_PARENT_HOPS)?;
    let type_name = plain_type_name(&item.ty)?;
    // The type is spelled in the item's module. Nothing on the way out from
    // the test may give that name another meaning.
    if function_binds_name(&function, &type_name) {
        return None;
    }
    let mut between = home;
    while between != declared_in {
        if module_rebinds_type(&between, &type_name) {
            return None;
        }
        between = enclosing_module(module_item(&between)?.syntax())?;
    }
    Some(ItemReceiver {
        type_name,
        initializer: item.initializer,
    })
}

/// The item list (or file root) that directly holds `node`; `None` when a
/// function, `impl` or `trait` body holds it instead.
fn enclosing_module(node: &SyntaxNode) -> Option<SyntaxNode> {
    let parent = node.parent()?;
    (ast::SourceFile::can_cast(parent.kind())
        || (ast::ItemList::can_cast(parent.kind())
            && parent
                .parent()
                .is_some_and(|module| ast::Module::can_cast(module.kind()))))
    .then_some(parent)
}

/// The inline `mod` whose item list `module` is.
fn module_item(module: &SyntaxNode) -> Option<ast::Module> {
    module.parent().and_then(ast::Module::cast)
}

fn file_root(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors()
        .find(|node| ast::SourceFile::can_cast(node.kind()))
}

/// Whether `file` is a library or binary crate root, where `crate::` names
/// the file's own root module.
fn is_crate_root_file(file: &Path) -> bool {
    file.file_name()
        .is_some_and(|name| name == "lib.rs" || name == "main.rs")
        && file
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|parent| parent == "src")
}

struct DeclaredItem {
    ty: ast::Type,
    initializer: Option<String>,
}

/// The item `name` means in `module`, and the module that declares it.
fn resolve(module: SyntaxNode, name: &str, hops: usize) -> Option<(SyntaxNode, DeclaredItem)> {
    let imports: Vec<Import> = module
        .children()
        .filter_map(ast::Use::cast)
        .flat_map(|item| imports_of(&item))
        .collect();
    let mut declared = module.children().filter(|node| item_named(node, name));
    match (declared.next(), declared.next()) {
        (Some(node), None) => {
            if imports.iter().any(|import| import.binds == name) {
                return None;
            }
            let item = declared_item(node)?;
            return Some((module, item));
        }
        (Some(_), Some(_)) => return None,
        (None, _) => {}
    }
    let hops = hops.checked_sub(1)?;
    let mut explicit = imports.iter().filter(|import| import.binds == name);
    match (explicit.next(), explicit.next()) {
        (Some(import), None) if import.path == format!("super::{name}") && !import.gated => {}
        (None, _) => {
            // A macro call in the item list may declare the name here, ahead
            // of any glob.
            if module
                .children()
                .any(|node| ast::MacroCall::can_cast(node.kind()))
                || !imports
                    .iter()
                    .any(|import| import.path == "super::*" && !import.gated)
            {
                return None;
            }
        }
        _ => return None,
    }
    resolve(
        enclosing_module(module_item(&module)?.syntax())?,
        name,
        hops,
    )
}

/// One leaf of a `use` declaration.
struct Import {
    /// The bound name, `*` for a glob.
    binds: String,
    path: String,
    /// The declaration carries an attribute that may remove it.
    gated: bool,
}

fn imports_of(item: &ast::Use) -> Vec<Import> {
    let gated = !attributes_keep_item(item);
    crate::analysis::classify::reveal::flattened_use_paths(&item.syntax().text().to_string())
        .into_iter()
        .map(|import| {
            let path = import.path.replace("r#", "");
            let binds = import.alias.as_deref().map_or_else(
                || path.rsplit("::").next().unwrap_or("").to_string(),
                |alias| unraw(alias).to_string(),
            );
            Import { binds, path, gated }
        })
        .collect()
}

fn unraw(text: &str) -> &str {
    text.trim_start_matches("r#")
}

fn item_named(node: &SyntaxNode, name: &str) -> bool {
    ast::Item::can_cast(node.kind())
        && ast::AnyHasName::cast(node.clone())
            .and_then(|item| item.name())
            .is_some_and(|bound| unraw(bound.text()) == name)
}

/// The declaration `node` when it is a `const` or `static` that no attribute
/// may remove or rewrite.
fn declared_item(node: SyntaxNode) -> Option<DeclaredItem> {
    if let Some(item) = ast::Const::cast(node.clone()) {
        return attributes_keep_item(&item).then_some(DeclaredItem {
            ty: item.ty()?,
            initializer: item.body().map(|body| body.syntax().text().to_string()),
        });
    }
    let item = ast::Static::cast(node)?;
    attributes_keep_item(&item).then_some(DeclaredItem {
        ty: item.ty()?,
        initializer: item
            .body()
            .filter(|_| item.mut_token().is_none())
            .map(|body| body.syntax().text().to_string()),
    })
}

/// Whether every attribute on `item` leaves it in the build as written.
fn attributes_keep_item(item: &impl HasAttrs) -> bool {
    item.attrs().all(|attr| {
        let text: String = attr
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let name = text.trim_start_matches(['#', '!', '[']);
        [
            "allow(",
            "expect(",
            "warn(",
            "deny(",
            "doc",
            "deprecated",
            "rustfmt::skip",
        ]
        .iter()
        .any(|known| name.starts_with(known))
    })
}

/// The type's name when `ty` is one plain name, behind at most one shared
/// borrow (`Encoding`, `&Encoding`, `&'static Encoding`).
fn plain_type_name(ty: &ast::Type) -> Option<String> {
    let ty = match ty {
        ast::Type::RefType(reference) if reference.mut_token().is_none() => reference.ty()?,
        other => other.clone(),
    };
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    let path = path.path()?;
    let segment = path.segment()?;
    if path.qualifier().is_some() || segment.generic_arg_list().is_some() {
        return None;
    }
    let name = segment.name_ref()?;
    (name.text() != "Self").then(|| unraw(name.text()).to_string())
}

/// Whether `module` itself gives the type name `name` a meaning other than
/// its parent's.
fn module_rebinds_type(module: &SyntaxNode, name: &str) -> bool {
    module.children().any(|node| item_named(&node, name))
        || module
            .children()
            .filter_map(ast::Use::cast)
            .flat_map(|item| imports_of(&item))
            .any(|import| import.binds == name && import.path != format!("super::{name}"))
}

/// Whether the function binds or imports `name` anywhere: a pattern, a
/// parameter, a generic parameter, an item or a `use`.
fn function_binds_name(function: &ast::Fn, name: &str) -> bool {
    function.syntax().descendants().any(|node| {
        ast::Name::cast(node.clone()).is_some_and(|bound| unraw(bound.text()) == name)
            || ast::Use::cast(node).is_some_and(|item| {
                imports_of(&item)
                    .iter()
                    .any(|import| import.binds == name || import.binds == "*")
            })
    })
}

/// [`function_binds_name`], and also a macro call that may bind `name` for the
/// code beside it: a statement macro other than the standard ones, or a macro
/// input that spells both `name` and a token that binds.
fn function_may_bind(function: &ast::Fn, name: &str) -> bool {
    function_binds_name(function, name)
        || function
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .any(|call| {
                let known = call
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| EXPRESSION_MACROS.contains(&unraw(name.text())));
                let statement = call
                    .syntax()
                    .ancestors()
                    .skip(1)
                    .find_map(|node| {
                        (!ast::MacroExpr::can_cast(node.kind())).then_some(node.kind())
                    })
                    .is_some_and(|kind| {
                        ast::ExprStmt::can_cast(kind) || ast::StmtList::can_cast(kind)
                    });
                (statement && !known) || macro_input_may_bind(&call, name)
            })
}

/// Standard macros that expand to one expression and bind nothing around it.
const EXPRESSION_MACROS: [&str; 19] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "writeln",
];

fn macro_input_may_bind(call: &ast::MacroCall, name: &str) -> bool {
    let Some(input) = call.token_tree() else {
        return false;
    };
    let tokens = || {
        input
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
    };
    let names =
        |token: &SyntaxToken| token.kind() == SyntaxKind::IDENT && unraw(token.text()) == name;
    tokens().any(|token| names(&token))
        && tokens().any(|token| {
            matches!(
                token.kind(),
                T![let]
                    | T![|]
                    | T![||]
                    | T![=>]
                    | T![for]
                    | T![const]
                    | T![static]
                    | T![fn]
                    | T![use]
            )
        })
}
