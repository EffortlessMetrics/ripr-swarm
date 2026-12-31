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

use std::collections::{HashMap, HashSet};

use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs, HasGenericParams, HasName},
};

use crate::analysis::facts::{RustIndex, skipped_sources};

/// Item macros that only declare tests, which no other test runs.
const TEST_ITEM_MACROS: &[&str] = &["proptest", "quickcheck"];

/// Attributes that run or register an item without any code naming it.
const UNNAMED_USE_ATTRS: &[&str] = &["ctor", "dtor", "distributed_slice"];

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
        for file in index.files().values() {
            graph.unreadable |= file.data().used_lexical_fallback;
            graph.read(&file.data().source);
        }
        // A generated or otherwise skipped file is still compiled. An index
        // with no recorded root (hand-built) has no disk to read.
        if let Some(root) = index.workspace_root.as_deref() {
            match skipped_sources::shared(index, root) {
                Some(sources) => sources.iter().for_each(|source| graph.read(source)),
                None => graph.unreadable = true,
            }
        }
        graph
    }

    fn read(&mut self, source: &str) {
        let parse = SourceFile::parse(source, Edition::CURRENT);
        self.unreadable |= !parse.errors().is_empty();
        for node in parse.tree().syntax().descendants() {
            self.add(node);
        }
    }

    fn add(&mut self, node: SyntaxNode) {
        let mut item = Item::default();
        let mut extra = HashSet::new();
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
                item.keys
                    .extend(name_of(ast::TypeAlias::cast(node.clone())));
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
                for param in imp
                    .generic_param_list()
                    .into_iter()
                    .flat_map(|list| list.generic_params())
                {
                    if let ast::GenericParam::TypeParam(param) = param
                        && let Some(name) = param.name()
                    {
                        keys.remove(&bare(name.text()));
                    }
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
                    Some("include") => self.unreadable = true,
                    Some(name) if TEST_ITEM_MACROS.contains(&name) => return,
                    _ => item.unnamed_use = true,
                }
            }
            SyntaxKind::USE => {
                // Only a rename writes a new name for an existing item.
                item.keys.extend(
                    node.descendants()
                        .filter_map(ast::Rename::cast)
                        .filter_map(|rename| rename.name())
                        .map(|n| bare(n.text())),
                );
                if item.keys.is_empty() {
                    return;
                }
            }
            _ => return,
        }
        if let Some(owner) = ast::AnyHasAttrs::cast(node.clone()) {
            for attr in owner.attrs() {
                for word in identifiers(attr.syntax()) {
                    // A workspace proc macro expands to code never seen here.
                    self.unreadable |= word.starts_with("proc_macro");
                    item.unnamed_use |= UNNAMED_USE_ATTRS.contains(&word.as_str());
                }
            }
        }
        let position = self.items.len();
        extra.extend(identifiers(&node));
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
                .any(|word| self.names.contains(word))
    }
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

/// The identifiers and string words under `node`, comments aside.
fn identifiers(node: &SyntaxNode) -> HashSet<String> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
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
