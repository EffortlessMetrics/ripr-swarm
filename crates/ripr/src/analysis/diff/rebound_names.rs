//! Names that a diff makes mean another item (#5334).
//!
//! A test that names `demo::Unit` can hold on the old code when the diff
//! changes `pub use v1::Unit` to `pub use v2::Unit`: the old name was another
//! type. Both sides of each changed file are compared, per module.

use crate::analysis::rust_index::is_test_file;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::{HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode, ast};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The names of one diff that may have meant another item before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ReboundNames {
    names: BTreeMap<String, Rebound>,
    /// A glob import that the diff removes may have supplied any name.
    any: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Rebound {
    /// Every word of what the name stood for and stands for.
    meanings: BTreeSet<String>,
    /// Both sides spell it. Otherwise a glob may have supplied it on one side,
    /// which most names beside a glob never were.
    spelled_twice: bool,
}

/// What the modules of a file bind, by the names of the enclosing items.
type Bindings = BTreeMap<Vec<String>, Scope>;

#[derive(Default)]
struct Scope {
    /// Each name with the spellings of what it stands for.
    names: BTreeMap<String, BTreeSet<String>>,
    globs: BTreeSet<String>,
}

impl ReboundNames {
    /// Compare the two sides of one changed file. The tests of a diff run
    /// against its old code as they are now, so what they import is not read.
    pub(super) fn note(&mut self, file: &Path, old_source: &str, new_source: &str) {
        if is_test_file(file) {
            return;
        }
        let (Some(old), Some(new)) = (bindings(old_source), bindings(new_source)) else {
            self.any = true;
            return;
        };
        for (place, now) in &new {
            let Some(before) = old.get(place) else {
                continue;
            };
            self.any |= !before.globs.is_subset(&now.globs);
            let names: BTreeSet<&String> = before.names.keys().chain(now.names.keys()).collect();
            for name in names {
                let (was, is) = (before.names.get(name), now.names.get(name));
                // A name with no item of its own may come from a glob.
                if was == is
                    || was.is_none() && before.globs.is_empty()
                    || is.is_none() && now.globs.is_empty()
                {
                    continue;
                }
                let spelled = || was.into_iter().chain(is).flatten();
                if spelled().all(|path| is_of_the_standard_library(path)) {
                    continue;
                }
                let rebound = self.names.entry(name.clone()).or_default();
                rebound.spelled_twice |= was.is_some() && is.is_some();
                rebound
                    .meanings
                    .extend(spelled().flat_map(|path| words(path)).map(str::to_string));
            }
        }
    }

    /// Whether the diff may have changed what the tests in `source` mean by a
    /// path to the type `type_name`.
    pub(super) fn may_reach(&self, type_name: &str, source: &str) -> bool {
        // Beside production code, only the test module's names count.
        let tests = source.find("#[cfg(test)]").unwrap_or(0);
        let source = source.get(tests..).unwrap_or(source);
        self.any
            || !self.names.is_empty() && {
                let spelled: BTreeSet<&str> = words(source).collect();
                self.names.iter().any(|(name, rebound)| {
                    name == type_name
                        || rebound.meanings.contains(type_name)
                        || rebound.spelled_twice && spelled.contains(name.as_str())
                })
            }
    }
}

fn is_of_the_standard_library(path: &str) -> bool {
    matches!(words(path).next(), Some("std" | "core" | "alloc"))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty() && *word != "r")
}

fn bindings(source: &str) -> Option<Bindings> {
    let parse = parse_clean_source_file(source)?;
    let mut found = Bindings::new();
    for node in parse.tree().syntax().descendants() {
        let Some(item) = ast::Item::cast(node) else {
            continue;
        };
        if !matches!(
            item,
            ast::Item::Use(_)
                | ast::Item::ExternCrate(_)
                | ast::Item::TypeAlias(_)
                | ast::Item::Enum(_)
                | ast::Item::Struct(_)
                | ast::Item::Union(_)
                | ast::Item::Module(_)
        ) {
            continue;
        }
        let Some(place) = place(item.syntax()) else {
            continue;
        };
        let scope = found.entry(place).or_default();
        let mut bind = |name: Option<ast::Name>, meaning: String| {
            if let Some(name) = name {
                let name = name.text().trim_start_matches("r#").to_string();
                scope.names.entry(name).or_default().insert(meaning);
            }
        };
        match &item {
            ast::Item::Use(item) => {
                if let Some(tree) = item.use_tree() {
                    read_use(&tree, "", scope);
                }
            }
            ast::Item::ExternCrate(item) => bind(
                item.rename().and_then(|rename| rename.name()),
                item.name_ref()
                    .map_or_else(String::new, |name| name.text().to_string()),
            ),
            ast::Item::TypeAlias(item) => bind(
                item.name(),
                item.ty()
                    .map_or_else(String::new, |ty| ty.syntax().text().to_string()),
            ),
            ast::Item::Enum(item) => bind(item.name(), String::new()),
            ast::Item::Struct(item) => bind(item.name(), String::new()),
            ast::Item::Union(item) => bind(item.name(), String::new()),
            ast::Item::Module(item) => bind(item.name(), String::new()),
            _ => {}
        }
    }
    Some(found)
}

/// The names of the items around `item`, or `None` inside a test module, a
/// function, a trait or an `impl`: nothing outside can name what those bind.
fn place(item: &SyntaxNode) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for around in item.ancestors().skip(1) {
        if let Some(module) = ast::Module::cast(around.clone()) {
            if module.attrs().any(|attr| {
                let text = attr.syntax().text().to_string();
                text.split_whitespace().collect::<String>() == "#[cfg(test)]"
            }) {
                return None;
            }
            names.push(module.name()?.text().trim_start_matches("r#").to_string());
        } else if ast::AssocItemList::can_cast(around.kind())
            || ast::BlockExpr::can_cast(around.kind())
        {
            return None;
        }
    }
    names.reverse();
    Some(names)
}

fn read_use(tree: &ast::UseTree, before: &str, scope: &mut Scope) {
    let own = tree
        .path()
        .map(|path| path.syntax().text().to_string())
        .unwrap_or_default();
    let path = match (before.is_empty(), own.is_empty()) {
        (true, _) => own,
        (_, true) => before.to_string(),
        _ => format!("{before}::{own}"),
    };
    let path = path
        .split_whitespace()
        .collect::<String>()
        .trim_end_matches("::self")
        .to_string();
    if let Some(list) = tree.use_tree_list() {
        for tree in list.use_trees() {
            read_use(&tree, &path, scope);
        }
        return;
    }
    if tree.star_token().is_some() {
        scope.globs.insert(path);
        return;
    }
    let name = match tree.rename() {
        Some(rename) => rename.name().map(|name| name.text().to_string()),
        None => words(&path).last().map(str::to_string),
    };
    if let Some(name) = name {
        let name = name.trim_start_matches("r#").to_string();
        scope.names.entry(name).or_default().insert(path);
    }
}

#[cfg(test)]
mod tests {
    use super::ReboundNames;
    use std::path::Path;

    /// Whether a test that names `demo::Unit` may have meant another type.
    fn renamed(old: &str, new: &str) -> bool {
        let mut names = ReboundNames::default();
        names.note(Path::new("src/lib.rs"), old, new);
        names.may_reach("Unit", "use demo::Unit;")
    }

    #[test]
    fn a_name_that_stood_for_another_type_is_seen() {
        for (old, new) in [
            ("pub use v1::Unit;", "pub use v2::Unit;"),
            (
                "pub use v1::{A, Unit};",
                "pub use v1::A;\npub use v2::Unit;",
            ),
            ("pub use v1::Size as Unit;", "pub use v2::Size as Unit;"),
            ("pub type Unit = v1::Unit;", "pub type Unit = v2::Unit;"),
            ("pub use v1::*;", "pub use v2::*;"),
            ("pub use v1::*;", "pub use v1::*;\npub use v2::Unit;"),
        ] {
            assert!(renamed(old, new), "{old} -> {new}");
        }
    }

    #[test]
    fn an_edit_beside_the_name_is_not() {
        for (old, new) in [
            ("pub use v1::Unit;", "pub use v1::{Unit, Other};"),
            ("pub use v1::Unit;", "pub use v1::{Unit};\nuse v2::Other;"),
            ("use std::fmt;", "use core::fmt;"),
            ("use a::Error;", "use b::Error;"),
            ("pub use v1::*;", "pub use v1::*;\npub struct Other;"),
            (
                "#[cfg(test)]\nmod tests { use super::v1::Unit; }",
                "#[cfg(test)]\nmod tests { use super::v2::Unit; }",
            ),
        ] {
            assert!(!renamed(old, new), "{old} -> {new}");
        }
    }
}
