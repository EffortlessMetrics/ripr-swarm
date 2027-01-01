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
//! module name that an `extern crate` binds, a macro that is not a standard
//! assertion or formatting macro.
//!
//! A `use` path that starts with a plain name starts at the crate root in
//! edition 2015, so it is read only where the file's package is known to be
//! on edition 2018 or later. `self::`, `super::` and a `const` written in the
//! block or module itself mean the same in every edition.
//!
//! Which item a name means may depend on the build configuration, so nothing
//! on the way is chosen past a condition: a `cfg` other than `cfg(test)`, a
//! `cfg_attr` or another unread attribute on the `fn`, on anything in it, or
//! on a `mod`, `use` or `const` the lookup meets gives no value, as does a
//! module path segment that both a `mod` and an import could mean.
//!
//! Every test `fn`, scope and macro input is read once, and a `fn` with more
//! than [`LIMIT`] reads of a name, or more than [`LIMIT`] names asked, is not
//! read, so the work stays in step with the file's size.

use super::{ITEM_FREE_MACROS, is_inert_attribute, literal_of, module_adds_no_item};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, ast,
    ast::{HasAttrs, HasName, HasVisibility},
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The most reads of one name, and the most names, read in one test `fn`.
const LIMIT: usize = 256;

/// What has been read of one file.
#[derive(Default)]
pub(super) struct Cache {
    functions: RefCell<HashMap<SyntaxNode, Rc<Function>>>,
    scopes: RefCell<HashMap<SyntaxNode, Rc<Scope>>>,
    /// Each module [`module_adds_no_item`] was asked about, with the answer:
    /// it walks the whole module.
    closed: RefCell<HashMap<SyntaxNode, bool>>,
    /// Whether the file's package is known to be on edition 2018 or later,
    /// where a `use` path may start at a name in scope. In 2015 it starts at
    /// the crate root.
    relative_imports: bool,
}

/// One test `fn`.
#[derive(Default)]
struct Function {
    /// Where each name is read, or `None` when some spelling of it is not a
    /// plain read. Empty when the whole `fn` is not read.
    reads: HashMap<String, Option<Vec<SyntaxNode>>>,
    /// The values asked for so far.
    values: RefCell<HashMap<String, Option<String>>>,
}

/// The items written directly in one block, module or file.
#[derive(Default)]
struct Scope {
    /// The items declaring each name where a value is read.
    values: HashMap<String, Vec<ast::Item>>,
    /// The items declaring each name where a type or module is read.
    types: HashMap<String, Vec<ast::Item>>,
    /// The explicit imports binding each name.
    imports: HashMap<String, Vec<Import>>,
    globs: Vec<Import>,
}

/// One leaf of a `use` tree.
#[derive(Clone)]
struct Import {
    path: Vec<String>,
    item: ast::Use,
}

/// What one scope says the name is.
enum Binding {
    Value(String),
    /// The scope binds the name, or may, to something that is not read.
    Unread,
    Absent,
}

impl Cache {
    pub(super) fn new(relative_imports: bool) -> Self {
        Self {
            relative_imports,
            ..Self::default()
        }
    }

    /// The literal every read of `name` in `function` comes to.
    pub(super) fn value(&self, function: &ast::Fn, name: &str) -> Option<String> {
        let home = function.syntax().parent()?;
        let read = Rc::clone(
            self.functions
                .borrow_mut()
                .entry(function.syntax().clone())
                .or_insert_with(|| Rc::new(Function::read(function))),
        );
        if let Some(value) = read.values.borrow().get(name) {
            return value.clone();
        }
        if read.values.borrow().len() >= LIMIT {
            return None;
        }
        let value = self.agreed_value(&read, &home, name);
        read.values
            .borrow_mut()
            .insert(name.to_string(), value.clone());
        value
    }

    fn agreed_value(&self, function: &Function, home: &SyntaxNode, name: &str) -> Option<String> {
        let mut value: Option<String> = None;
        for at in function.reads.get(name)?.as_ref()? {
            let read = self.lookup(at, home, name)?;
            if value.as_ref().is_some_and(|seen| *seen != read) {
                return None;
            }
            value = Some(read);
        }
        value
    }

    /// The value of `name` read at `at`: the innermost block that binds it,
    /// else an item or explicit import of the module `home`.
    fn lookup(&self, at: &SyntaxNode, home: &SyntaxNode, name: &str) -> Option<String> {
        for block in at.ancestors().take_while(|node| node != home) {
            if !ast::StmtList::can_cast(block.kind()) {
                continue;
            }
            match self.binding(&block, home, name, true) {
                Binding::Value(value) => return Some(value),
                Binding::Unread => return None,
                Binding::Absent => {}
            }
        }
        match self.binding(home, home, name, false) {
            Binding::Value(value) => Some(value),
            Binding::Unread | Binding::Absent => None,
        }
    }

    fn scope(&self, node: &SyntaxNode) -> Rc<Scope> {
        Rc::clone(
            self.scopes
                .borrow_mut()
                .entry(node.clone())
                .or_insert_with(|| Rc::new(Scope::read(node))),
        )
    }

    /// What `scope`, a block or the test's module, says `name` is. A module's
    /// globs are left to the test-file reading.
    fn binding(
        &self,
        scope: &SyntaxNode,
        home: &SyntaxNode,
        name: &str,
        is_block: bool,
    ) -> Binding {
        let read = self.scope(scope);
        let value = |value: Option<String>| value.map_or(Binding::Unread, Binding::Value);
        let declared = read.values.get(name).map_or(&[][..], Vec::as_slice);
        let explicit = read.imports.get(name).map_or(&[][..], Vec::as_slice);
        match (declared, explicit) {
            ([], []) => {}
            ([ast::Item::Const(item)], []) => return value(literal_of(item)),
            ([], [import]) => return value(self.imported(import, &import.path, home)),
            _ => return Binding::Unread,
        }
        if !is_block {
            return Binding::Absent;
        }
        match read.globs.as_slice() {
            [] => Binding::Absent,
            [glob] => {
                let mut path = glob.path.clone();
                path.push(name.to_string());
                value(self.imported(glob, &path, home))
            }
            _ => Binding::Unread,
        }
    }

    /// The literal of the `const` that `path` of `import` names.
    fn imported(&self, import: &Import, path: &[String], home: &SyntaxNode) -> Option<String> {
        if import.item.attrs().next().is_some() {
            return None;
        }
        let (name, modules) = path.split_last()?;
        let target = self.module_at(modules, import.item.syntax(), home)?;
        let read = self.scope(&target);
        if read.imports.contains_key(name) {
            return None;
        }
        let [ast::Item::Const(item)] = read.values.get(name)?.as_slice() else {
            return None;
        };
        // A glob takes a `pub` const, or a private one of an enclosing module.
        // A restricted visibility may pass it over, so it is not read.
        let is_glob = path.len() != import.path.len();
        if is_glob {
            let ancestor = import
                .item
                .syntax()
                .ancestors()
                .any(|above| above == target);
            let readable = match item.visibility() {
                Some(visibility) => visibility.syntax().text() == "pub",
                None => ancestor,
            };
            if !readable {
                return None;
            }
        }
        literal_of(item)
    }

    /// The item list the module path `segments` names, read from the `use`
    /// item `from` in the test's module `home`.
    fn module_at(
        &self,
        segments: &[String],
        from: &SyntaxNode,
        home: &SyntaxNode,
    ) -> Option<SyntaxNode> {
        let (first, mut rest) = segments.split_first()?;
        let mut module = match first.as_str() {
            "self" => home.clone(),
            "super" => parent_module(home)?,
            "crate" | "" => return None,
            // From the crate root, which this file need not be.
            _ if !self.relative_imports => return None,
            _ => self.first_module(first, from, home)?,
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
        rest.iter().try_fold(module, |module, segment| {
            self.child_module(&module, segment)?
        })
    }

    /// The `mod name` of `scope`: `Some(None)` when nothing is declared with
    /// that name, `None` when what is declared is not read.
    fn child_module(&self, scope: &SyntaxNode, name: &str) -> Option<Option<SyntaxNode>> {
        let read = self.scope(scope);
        let Some(declared) = read.types.get(name) else {
            return Some(None);
        };
        // An import of the name beside the `mod`: one of them is compiled
        // out, and which is not read.
        let [ast::Item::Module(module)] = declared.as_slice() else {
            return None;
        };
        if read.imports.contains_key(name) || !is_plain_module(module) {
            return None;
        }
        Some(Some(module.item_list()?.syntax().clone()))
    }

    /// The module a path's first plain segment names: a `mod` of an enclosing
    /// block or of the test's module, or of the file when the module reads
    /// the file's names through its one glob `use super::*;`.
    fn first_module(&self, name: &str, from: &SyntaxNode, home: &SyntaxNode) -> Option<SyntaxNode> {
        for block in from
            .ancestors()
            .take_while(|node| node != home)
            .filter(|node| ast::StmtList::can_cast(node.kind()))
        {
            if let Some(module) = self.child_module(&block, name)? {
                return Some(module);
            }
            if self.scope(&block).imports.contains_key(name) {
                return None;
            }
        }
        if let Some(module) = self.child_module(home, name)? {
            return Some(module);
        }
        let read = self.scope(home);
        let [glob] = read.globs.as_slice() else {
            return None;
        };
        if read.imports.contains_key(name)
            || glob.path != ["super"]
            || !glob.item.attrs().all(|attr| is_plain_attribute(&attr))
        {
            return None;
        }
        let items = ast::ItemList::cast(home.clone())?;
        let module = ast::Module::cast(home.parent()?)?;
        let adds_no_item = *self
            .closed
            .borrow_mut()
            .entry(home.clone())
            .or_insert_with(|| module_adds_no_item(&module, &items));
        if !adds_no_item {
            return None;
        }
        let file = parent_module(home)?;
        if self.scope(&file).imports.contains_key(name) {
            return None;
        }
        self.child_module(&file, name)?
    }
}

impl Scope {
    fn read(node: &SyntaxNode) -> Self {
        let mut scope = Self::default();
        for item in node.children().filter_map(ast::Item::cast) {
            let (value, ty) = match &item {
                ast::Item::Const(item) => (item.name(), None),
                ast::Item::Static(item) => (item.name(), None),
                ast::Item::Fn(item) => (item.name(), None),
                ast::Item::Struct(item) => (item.name(), item.name()),
                ast::Item::Module(item) => (None, item.name()),
                ast::Item::Enum(item) => (None, item.name()),
                ast::Item::Union(item) => (None, item.name()),
                ast::Item::Trait(item) => (None, item.name()),
                ast::Item::TypeAlias(item) => (None, item.name()),
                _ => (None, None),
            };
            if let Some(name) = value {
                scope
                    .values
                    .entry(name.text().to_string())
                    .or_default()
                    .push(item.clone());
            }
            let ty = match &item {
                ast::Item::ExternCrate(item) => extern_crate_binding(item),
                _ => ty.map(|name| name.text().to_string()),
            };
            if let Some(name) = ty {
                scope.types.entry(name).or_default().push(item.clone());
            }
            if let ast::Item::Use(item) = &item
                && let Some(tree) = item.use_tree()
            {
                scope.import(&tree, &[], item);
            }
        }
        scope
    }

    fn import(&mut self, tree: &ast::UseTree, prefix: &[String], item: &ast::Use) {
        let mut path = prefix.to_vec();
        if let Some(own) = tree.path() {
            path.extend(
                own.segments()
                    .map(|segment| segment.syntax().text().to_string().trim().to_string()),
            );
        }
        if let Some(list) = tree.use_tree_list() {
            for child in list.use_trees() {
                self.import(&child, &path, item);
            }
            return;
        }
        let glob = tree.star_token().is_some();
        if !glob && path.last().is_some_and(|last| last == "self") {
            path.pop();
        }
        let binds = match tree.rename() {
            Some(rename) => rename.name().map(|name| name.text().to_string()),
            None => path.last().cloned(),
        };
        let import = Import {
            path,
            item: item.clone(),
        };
        if glob {
            self.globs.push(import);
        } else if let Some(name) = binds {
            self.imports.entry(name).or_default().push(import);
        }
    }
}

/// The name `extern crate` binds: its alias, or else the crate's own name.
/// `as _` binds none.
fn extern_crate_binding(item: &ast::ExternCrate) -> Option<String> {
    match item.rename() {
        Some(rename) => rename.name().map(|name| name.text().to_string()),
        None => item.name_ref().map(|name| name.syntax().text().to_string()),
    }
}

impl Function {
    fn read(function: &ast::Fn) -> Self {
        Self::reads_of(function).map_or_else(Self::default, |reads| Self {
            reads,
            values: RefCell::default(),
        })
    }

    fn reads_of(function: &ast::Fn) -> Option<HashMap<String, Option<Vec<SyntaxNode>>>> {
        let home = function.syntax().parent()?;
        if !is_read_home(&home) {
            return None;
        }
        let body = function.body()?;
        // The test's own attributes may name its harness; only a condition
        // among them matters. Inside, every attribute must be a plain one.
        if function.attrs().any(|attr| is_condition(&attr))
            || body
                .syntax()
                .descendants()
                .filter_map(ast::Attr::cast)
                .any(|attr| !is_plain_attribute(&attr))
        {
            return None;
        }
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
        let mut reads: HashMap<String, Option<Vec<SyntaxNode>>> = HashMap::new();
        let mut macros = HashMap::new();
        let tokens = function
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::IDENT);
        for token in tokens {
            let parent = token.parent()?;
            if parent
                .ancestors()
                .any(|node| ast::Use::can_cast(node.kind()))
            {
                continue;
            }
            let declares = ast::Name::can_cast(parent.kind());
            // A `const` declares the name; a pattern or another item takes it.
            if declares
                && parent
                    .parent()
                    .is_some_and(|node| ast::Const::can_cast(node.kind()))
            {
                continue;
            }
            let entry = reads
                .entry(token.text().to_string())
                .or_insert_with(|| Some(Vec::new()));
            let Some(found) = entry else {
                continue;
            };
            if declares || found.len() >= LIMIT || !is_bare_read(&token, body.syntax(), &mut macros)
            {
                *entry = None;
            } else {
                found.push(parent);
            }
        }
        Some(reads)
    }
}

/// Whether `token` stands alone as a value inside `body`: no part of a path,
/// field or ascription, and in no macro input that could bind it. `macros`
/// keeps the answer for each macro call, which many reads share.
fn is_bare_read(
    token: &SyntaxToken,
    body: &SyntaxNode,
    macros: &mut HashMap<SyntaxNode, bool>,
) -> bool {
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
    for node in parent.ancestors() {
        if node == *body {
            return true;
        }
        // A `mod` written inside the `fn` does not see the blocks around it.
        if ast::Module::can_cast(node.kind()) {
            return false;
        }
        if let Some(call) = ast::MacroCall::cast(node.clone())
            && !*macros.entry(node).or_insert_with(|| cannot_bind(&call))
        {
            return false;
        }
    }
    false
}

/// Whether the input of `call` can introduce no binding: not `matches!`, and
/// no block or closure in it.
fn cannot_bind(call: &ast::MacroCall) -> bool {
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
}

/// The attribute's text without whitespace.
fn compact(attr: &ast::Attr) -> String {
    attr.syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

/// A `cfg` other than `cfg(test)`, or any `cfg_attr`.
fn is_condition(attr: &ast::Attr) -> bool {
    let text = compact(attr);
    let inner = text.trim_start_matches(['#', '!', '[']);
    inner.starts_with("cfg_attr(") || (inner.starts_with("cfg(") && inner != "cfg(test)]")
}

/// An attribute that cannot change which item a name means: an inner one only
/// as documentation, an outer one the compiler reads itself and that sets no
/// condition but `test`.
fn is_plain_attribute(attr: &ast::Attr) -> bool {
    let text = compact(attr);
    if text.starts_with("#![") {
        return text.starts_with("#![doc");
    }
    is_inert_attribute(attr) && !is_condition(attr)
}

fn is_plain_module(module: &ast::Module) -> bool {
    module.attrs().all(|attr| is_plain_attribute(&attr))
        && module.item_list().is_some_and(|items| {
            items
                .syntax()
                .children()
                .filter_map(ast::Attr::cast)
                .all(|attr| is_plain_attribute(&attr))
        })
}

/// The file, or an unconditional `mod` that is a direct item of it. A file's
/// lint and language attributes are fine; a condition on it is not.
fn is_read_home(node: &SyntaxNode) -> bool {
    let unconditional = |file: &SyntaxNode| {
        ast::SourceFile::can_cast(file.kind())
            && !file
                .children()
                .filter_map(ast::Attr::cast)
                .any(|attr| is_condition(&attr))
    };
    if !ast::ItemList::can_cast(node.kind()) {
        return unconditional(node);
    }
    node.parent()
        .and_then(ast::Module::cast)
        .is_some_and(|module| {
            is_plain_module(&module) && module.syntax().parent().is_some_and(|p| unconditional(&p))
        })
}

fn parent_module(module: &SyntaxNode) -> Option<SyntaxNode> {
    module
        .parent()
        .and_then(ast::Module::cast)?
        .syntax()
        .parent()
}
