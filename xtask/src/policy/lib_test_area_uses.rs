//! Finds `ripr` lib code that a partial lib-test build would keep while it
//! leaves out a test module that code names (#20172).
//!
//! A gated test module (see `lib_test_areas`) is absent from every build that
//! skips its area. A file that names it must be absent from the same builds,
//! or the partial build stops with an unresolved path, as in #19694, #19754
//! and #20172.
//!
//! The reader resolves written paths only: `use` trees and `a::b` paths,
//! inside macro calls too, through `crate`, `self`, `super`, a child module
//! and a `use super::*` parent. It does not follow a method or associated
//! function that a gated module adds to a production type, a renamed import,
//! or a path that a macro builds. The partial build itself stays the proof.

use std::collections::{BTreeMap, BTreeSet};

use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, NodeOrToken, SourceFile, SyntaxKind, SyntaxNode, T};

use super::lib_test_areas::{gate_area, normalize, path_attribute};

/// A path below the crate root, one name per segment.
type ModulePath = Vec<String>;

/// What one source file contributes: the modules it declares and the paths
/// it writes, each under the inline modules that enclose it.
#[derive(Debug, Default)]
pub(crate) struct FileUses {
    /// Inline module path, name and candidate files. An inline module itself
    /// has no candidate.
    modules: Vec<(ModulePath, String, Vec<String>)>,
    paths: BTreeSet<(ModulePath, ModulePath)>,
    /// Inline module paths that contain `use super::*`.
    globs_parent: BTreeSet<ModulePath>,
}

/// One path that names a test module some partial build leaves out while it
/// keeps the file that names it.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct GatedUse {
    /// The file that names the module, below `src`.
    pub(crate) user: String,
    /// The gated test module file, below `src`.
    pub(crate) target: String,
    pub(crate) target_area: String,
}

/// The inline modules whose braces enclose `node`. An attribute on a module
/// is outside it.
fn inline_path(node: &SyntaxNode) -> ModulePath {
    let mut names = node
        .ancestors()
        .filter_map(ast::ItemList::cast)
        .filter_map(|list| ast::Module::cast(list.syntax().parent()?))
        .filter_map(|module| module.name().map(|name| name.text().to_string()))
        .collect::<Vec<_>>();
    names.reverse();
    names
}

fn use_tree_paths(tree: &ast::UseTree, prefix: &[String], paths: &mut Vec<ModulePath>) {
    let mut path = prefix.to_vec();
    if let Some(written) = tree.path() {
        path.extend(
            written
                .syntax()
                .descendants_with_tokens()
                .filter_map(NodeOrToken::into_token)
                .filter(|token| is_segment(token.kind()))
                .map(|token| token.text().to_string()),
        );
    }
    match tree.use_tree_list() {
        Some(list) => {
            for child in list.use_trees() {
                use_tree_paths(&child, &path, paths);
            }
        }
        None => {
            if tree.star_token().is_some() {
                path.push("*".to_string());
            }
            paths.push(path);
        }
    }
}

fn is_segment(kind: SyntaxKind) -> bool {
    matches!(kind, SyntaxKind::IDENT | T![super] | T![self] | T![crate])
}

/// The modules and paths of the parsed file at `relative` (below `src`).
pub(crate) fn file_uses(relative: &str, file: &SourceFile) -> FileUses {
    let (directory, file_name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let child_dir = if matches!(file_name, "mod.rs" | "lib.rs" | "main.rs") {
        directory
    } else {
        relative.strip_suffix(".rs").unwrap_or(relative)
    };
    let mut uses = FileUses::default();
    for node in file.syntax().descendants() {
        if let Some(module) = ast::Module::cast(node.clone()) {
            let Some(name) = module.name().map(|name| name.text().to_string()) else {
                continue;
            };
            let inline = inline_path(&node);
            let candidates = if module.item_list().is_some() {
                Vec::new()
            } else if let Some(path) = path_attribute(&module) {
                // Inside an inline module, `#[path]` starts from its directory.
                let base = if inline.is_empty() {
                    directory.to_string()
                } else {
                    format!("{child_dir}/{}", inline.join("/"))
                };
                vec![normalize(&format!("{base}/{path}"))]
            } else {
                let stem = normalize(&format!("{child_dir}/{}/{name}", inline.join("/")));
                vec![format!("{stem}.rs"), format!("{stem}/mod.rs")]
            };
            uses.modules.push((inline, name, candidates));
        } else if let Some(item) = ast::Use::cast(node.clone())
            && let Some(tree) = item.use_tree()
            // `use ::name::..` starts at an external crate.
            && !tree.syntax().text().to_string().starts_with("::")
        {
            let inline = inline_path(&node);
            let mut paths = Vec::new();
            use_tree_paths(&tree, &[], &mut paths);
            for path in paths {
                if path == ["super", "*"] {
                    uses.globs_parent.insert(inline.clone());
                }
                uses.paths.insert((inline.clone(), path));
            }
        }
    }
    collect_written_paths(file, &mut uses);
    uses
}

/// `a::b::c` runs outside `use` items, read from tokens so that a path in a
/// macro call counts.
fn collect_written_paths(file: &SourceFile, uses: &mut FileUses) {
    let mut path = ModulePath::new();
    let mut inline = ModulePath::new();
    let mut separated = false;
    let mut finish = |path: &mut ModulePath, inline: &ModulePath| {
        if path.len() > 1 {
            uses.paths.insert((inline.clone(), std::mem::take(path)));
        } else {
            path.clear();
        }
    };
    let mut colons = 0usize;
    for token in file
        .syntax()
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !token.kind().is_trivia())
    {
        // `::` is one token in parsed code and two `:` tokens in a macro call.
        let kind = token.kind();
        if kind == T![::] || kind == T![:] {
            colons += if kind == T![::] { 2 } else { 1 };
            separated = colons == 2;
            continue;
        }
        colons = 0;
        if !(separated && is_segment(kind) && !path.is_empty()) {
            finish(&mut path, &inline);
        }
        if is_segment(kind) {
            if path.is_empty() {
                // `::name::..` starts at an external crate, and a name after
                // `Type::<T>::` or `<T>::` belongs to a type.
                if separated {
                    separated = false;
                    continue;
                }
                let Some(parent) = token.parent() else {
                    continue;
                };
                if parent
                    .ancestors()
                    .any(|node| ast::Use::can_cast(node.kind()))
                {
                    separated = false;
                    continue;
                }
                inline = inline_path(&parent);
            }
            path.push(token.text().to_string());
        }
        separated = false;
    }
    finish(&mut path, &inline);
}

/// Every module path of the crate with its file, `None` for an inline one.
pub(super) fn module_files(
    files: &BTreeMap<String, FileUses>,
) -> BTreeMap<ModulePath, Option<String>> {
    let mut modules = BTreeMap::new();
    let mut pending = vec![(ModulePath::new(), "lib.rs".to_string())];
    while let Some((path, file)) = pending.pop() {
        let Some(uses) = files.get(&file) else {
            continue;
        };
        if modules.insert(path.clone(), Some(file)).is_some() {
            continue;
        }
        for (inline, name, candidates) in &uses.modules {
            let mut child = path.clone();
            child.extend(inline.iter().cloned());
            child.push(name.clone());
            match candidates
                .iter()
                .find(|candidate| files.contains_key(*candidate))
            {
                Some(found) => pending.push((child, found.clone())),
                None => {
                    modules.entry(child).or_insert(None);
                }
            }
        }
    }
    modules
}

/// The absolute path `written` names from module `scope`.
fn absolute(scope: &[String], written: &[String]) -> Option<ModulePath> {
    let mut path = scope.to_vec();
    let mut rest = written;
    if let Some((first, tail)) = rest.split_first()
        && first == "crate"
    {
        path.clear();
        rest = tail;
    }
    while let Some((first, tail)) = rest.split_first() {
        match first.as_str() {
            "self" => {}
            "super" => {
                path.pop()?;
            }
            _ => break,
        }
        rest = tail;
    }
    path.extend(rest.iter().cloned());
    Some(path)
}

/// The uses in `files` that a partial build cannot resolve. `sources` holds
/// each file's text, whose first line is its gate.
pub(crate) fn gated_uses(
    sources: &BTreeMap<String, String>,
    files: &BTreeMap<String, FileUses>,
    modules: &BTreeMap<ModulePath, Option<String>>,
) -> Vec<GatedUse> {
    let area_of = |path: &[String]| {
        let file = modules.get(path)?.as_ref()?;
        let area = gate_area(sources.get(file)?.lines().next()?)?;
        Some((file, area))
    };
    let mut found = BTreeSet::new();
    for (module, file) in modules {
        let Some((file, uses)) = file
            .as_ref()
            .and_then(|file| Some((file, files.get(file)?)))
        else {
            continue;
        };
        // The builds that keep this file keep every area it sits under.
        let own_areas = (0..=module.len())
            .filter_map(|end| area_of(&module[..end]))
            .map(|(_, area)| area)
            .collect::<BTreeSet<_>>();
        for (inline, written) in &uses.paths {
            let mut scope = module.clone();
            scope.extend(inline.iter().cloned());
            let mut candidates = absolute(&scope, written).into_iter().collect::<Vec<_>>();
            let plain = written
                .first()
                .is_some_and(|first| !matches!(first.as_str(), "crate" | "self" | "super"));
            // `use super::*` brings in the parent's child modules, unless the
            // scope declares a module of that name itself.
            if plain && uses.globs_parent.contains(inline) {
                let mut own = scope.clone();
                own.extend(written.first().cloned());
                if !modules.contains_key(&own) {
                    scope.pop();
                    scope.extend(written.iter().cloned());
                    candidates.push(scope);
                }
            }
            for path in candidates {
                for end in 1..=path.len() {
                    if let Some((target, area)) = area_of(&path[..end])
                        && !own_areas.contains(area)
                    {
                        found.insert(GatedUse {
                            user: file.clone(),
                            target: target.clone(),
                            target_area: area.to_string(),
                        });
                    }
                }
            }
        }
    }
    found.into_iter().collect()
}

#[cfg(test)]
#[path = "lib_test_area_uses_tests.rs"]
mod tests;
