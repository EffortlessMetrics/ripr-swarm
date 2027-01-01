//! Built-in attributes that expand to nothing (#18073).
//!
//! Bounded constructions that refuse on "any attribute" lose credit in nearly
//! every real crate, because a lint level such as `#[allow(..)]` or `#[inline]` appears
//! somewhere in the workspace. These attributes are resolved by the compiler
//! itself: a macro cannot shadow a built-in attribute name, and none of them
//! introduces an item, a binding or a call. Unknown paths, `cfg_attr` (which
//! expands to any attribute) and multi-segment paths stay outside this set.

use ra_ap_syntax::{AstNode, ast};

/// Built-in attributes that neither bind a name nor add code. `cfg` and
/// `derive` are deliberately absent: `cfg` can remove code, and a derive name
/// resolves through ordinary imports (see [`builtin_derive_only`]).
const INERT_BUILTIN_ATTRIBUTES: &[&str] = &[
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "doc",
    "inline",
    "must_use",
    "repr",
    "non_exhaustive",
    "track_caller",
    "cold",
    "deprecated",
];

/// The derives the standard prelude supplies. A file may import a derive
/// macro under one of these names, so callers pair this list with
/// [`source_rebinds_builtin_derive`].
pub(crate) const BUILTIN_DERIVES: &[&str] = &[
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
];

/// Whether the attribute is one of the built-in attributes that expand to
/// nothing: lint levels, `doc`, `inline`, `must_use`, `repr`,
/// `non_exhaustive`, `track_caller`, `cold` and `deprecated`, in outer or
/// inner position.
pub(crate) fn attribute_is_inert_builtin(attr: &ast::Attr) -> bool {
    attr.meta()
        .and_then(|meta| meta.simple_name())
        .is_some_and(|name| INERT_BUILTIN_ATTRIBUTES.contains(&name.as_str()))
}

/// Whether the attribute is a `derive` naming only prelude derives. The
/// generated implementations add no item, binding or call of a workspace
/// name, provided the file does not rebind the derive names.
pub(crate) fn builtin_derive_only(attr: &ast::Attr) -> bool {
    let compact: String = attr
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    compact
        .strip_prefix("#[derive(")
        .and_then(|value| value.strip_suffix(")]"))
        .is_some_and(|names| {
            names
                .trim_end_matches(',')
                .split(',')
                .all(|name| BUILTIN_DERIVES.contains(&name))
        })
}

/// Whether an import or extern crate in the parsed file could bind one of the
/// prelude derive names, making a `#[derive(..)]` resolve to a user macro.
/// Any glob import outside the workspace's own modules counts, since its
/// target may export such a macro.
pub(crate) fn source_rebinds_builtin_derive(file: &ast::SourceFile) -> bool {
    file.syntax().descendants().any(|node| {
        if !(ast::Use::can_cast(node.kind()) || ast::ExternCrate::can_cast(node.kind())) {
            return false;
        }
        let text = node.text().to_string();
        binds_builtin_derive_name(&text) || (text.contains('*') && !local_module_glob(&text))
    })
}

/// Whether a `use` or `extern crate` item binds one of [`BUILTIN_DERIVES`]
/// by name. Names are whole identifiers, so `HashMap` or `Ordering` never
/// read as `Hash` or `Ord` (review on #18221). An unrenamed import rooted at
/// `std`, `core` or `alloc` (`use std::hash::Hash;`) binds the same built-in
/// derive the prelude does, so it is not a rebind; a rename (`as Debug`)
/// anywhere in the item still is.
fn binds_builtin_derive_name(text: &str) -> bool {
    let names_derive = text
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .any(|token| BUILTIN_DERIVES.contains(&token));
    if !names_derive {
        return false;
    }
    let renamed = text
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .any(|token| token == "as");
    let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    let std_rooted = compact
        .strip_prefix("use")
        .map(|path| path.trim_start_matches("::"))
        .is_some_and(|path| {
            ["std::", "core::", "alloc::"]
                .iter()
                .any(|root| path.starts_with(root))
        });
    renamed || !std_rooted
}

/// Whether the parsed file holds a workspace-local glob (`use super::*;` and
/// the like). Such a glob also imports the target module's private `use`
/// bindings, and glob names shadow the std prelude, so a derive name another
/// workspace file imports can reach this file through it. The caller decides
/// that across the workspace; this file alone cannot.
pub(crate) fn source_has_local_module_glob(file: &ast::SourceFile) -> bool {
    file.syntax()
        .descendants()
        .filter(|node| ast::Use::can_cast(node.kind()))
        .any(|node| local_module_glob(&node.text().to_string()))
}

/// `use super::*;`, `use self::*;`, `use crate::*;` and chains of those reach
/// only workspace modules. They are not rebinds by themselves, but they carry
/// whatever those modules import ([`source_has_local_module_glob`]).
fn local_module_glob(text: &str) -> bool {
    let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    let Some(path) = compact
        .strip_prefix("use")
        .and_then(|rest| rest.strip_suffix(';'))
        .and_then(|rest| rest.strip_suffix("::*"))
    else {
        return false;
    };
    path.split("::")
        .all(|segment| matches!(segment, "crate" | "self" | "super"))
}

#[cfg(test)]
mod tests;
