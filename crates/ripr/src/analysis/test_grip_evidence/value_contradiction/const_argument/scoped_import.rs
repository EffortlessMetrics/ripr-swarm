//! #21740: the value of a plain name that the test reads from a `const` item
//! brought into scope inside its file: a block's own `const`, a `use` of one
//! (`use k::x;`, `as y`, a glob), or the same two written directly in the
//! module that holds the test `fn`.
//!
//! The lookup follows Rust's: the innermost block that binds the name wins,
//! an explicit item or import over a glob, and an import path is read through
//! inline `mod`s of the same file. Every read of the name in the test `fn`
//! must come to one literal. Anything else gives no value: a binding of the
//! name in any pattern, a `static`, a computed or attributed `const`, a
//! re-export, two globs, a `crate::` path, a `mod` written out of line, a
//! macro that is not a standard assertion or formatting macro.

use super::{ITEM_FREE_MACROS, is_inert_attribute, literal_of};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, ast,
    ast::{HasAttrs, HasName},
};

/// What one scope says the name is.
enum Binding {
    Value(String),
    /// The scope binds the name, or may, to something that is not read.
    Unread,
    Absent,
}

/// The literal every read of `name` in `function` comes to.
pub(super) fn value(function: &ast::Fn, name: &str) -> Option<String> {
    let home = function.syntax().parent()?;
    if !is_module_scope(&home) {
        return None;
    }
    let body = function.body()?;
    for call in function
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
    {
        let path = call.path()?.syntax().text().to_string();
        if !ITEM_FREE_MACROS.contains(&path.trim()) {
            return None;
        }
    }
    let mut value: Option<String> = None;
    let tokens = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == name);
    for token in tokens {
        let parent = token.parent()?;
        if parent
            .ancestors()
            .any(|node| ast::Use::can_cast(node.kind()))
        {
            continue;
        }
        if ast::Name::can_cast(parent.kind()) {
            // A `const` declares the name; a pattern or another item takes it.
            if parent
                .parent()
                .is_some_and(|node| ast::Const::can_cast(node.kind()))
            {
                continue;
            }
            return None;
        }
        if !is_bare_read(&token, body.syntax()) {
            return None;
        }
        let read = lookup(&parent, &home, name)?;
        if value.as_ref().is_some_and(|seen| *seen != read) {
            return None;
        }
        value = Some(read);
    }
    value
}

/// Whether `token` stands alone as a value inside `body`: no part of a path,
/// field or ascription, and in no macro input that could bind it.
fn is_bare_read(token: &SyntaxToken, body: &SyntaxNode) -> bool {
    let code = |token: &SyntaxToken| !token.kind().is_trivia();
    let before = std::iter::successors(token.prev_token(), SyntaxToken::prev_token).find(code);
    let after = std::iter::successors(token.next_token(), SyntaxToken::next_token).find(code);
    let joins = |token: Option<SyntaxToken>| {
        token.is_none_or(|token| matches!(token.text(), "." | ":" | "::" | "!"))
    };
    if joins(before) || joins(after) {
        return false;
    }
    let Some(parent) = token.parent() else {
        return false;
    };
    // A `mod` written inside the `fn` does not see the blocks around it.
    let mut inside = false;
    for node in parent.ancestors() {
        if node == *body {
            inside = true;
            break;
        }
        if ast::Module::can_cast(node.kind()) {
            break;
        }
    }
    if !inside {
        return false;
    }
    parent
        .ancestors()
        .filter_map(ast::MacroCall::cast)
        .all(|call| {
            let matcher = call
                .path()
                .is_some_and(|path| path.syntax().text().to_string().trim() == "matches");
            !matcher
                && !call
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .skip_while(|token| token.text() != "!")
                    .skip_while(|token| !matches!(token.text(), "(" | "[" | "{"))
                    .skip(1)
                    .any(|token| matches!(token.text(), "{" | "|" | "||"))
        })
}

fn is_module_scope(node: &SyntaxNode) -> bool {
    ast::SourceFile::can_cast(node.kind())
        || (ast::ItemList::can_cast(node.kind())
            && node
                .parent()
                .and_then(ast::Module::cast)
                .and_then(|module| module.syntax().parent())
                .is_some_and(|above| ast::SourceFile::can_cast(above.kind())))
}

/// The value of `name` read at `at`: the innermost block that binds it, else
/// an item or explicit import of the module `home`.
fn lookup(at: &SyntaxNode, home: &SyntaxNode, name: &str) -> Option<String> {
    for block in at.ancestors().take_while(|node| node != home) {
        if !ast::StmtList::can_cast(block.kind()) {
            continue;
        }
        match binding(&block, home, name, true) {
            Binding::Value(value) => return Some(value),
            Binding::Unread => return None,
            Binding::Absent => {}
        }
    }
    match binding(home, home, name, false) {
        Binding::Value(value) => Some(value),
        Binding::Unread | Binding::Absent => None,
    }
}

fn items_of(scope: &SyntaxNode) -> impl Iterator<Item = ast::Item> {
    scope.children().filter_map(ast::Item::cast)
}

/// Whether `item` declares `name` where a value is read.
fn declares(item: &ast::Item, name: &str) -> bool {
    let declared = match item {
        ast::Item::Const(item) => item.name(),
        ast::Item::Static(item) => item.name(),
        ast::Item::Fn(item) => item.name(),
        ast::Item::Struct(item) => item.name(),
        _ => None,
    };
    declared.is_some_and(|declared| declared.text() == name)
}

/// One leaf of a `use` tree: its path, and the name it binds (`None` for a
/// glob).
struct Import {
    path: Vec<String>,
    binds: Option<String>,
    item: ast::Use,
}

fn imports_of(scope: &SyntaxNode) -> Vec<Import> {
    let mut imports = Vec::new();
    for item in items_of(scope) {
        if let ast::Item::Use(item) = item
            && let Some(tree) = item.use_tree()
        {
            leaves(&tree, &[], &item, &mut imports);
        }
    }
    imports
}

fn leaves(tree: &ast::UseTree, prefix: &[String], item: &ast::Use, imports: &mut Vec<Import>) {
    let mut path = prefix.to_vec();
    if let Some(own) = tree.path() {
        path.extend(
            own.segments()
                .map(|segment| segment.syntax().text().to_string().trim().to_string()),
        );
    }
    if let Some(list) = tree.use_tree_list() {
        for child in list.use_trees() {
            leaves(&child, &path, item, imports);
        }
        return;
    }
    let binds = if tree.star_token().is_some() {
        None
    } else {
        if path.last().is_some_and(|last| last == "self") {
            path.pop();
        }
        match tree.rename() {
            Some(rename) => Some(
                rename
                    .name()
                    .map_or_else(|| "_".to_string(), |name| name.text().to_string()),
            ),
            None => path.last().cloned(),
        }
    };
    imports.push(Import {
        path,
        binds,
        item: item.clone(),
    });
}

/// What `scope`, a block or the test's module, says `name` is. A module's
/// globs are left to the test-file reading.
fn binding(scope: &SyntaxNode, home: &SyntaxNode, name: &str, is_block: bool) -> Binding {
    let declared: Vec<ast::Item> = items_of(scope)
        .filter(|item| declares(item, name))
        .collect();
    let imports = imports_of(scope);
    let explicit: Vec<&Import> = imports
        .iter()
        .filter(|import| import.binds.as_deref() == Some(name))
        .collect();
    let value = |value: Option<String>| value.map_or(Binding::Unread, Binding::Value);
    match (declared.as_slice(), explicit.as_slice()) {
        ([], []) => {}
        ([ast::Item::Const(item)], []) => return value(literal_of(item)),
        ([], [import]) => return value(imported(import, &import.path, home)),
        _ => return Binding::Unread,
    }
    if !is_block {
        return Binding::Absent;
    }
    let mut globs = imports.iter().filter(|import| import.binds.is_none());
    match (globs.next(), globs.next()) {
        (None, _) => Binding::Absent,
        (Some(glob), None) => {
            let mut path = glob.path.clone();
            path.push(name.to_string());
            value(imported(glob, &path, home))
        }
        _ => Binding::Unread,
    }
}

/// The literal of the `const` that `path` of `import` names.
fn imported(import: &Import, path: &[String], home: &SyntaxNode) -> Option<String> {
    if import.item.attrs().next().is_some() {
        return None;
    }
    let (name, modules) = path.split_last()?;
    let target = module_at(modules, import.item.syntax(), home)?;
    let mut declared = items_of(&target).filter(|item| declares(item, name));
    let (Some(ast::Item::Const(item)), None) = (declared.next(), declared.next()) else {
        return None;
    };
    if imports_of(&target)
        .iter()
        .any(|other| other.binds.as_deref() == Some(name.as_str()))
    {
        return None;
    }
    // A glob passes over a private const of a child module.
    let ancestor = import
        .item
        .syntax()
        .ancestors()
        .any(|above| above == target);
    let private = !item
        .syntax()
        .children()
        .any(|child| child.kind() == SyntaxKind::VISIBILITY);
    if private && !ancestor {
        return None;
    }
    literal_of(&item)
}

/// The item list the module path `segments` names, read from the `use` item
/// `from` in the test's module `home`.
fn module_at(segments: &[String], from: &SyntaxNode, home: &SyntaxNode) -> Option<SyntaxNode> {
    let (first, mut rest) = segments.split_first()?;
    let mut module = match first.as_str() {
        "self" => home.clone(),
        "super" => parent_module(home)?,
        "crate" | "" => return None,
        _ => first_module(first, from, home)?,
    };
    if matches!(first.as_str(), "self" | "super") {
        while let Some((segment, after)) = rest.split_first() {
            if segment != "super" {
                break;
            }
            module = parent_module(&module)?;
            rest = after;
        }
    }
    rest.iter()
        .try_fold(module, |module, segment| child_module(&module, segment)?)
}

fn parent_module(module: &SyntaxNode) -> Option<SyntaxNode> {
    module
        .parent()
        .and_then(ast::Module::cast)?
        .syntax()
        .parent()
}

/// `Some(None)` when `scope` declares no `mod name`; `None` when it declares
/// one that is not read.
fn child_module(scope: &SyntaxNode, name: &str) -> Option<Option<SyntaxNode>> {
    let mut found = items_of(scope).filter_map(|item| match item {
        ast::Item::Module(module) if module.name().is_some_and(|own| own.text() == name) => {
            Some(module)
        }
        _ => None,
    });
    let Some(module) = found.next() else {
        return Some(None);
    };
    if found.next().is_some() || !module.attrs().all(|attr| is_inert_attribute(&attr)) {
        return None;
    }
    let items = module.item_list()?;
    Some(Some(items.syntax().clone()))
}

/// The module a path's first plain segment names: a `mod` of an enclosing
/// block or of the test's module, or of the file when the module's one glob
/// is `use super::*;`.
fn first_module(name: &str, from: &SyntaxNode, home: &SyntaxNode) -> Option<SyntaxNode> {
    let renamed = |scope: &SyntaxNode| {
        imports_of(scope)
            .iter()
            .any(|import| import.binds.as_deref() == Some(name))
    };
    for block in from
        .ancestors()
        .take_while(|node| node != home)
        .filter(|node| ast::StmtList::can_cast(node.kind()))
    {
        if let Some(module) = child_module(&block, name)? {
            return Some(module);
        }
        if renamed(&block) {
            return None;
        }
    }
    if let Some(module) = child_module(home, name)? {
        return Some(module);
    }
    let globs: Vec<Vec<String>> = imports_of(home)
        .into_iter()
        .filter(|import| import.binds.is_none())
        .map(|import| import.path)
        .collect();
    if renamed(home) || globs != [["super"]] {
        return None;
    }
    let file = parent_module(home)?;
    if renamed(&file) {
        return None;
    }
    child_module(&file, name)?
}
