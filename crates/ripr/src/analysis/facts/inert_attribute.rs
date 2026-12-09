//! Built-in attributes that expand to nothing (#18073).
//!
//! Bounded constructions that refuse on "any attribute" lose credit in nearly
//! every real crate, because `#[allow(dead_code)]` or `#[inline]` appears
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
        BUILTIN_DERIVES.iter().any(|name| text.contains(name))
            || (text.contains('*') && !local_module_glob(&text))
    })
}

/// `use super::*;`, `use self::*;`, `use crate::*;` and chains of those reach
/// only workspace modules, whose own imports this scan also reads.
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
mod tests {
    use super::*;
    use ra_ap_syntax::{Edition, SourceFile};

    fn attrs(source: &str) -> Vec<ast::Attr> {
        let parse = SourceFile::parse(source, Edition::Edition2024);
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Attr::cast)
            .collect()
    }

    #[test]
    fn lint_and_codegen_attributes_are_inert() {
        let source = "#![allow(clippy::all)]\n#[allow(dead_code)]\n#[inline(always)]\n\
                      #[must_use = \"use it\"]\n#[deprecated]\n#[expect(unused)]\n\
                      #[repr(C)]\n#[cold]\n#[track_caller]\n#[doc(hidden)]\nfn zz() {}\n";
        let found = attrs(source);
        assert_eq!(found.len(), 10);
        assert!(found.iter().all(attribute_is_inert_builtin));
    }

    #[test]
    fn expanding_and_unknown_attributes_are_not_inert() {
        for source in [
            "#[some_proc_macro::attr] fn zz() {}",
            "#[my_attr] fn zz() {}",
            "#[cfg_attr(test, my_attr)] fn zz() {}",
            "#[cfg(feature = \"x\")] fn zz() {}",
            "#[derive(Debug)] struct S;",
            "#[tokio::test] fn zz() {}",
            "#[lint::allow(x)] fn zz() {}",
        ] {
            let found = attrs(source);
            assert_eq!(found.len(), 1, "{source}");
            assert!(!attribute_is_inert_builtin(&found[0]), "{source}");
        }
    }

    #[test]
    fn only_prelude_derives_count_as_builtin() {
        let builtin = attrs("#[derive(Debug, Clone, PartialEq,)] struct S;");
        assert!(builtin_derive_only(&builtin[0]));
        let custom = attrs("#[derive(Debug, Serialize)] struct S;");
        assert!(!builtin_derive_only(&custom[0]));
        let pathed = attrs("#[derive(serde::Serialize)] struct S;");
        assert!(!builtin_derive_only(&pathed[0]));
    }

    #[test]
    fn imports_that_could_rename_a_derive_are_detected() {
        let parse = |source: &str| SourceFile::parse(source, Edition::Edition2024).tree();
        assert!(source_rebinds_builtin_derive(&parse(
            "use my_derive::Debug;"
        )));
        assert!(source_rebinds_builtin_derive(&parse("use other::*;")));
        assert!(source_rebinds_builtin_derive(&parse(
            "extern crate x as Clone;"
        )));
        assert!(!source_rebinds_builtin_derive(&parse("use std::fmt;")));
        assert!(!source_rebinds_builtin_derive(&parse(
            "mod tests { use super::*; }"
        )));
        assert!(source_rebinds_builtin_derive(&parse(
            "use super::{inner::*};"
        )));
    }
}
