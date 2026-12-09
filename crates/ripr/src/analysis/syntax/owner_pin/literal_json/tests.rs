#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::super::owner_pin_assertions;
use super::{
    crate_namespace_rebound, json_namespace_rebound, literal_json_import_visible,
    literal_json_import_visible_among, take_canonical_import_checks, take_use_scan_count,
};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::AstNode;

#[test]
fn a_use_tree_that_binds_serde_json_from_elsewhere_rebinds_the_namespace() {
    let rebinds = |source: &str| {
        ra_ap_syntax::ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT)
            .tree()
            .syntax()
            .descendants()
            .any(|node| json_namespace_rebound(&node))
    };
    for source in [
        "use other::serde_json;",
        "use other::/* note */serde_json;",
        "use other::{serde_json};",
        "use other::serde_json::{self};",
        "use other::{serde_json::{self}};",
        "use crate::serde_json::{self, json};",
        "use self::serde_json;",
        "use super::serde_json::{self};",
        "use other as serde_json;",
        "mod serde_json {}",
    ] {
        assert!(rebinds(source), "{source}");
    }
    for source in [
        "use serde_json::json;",
        "use serde_json::{json, Value};",
        "use serde_json::{self, json};",
        "use ::serde_json::{self};",
        "use serde_json::{self};",
        "use /* note */ serde_json::{self, json};",
        "use serde_json;",
        "use ::serde_json;",
        "use r#serde_json::{self, json};",
        "use other::json;",
    ] {
        assert!(!rebinds(source), "{source}");
    }
}

#[test]
fn the_crates_own_same_named_macro_does_not_rebind_its_namespace() {
    let rebinds = |source: &str| {
        ra_ap_syntax::ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT)
            .tree()
            .syntax()
            .descendants()
            .any(|node| crate_namespace_rebound(&node, "anyhow"))
    };
    for source in [
        "use other::anyhow;",
        "use other::{anyhow::{self}};",
        "use other as anyhow;",
        "extern crate other as anyhow;",
        "mod anyhow {}",
    ] {
        assert!(rebinds(source), "{source}");
    }
    for source in [
        "use anyhow::anyhow;",
        "use ::anyhow::anyhow;",
        "use anyhow::{anyhow, Result};",
        "use anyhow::{self, anyhow};",
        "use anyhow;",
    ] {
        assert!(!rebinds(source), "{source}");
    }
}

#[test]
fn json_use_scan_runs_once_per_file_not_per_macro() {
    let mut src = String::from("use serde_json::json;\n#[test]\nfn checks() {\n");
    for i in 0..40 {
        src.push_str(&format!(
            "    let _p{i} = json!(null);\n    assert_eq!(1, 1);\n"
        ));
    }
    src.push_str("}\n");
    let _ = take_use_scan_count();
    let assertions = owner_pin_assertions(&src, &["assert_eq", "json"]);
    assert!(assertions.parsed, "synthetic json-macro file must parse");
    assert_eq!(
        take_use_scan_count(),
        1,
        "import visibility must scan the file's use items once, not once per macro"
    );
}

/// #13703: whether a `use` is a canonical json import is decided once
/// per item when the file's uses are collected, not once per (macro
/// call, item), and the answers match asking every item for every call.
#[test]
fn canonical_json_imports_are_decided_once_per_use_not_per_macro() -> Result<(), String> {
    let mut src = String::new();
    for i in 0..30 {
        src.push_str(&format!("use std::collections::BTreeMap as M{i};\n"));
    }
    src.push_str("#[cfg(test)]\nuse serde_json::json;\n");
    src.push_str("mod inner {\n    use serde_json::json;\n    fn g() { json!(null); }\n}\n");
    src.push_str("mod renamed {\n    use serde_json::json as j;\n    fn h() { json!(1); }\n}\n");
    src.push_str("#[test]\nfn checks() {\n");
    for _ in 0..40 {
        src.push_str("    assert_eq!(1, 1);\n");
    }
    src.push_str("}\n");
    let _ = take_canonical_import_checks();
    let assertions = owner_pin_assertions(&src, &["assert_eq", "json"]);
    assert!(assertions.parsed, "synthetic file must parse");
    let checks = take_canonical_import_checks();
    // 33 `use` items are each asked once at collection; only the one
    // canonical import is asked again per macro call (42 calls), where
    // asking every item for every call would be 33 * 42.
    assert!(
        (33..=33 + 2 * 42).contains(&checks),
        "{checks} canonical-import checks for 33 uses and 42 macro calls"
    );

    let parse = parse_clean_source_file(&src).ok_or_else(|| "parse".to_string())?;
    let file = parse.tree();
    let every_use: Vec<_> = file
        .syntax()
        .descendants()
        .filter_map(ra_ap_syntax::ast::Use::cast)
        .collect();
    let canonical = super::literal_json_uses(&file);
    assert_eq!(every_use.len(), 33);
    assert_eq!(canonical.len(), 1, "attributed and renamed imports are out");
    let calls: Vec<_> = file
        .syntax()
        .descendants()
        .filter_map(ra_ap_syntax::ast::MacroCall::cast)
        .collect();
    let visible: Vec<bool> = calls
        .iter()
        .map(|call| literal_json_import_visible_among(&canonical, call.syntax()))
        .collect();
    let unfiltered: Vec<bool> = calls
        .iter()
        .map(|call| literal_json_import_visible_among(&every_use, call.syntax()))
        .collect();
    assert_eq!(visible, unfiltered);
    assert_eq!(visible.iter().filter(|seen| **seen).count(), 1);
    assert!(visible[0], "only the call beside the plain import sees it");
    Ok(())
}

#[test]
fn cached_uses_keep_per_call_scope() -> Result<(), String> {
    let source = "mod other { use serde_json::json; }\nfn f() { json!(null); }\n";
    let parse = parse_clean_source_file(source).ok_or_else(|| "parse".to_string())?;
    let file = parse.tree();
    let call = file
        .syntax()
        .descendants()
        .find_map(ra_ap_syntax::ast::MacroCall::cast)
        .ok_or_else(|| "json call".to_string())?;
    assert_eq!(
        literal_json_import_visible_among(&super::literal_json_uses(&file), call.syntax()),
        literal_json_import_visible(call.syntax())
    );
    assert!(
        !literal_json_import_visible(call.syntax()),
        "a use in another module must not make json visible"
    );
    Ok(())
}
