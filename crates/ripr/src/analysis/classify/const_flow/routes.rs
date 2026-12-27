//! #21255: whether the names a test uses led to the changed constant's reader
//! before the diff too. With `pub use tw::scale;` rewritten to
//! `pub use rates::scale;` beside the constant, an unedited reader answers a
//! test that another function answered before, and the test may have passed.

use super::admission::{enclosing, is_inert, tokens};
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
    /// The inline modules around it.
    scope: Vec<String>,
    name: String,
    /// The attributes that may leave it out of a build or give it a body.
    attributes: Vec<String>,
    /// The keyword of the item, or the text of a macro call.
    item: String,
    /// The path a `use` reads.
    path: String,
}

impl Route {
    /// A `mod` whose file an attribute names.
    fn is_mounted(&self) -> bool {
        self.item == "mod" && self.attributes.iter().any(|text| text.contains("path"))
    }

    /// Whether this `use` goes through the module `name`.
    fn passes_through(&self, name: &str) -> bool {
        let mut segments: Vec<&str> = self.path.split("::").collect();
        if self.name != GLOB {
            segments.pop();
        }
        segments.iter().any(|segment| plain(segment) == name)
    }
}

/// Who can reach a name through a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Reach {
    /// `pub`, or renamed on the way, so a public item may lead through it.
    Anywhere,
    /// `pub(crate)` and the like: the unit tests of the crate.
    Crate,
    /// Private: the unit tests in the module or below it.
    Module,
}

#[derive(Clone, Debug)]
struct ChangedRoute {
    file: PathBuf,
    name: String,
    reach: Reach,
    /// Different things give the name before and after the diff, and a `use`
    /// may pass through it: one of the file does, or it is a `mod` with a
    /// `path`.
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
            let seen = match route.reach {
                Reach::Anywhere => true,
                Reach::Crate => !integration,
                Reach::Module => !integration && holds_module_of(&route.file, &test.file),
            };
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
        let is_root = matches!(
            file.path.file_name().and_then(|name| name.to_str()),
            Some("lib.rs" | "main.rs")
        );
        let old = routes(&reconstruct_old_source(source, file)?, is_root)?;
        let new = routes(source, is_root)?;
        let names = |side: &BTreeSet<(Route, Reach)>, other: &BTreeSet<(Route, Reach)>| {
            side.iter()
                .filter(|(route, _)| !other.iter().any(|(kept, _)| kept == route))
                .cloned()
                .collect::<Vec<_>>()
        };
        let (gone, come) = (names(&old, &new), names(&new, &old));
        let gone_glob = |scope: &[String]| {
            gone.iter()
                .any(|(route, _)| route.name == GLOB && route.scope == scope)
        };
        let old_glob = |scope: &[String]| {
            old.iter()
                .any(|(route, _)| route.name == GLOB && route.item == "use" && route.scope == scope)
        };
        // A name led elsewhere before only if what gave it is gone, or if a
        // glob gave it and the new route hides or replaces that glob, or a
        // removed macro call did. A name that is merely new was in no test
        // that compiled.
        let moved = gone
            .iter()
            .filter(|(route, _)| route.name != GLOB)
            .chain(come.iter().filter(|(route, _)| match route.name.as_str() {
                GLOB => gone_glob(&route.scope),
                _ => old_glob(&route.scope) || gone_glob(&route.scope),
            }));
        for (route, reach) in moved {
            changed.push(ChangedRoute {
                file: file.path.clone(),
                name: route.name.clone(),
                reach: *reach,
                between: *reach == Reach::Anywhere
                    && [&gone, &come].iter().all(|side| {
                        side.iter().any(|(other, _)| {
                            other.name == route.name && other.scope == route.scope
                        })
                    })
                    && (gone
                        .iter()
                        .chain(&come)
                        .any(|(other, _)| other.name == route.name && other.is_mounted())
                        || old
                            .iter()
                            .chain(&new)
                            .any(|(other, _)| other.passes_through(&route.name))),
            });
        }
    }
    Some(changed)
}

/// The names each module of `source` gives outside test-only items. In the
/// root file of a crate, `crate::m::f` is `m::f`.
fn routes(source: &str, is_root: bool) -> Option<BTreeSet<(Route, Reach)>> {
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
        let texts = |kept: &dyn Fn(&ast::Attr) -> bool| -> Vec<String> {
            attributes
                .iter()
                .filter(|attribute| kept(attribute))
                .map(|attribute| attribute.syntax().text().to_string())
                .collect()
        };
        if attributes_require_test(texts(&|_| true)) {
            continue;
        }
        let scope = enclosing(node);
        let attributes = texts(&|attribute| !is_inert(attribute) && !is_header(attribute));
        let mut give = |name: String, item: &str, path: String, reach: Reach| {
            let route = Route {
                scope: scope.clone(),
                name,
                attributes: attributes.clone(),
                item: item.to_string(),
                path,
            };
            found.insert((route, reach));
        };
        let mut declare = |name: Option<ast::Name>, item: &str| {
            if let Some(name) = name {
                give(plain(name.text()), item, String::new(), Reach::Anywhere);
            }
        };
        match &item {
            ast::Item::Module(module) => declare(module.name(), "mod"),
            ast::Item::Fn(function) => declare(function.name(), "fn"),
            ast::Item::Const(constant) => declare(constant.name(), "const"),
            ast::Item::Static(value) => declare(value.name(), "static"),
            ast::Item::Use(import) => {
                let shown = match import.visibility() {
                    Some(shown) if shown.syntax().text() == "pub" => Reach::Anywhere,
                    Some(_) => Reach::Crate,
                    None => Reach::Module,
                };
                for leaf in leaves(&import.use_tree()?, "")? {
                    let path = match leaf.path.strip_prefix("crate::") {
                        Some(path) if is_root && scope.is_empty() => path.to_string(),
                        _ => leaf.path,
                    };
                    let reach = if leaf.renamed { Reach::Anywhere } else { shown };
                    give(leaf.name, "use", path, reach);
                }
            }
            // It may write any item. `thread_local!` and `lazy_static!`
            // declare only what they are handed the name of.
            ast::Item::MacroCall(call) => {
                let words = tokens(call.syntax());
                let text = words.join(" ");
                let declares_by_name = words
                    .iter()
                    .take_while(|word| *word != "!")
                    .last()
                    .is_some_and(|name| matches!(name.as_str(), "thread_local" | "lazy_static"));
                if !declares_by_name {
                    give(GLOB.to_string(), &text, String::new(), Reach::Anywhere);
                }
                for word in &words {
                    give(plain(word), &text, String::new(), Reach::Anywhere);
                }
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
        routes(source, true)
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
            routes(source, true)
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
