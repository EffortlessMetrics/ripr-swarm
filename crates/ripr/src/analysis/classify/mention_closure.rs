//! Which names lead to a function by mention (#12256).
//!
//! A call graph misses a function passed by value (`map(read_word)`), held in
//! a `static` or a struct field, or run by an implicit trait impl (`Drop`,
//! `Add`, `Display`). Each of those still writes a name. So the reading here
//! is over identifiers: an item that writes a marked name is marked, and so
//! is every name that brings the item into use. A test whose body writes no
//! marked name cannot run the owner.
//!
//! The reading errs towards "may run": names are bare (`r#x` is `x`), comments
//! aside every identifier and string word counts, sources discovery skips are
//! read too (#20863), and anything it cannot read (a parse error, `include!`,
//! a workspace proc macro) marks every test.
//!
//! Two ways of writing a name need more than the word itself. A type alias or
//! a `use .. as` rename is the same type under either name, so a marked alias
//! marks its target. And an attribute, `use`, item macro or `mod` declaration
//! can name a module or type that holds a marked item without naming the item
//! (`#[serde(with = "codec")]`); [`QUALIFIER`] keys carry that.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs, HasGenericParams, HasName},
};

use crate::analysis::facts::{RustIndex, skipped_sources};

/// Item macros that only declare tests, which no other test runs.
const TEST_ITEM_MACROS: &[&str] = &["proptest", "quickcheck"];

/// Attributes that run, register or export an item without any code naming
/// it. Only words outside string literals count: a `reason = ".."` is prose.
const UNNAMED_USE_ATTRS: &[&str] = &[
    "alloc_error_handler",
    "ctor",
    "distributed_slice",
    "dtor",
    "export_name",
    "global_allocator",
    "link_section",
    "linkage",
    "no_mangle",
    "panic_handler",
    "typetag",
    "used",
];

/// Prefix of a name written as something that may hold the item used: `::m`
/// for a module or type `m` around a marked item. No identifier holds a `:`.
const QUALIFIER: &str = "::";

/// The holder of every item in a skipped source, which a string can name by
/// a path this reading does not follow.
const ANY_QUALIFIER: &str = "::*";

/// One item of the workspace: the names that bring it into use, or none when
/// it is in use without being named (an item macro, a blanket impl).
#[derive(Default)]
struct Item {
    keys: Vec<String>,
    unnamed_use: bool,
}

/// Every item of the workspace, by the identifiers it writes.
#[derive(Default)]
pub(super) struct MentionGraph {
    items: Vec<Item>,
    writers: HashMap<String, Vec<usize>>,
    /// Alias or rename to the names it stands for.
    stands_for: HashMap<String, HashSet<String>>,
    /// Some source cannot be read, so any test may run anything.
    unreadable: bool,
}

/// The names that lead to one owner.
pub(super) struct OwnerMentions {
    names: HashSet<String>,
    every_test: bool,
}

impl MentionGraph {
    pub(super) fn build(index: &RustIndex) -> Self {
        let mut graph = Self::default();
        for (path, file) in index.files().iter() {
            graph.unreadable |= file.data().used_lexical_fallback;
            graph.read(&file.data().source, &file_qualifiers(path));
        }
        // A generated or otherwise skipped file is still compiled. An index
        // with no recorded root (hand-built) has no disk to read.
        if let Some(root) = index.workspace_root.as_deref() {
            match skipped_sources::shared(index, root) {
                // Held by every name it was read under, and by `::*`.
                Some(sources) => sources.iter().for_each(|source| {
                    let mut holders: Vec<String> = source
                        .paths
                        .iter()
                        .flat_map(|path| file_qualifiers(path))
                        .collect();
                    holders.push(ANY_QUALIFIER.to_string());
                    graph.read(&source.text, &holders);
                }),
                None => graph.unreadable = true,
            }
        }
        graph
    }

    /// Reads one file, whose items are all held by `file_holders`.
    fn read(&mut self, source: &str, file_holders: &[String]) {
        let parse = SourceFile::parse(source, Edition::CURRENT);
        // The text check spares collecting every token of a file that cannot
        // hold `include!`.
        self.unreadable |= !parse.errors().is_empty()
            || (source.contains("include") && splices_a_file(parse.tree().syntax()));
        for node in parse.tree().syntax().descendants() {
            self.add(node, file_holders);
        }
    }

    /// `to` names what `from` names, for each `from` written as an alias.
    fn alias(&mut self, from: String, to: impl IntoIterator<Item = String>) {
        self.stands_for.entry(from).or_default().extend(to);
    }

    fn add(&mut self, node: SyntaxNode, file_holders: &[String]) {
        let mut item = Item::default();
        let mut extra = HashSet::new();
        // Whether every word of this item may name a holder of what it uses.
        let mut names_holders = false;
        match node.kind() {
            SyntaxKind::FN => {
                item.keys.extend(name_of(ast::Fn::cast(node.clone())));
                // `Self` in an associated function stands for the impl type.
                if let Some(self_ty) = node
                    .parent()
                    .and_then(|list| list.parent())
                    .and_then(ast::Impl::cast)
                    .and_then(|imp| imp.self_ty())
                {
                    extra = identifiers(self_ty.syntax());
                }
            }
            SyntaxKind::STATIC => item.keys.extend(name_of(ast::Static::cast(node.clone()))),
            SyntaxKind::CONST => item.keys.extend(name_of(ast::Const::cast(node.clone()))),
            SyntaxKind::TYPE_ALIAS => {
                let Some(alias) = ast::TypeAlias::cast(node.clone()) else {
                    return;
                };
                if let Some(name) = alias.name().map(|n| bare(n.text())) {
                    if let Some(target) = alias.ty() {
                        let mut targets = type_names(target.syntax());
                        for param in type_parameters(&alias) {
                            targets.remove(&param);
                        }
                        // So a marked `::Target` marks the alias too: an
                        // attribute can name the alias for its items.
                        extra.extend(targets.iter().map(|target| qualified(target)));
                        self.alias(name.clone(), targets);
                    }
                    item.keys.push(name);
                }
            }
            SyntaxKind::MODULE => {
                // An inline module holds its items; a `mod x;` can mount a
                // file of another name (`#[path]`).
                let Some(module) = ast::Module::cast(node.clone()) else {
                    return;
                };
                if module.item_list().is_some() {
                    return;
                }
                let Some(name) = module.name() else {
                    return;
                };
                item.keys.push(qualified(&bare(name.text())));
                names_holders = true;
            }
            SyntaxKind::STRUCT => item.keys.extend(name_of(ast::Struct::cast(node.clone()))),
            SyntaxKind::UNION => item.keys.extend(name_of(ast::Union::cast(node.clone()))),
            SyntaxKind::TRAIT => item.keys.extend(name_of(ast::Trait::cast(node.clone()))),
            SyntaxKind::MACRO_RULES => {
                item.keys
                    .extend(name_of(ast::MacroRules::cast(node.clone())));
            }
            SyntaxKind::MACRO_DEF => item.keys.extend(name_of(ast::MacroDef::cast(node.clone()))),
            SyntaxKind::ENUM => {
                let Some(declared) = ast::Enum::cast(node.clone()) else {
                    return;
                };
                item.keys.extend(declared.name().map(|n| bare(n.text())));
                item.keys.extend(
                    declared
                        .variant_list()
                        .into_iter()
                        .flat_map(|list| list.variants())
                        .filter_map(|variant| variant.name())
                        .map(|n| bare(n.text())),
                );
            }
            SyntaxKind::IMPL => {
                let Some(imp) = ast::Impl::cast(node.clone()) else {
                    return;
                };
                // Inherent items are only used by name; each `fn` is read on
                // its own. A trait impl can run with no method named.
                let (Some(trait_ty), Some(self_ty)) = (imp.trait_(), imp.self_ty()) else {
                    return;
                };
                let mut keys = identifiers(self_ty.syntax());
                let trait_name = match &trait_ty {
                    ast::Type::PathType(path) => path
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .map(|name| bare(name.text())),
                    _ => None,
                };
                keys.extend(
                    identifiers(trait_ty.syntax())
                        .into_iter()
                        .filter(|name| Some(name) != trait_name.as_ref()),
                );
                for param in type_parameters(&imp) {
                    keys.remove(&param);
                }
                item.unnamed_use = keys.is_empty();
                item.keys.extend(keys);
            }
            SyntaxKind::MACRO_CALL => {
                if !node.parent().is_some_and(|parent| {
                    matches!(
                        parent.kind(),
                        SyntaxKind::SOURCE_FILE
                            | SyntaxKind::ITEM_LIST
                            | SyntaxKind::ASSOC_ITEM_LIST
                            | SyntaxKind::MACRO_ITEMS
                    )
                }) {
                    return;
                }
                let name = ast::MacroCall::cast(node.clone())
                    .and_then(|call| call.path())
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .map(|name| bare(name.text()));
                match name.as_deref() {
                    Some(name) if TEST_ITEM_MACROS.contains(&name) => return,
                    _ => item.unnamed_use = true,
                }
                names_holders = true;
            }
            SyntaxKind::USE => {
                // A rename writes a new name for an existing item, and any
                // `use` can bring one into the module it stands in.
                for rename in node.descendants().filter_map(ast::Rename::cast) {
                    let Some(name) = rename.name().map(|n| bare(n.text())) else {
                        continue;
                    };
                    if let Some(target) = renamed(&rename) {
                        self.alias(name.clone(), [target]);
                    }
                    item.keys.push(qualified(&name));
                    item.keys.push(name);
                }
                names_holders = true;
            }
            _ => return,
        }
        if let Some(owner) = ast::AnyHasAttrs::cast(node.clone()) {
            for attr in owner.attrs() {
                // A workspace proc macro expands to code never seen here.
                self.unreadable |= identifiers(attr.syntax())
                    .iter()
                    .any(|word| word.starts_with("proc_macro"));
                item.unnamed_use |= code_identifiers(attr.syntax())
                    .iter()
                    .any(|word| UNNAMED_USE_ATTRS.contains(&word.as_str()));
            }
        }
        // A `use` stands in its modules; anything else that can be named is
        // held by its modules, its `impl` type or its trait.
        item.keys.extend(holders(&node));
        item.keys
            .extend(file_holders.iter().map(|holder| holder.to_string()));
        let position = self.items.len();
        extra.extend(identifiers(&node));
        if names_holders {
            let held: Vec<_> = extra.iter().map(|word| qualified(word)).collect();
            extra.extend(held);
        }
        extra.extend(attribute_holders(&node));
        for word in extra {
            self.writers.entry(word).or_default().push(position);
        }
        self.items.push(item);
    }

    /// The names that lead to `owner` by any chain of mentions.
    pub(super) fn leading_to(&self, owner: &str) -> OwnerMentions {
        let mut names = HashSet::from([bare(owner)]);
        let mut pending = vec![bare(owner)];
        let mut marked = vec![false; self.items.len()];
        let mut every_test = self.unreadable;
        while let Some(name) = pending.pop() {
            for target in self.stands_for.get(&name).into_iter().flatten() {
                if names.insert(target.clone()) {
                    pending.push(target.clone());
                }
            }
            for &position in self.writers.get(&name).into_iter().flatten() {
                if std::mem::replace(&mut marked[position], true) {
                    continue;
                }
                let item = &self.items[position];
                every_test |= item.unnamed_use;
                for key in &item.keys {
                    if names.insert(key.clone()) {
                        pending.push(key.clone());
                    }
                }
            }
        }
        OwnerMentions { names, every_test }
    }
}

impl OwnerMentions {
    /// Whether a test with this body may run the owner.
    pub(super) fn may_run(&self, test_body: &str) -> bool {
        if self.every_test {
            return true;
        }
        let parse = SourceFile::parse(test_body, Edition::CURRENT);
        !parse.errors().is_empty()
            || identifiers(parse.tree().syntax())
                .iter()
                .chain(&attribute_holders(parse.tree().syntax()))
                .any(|word| self.names.contains(word))
    }
}

/// Whether `include!` is written anywhere under `node`: as an item, inside
/// an expression or in a macro's token tree (where it parses as no macro
/// call), or renamed by a `use`. It splices in a file this reading may not
/// hold. `include_str!` and `include_bytes!` bring data, not code.
fn splices_a_file(node: &SyntaxNode) -> bool {
    let words: Vec<String> = node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| bare(token.text()))
        .collect();
    words.iter().enumerate().any(|(position, word)| {
        let next = |ahead: usize| words.get(position + ahead).map(String::as_str);
        word == "include"
            && (next(1) == Some("as")
                || (next(1) == Some("!") && matches!(next(2), Some("(" | "[" | "{"))))
    })
}

/// A name as [`identifiers`] splits it out of a token: a raw identifier is
/// written without its `r#`.
fn bare(name: &str) -> String {
    name.strip_prefix("r#").unwrap_or(name).to_string()
}

fn name_of(item: Option<impl HasName>) -> Option<String> {
    item.and_then(|item| item.name())
        .map(|name| bare(name.text()))
}

fn qualified(name: &str) -> String {
    format!("{QUALIFIER}{name}")
}

/// The module names a file's path gives it, over-read: every directory and the
/// file stem, so `codec.rs` and `codec/mod.rs` both read as `codec`.
fn file_qualifiers(path: &Path) -> Vec<String> {
    path.with_extension("")
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .map(|part| qualified(&part.replace('-', "_")))
        .collect()
}

/// The inline modules, `impl` types and traits around `node`.
fn holders(node: &SyntaxNode) -> HashSet<String> {
    let mut holders = HashSet::new();
    for around in node.ancestors().skip(1) {
        if let Some(module) = ast::Module::cast(around.clone()) {
            holders.extend(module.name().map(|n| qualified(&bare(n.text()))));
        } else if let Some(declared) = ast::Trait::cast(around.clone()) {
            holders.extend(declared.name().map(|n| qualified(&bare(n.text()))));
        } else if let Some(self_ty) = ast::Impl::cast(around).and_then(|imp| imp.self_ty()) {
            holders.extend(type_names(self_ty.syntax()).iter().map(|n| qualified(n)));
        }
    }
    holders
}

/// The holders the attributes under `node` may name, fields' and variants'
/// included. A string can also name a file whose module name is not known.
fn attribute_holders(node: &SyntaxNode) -> HashSet<String> {
    let mut holders = HashSet::new();
    for attr in node.descendants().filter_map(ast::Attr::cast) {
        holders.extend(identifiers(attr.syntax()).iter().map(|n| qualified(n)));
        if attr
            .syntax()
            .descendants_with_tokens()
            .any(|element| element.kind() == SyntaxKind::STRING)
        {
            holders.insert(ANY_QUALIFIER.to_string());
        }
    }
    holders
}

/// The last segment of every path type under `node`: the types it is made of,
/// module paths aside.
fn type_names(node: &SyntaxNode) -> HashSet<String> {
    node.descendants()
        .filter_map(ast::PathType::cast)
        .filter_map(|ty| ty.path()?.segment()?.name_ref())
        .map(|name| bare(name.text()))
        .filter(|name| name != "Self")
        .collect()
}

fn type_parameters(item: &impl HasGenericParams) -> Vec<String> {
    item.generic_param_list()
        .into_iter()
        .flat_map(|list| list.generic_params())
        .filter_map(|param| match param {
            ast::GenericParam::TypeParam(param) => param.name(),
            _ => None,
        })
        .map(|name| bare(name.text()))
        .collect()
}

/// The name a rename gives another name to: `a::B as C` and
/// `a::B::{self as C}` both rename `B`.
fn renamed(rename: &ast::Rename) -> Option<String> {
    rename
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .filter_map(|tree| tree.path()?.segment()?.name_ref())
        .map(|name| bare(name.text()))
        .find(|name| name != "self")
}

/// The identifiers and string words under `node`, comments aside.
fn identifiers(node: &SyntaxNode) -> HashSet<String> {
    words(node, true)
}

/// The identifiers under `node`, string literals and comments aside.
fn code_identifiers(node: &SyntaxNode) -> HashSet<String> {
    words(node, false)
}

fn words(node: &SyntaxNode, strings: bool) -> HashSet<String> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .filter(|token| strings || token.kind() != SyntaxKind::STRING)
        .flat_map(|token| {
            token
                .text()
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|word| !word.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}
