//! #21255: whether the names a test uses led to the changed constant's reader
//! before the diff too. With `pub use tw::scale;` rewritten to
//! `pub use rates::scale;` beside the constant, an unedited reader answers a
//! test that another function answered before, and the test may have passed.

use super::admission::{enclosing, is_inert};
use crate::analysis::classify::call_identity::under_tests_dir;
use crate::analysis::classify::related_tests::normalize_path;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::cfg_predicates::attributes_require_test;
use crate::analysis::facts::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::rust_index::is_test_file;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasName, HasVisibility},
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// One way a module gives a name: a declaration or one leaf of a `use`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Route {
    name: String,
    /// What gives it, with its module and attributes.
    from: String,
}

/// Who can reach a name through a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Reach {
    /// `pub`, or renamed on the way, so a public item may lead through it.
    Anywhere,
    /// The unit tests of the crate.
    Crate,
}

#[derive(Clone, Debug)]
struct ChangedRoute {
    file: PathBuf,
    name: String,
    reach: Reach,
    /// Different things give the name before and after the diff, and a `use`
    /// of the file passes through it.
    between: bool,
}

/// The names whose source the diff changes, read once per run.
#[derive(Clone, Debug, Default)]
pub(super) struct ChangedRoutes {
    files: Arc<Vec<ChangedFile>>,
    /// `None` when one side of a changed file cannot be read.
    read: Arc<OnceLock<Option<Vec<ChangedRoute>>>>,
}

impl ChangedRoutes {
    pub(super) fn new(files: Vec<ChangedFile>) -> Self {
        Self {
            files: Arc::new(files),
            read: Arc::default(),
        }
    }

    /// Whether no changed name can have led `test` elsewhere than to `reader`.
    pub(super) fn keep(
        &self,
        test: &TestSummary,
        reader: &FunctionSummary,
        index: &RustIndex,
    ) -> bool {
        let Some(changed) = self.read.get_or_init(|| read(&self.files, index)) else {
            return false;
        };
        if changed.is_empty() {
            return true;
        }
        let mut names = module_names(&reader.file);
        if let Some(facts) = index.files().get(&test.file)
            && let Some(parse) = parse_clean_source_file_memoized(&facts.source)
        {
            let root = parse.tree();
            // What stands before a `::` in the test's paths.
            names.extend(
                root.syntax()
                    .descendants()
                    .filter_map(ast::Path::cast)
                    .filter(|path| {
                        path.syntax().parent().is_some_and(|around| {
                            ast::Path::can_cast(around.kind())
                                || ast::UseTree::cast(around).is_some_and(|tree| {
                                    tree.use_tree_list().is_some() || tree.star_token().is_some()
                                })
                        })
                    })
                    .filter_map(|path| Some(plain(path.segment()?.name_ref()?.text()))),
            );
        } else {
            return false;
        }
        let integration = under_tests_dir(&test.file);
        !changed.iter().any(|route| {
            let named = route.name == plain(&reader.name)
                || (names.contains(&route.name) && route.reach == Reach::Anywhere);
            let seen = route.reach == Reach::Anywhere
                || (!integration && holds_module_of(&route.file, &test.file));
            route.name == GLOB && seen || named && seen || route.between
        })
    }
}

/// The name of a route that may give any name.
const GLOB: &str = "*";

fn plain(name: impl AsRef<str>) -> String {
    name.as_ref().trim_start_matches("r#").to_string()
}

/// The modules a file path spells below its source root.
fn module_names(file: &Path) -> BTreeSet<String> {
    let path = normalize_path(file);
    let path = path.trim_end_matches(".rs");
    let below = path.rsplit_once("src/").map_or(path, |(_, below)| below);
    below.split('/').map(plain).collect()
}

/// Whether `test` lies in the module `file` holds, or in one below it.
fn holds_module_of(file: &Path, test: &Path) -> bool {
    if file == test {
        return true;
    }
    let below = match file.file_stem().and_then(|stem| stem.to_str()) {
        Some("lib" | "main" | "mod") => file.parent().map(Path::to_path_buf),
        _ => Some(file.with_extension("")),
    };
    below.is_some_and(|below| test.starts_with(below))
}

fn read(files: &[ChangedFile], index: &RustIndex) -> Option<Vec<ChangedRoute>> {
    let mut changed = Vec::new();
    for file in files {
        if is_test_file(&file.path) || !file.path.extension().is_some_and(|end| end == "rs") {
            continue;
        }
        let source = &index.files().get(&file.path)?.source;
        let old = routes(&reconstruct_old_source(source, file)?)?;
        let new = routes(source)?;
        let names = |side: &BTreeSet<(Route, Reach)>, other: &BTreeSet<(Route, Reach)>| {
            side.iter()
                .filter(|(route, _)| !other.iter().any(|(kept, _)| kept == route))
                .cloned()
                .collect::<Vec<_>>()
        };
        let (gone, come) = (names(&old, &new), names(&new, &old));
        for (route, reach) in gone.iter().chain(&come) {
            // A glob the diff adds gives way to what named the item before.
            if route.name == GLOB && !gone.iter().any(|(lost, _)| lost == route) {
                continue;
            }
            changed.push(ChangedRoute {
                file: file.path.clone(),
                name: route.name.clone(),
                reach: *reach,
                between: *reach == Reach::Anywhere
                    && [&gone, &come]
                        .iter()
                        .all(|side| side.iter().any(|(other, _)| other.name == route.name))
                    && old.iter().chain(&new).any(|(other, _)| {
                        other
                            .from
                            .rsplit_once(" use ")
                            .is_some_and(|(_, path)| passes_through(path, &route.name))
                    }),
            });
        }
    }
    Some(changed)
}

/// Whether the `use` of `path` goes through the module `name`.
fn passes_through(path: &str, name: &str) -> bool {
    let mut segments = path.split("::").map(plain);
    segments.any(|segment| segment == name) && !path.ends_with(&format!("::{name}"))
}

/// The names each module of `source` gives outside test-only items.
fn routes(source: &str) -> Option<BTreeSet<(Route, Reach)>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let root = parse.tree();
    let mut found = BTreeSet::new();
    for item in root.syntax().descendants().filter_map(ast::Item::cast) {
        let node = item.syntax();
        // An item of a body, or a macro in an expression, names nothing outside.
        if !node.parent().is_some_and(|around| {
            ast::ItemList::can_cast(around.kind()) || ast::SourceFile::can_cast(around.kind())
        }) {
            continue;
        }
        let attributes: Vec<ast::Attr> = node
            .ancestors()
            .flat_map(|around| {
                around
                    .children()
                    .filter_map(ast::Attr::cast)
                    .collect::<Vec<_>>()
            })
            .collect();
        if attributes_require_test(
            attributes
                .iter()
                .map(|attr| attr.syntax().text().to_string()),
        ) {
            continue;
        }
        let place = format!(
            "{:?} {:?}",
            enclosing(node),
            attributes
                .iter()
                .filter(|attribute| !is_inert(attribute) && !is_header(attribute))
                .map(|attribute| attribute.syntax().text().to_string())
                .collect::<Vec<_>>()
        );
        let mut give = |name: String, from: String, reach: Reach| {
            let from = format!("{place} {from}");
            found.insert((Route { name, from }, reach));
        };
        match &item {
            ast::Item::Use(import) => {
                let public = is_public(import);
                for leaf in leaves(&import.use_tree()?, "")? {
                    let reach = if public || leaf.renamed {
                        Reach::Anywhere
                    } else {
                        Reach::Crate
                    };
                    give(leaf.name, format!("use {}", leaf.path), reach);
                }
            }
            // It may write any item it is handed the name of.
            ast::Item::MacroCall(call) => {
                let text = call.syntax().text().to_string();
                if call
                    .path()
                    .is_some_and(|path| path.syntax().text() == "include")
                {
                    give(GLOB.to_string(), text.clone(), Reach::Anywhere);
                }
                for name in text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')) {
                    give(plain(name), text.clone(), Reach::Anywhere);
                }
            }
            ast::Item::Module(module) => {
                give(
                    plain(module.name()?.text()),
                    "mod".to_string(),
                    Reach::Anywhere,
                );
            }
            ast::Item::Fn(function) => {
                give(
                    plain(function.name()?.text()),
                    "fn".to_string(),
                    Reach::Anywhere,
                );
            }
            ast::Item::Const(constant) => {
                if let Some(name) = constant.name() {
                    give(plain(name.text()), "const".to_string(), Reach::Anywhere);
                }
            }
            ast::Item::Static(value) => {
                give(
                    plain(value.name()?.text()),
                    "static".to_string(),
                    Reach::Anywhere,
                );
            }
            _ => {}
        }
    }
    Some(found)
}

/// An attribute of the whole file that leaves the file in every build.
fn is_header(attribute: &ast::Attr) -> bool {
    attribute
        .syntax()
        .parent()
        .is_some_and(|file| ast::SourceFile::can_cast(file.kind()))
        && match attribute.meta() {
            Some(ast::Meta::CfgMeta(_)) => false,
            Some(ast::Meta::CfgAttrMeta(adds)) => !adds
                .metas()
                .any(|meta| matches!(meta, ast::Meta::CfgMeta(_))),
            _ => true,
        }
}

fn is_public(item: &impl HasVisibility) -> bool {
    item.visibility()
        .is_some_and(|visibility| visibility.syntax().text() == "pub")
}

struct Leaf {
    name: String,
    path: String,
    renamed: bool,
}

/// The names one `use` tree brings, under `prefix`. A glob of the standard
/// library brings no function of the workspace.
fn leaves(tree: &ast::UseTree, prefix: &str) -> Option<Vec<Leaf>> {
    let own = tree.path().map(|path| {
        path.syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect::<String>()
    });
    let path = [Some(prefix.to_string()), own]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("::");
    if let Some(list) = tree.use_tree_list() {
        let mut found = Vec::new();
        for tree in list.use_trees() {
            found.extend(leaves(&tree, &path)?);
        }
        return Some(found);
    }
    if tree.star_token().is_some() {
        let root = path.trim_start_matches("::").split("::").next()?;
        if matches!(root, "std" | "core" | "alloc") {
            return Some(Vec::new());
        }
        return Some(vec![Leaf {
            name: GLOB.to_string(),
            path,
            renamed: false,
        }]);
    }
    // `self::m::f` and `m::f` name one item.
    let path = path
        .trim_end_matches("::self")
        .trim_start_matches("self::")
        .to_string();
    let last = plain(path.rsplit("::").next()?);
    let name = match tree.rename() {
        Some(rename) => match rename.name() {
            Some(name) => plain(name.text()),
            None => return Some(Vec::new()),
        },
        None => last.clone(),
    };
    Some(vec![Leaf {
        renamed: name != last,
        name,
        path,
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(source: &str) -> Vec<String> {
        routes(source)
            .into_iter()
            .flatten()
            .map(|(route, _)| route.name)
            .collect()
    }

    #[test]
    fn a_use_tree_gives_each_leaf_and_no_test_only_name() {
        assert_eq!(
            names(
                "pub use a::{b, c as d, e::{self, *}, _x as _};\nuse std::fmt::*;\n#[cfg(test)]\nmod tests { use super::*; }\n"
            ),
            ["*", "b", "d", "e"]
        );
    }

    #[test]
    fn a_body_or_visibility_edit_changes_no_route() {
        let given = |source: &str| -> Vec<Route> {
            routes(source)
                .into_iter()
                .flatten()
                .map(|(route, _)| route)
                .collect()
        };
        assert_eq!(
            given("mod m;\nfn f() { 1 }\nuse a::{b, c};\n"),
            given("#[doc(hidden)]\npub mod m;\nfn f() { use x::y; 2 }\nuse a::c;\nuse a::b;\n")
        );
        assert_ne!(given("mod m;\n"), given("#[path = \"n.rs\"]\nmod m;\n"));
    }
}
