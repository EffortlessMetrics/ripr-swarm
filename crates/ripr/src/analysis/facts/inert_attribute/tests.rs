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
    let source = concat!(
        "#![allow(clippy::all)]\n#[allow(dead",
        "_code)]\n#[inline(always)]\n#[must_use = \"use it\"]\n#[deprecated]\n",
        "#[expect(unused)]\n#[repr(C)]\n#[cold]\n#[track_caller]\n#[doc(hidden)]\nfn zz() {}\n"
    );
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

#[test]
fn derive_names_match_whole_identifiers_and_std_paths_are_the_builtin() {
    let parse = |source: &str| SourceFile::parse(source, Edition::Edition2024).tree();
    for source in [
        "use std::collections::HashMap;",
        "use std::cmp::Ordering;",
        "use crate::cloner::CloneWith;",
        "use debug_tools::DebugMap;",
        "use std::hash::Hash;",
        "use core::fmt::{Debug, Display};",
        "use ::std::cmp::Ord;",
    ] {
        assert!(!source_rebinds_builtin_derive(&parse(source)), "{source}");
    }
    for source in [
        "use std::fmt::Display as Debug;",
        "use my_derive::{Clone, Other};",
        "use other::Thing as Hash;",
    ] {
        assert!(source_rebinds_builtin_derive(&parse(source)), "{source}");
    }
}

#[test]
fn local_module_globs_are_found_for_the_workspace_check() {
    let parse = |source: &str| SourceFile::parse(source, Edition::Edition2024).tree();
    assert!(source_has_local_module_glob(&parse("use super::*;")));
    assert!(source_has_local_module_glob(&parse(
        "mod tests { use crate::*; }"
    )));
    assert!(!source_has_local_module_glob(&parse("use other::*;")));
    assert!(!source_has_local_module_glob(&parse("use super::Bag;")));
}
