//! What a name in a test means, read from the imports in front of
//! it.

use super::context::{Context, function_in};
use crate::analysis::RustIndex;
use crate::analysis::classify::{owner_import_crate_names, root_library_member_module_path};
use crate::analysis::facts::{FunctionSummary, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxNode};
use std::collections::BTreeSet;

/// The imports one name may be followed through.
const MAX_IMPORTS: usize = 5;

/// The functions of the standard library whose path [`of_the_library`] reads.
const KEPT_FROM_VIEW: [&str; 4] = ["drop", "black_box", "catch_unwind", "AssertUnwindSafe"];

/// The library that holds the owner, as one test file names it.
pub(super) struct Imports<'a> {
    context: &'a Context<'a>,
    /// The module of the owner's file, from the library's root.
    file: Vec<String>,
    /// The names the test's crate has for that library.
    crates: BTreeSet<String>,
    /// The test stands in the owner's file.
    inside: bool,
}

impl<'a> Imports<'a> {
    /// `None` when the owner's place in its library is not certain.
    pub(super) fn of(
        test: &TestSummary,
        owner: &FunctionSummary,
        context: &'a Context<'a>,
        index: &RustIndex,
    ) -> Option<Self> {
        let mut file = root_library_member_module_path(index, owner)?;
        let inline = context.modules();
        if !file.ends_with(inline) {
            return None;
        }
        file.truncate(file.len() - inline.len());
        Some(Self {
            context,
            file,
            crates: owner_import_crate_names(index, Some(owner), &test.file, &owner.name)
                .into_owned(),
            inside: test.file == owner.file,
        })
    }

    /// The constant of the owner's file that `path` means at `node`.
    pub(super) fn constant(
        &self,
        path: &ast::Path,
        node: &SyntaxNode,
    ) -> Option<(ast::Type, ast::Expr)> {
        let place = self.resolve(node, &segments(path)?, MAX_IMPORTS)?;
        self.context
            .constant_at(place.strip_prefix(self.file.as_slice())?)
    }

    /// The function of the owner's module that `path` means at `node`.
    pub(super) fn function(&self, path: &ast::Path, node: &SyntaxNode) -> Option<ast::Fn> {
        let place = self.resolve(node, &segments(path)?, MAX_IMPORTS)?;
        self.context
            .function_at(place.strip_prefix(self.file.as_slice())?)
    }

    /// Whether `path` at `node` means an item of the owner's own module.
    pub(super) fn of_the_owners_module(&self, path: &ast::Path, node: &SyntaxNode) -> bool {
        let place = segments(path).and_then(|path| self.resolve(node, &path, MAX_IMPORTS));
        place.is_some_and(|place| {
            place
                .strip_prefix(self.file.as_slice())
                .and_then(|place| place.split_last())
                .is_some_and(|(_, module)| module == self.context.modules())
        })
    }

    /// Whether the test's crate has `name` for the library of the owner.
    pub(super) fn names_the_library(&self, name: &str) -> bool {
        self.crates.contains(name)
    }

    /// Whether `ty`, written in the function `test` of `source`, is the type
    /// that the owner's file declares.
    pub(super) fn leads_to_a_type(&self, ty: &str, source: &str, test: &TestSummary) -> bool {
        let place = parse_clean_source_file_memoized(source).and_then(|parse| {
            let at = (source, test.start_line);
            let test = function_in(&parse.tree(), &test.name, &test.body, at)?;
            let block = test.body()?.stmt_list()?;
            self.resolve(
                &block.statements().next()?.syntax().clone(),
                &[ty.to_string()],
                MAX_IMPORTS,
            )
        });
        place.is_some_and(|place| {
            place
                .strip_prefix(self.file.as_slice())
                .is_some_and(|place| self.context.declares(place))
        })
    }

    /// The path from the library's root that `path`, written at `node`, means.
    fn resolve(&self, node: &SyntaxNode, path: &[String], left: usize) -> Option<Vec<String>> {
        let left = left.checked_sub(1)?;
        let (first, rest) = path.split_first()?;
        let within = |mut place: Vec<String>| {
            place.extend_from_slice(rest);
            place
        };
        match first.as_str() {
            "crate" => return self.inside.then(|| rest.to_vec()),
            "self" => return Some(within(self.module_of(node)?)),
            "super" => {
                let mut place = self.module_of(node)?;
                let up = path.iter().take_while(|part| *part == "super").count();
                place.truncate(place.len().checked_sub(up)?);
                place.extend_from_slice(path.get(up..)?);
                return Some(place);
            }
            _ => {}
        }
        for scope in node.ancestors().skip(1) {
            let items: Vec<ast::Item> = if let Some(block) = ast::StmtList::cast(scope.clone()) {
                block
                    .statements()
                    .filter_map(|statement| match statement {
                        ast::Stmt::Item(item) => Some(item),
                        _ => None,
                    })
                    .collect()
            } else if let Some(module) = ast::ItemList::cast(scope.clone()) {
                module.items().collect()
            } else if let Some(file) = SourceFile::cast(scope.clone()) {
                file.items().collect()
            } else {
                continue;
            };
            let in_a_block = ast::StmtList::can_cast(scope.kind());
            let mut globs = Vec::new();
            for item in &items {
                // A macro may declare the name, in front of any glob.
                if !in_a_block && is_named_by_a_macro(item, first) {
                    return None;
                }
                let ast::Item::Use(import) = item else {
                    if declared_name(item).is_some_and(|name| name == *first) {
                        let module = self.module_of(item.syntax()).filter(|_| !in_a_block)?;
                        return Some([module, path.to_vec()].concat());
                    }
                    continue;
                };
                for leaf in leaves(import)? {
                    match &leaf.name {
                        Some(name) if name == first && leaf.path != path[..1] => {
                            // A `cfg` may leave the import out.
                            if import.attrs().next().is_some() {
                                return None;
                            }
                            return self.resolve(import.syntax(), &leaf.path, left).map(within);
                        }
                        Some(_) => {}
                        None => globs.push((import, leaf.path)),
                    }
                }
            }
            if !self.crates.contains(first) {
                for (import, path) in &globs {
                    let found = self
                        .resolve(import.syntax(), path, left)
                        .filter(|_| import.attrs().next().is_none())
                        .map(|module| [module, vec![first.clone()]].concat())
                        .filter(|place| {
                            place
                                .strip_prefix(self.file.as_slice())
                                .is_some_and(|place| self.context.declares(place))
                        });
                    if let Some(place) = found {
                        return Some(within(place));
                    }
                }
                // The glob may hold the name, in front of what is outside.
                if in_a_block && !globs.is_empty() {
                    return None;
                }
            }
            if !in_a_block {
                break;
            }
        }
        self.crates.contains(first).then(|| rest.to_vec())
    }

    /// The module around `node`, from the library's root.
    fn module_of(&self, node: &SyntaxNode) -> Option<Vec<String>> {
        let inner = modules_around(node)?;
        self.inside.then(|| [self.file.clone(), inner].concat())
    }
}

/// Whether `item` is a macro or its call, with `name` in it.
fn is_named_by_a_macro(item: &ast::Item, name: &str) -> bool {
    matches!(item, ast::Item::MacroCall(_) | ast::Item::MacroRules(_))
        && super::locals::names(item.syntax(), name)
}

/// The names of the inline modules around `node`, the outermost first.
pub(super) fn modules_around(node: &SyntaxNode) -> Option<Vec<String>> {
    let mut names = node
        .ancestors()
        .skip(1)
        .filter_map(ast::Module::cast)
        .map(|module| module.name().map(|name| plain(name.text())))
        .collect::<Option<Vec<_>>>()?;
    names.reverse();
    Some(names)
}

/// Whether a `use` in a block around `node` gives `name`.
pub(super) fn imported_in_a_block(node: &SyntaxNode, name: &str) -> bool {
    node.ancestors()
        .filter_map(ast::StmtList::cast)
        .flat_map(|block| block.statements())
        .any(|statement| match statement {
            ast::Stmt::Item(ast::Item::Use(import)) => leaves(&import).is_none_or(|leaves| {
                leaves
                    .iter()
                    .any(|leaf| leaf.name.as_ref().is_none_or(|found| found == name))
            }),
            _ => false,
        })
}

/// `hint::black_box` for a path that means `std::hint::black_box` in the file
/// of `node`. `None` when the file declares its first name.
pub(super) fn of_the_library(path: &ast::Path, node: &SyntaxNode) -> Option<String> {
    let mut path = segments(path)?;
    if !KEPT_FROM_VIEW.contains(&path.last()?.as_str()) {
        return None;
    }
    let first = path.first()?.clone();
    let file = node.ancestors().last()?;
    let of_std = ["std", "core"].contains(&first.as_str()) && path.len() > 1;
    if of_std && means_another(&file, &first) || brings_unread_names(&file, &first) {
        return None;
    }
    if !of_std {
        let mut meant = None;
        for item in file.descendants().filter_map(ast::Item::cast) {
            if declared_name(&item).is_some_and(|name| name == first) {
                return None;
            }
            let ast::Item::Use(import) = item else {
                continue;
            };
            for leaf in leaves(&import)? {
                if leaf.name.as_ref() != Some(&first) {
                    continue;
                }
                if meant
                    .replace(leaf.path.clone())
                    .is_some_and(|other| other != leaf.path)
                {
                    return None;
                }
            }
        }
        let meant = match meant {
            Some(meant) => meant,
            None if path == ["drop"] => ["std", "mem", "drop"].map(String::from).to_vec(),
            None => return None,
        };
        path.splice(..1, meant);
    }
    let (holder, rest) = path.split_first()?;
    ["std", "core"]
        .contains(&holder.as_str())
        .then(|| rest.join("::"))
}

/// One name a `use` brings in, or a glob, which has no name.
pub(super) struct Leaf {
    pub(super) path: Vec<String>,
    pub(super) name: Option<String>,
}

pub(super) fn leaves(import: &ast::Use) -> Option<Vec<Leaf>> {
    let mut found = Vec::new();
    collect(&import.use_tree()?, &[], &mut found)?;
    Some(found)
}

fn collect(tree: &ast::UseTree, prefix: &[String], found: &mut Vec<Leaf>) -> Option<()> {
    let mut path = prefix.to_vec();
    if let Some(own) = tree.path() {
        path.extend(segments(&own)?);
    }
    if let Some(list) = tree.use_tree_list() {
        return list
            .use_trees()
            .try_for_each(|tree| collect(&tree, &path, found));
    }
    let name = if tree.star_token().is_some() {
        None
    } else {
        // `use m::{self}` names the module.
        if path.len() > 1 && path.last().is_some_and(|last| last == "self") {
            path.pop();
        }
        match tree.rename() {
            Some(rename) => Some(
                rename
                    .name()
                    .map_or_else(|| "_".to_string(), |name| plain(name.text())),
            ),
            None => Some(path.last()?.clone()),
        }
    };
    found.push(Leaf { path, name });
    Some(())
}

/// The names of a path without arguments.
fn segments(path: &ast::Path) -> Option<Vec<String>> {
    path.segments()
        .map(|segment| {
            let text = segment.syntax().text().to_string();
            text.chars()
                .all(|character| character.is_alphanumeric() || "_#:".contains(character))
                .then(|| plain(text.trim_start_matches("::")))
        })
        .collect()
}

/// Whether an item of `file` or an import from elsewhere has the name of a
/// module of the standard library.
pub(super) fn means_another(file: &SyntaxNode, name: &str) -> bool {
    let mut items = file.descendants().filter_map(ast::Item::cast);
    items.any(|item| {
        let ast::Item::Use(import) = &item else {
            return declared_name(&item).is_some_and(|declared| declared == name);
        };
        leaves(import).is_none_or(|leaves| {
            leaves.iter().any(|leaf| {
                let of_std = || matches!(leaf.path.first(), Some(first) if first == "std" || first == "core");
                leaf.name.as_deref() == Some(name) && !of_std()
            })
        })
    })
}

/// Whether `name` may come from a macro among the items of `file`, or from a
/// glob over a module in a file of its own.
fn brings_unread_names(file: &SyntaxNode, name: &str) -> bool {
    let items = || file.descendants().filter_map(ast::Item::cast);
    let elsewhere: Vec<String> = items()
        .filter_map(|item| match item {
            ast::Item::Module(module) if module.item_list().is_none() => module.name(),
            _ => None,
        })
        .map(|module| plain(module.text()))
        .collect();
    items().any(|item| match &item {
        ast::Item::MacroRules(_) => super::locals::names(item.syntax(), name),
        ast::Item::MacroCall(_) => {
            let parent = item.syntax().parent();
            let of_a_module = parent.is_some_and(|parent| {
                SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind())
            });
            of_a_module && super::locals::names(item.syntax(), name)
        }
        ast::Item::Use(import) => leaves(import).is_none_or(|leaves| {
            leaves.iter().any(|leaf| {
                leaf.name.is_none()
                    && leaf
                        .path
                        .iter()
                        .find(|part| !["self", "crate", "super"].contains(&part.as_str()))
                        .is_some_and(|first| elsewhere.contains(first))
            })
        }),
        _ => false,
    })
}

/// The name an item puts beside the constants and modules of its scope.
pub(super) fn declared_name(item: &ast::Item) -> Option<String> {
    let name = match item {
        ast::Item::Const(item) => item.name(),
        ast::Item::Static(item) => item.name(),
        ast::Item::Module(item) => item.name(),
        ast::Item::Fn(item) => item.name(),
        ast::Item::Struct(item) => item.name(),
        ast::Item::Enum(item) => item.name(),
        ast::Item::Union(item) => item.name(),
        ast::Item::Trait(item) => item.name(),
        ast::Item::TypeAlias(item) => item.name(),
        _ => None,
    };
    name.map(|name| plain(name.text()))
}

fn plain(name: &str) -> String {
    name.trim_start_matches("r#").to_string()
}
