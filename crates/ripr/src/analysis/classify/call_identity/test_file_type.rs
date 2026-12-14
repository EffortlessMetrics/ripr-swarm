//! Whether a test's qualified call `Type::name(..)` runs a type its own file
//! declares rather than the changed crate type (#19619).
//!
//! A test file may declare a type of the owner's type name (`mod other { pub
//! struct C; impl C { pub fn check(..) } }`) and bring it into the test's
//! scope (`use other::C;`). Its call `C::check(..)` then runs the test-file
//! type, so it is no evidence about the crate's `C::check`. The reading is
//! lexical and withhold-only, mirroring the free-function rival readings in
//! the parent module (RIPR-SPEC-0197):
//!
//! - every spelled call of the owner's name in the test is `Type::name(..)`
//!   with the owner's bare type name as the whole qualifier (a method call, a
//!   bare call, a longer path or an unreadable qualifier leaves the credit);
//! - at each call, the innermost scope that binds the type name settles it:
//!   the blocks around the call, then the enclosing module. A declaration
//!   (`struct`, `enum`, `union`, `trait`, or a `type` alias that reads to
//!   one), an explicit `use` that reads to one, or, when the scope binds the
//!   name no other way, a glob of an inline module of the file that declares
//!   it, binds the test-file type. An explicit binding beats a glob, and a
//!   declaration beats both;
//! - anything else keeps the credit: a path that leaves the file, an
//!   out-of-line module, a renaming import, a second binding of the name, a
//!   glob the reader cannot read, an attribute other than a plain inert one
//!   on a binding item or on a module it passes through, a macro definition
//!   or item-position macro in the file, an `include!`, or a `#[path]`.

use super::{
    call_site_offsets, has_path_attribute, integration_test_root, source_may_splice_items,
};
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextSize,
    ast::{self, HasName, HasVisibility},
};

/// How many aliases and imports one resolution follows.
const MAX_DEPTH: usize = 6;

/// Attributes that cannot remove, rename or replace the item they mark.
const INERT_ATTRIBUTES: [&str; 11] = [
    "derive",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "doc",
    "repr",
    "must_use",
    "non_exhaustive",
    "deprecated",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reading {
    /// The name is a type the test's own file declares.
    TestFile,
    /// Anything else, or not settled.
    Elsewhere,
}

struct Context {
    root: SyntaxNode,
    /// `crate::` names this file's root (an integration-test crate root).
    crate_is_file_root: bool,
}

/// One use leaf: the path it imports and the name it binds.
struct Leaf {
    path: Vec<String>,
    glob: bool,
    renamed: bool,
}

/// What a scope binds in the type namespace for one name, plus its globs.
#[derive(Default)]
struct Binders {
    decls: Vec<SyntaxNode>,
    modules: Vec<SyntaxNode>,
    imports: Vec<Leaf>,
    other: usize,
    globs: Vec<Vec<String>>,
    unreadable: bool,
}

impl Binders {
    fn count(&self) -> usize {
        self.decls.len() + self.modules.len() + self.imports.len() + self.other
    }
}

/// Whether every call of `owner`'s name in `test` is `impl_type::name(..)`
/// and each such qualifier reads to a type the test's own file declares.
/// `true` withholds the owner; anything not read keeps the credit.
pub(in crate::analysis) fn qualified_calls_bind_test_file_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    impl_type: &str,
) -> bool {
    if test.file == owner.file
        || test.generated.is_some()
        || !test.body.contains(owner.name.as_str())
    {
        return false;
    }
    let type_name = impl_type.trim_start_matches("r#");
    let Some(facts) = index.files().get(&test.file) else {
        return false;
    };
    let source: &str = &facts.source;
    if !source.contains(type_name)
        || source_may_splice_items(source, true)
        || has_path_attribute(source)
    {
        return false;
    }
    let sites = call_site_offsets(&test.body, &owner.name, true);
    if sites.is_empty()
        || sites.iter().any(|(qualifier, is_method, _)| {
            *is_method
                || !qualifier.as_deref().is_some_and(|segments| {
                    matches!(segments, [only] if only.trim_start_matches("r#") == type_name)
                })
        })
    {
        return false;
    }
    let Some(snapshot) = index.source_syntax.get(index, &test.file) else {
        return false;
    };
    // The file must declare a type of the name somewhere for any call to read
    // to one; the masked copy is shared per snapshot.
    let masked =
        snapshot.masked_source(|| crate::analysis::extract::mask_comments_and_strings(source));
    if !declares_type_word(masked, type_name) {
        return false;
    }
    let Some(tree) = snapshot.tree() else {
        return false;
    };
    let test_name = test.name.trim_start_matches("r#");
    let mut functions = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|item| {
            item.name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == test_name)
                && item.fn_token().is_some_and(|token| {
                    (snapshot.line(item.syntax().text_range().start())
                        ..=snapshot.line(token.text_range().start()))
                        .contains(&test.start_line)
                })
        });
    let (Some(function), None) = (functions.next(), functions.next()) else {
        return false;
    };
    let text = function.syntax().text().to_string();
    let Some(body_at) = text.find(test.body.as_ref() as &str) else {
        return false;
    };
    let Some(base) = TextSize::try_from(body_at)
        .ok()
        .map(|at| function.syntax().text_range().start() + at)
    else {
        return false;
    };
    let context = Context {
        root: tree.syntax().clone(),
        crate_is_file_root: integration_test_root(index, &test.file),
    };
    sites.iter().all(|(_, _, offset)| {
        let Some(at) = TextSize::try_from(*offset).ok().map(|at| base + at) else {
            return false;
        };
        let Some(token) = tree.syntax().token_at_offset(at).right_biased() else {
            return false;
        };
        if token.text().trim_start_matches("r#") != owner.name {
            return false;
        }
        let chain = scope_chain(token.parent_ancestors());
        resolve_name(&context, &chain, type_name, 0) == Reading::TestFile
    })
}

/// Whether masked `text` holds `struct`, `enum`, `union`, `type` or `trait`
/// followed by `name` as a whole word.
fn declares_type_word(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let after = text.get(at + name.len()..).unwrap_or_default();
        if after.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_') {
            return false;
        }
        let before = text.get(..at).unwrap_or_default().trim_end();
        let word_start = before
            .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .map_or(0, |at| at + 1);
        matches!(
            before.get(word_start..),
            Some("struct" | "enum" | "union" | "type" | "trait")
        )
    })
}

/// The scopes around a position, innermost first, ending at the enclosing
/// module (an inline module's item list, or the file).
fn scope_chain(ancestors: impl Iterator<Item = SyntaxNode>) -> Vec<SyntaxNode> {
    let mut chain = Vec::new();
    for node in ancestors {
        if ast::StmtList::can_cast(node.kind()) {
            chain.push(node);
        } else if ast::ItemList::can_cast(node.kind()) || ast::SourceFile::can_cast(node.kind()) {
            chain.push(node);
            break;
        }
    }
    chain
}

fn items(scope: &SyntaxNode) -> impl Iterator<Item = ast::Item> {
    scope.children().filter_map(ast::Item::cast)
}

fn is_module_scope(node: &SyntaxNode) -> bool {
    ast::ItemList::can_cast(node.kind()) || ast::SourceFile::can_cast(node.kind())
}

/// An item's attributes are all plain inert ones.
fn attributes_are_inert(node: &SyntaxNode) -> bool {
    node.children().filter_map(ast::Attr::cast).all(|attr| {
        attr.simple_name()
            .is_some_and(|name| INERT_ATTRIBUTES.contains(&name.as_str()))
    })
}

fn path_segments(path: &ast::Path) -> Option<Vec<String>> {
    let mut segments = Vec::new();
    for (position, segment) in path.segments().enumerate() {
        // A leading `::`, a generic argument or a qualified self type is not
        // read.
        if segment.coloncolon_token().is_some() && position == 0 {
            return None;
        }
        let name = segment.name_ref()?;
        let text = segment.syntax().text().to_string();
        let text = text.trim();
        if text != &*name.text() {
            return None;
        }
        segments.push(name.text().trim_start_matches("r#").to_string());
    }
    (!segments.is_empty()).then_some(segments)
}

fn flatten_use(tree: &ast::UseTree, prefix: &[String], out: &mut Vec<Leaf>, unreadable: &mut bool) {
    let mut path = prefix.to_vec();
    if let Some(spelled) = tree.path() {
        match path_segments(&spelled) {
            Some(segments) => path.extend(segments),
            None => {
                *unreadable = true;
                return;
            }
        }
    } else if tree.coloncolon_token().is_some() {
        *unreadable = true;
        return;
    }
    if let Some(list) = tree.use_tree_list() {
        for inner in list.use_trees() {
            flatten_use(&inner, &path, out, unreadable);
        }
        return;
    }
    out.push(Leaf {
        path,
        glob: tree.star_token().is_some(),
        renamed: tree.rename().is_some(),
    });
}

/// The name a leaf binds, `None` for a glob or an underscore rename.
fn bound_name(leaf: &Leaf, tree_rename: Option<&str>) -> Option<String> {
    if leaf.glob {
        return None;
    }
    if let Some(name) = tree_rename {
        return Some(name.to_string());
    }
    let mut segments = leaf.path.iter().rev();
    let last = segments.next()?;
    if last == "self" {
        return segments.next().cloned();
    }
    Some(last.clone())
}

fn binders_in(scope: &SyntaxNode, name: &str) -> Binders {
    let mut found = Binders::default();
    for item in items(scope) {
        let node = item.syntax().clone();
        let spelled = |named: &dyn Fn() -> Option<ast::Name>| {
            named().is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
        };
        match &item {
            ast::Item::Struct(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Enum(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Union(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Trait(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::TypeAlias(it) if spelled(&|| it.name()) => found.decls.push(node),
            ast::Item::Module(it) if spelled(&|| it.name()) => found.modules.push(node),
            ast::Item::ExternCrate(it) => {
                let renamed = it.rename().and_then(|rename| rename.name());
                let bound = renamed
                    .map(|ident| ident.text().to_string())
                    .or_else(|| it.name_ref().map(|ident| ident.text().to_string()));
                if bound.is_some_and(|bound| bound.trim_start_matches("r#") == name) {
                    found.other += 1;
                }
            }
            ast::Item::Use(it) => {
                let Some(tree) = it.use_tree() else {
                    found.unreadable = true;
                    continue;
                };
                let mut leaves = Vec::new();
                let mut unreadable = false;
                flatten_use(&tree, &[], &mut leaves, &mut unreadable);
                if unreadable {
                    found.unreadable = true;
                    continue;
                }
                let mut binds_here = false;
                let mut leaf_renames = Vec::new();
                collect_renames(&tree, &mut leaf_renames);
                for (position, leaf) in leaves.into_iter().enumerate() {
                    if leaf.glob {
                        binds_here = true;
                        found.globs.push(leaf.path);
                        continue;
                    }
                    let rename = leaf_renames.get(position).and_then(Option::as_deref);
                    if bound_name(&leaf, rename).as_deref() == Some(name) {
                        binds_here = true;
                        found.imports.push(leaf);
                    }
                }
                if binds_here && !attributes_are_inert(it.syntax()) {
                    found.unreadable = true;
                }
            }
            _ => {}
        }
    }
    if found
        .decls
        .iter()
        .chain(&found.modules)
        .any(|node| !attributes_are_inert(node))
    {
        found.unreadable = true;
    }
    found
}

/// The rename each leaf of `tree` carries, in the order [`flatten_use`]
/// pushes the leaves.
fn collect_renames(tree: &ast::UseTree, out: &mut Vec<Option<String>>) {
    if let Some(list) = tree.use_tree_list() {
        for inner in list.use_trees() {
            collect_renames(&inner, out);
        }
        return;
    }
    out.push(
        tree.rename()
            .and_then(|rename| rename.name())
            .map(|ident| ident.text().trim_start_matches("r#").to_string()),
    );
}

/// The reading of the type name `name` in the innermost scope of `chain`
/// that binds it.
fn resolve_name(context: &Context, chain: &[SyntaxNode], name: &str, depth: usize) -> Reading {
    if depth > MAX_DEPTH {
        return Reading::Elsewhere;
    }
    for (at, scope) in chain.iter().enumerate() {
        let found = binders_in(scope, name);
        if found.unreadable {
            return Reading::Elsewhere;
        }
        match found.count() {
            0 if found.globs.is_empty() => continue,
            0 => {
                let rival = found.globs.iter().any(|glob| {
                    glob_declares_type(context, chain.get(at..).unwrap_or_default(), glob, name)
                });
                return if rival {
                    Reading::TestFile
                } else {
                    Reading::Elsewhere
                };
            }
            1 => {}
            _ => return Reading::Elsewhere,
        }
        if let Some(decl) = found.decls.first() {
            return classify_declaration(context, decl, depth);
        }
        if let Some(leaf) = found.imports.first() {
            if leaf.renamed {
                return Reading::Elsewhere;
            }
            return resolve_path(
                context,
                chain.get(at..).unwrap_or_default(),
                &leaf.path,
                depth + 1,
            );
        }
        return Reading::Elsewhere;
    }
    Reading::Elsewhere
}

/// A declaration node of a type-namespace item.
fn classify_declaration(context: &Context, decl: &SyntaxNode, depth: usize) -> Reading {
    if !attributes_are_inert(decl) {
        return Reading::Elsewhere;
    }
    let Some(item) = ast::Item::cast(decl.clone()) else {
        return Reading::Elsewhere;
    };
    match item {
        ast::Item::Struct(_) | ast::Item::Enum(_) | ast::Item::Union(_) | ast::Item::Trait(_) => {
            Reading::TestFile
        }
        ast::Item::TypeAlias(alias) => {
            if alias.syntax().children().any(|child| {
                ast::GenericParamList::can_cast(child.kind())
                    || ast::WhereClause::can_cast(child.kind())
            }) {
                return Reading::Elsewhere;
            }
            let Some(ast::Type::PathType(target)) = alias.ty() else {
                return Reading::Elsewhere;
            };
            let Some(segments) = target.path().and_then(|path| path_segments(&path)) else {
                return Reading::Elsewhere;
            };
            let chain = scope_chain(decl.ancestors().skip(1));
            resolve_path(context, &chain, &segments, depth + 1)
        }
        _ => Reading::Elsewhere,
    }
}

/// The reading of a spelled path from the scopes in `chain`.
fn resolve_path(context: &Context, chain: &[SyntaxNode], path: &[String], depth: usize) -> Reading {
    if depth > MAX_DEPTH {
        return Reading::Elsewhere;
    }
    let Some((last, module)) = path.split_last() else {
        return Reading::Elsewhere;
    };
    if module.is_empty() {
        if matches!(last.as_str(), "crate" | "self" | "super") {
            return Reading::Elsewhere;
        }
        return resolve_name(context, chain, last, depth);
    }
    let Some(scope) = resolve_module(context, chain, module) else {
        return Reading::Elsewhere;
    };
    declared_in(context, &scope, last, depth)
}

/// The reading of `name` as an item of module `scope` itself.
fn declared_in(context: &Context, scope: &SyntaxNode, name: &str, depth: usize) -> Reading {
    let found = binders_in(scope, name);
    match (found.unreadable, found.count(), found.decls.first()) {
        (false, 1, Some(decl)) => classify_declaration(context, decl, depth),
        _ => Reading::Elsewhere,
    }
}

/// The module scope a module path names from the scopes in `chain`: an
/// inline module, never a file-backed one.
fn resolve_module(context: &Context, chain: &[SyntaxNode], path: &[String]) -> Option<SyntaxNode> {
    let mut scope;
    let mut rest = path;
    match rest.first()?.as_str() {
        "crate" => {
            if !context.crate_is_file_root {
                return None;
            }
            scope = context.root.clone();
            rest = rest.get(1..)?;
        }
        "self" | "super" => {
            scope = chain.last()?.clone();
            while let Some(first) = rest.first() {
                match first.as_str() {
                    "self" => {}
                    "super" => scope = parent_module_scope(&scope)?,
                    _ => break,
                }
                rest = rest.get(1..)?;
            }
        }
        first => {
            scope = lexical_module(chain, first)?;
            rest = rest.get(1..)?;
        }
    }
    for segment in rest {
        scope = child_module(&scope, segment)?;
    }
    Some(scope)
}

fn parent_module_scope(scope: &SyntaxNode) -> Option<SyntaxNode> {
    scope.ancestors().skip(1).find(is_module_scope)
}

/// The inline module `name` that the innermost binding scope of `chain`
/// declares.
fn lexical_module(chain: &[SyntaxNode], name: &str) -> Option<SyntaxNode> {
    for scope in chain {
        let found = binders_in(scope, name);
        if found.unreadable {
            return None;
        }
        if found.count() == 0 {
            if found.globs.is_empty() {
                continue;
            }
            return None;
        }
        return module_item_scope(&found);
    }
    None
}

fn child_module(scope: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    let found = binders_in(scope, name);
    if found.unreadable {
        return None;
    }
    module_item_scope(&found)
}

/// The item list of the one module a scope binds a name to.
fn module_item_scope(found: &Binders) -> Option<SyntaxNode> {
    if found.count() != 1 {
        return None;
    }
    let module = ast::Module::cast(found.modules.first()?.clone())?;
    module.item_list().map(|list| list.syntax().clone())
}

/// Whether a glob of `path` from the scopes in `chain` imports a type `name`
/// that an inline module of the file declares: the module is read from the
/// file, and the declaration is visible to the glob (an ancestor module sees
/// every item; any other module only its `pub` ones).
fn glob_declares_type(
    context: &Context,
    chain: &[SyntaxNode],
    path: &[String],
    name: &str,
) -> bool {
    let Some(module) = resolve_module(context, chain, path) else {
        return false;
    };
    let found = binders_in(&module, name);
    if found.unreadable || found.count() != 1 {
        return false;
    }
    let Some(decl) = found.decls.first() else {
        return false;
    };
    let Some(importer) = chain.last() else {
        return false;
    };
    let sees_everything = importer.ancestors().any(|ancestor| ancestor == module);
    let visible = sees_everything
        || ast::Item::cast(decl.clone()).is_some_and(|item| match item {
            ast::Item::Struct(it) => it.visibility().is_some(),
            ast::Item::Enum(it) => it.visibility().is_some(),
            ast::Item::Union(it) => it.visibility().is_some(),
            ast::Item::Trait(it) => it.visibility().is_some(),
            _ => false,
        });
    visible && classify_declaration(context, decl, 0) == Reading::TestFile
}
