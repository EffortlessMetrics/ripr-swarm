//! What the names that a run takes by their spelling mean in the workspace.
//!
//! A run reads the owner's file, and takes `Row`, `Duration` or `v.first()` for
//! the type or method of that file or of the standard library. Another file
//! may give the same name another meaning, by an import, by a trait with a
//! method for `Vec`, or by a second `impl` of the type. Where one may, the run
//! gives no answer.

use super::context::{Context, KNOWN_TYPES, redefines_a_known_name};
use super::imports::{Imports, Leaf, leaves};
use super::values::IntType;
use crate::analysis::RustIndex;
use crate::analysis::facts::{FunctionSummary, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::analysis::syntax::run_memo::{Product, memoize};
use ra_ap_syntax::ast::{self, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind, SyntaxToken};
use std::collections::BTreeSet;
use std::rc::Rc;

/// The names of the standard library that a file has to import.
const IMPORTED: [&str; 6] = ["Arc", "Cow", "Duration", "Ordering", "Rc", "cmp"];

/// What the items of the workspace say of those names.
#[derive(Default)]
pub(super) struct Names {
    /// The types of the owner's file whose name may mean another type, or
    /// that run code of their own when they are dropped or dereferenced.
    foreign: BTreeSet<String>,
    /// The functions that another file gives a type of the owner's file.
    elsewhere: BTreeSet<(String, String)>,
    /// The methods that a trait of the workspace gives a type of the library.
    hidden: BTreeSet<String>,
    /// The types behind the aliases of other files.
    aliased: String,
}

impl Names {
    pub(super) fn is_foreign(&self, ty: &str) -> bool {
        self.foreign.contains(ty)
    }

    /// Whether another file declares `ty::name`.
    pub(super) fn is_elsewhere(&self, ty: &str, name: &str) -> bool {
        let mut elsewhere = self.elsewhere.iter();
        elsewhere.any(|(held, function)| held == ty && function == name)
    }

    /// The types whose `name` another file declares.
    pub(super) fn holders<'n>(&'n self, name: &'n str) -> impl Iterator<Item = &'n str> {
        let elsewhere = self.elsewhere.iter();
        elsewhere.filter_map(move |(ty, function)| (function == name).then_some(ty.as_str()))
    }

    pub(super) fn is_hidden(&self, method: &str) -> bool {
        self.hidden.contains(method)
    }

    pub(super) fn aliased(&self) -> &str {
        &self.aliased
    }

    /// `None` when a file is not read, or may give a name of the standard
    /// library another meaning.
    pub(super) fn of(
        owner: &FunctionSummary,
        context: &Context<'_>,
        tests: &[&&TestSummary],
        index: &RustIndex,
    ) -> Option<Self> {
        let mut files = Vec::new();
        for (path, file) in index.files().iter() {
            files.push((path, Items::of(&file.data().source)?));
        }
        let own = &files.iter().find(|(path, _)| **path == owner.file)?.1;
        let mut read = vec![(own, Spelled::of(context.source())?)];
        for (path, items) in &files {
            if **path != owner.file && tests.iter().any(|test| test.file == **path) {
                let source = &index.files().get(*path)?.data().source;
                let tree = parse_clean_source_file_memoized(source)?.tree();
                if redefines_a_known_name(&tree) {
                    return None;
                }
                read.push((items, Spelled::of(source)?));
            }
        }
        if (read.iter()).any(|(items, spelled)| spelled.may_glob_a_known_name(items, &files)) {
            return None;
        }
        let modules = || files.iter().flat_map(|(_, items)| &items.modules);
        let mut names = Self::default();
        for ty in &own.types {
            let others = files.iter().filter(|(path, _)| **path != owner.file);
            let homonym = others.clone().any(|(_, items)| items.types.contains(ty));
            // A block beside another type of the name is that one's.
            for (_, items) in others.filter(|(_, items)| !items.types.contains(ty)) {
                let blocks = items.blocks.iter().filter(|block| block.is_of(ty));
                let functions = blocks.flat_map(|block| &block.functions);
                names
                    .elsewhere
                    .extend(functions.map(|function| (ty.clone(), function.clone())));
            }
            let dropped = files.iter().any(|(_, items)| {
                let mut blocks = items.blocks.iter();
                blocks.any(|block| {
                    block.is_of(ty) && matches!(block.held.as_deref(), Some("Deref" | "Drop"))
                })
            });
            let is_a_module = |name: &String| modules().any(|module| module == name);
            let (own, spelled) = read.first()?;
            let in_its_file = own.leaves.iter().all(|leaf| {
                leaf.name.as_ref() != Some(ty)
                    || leaf.path.split_last().is_some_and(|(last, before)| {
                        last == ty && leads_to_the_file(before, homonym, is_a_module)
                    })
            }) && spelled.chains.iter().all(|chain| {
                (chain.iter().position(|part| part == ty))
                    .and_then(|at| chain.get(..at))
                    .is_none_or(|before| {
                        before.is_empty() || leads_to_the_file(before, homonym, is_a_module)
                    })
            });
            let in_the_tests = tests.iter().all(|test| {
                test.file == owner.file
                    || !test.body.contains(ty.as_str())
                    || Imports::of(test, owner, context, index).is_some_and(|imports| {
                        let file = files.iter().find(|(path, _)| **path == test.file);
                        file.is_some_and(|(_, items)| {
                            means_the_type(ty, homonym, test, items, &imports, index, is_a_module)
                        })
                    })
            });
            if dropped || !in_its_file || !in_the_tests {
                names.foreign.insert(ty.clone());
            }
        }
        for (_, items) in &files {
            for held in &items.traits {
                let in_scope = read.iter().any(|(items, spelled)| {
                    spelled.words.contains(&held.name) || items.leaves.iter().any(is_a_far_glob)
                });
                if in_scope && reaches_a_library_type(&held.name, &files) {
                    names.hidden.extend(held.functions.iter().cloned());
                }
            }
        }
        // An alias may stand for another one.
        let mut words: BTreeSet<String> = read
            .iter()
            .flat_map(|(_, spelled)| spelled.words.iter().cloned())
            .collect();
        for _ in 0..3 {
            for (name, ty) in files.iter().flat_map(|(_, items)| &items.aliases) {
                if words.contains(name) && !names.aliased.contains(ty.as_str()) {
                    names.aliased.push_str(ty);
                    names.aliased.push(' ');
                    words.extend(ty.split(|part: char| !is_in_a_name(part)).map(String::from));
                }
            }
        }
        Some(names)
    }
}

/// Whether what stands in front of the name of a type can only lead to the
/// one of the owner's file; when no other type has the name, any module of
/// the workspace does.
fn leads_to_the_file(
    before: &[String],
    homonym: bool,
    is_a_module: impl Fn(&String) -> bool,
) -> bool {
    if homonym {
        return before.iter().all(|part| part == "super" || part == "self");
    }
    before.first().is_some_and(|first| {
        matches!(first.as_str(), "crate" | "self" | "super") || is_a_module(first)
    })
}

/// Whether `ty`, in a test of another file, is the type of the owner's file.
fn means_the_type(
    ty: &str,
    homonym: bool,
    test: &TestSummary,
    items: &Items,
    imports: &Imports<'_>,
    index: &RustIndex,
    is_a_module: impl Fn(&String) -> bool,
) -> bool {
    let known = |before: &[String]| {
        before
            .first()
            .is_some_and(|first| imports.names_the_library(first))
            || leads_to_the_file(before, false, &is_a_module)
    };
    let Some(spelled) = Spelled::of(&test.body) else {
        return false;
    };
    let mut before = spelled.chains.iter().filter_map(|chain| {
        let at = chain.iter().position(|part| part == ty)?;
        chain.get(..at).filter(|before| !before.is_empty())
    });
    if homonym {
        let file = index.files().get(&test.file).map(|file| file.data());
        return before.next().is_none()
            && file.is_some_and(|file| {
                imports.leads_to_a_type(ty, &file.source, (&test.name, &test.body))
            });
    }
    before.all(known)
        && items.leaves.iter().chain(&spelled.leaves).all(|leaf| {
            leaf.name.as_deref() != Some(ty)
                || (leaf.path.split_last())
                    .is_some_and(|(last, before)| last == ty && known(before))
        })
}

/// Whether some type outside the workspace has the trait `name`: one with an
/// `impl` for it, for every type, or in a macro.
fn reaches_a_library_type<K>(name: &str, files: &[(K, Rc<Items>)]) -> bool {
    let declared = |ty: &String| files.iter().any(|(_, items)| items.types.contains(ty));
    files.iter().any(|(_, items)| {
        items.in_macros.contains(name)
            || items.blocks.iter().any(|block| {
                block.held.as_deref() == Some(name) && !block.of.as_ref().is_some_and(declared)
            })
    })
}

/// A glob import that may bring in names of another file.
fn is_a_far_glob(leaf: &Leaf) -> bool {
    let library = |first: &String| matches!(first.as_str(), "std" | "core" | "alloc");
    leaf.name.is_none()
        && !leaf.path.first().is_some_and(library)
        && !leaf
            .path
            .iter()
            .all(|part| part == "super" || part == "self")
}

struct Trait {
    name: String,
    functions: Vec<String>,
}

struct Implementation {
    /// The last name of the type; none for a reference or a slice.
    of: Option<String>,
    held: Option<String>,
    functions: Vec<String>,
}

impl Implementation {
    fn is_of(&self, ty: &str) -> bool {
        self.of.as_deref() == Some(ty)
    }
}

/// The items of a file outside its functions.
#[derive(Default)]
struct Items {
    types: BTreeSet<String>,
    modules: Vec<String>,
    aliases: Vec<(String, String)>,
    traits: Vec<Trait>,
    blocks: Vec<Implementation>,
    leaves: Vec<Leaf>,
    /// The names in its `macro_rules!`.
    in_macros: BTreeSet<String>,
}

impl Items {
    /// `None` for a file that does not parse.
    fn of(source: &str) -> Option<Rc<Self>> {
        memoize(Product::SpelledNames, 0, source, || {
            let file = parse_clean_source_file_memoized(source)?.tree();
            let mut found = Self::default();
            found.add(file.items())?;
            Some(Rc::new(found))
        })
    }

    fn add(&mut self, items: impl Iterator<Item = ast::Item>) -> Option<()> {
        let text = |name: Option<ast::Name>| name.map(|name| name.text().to_string());
        for item in items {
            match item {
                ast::Item::Struct(item) => self.types.extend(text(item.name())),
                ast::Item::Enum(item) => self.types.extend(text(item.name())),
                ast::Item::Union(item) => self.types.extend(text(item.name())),
                ast::Item::TypeAlias(item) => {
                    let ty = item.ty()?.syntax().text().to_string();
                    self.types.extend(text(item.name()));
                    self.aliases.push((text(item.name())?, ty));
                }
                ast::Item::Trait(item) => {
                    let name = text(item.name())?;
                    self.types.insert(name.clone());
                    let functions = functions_of(item.assoc_item_list());
                    self.traits.push(Trait { name, functions });
                }
                ast::Item::Impl(item) => {
                    self.blocks.push(Implementation {
                        of: item.self_ty().and_then(|ty| last_name(&ty)),
                        held: item.trait_().and_then(|held| last_name(&held)),
                        functions: functions_of(item.assoc_item_list()),
                    });
                }
                ast::Item::Module(item) => {
                    self.modules.extend(text(item.name()));
                    if let Some(list) = item.item_list() {
                        self.add(list.items())?;
                    }
                }
                ast::Item::Use(item) => self.leaves.extend(leaves(&item)?),
                ast::Item::MacroRules(item) => {
                    self.in_macros.extend(words(
                        item.syntax()
                            .descendants_with_tokens()
                            .filter_map(|element| element.into_token()),
                    ));
                }
                _ => {}
            }
        }
        Some(())
    }
}

fn functions_of(list: Option<ast::AssocItemList>) -> Vec<String> {
    let items = list.into_iter().flat_map(|list| list.assoc_items());
    let functions = items.filter_map(|item| match item {
        ast::AssocItem::Fn(function) => Some(function.name()?.text().to_string()),
        _ => None,
    });
    functions.collect()
}

fn last_name(ty: &ast::Type) -> Option<String> {
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    Some(path.path()?.segment()?.name_ref()?.text().to_string())
}

/// The names that a file or a function spells.
struct Spelled {
    words: BTreeSet<String>,
    /// `a::b::C`, of two parts or more, outside a `use`.
    chains: Vec<Vec<String>>,
    /// The imports in the bodies of its functions as well.
    leaves: Vec<Leaf>,
}

impl Spelled {
    fn of(source: &str) -> Option<Rc<Self>> {
        memoize(Product::SpelledNames, 1, source, || {
            let file = parse_clean_source_file_memoized(source)?.tree();
            Some(Rc::new(Self::in_file(&file)))
        })
    }

    fn in_file(file: &SourceFile) -> Self {
        let tokens = file.syntax().descendants_with_tokens();
        let tokens: Vec<SyntaxToken> = tokens
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect();
        let mut chains: Vec<Vec<String>> = Vec::new();
        let mut chain: Vec<String> = Vec::new();
        let mut colons = 0;
        for token in &tokens {
            match token.kind() {
                SyntaxKind::COLON2 => colons += 2,
                SyntaxKind::COLON => colons += 1,
                kind if is_a_name(kind) => {
                    if colons != 2 {
                        chains.push(std::mem::take(&mut chain));
                    }
                    colons = 0;
                    if !token
                        .parent_ancestors()
                        .any(|node| ast::Use::can_cast(node.kind()))
                    {
                        chain.push(token.text().to_string());
                    }
                }
                _ => {
                    colons = 0;
                    chains.push(std::mem::take(&mut chain));
                }
            }
        }
        chains.push(chain);
        chains.retain(|chain| chain.len() > 1);
        let words = words(tokens.into_iter());
        let imports = file.syntax().descendants().filter_map(ast::Use::cast);
        let leaves = imports.filter_map(|import| leaves(&import)).flatten();
        Self {
            words,
            chains,
            leaves: leaves.collect(),
        }
    }

    /// Whether a glob import may give one of the names that the run takes for
    /// those of the standard library.
    fn may_glob_a_known_name<K>(&self, items: &Items, files: &[(K, Rc<Items>)]) -> bool {
        let imported = |name: &str| {
            let mut leaves = items.leaves.iter();
            leaves.any(|leaf| leaf.name.as_deref() == Some(name))
        };
        items.leaves.iter().any(is_a_far_glob)
            && KNOWN_TYPES.iter().chain(&["cmp"]).any(|name| {
                self.words.contains(*name)
                    && !imported(name)
                    && files.iter().any(|(_, items)| {
                        items.types.contains(*name)
                            || *name == "cmp" && items.modules.iter().any(|module| module == name)
                    })
            })
    }
}

fn is_a_name(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::IDENT
            | SyntaxKind::CRATE_KW
            | SyntaxKind::SELF_KW
            | SyntaxKind::SELF_TYPE_KW
            | SyntaxKind::SUPER_KW
    )
}

fn is_in_a_name(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn words(tokens: impl Iterator<Item = SyntaxToken>) -> BTreeSet<String> {
    let names = tokens.filter(|token| token.kind() == SyntaxKind::IDENT);
    names.map(|token| token.text().to_string()).collect()
}

/// Whether `text`, of which nothing says what it imports, takes a name of the
/// standard library for granted, as `cmp::max` may be another module's, or
/// names a type that may stand for a narrow number.
pub(super) fn needs_its_file(text: &str) -> bool {
    let Some((spelled, file)) =
        Spelled::of(text).zip(parse_clean_source_file_memoized(text).map(|parse| parse.tree()))
    else {
        return true;
    };
    let library = |chain: &Vec<String>| {
        let first = chain.first().map(String::as_str);
        matches!(first, Some("std" | "core" | "alloc"))
    };
    let mut chains = spelled.chains.iter().filter(|chain| !library(chain));
    let mut types = file.syntax().descendants().filter_map(ast::PathType::cast);
    chains.any(|chain| chain.iter().any(|part| IMPORTED.contains(&part.as_str())))
        || types.any(|ty| {
            let name = ty.syntax().text().to_string();
            name.chars().all(is_in_a_name)
                && name != "str"
                && name != "_"
                && !KNOWN_TYPES.contains(&name.as_str())
                && IntType::named(&name).is_none()
        })
}

#[cfg(test)]
mod tests;
