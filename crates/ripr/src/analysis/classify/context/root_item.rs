//! #23435: a library's crate root that names an item itself.
//!
//! `use gauge::Cap;` can bind another crate's `Cap` only through a glob
//! re-export or code ripr did not place (a module mounted inside a macro call,
//! an `include!`). An explicit name in the crate root settles it: it hides a
//! glob's, and a second explicit one does not compile (E0252, E0255). An item
//! under a `cfg` settles nothing: another build may name something else.

use std::path::{Path, PathBuf};

use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName, HasVisibility};

use super::super::reveal::{contains_as_whole_word, flattened_use_paths};
use crate::analysis::facts::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;

/// Whether `file` reaches `name` in another crate only as `krate::name`, and
/// the library rooted at `owner_root` binds that to an item of its own.
pub(super) fn root_names_its_own(
    index: &RustIndex,
    owner_root: &Path,
    name: &str,
    file: &Path,
) -> bool {
    imports_from_a_crate_root_only(index, name, file) && root_binds(index, owner_root, name)
}

/// Whether each path to `name` in `file` has one segment before it.
fn imports_from_a_crate_root_only(index: &RustIndex, name: &str, file: &Path) -> bool {
    let Some(facts) = index.files().get(file) else {
        return false;
    };
    let imports: Vec<_> = flattened_use_paths(&facts.source)
        .into_iter()
        .filter(|import| contains_as_whole_word(&import.path, name))
        .collect();
    let is_direct = |path: &str| {
        path.split_once("::").is_some_and(|(root, item)| {
            item.trim() == name && !matches!(root.trim(), "" | "crate" | "self" | "super")
        })
    };
    // A path written in the code (`gauge::fs::Cap::new(5)`) is another way.
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&facts.source);
    let written_deep = masked.match_indices("::").any(|(at, _)| {
        masked[at + 2..]
            .trim_start()
            .strip_prefix(name)
            .is_some_and(|rest| !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_'))
            && masked[..at]
                .trim_end()
                .trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_')
                .trim_end()
                .ends_with("::")
    });
    !imports.is_empty()
        && !written_deep
        && !an_inner_glob_may_hide_an_import(&facts.source)
        && imports
            .iter()
            .all(|import| import.alias.is_none() && is_direct(&import.path))
}

/// Whether a block or an inner module of `source` has a glob import of names
/// that are not already those of the file: what it brings in hides an import
/// written further out (`use gauge::fs::*;` inside a test).
fn an_inner_glob_may_hide_an_import(source: &str) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .filter(|import| {
            import
                .syntax()
                .parent()
                .is_some_and(|parent| !ast::SourceFile::can_cast(parent.kind()))
        })
        .flat_map(|import| flattened_use_paths(&import.syntax().text().to_string()))
        .any(|import| {
            let Some((module, "*")) = import
                .path
                .rsplit_once("::")
                .map(|(module, last)| (module, last.trim()))
            else {
                return false;
            };
            let mut segments = module.split("::").map(str::trim);
            !matches!(segments.clone().next(), Some("std" | "core" | "alloc"))
                && !segments.all(|segment| segment == "super")
        })
}

/// Whether the crate root declares `name`, or names it in one `pub use` from
/// the file of a module of its own that declares it.
fn root_binds(index: &RustIndex, owner_root: &Path, name: &str) -> bool {
    let Some(root) = index.files().get(owner_root) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file_memoized(&root.source) else {
        return false;
    };
    let file = parse.tree();
    if declares(&file, name) {
        return true;
    }
    // Where a module's file lies is known only without `#[path]`.
    if root.source.contains("path") && root.source.replace(' ', "").contains("path=") {
        return false;
    }
    let mut paths = file.items().filter_map(|item| match item {
        ast::Item::Use(item) => {
            let settles = item.visibility().is_some() && is_in_every_build(&item);
            let text = item.syntax().text().to_string();
            let named: Vec<_> = flattened_use_paths(&text)
                .into_iter()
                .filter(|import| match &import.alias {
                    Some(alias) => alias == name,
                    None => import.path.rsplit("::").next() == Some(name),
                })
                .collect();
            (!named.is_empty()).then_some((settles, named))
        }
        _ => None,
    });
    let Some((true, named)) = paths.next() else {
        return false;
    };
    let ([import], None) = (named.as_slice(), paths.next()) else {
        return false;
    };
    import.alias.is_none()
        && module_file(&file, owner_root, &import.path, index).is_some_and(|module| {
            index
                .files()
                .get(&module)
                .and_then(|facts| parse_clean_source_file_memoized(&facts.source))
                .is_some_and(|parse| declares(&parse.tree(), name))
        })
}

/// The file of `gauge` in `crate::gauge::Cap`, when the crate root mounts that
/// module from a file of its own.
fn module_file(
    root: &ast::SourceFile,
    owner_root: &Path,
    path: &str,
    index: &RustIndex,
) -> Option<PathBuf> {
    let segments: Vec<&str> = path.split("::").map(str::trim).collect();
    let module = match segments[..] {
        ["crate" | "self", module, _] | [module, _] => module,
        _ => return None,
    };
    // `mod gauge;` at the top level, once. One inside a macro call is not seen
    // and not needed: a second module of the name would not compile, but the
    // name could then be a dependency's.
    let mut mounts = root.items().filter_map(|item| match item {
        ast::Item::Module(item) if item.name().is_some_and(|name| name.text() == module) => {
            Some(item.item_list().is_none() && is_in_every_build(&item))
        }
        _ => None,
    });
    if mounts.next() != Some(true) || mounts.next().is_some() {
        return None;
    }
    let source_dir = owner_root.parent()?;
    let flat = source_dir.join(format!("{module}.rs"));
    let nested = source_dir.join(module).join("mod.rs");
    match (
        index.files().get(&flat).is_some(),
        index.files().get(&nested).is_some(),
    ) {
        (true, false) => Some(flat),
        (false, true) => Some(nested),
        _ => None,
    }
}

/// Whether `file` declares a type or function `name` among its own items, in
/// every build.
fn declares(file: &ast::SourceFile, name: &str) -> bool {
    file.items().any(|item| {
        let declared = match &item {
            ast::Item::Struct(item) => item.name(),
            ast::Item::Enum(item) => item.name(),
            ast::Item::Union(item) => item.name(),
            ast::Item::Fn(item) => item.name(),
            _ => None,
        };
        declared.is_some_and(|declared| declared.text() == name) && is_in_every_build(&item)
    })
}

/// Whether `item` has no attribute that may leave it out or rewrite its name.
fn is_in_every_build(item: &impl HasAttrs) -> bool {
    item.attrs().all(|attribute| {
        attribute.path().is_some_and(|path| {
            matches!(
                path.syntax().text().to_string().as_str(),
                "derive"
                    | "doc"
                    | "allow"
                    | "expect"
                    | "warn"
                    | "deny"
                    | "must_use"
                    | "non_exhaustive"
                    | "repr"
                    | "inline"
                    | "deprecated"
                    | "macro_use"
                    | "track_caller"
            )
        })
    })
}
