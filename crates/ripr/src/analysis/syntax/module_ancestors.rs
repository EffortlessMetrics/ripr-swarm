//! The files of the modules that enclose an out-of-line module file (#16277).
//!
//! A test module file such as `src/tests.rs` usually starts with
//! `use super::*;`, which reaches the items of the file that declares it. A
//! reading that must know what such a glob can bring in reads those files
//! too. Only default module resolution is followed: a declaration with a
//! `#[path]` (or a `cfg_attr` that may add one), one nested in an inline
//! module, or a file declared from more than one candidate breaks the
//! chain, and a chain that does not reach a crate root is not used at all,
//! so a glob that leaves the file stays unsettled.

use crate::analysis::workspace::module_parent_candidates;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName};
use std::path::{Path, PathBuf};

/// A module tree deeper than this is not followed further.
const MAX_ENCLOSING_FILES: usize = 8;

/// The files that enclose `file`, nearest first, each declaring the next
/// one's module at its own top level with a plain `mod name;`, up to a crate
/// root (`src/lib.rs`, `src/main.rs`, `src/bin/<name>/main.rs`, or a Cargo
/// target file such as `tests/it.rs`; a `lib.rs` or `main.rs` another file
/// declares as a module is not one);
/// empty for a crate root itself, and `None`
/// when the chain does not reach one. `tree_of` returns the parsed tree of an
/// indexed file, `None` for any other path. `confirms_root` must also accept
/// a root the path shape admits, so the package manifest, not a file or
/// directory name alone, settles target identity (`tests/src/lib.rs` beside
/// `tests/it.rs` is a module file).
pub(crate) fn enclosing_module_files(
    file: &Path,
    tree_of: impl FnMut(&Path) -> Option<ast::SourceFile>,
    confirms_root: impl Fn(&Path) -> bool,
) -> Option<Vec<ast::SourceFile>> {
    enclosing_module_files_where(file, tree_of, confirms_root, |_| true)
}

/// Follow the same confirmed chain, requiring each declaration that can mount
/// the child to satisfy `accepts`. Its syntax also carries the parent file's
/// inner attributes. A sibling declaration cannot supply the child's scope.
pub(crate) fn enclosing_module_files_where(
    file: &Path,
    mut tree_of: impl FnMut(&Path) -> Option<ast::SourceFile>,
    confirms_root: impl Fn(&Path) -> bool,
    accepts: impl Fn(&ast::Module) -> bool,
) -> Option<Vec<ast::SourceFile>> {
    let mut enclosing = Vec::new();
    let mut current = file.to_path_buf();
    // Whether `current` was reached as the stem-named parent of the file
    // below it (`src/lib.rs` above `src/lib/tests.rs`). A crate root's
    // `mod tests;` resolves beside the root (`src/tests.rs`), so such a file
    // is a module of something else, never the crate root itself.
    let mut reached_by_stem = false;
    while enclosing.len() < MAX_ENCLOSING_FILES {
        let child = module_name(&current)?;
        let candidates: Vec<(PathBuf, ast::SourceFile)> = module_parent_candidates(&current)
            .into_iter()
            .filter(|candidate| *candidate != current)
            .filter_map(|candidate| {
                let tree = tree_of(&candidate)?;
                Some((candidate, tree))
            })
            .collect();
        if is_crate_root_name(&current)
            && !candidates
                .iter()
                .any(|(_, tree)| names_module_at_top_level(tree, &child))
        {
            if reached_by_stem || !confirms_root(&current) {
                return None;
            }
            // A crate root: every step below it is confirmed. A `lib.rs`
            // that a neighbouring file declares as `mod lib;` is a module
            // file instead, and is followed like any other.
            return Some(enclosing);
        }
        // A candidate that declares the child with a `#[path]` (or a
        // `cfg_attr` that may add one) may load this very file as well, so
        // a plain declarer elsewhere does not settle the parent.
        if candidates
            .iter()
            .any(|(_, tree)| moves_module_at_top_level(tree, &child))
        {
            return None;
        }
        let mut declaring: Vec<(PathBuf, ast::SourceFile)> = candidates
            .into_iter()
            .filter(|(_, tree)| declares_at_top_level(tree, &child))
            .collect();
        if declaring.is_empty() && is_cargo_target_root(&current) {
            // `tests/it.rs`, `benches/b.rs`, `examples/e.rs` or
            // `src/bin/tool.rs`: Cargo compiles it as its own crate root.
            // Such a root resolves `mod cases;` to `tests/cases.rs`, so a
            // `tests/it/cases.rs` that reached it is only the module of a
            // mounted `it` (`mod it;` in a sibling root), not of this root.
            return (enclosing.is_empty() && confirms_root(&current)).then_some(enclosing);
        }
        if declaring.len() != 1 {
            break;
        }
        let Some((parent, tree)) = declaring.pop() else {
            break;
        };
        if !default_declarations(&tree, &child).all(|module| accepts(&module)) {
            return None;
        }
        reached_by_stem = parent.parent() != declaring_directory(&current);
        enclosing.push(tree);
        current = parent;
    }
    // The chain stopped short of a crate root, so even its first file may be
    // an unused file beside an inline module that really declares the child
    // (`mod a { mod tests; }` in `lib.rs` beside a stale `a.rs`), and an
    // unread enclosing module may define macros the child sees.
    None
}

/// The directory whose `mod.rs`, `lib.rs` or `main.rs` may declare `file`:
/// its own directory, or the one above for a `mod.rs`.
fn declaring_directory(file: &Path) -> Option<&Path> {
    let directory = file.parent()?;
    if file.file_name().is_some_and(|name| name == "mod.rs") {
        directory.parent()
    } else {
        Some(directory)
    }
}

/// Whether Cargo's default target discovery compiles `file` as a crate root:
/// a file directly under `tests`, `benches` or `examples` with no `src`
/// directory above it, or directly under `src/bin`. Asked only when no file
/// declares it as a module.
fn is_cargo_target_root(file: &Path) -> bool {
    let names = path_names(file);
    match names.as_slice() {
        [.., directory, _] if matches!(directory.as_str(), "tests" | "benches" | "examples") => {
            src_components(&names) == 0
        }
        [.., src, bin, _] => src == "src" && bin == "bin" && src_components(&names) == 1,
        _ => false,
    }
}

/// Whether the file sits where Cargo's default target discovery places a
/// crate root: `src/lib.rs`, `src/main.rs` or `src/bin/<name>/main.rs`, with
/// no other `src` directory on the path. A `lib.rs` elsewhere (`src/a/lib.rs`
/// or `src/src/lib.rs`) may be a module file declared from an inline module
/// (`mod a { mod lib; }`), so its file name alone does not settle it.
fn is_crate_root_name(file: &Path) -> bool {
    let names = path_names(file);
    let placed = match names.as_slice() {
        [.., src, file] => src == "src" && matches!(file.as_str(), "lib.rs" | "main.rs"),
        _ => false,
    } || matches!(
        names.as_slice(),
        [.., src, bin, _, main] if src == "src" && bin == "bin" && main == "main.rs"
    );
    placed && src_components(&names) == 1
}

/// The path's components as text, lossily.
fn path_names(file: &Path) -> Vec<String> {
    file.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect()
}

/// How many components of the path are named `src`.
fn src_components(names: &[String]) -> usize {
    names.iter().filter(|name| *name == "src").count()
}

/// The module name a file holds when another file declares it: the stem, or
/// the directory name of a `mod.rs`.
fn module_name(file: &Path) -> Option<String> {
    let file_name = file.file_name()?.to_str()?;
    let stem = if file_name == "mod.rs" {
        file.parent()?.file_name()?
    } else {
        file.file_stem()?
    };
    stem.to_str().map(str::to_string)
}

/// Whether the file declares a module of that name anywhere, in any form:
/// a sibling target root such as `tests/all.rs` with `mod it;` mounts
/// `tests/it.rs` as its module, so that file is not only its own root.
pub(crate) fn declares_module_named(tree: &ast::SourceFile, name: &str) -> bool {
    tree.syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| {
            module
                .name()
                .is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
        })
}

/// Whether the file's own top level declares a module of that name in any
/// form: out of line, inline, or moved by an attribute.
fn names_module_at_top_level(tree: &ast::SourceFile, name: &str) -> bool {
    tree.items().any(|item| {
        let ast::Item::Module(module) = item else {
            return false;
        };
        module
            .name()
            .is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
    })
}

/// Whether the file's own top level declares `mod name;` with no attribute
/// that may move it to another path.
fn declares_at_top_level(tree: &ast::SourceFile, name: &str) -> bool {
    default_declarations(tree, name).next().is_some()
}

fn default_declarations<'a>(
    tree: &'a ast::SourceFile,
    name: &'a str,
) -> impl Iterator<Item = ast::Module> + 'a {
    tree.items().filter_map(move |item| {
        let ast::Item::Module(module) = item else {
            return None;
        };
        (module.item_list().is_none()
            && module
                .name()
                .is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
            && !module.attrs().any(|attr| may_move_module(&attr)))
        .then_some(module)
    })
}

/// Whether the file's own top level declares an out-of-line `mod name;`
/// whose attributes may move it to another path.
fn moves_module_at_top_level(tree: &ast::SourceFile, name: &str) -> bool {
    tree.items().any(|item| {
        let ast::Item::Module(module) = item else {
            return false;
        };
        module.item_list().is_none()
            && module
                .name()
                .is_some_and(|ident| ident.text().trim_start_matches("r#") == name)
            && module.attrs().any(|attr| may_move_module(&attr))
    })
}

/// A `#[path]` attribute, or a `cfg_attr` that spells `path` among the
/// attributes it may add. Other attributes (`cfg`, `doc`, lints) leave
/// default resolution in place.
fn may_move_module(attr: &ast::Attr) -> bool {
    match attribute_name(attr).as_str() {
        "" | "path" => true,
        "cfg_attr" => attr.syntax().text().to_string().contains("path"),
        _ => false,
    }
}

/// The leading path of an attribute (`cfg` for `#[cfg(test)]`), read from
/// its text: `ast::Attr::path` has no path for the dedicated `cfg` and
/// `cfg_attr` meta nodes. Empty when the attribute spells none. A raw
/// spelling (`#[r#macro_use]`) names the same attribute.
pub(super) fn attribute_name(attr: &ast::Attr) -> String {
    let text = attr
        .meta()
        .map(|meta| meta.syntax().text().to_string())
        .unwrap_or_default();
    let text = text.trim_start();
    text.strip_prefix("r#")
        .unwrap_or(text)
        .chars()
        .take_while(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | ':'))
        .collect()
}

#[cfg(test)]
mod tests;
