#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;
use std::collections::BTreeSet;

#[test]
fn binding_free_index_is_collected_once_per_file_not_per_macro() {
    let mut src = String::from("macro_rules! wrap { ($e:expr) => { $e }; }\nfn f() {\n");
    for i in 0..40 {
        src.push_str(&format!("    wrap!(format!(\"{i}\"));\n"));
    }
    src.push_str("}\n");
    let _ = take_binding_free_index_count();
    let _sites = trusted_macro_binding_sites(
        &src,
        &BTreeSet::new(),
        &["assert_eq", "assert", "format"],
        &|_, _| true,
        &|_| false,
    );
    assert_eq!(
        take_binding_free_index_count(),
        1,
        "wrapper facts must be collected once per parsed file, not once per macro"
    );
}

/// The textual scope of a wrapper in an inline module walks that whole
/// module, so it is answered once per definition, not once per call and
/// queried name set (#11613).
#[test]
fn wrapper_definition_facts_are_answered_once_per_definition_not_per_call() {
    let mut src =
        String::from("mod inner {\n    macro_rules! wrap { ($e:expr) => { $e }; }\n    fn f() {\n");
    for i in 0..40 {
        src.push_str(&format!("        wrap!(format!(\"{i}\"));\n"));
    }
    src.push_str("    }\n}\n");
    let _ = take_wrapper_definition_count();
    let sites = trusted_macro_binding_sites(
        &src,
        &BTreeSet::new(),
        &["assert_eq", "assert", "format"],
        &|_, _| true,
        &|_| false,
    );
    assert_eq!(
        take_wrapper_definition_count(),
        1,
        "a wrapper definition's scope and body must be read once per file"
    );
    // The union scan and each singleton-name scan share one file index,
    // so the definition is still read once across all of them.
    let (union, singletons) = trusted_macro_binding_site_sets(
        &src,
        &BTreeSet::new(),
        &["assert_eq", "assert", "format"],
        &["format", "assert_eq"],
        &|_, _| true,
        &|_| false,
    );
    assert_eq!(
        take_wrapper_definition_count(),
        1,
        "a wrapper definition must be read once across the union and singleton scans"
    );
    assert!(union.is_empty(), "{union:?}");
    assert!(singletons.is_empty(), "{singletons:?}");
    // The memo keeps the answer: every call of the bounded, inert wrapper
    // stays binding-free, exactly as the file-level wrapper does.
    let mut file_level = String::from("macro_rules! wrap { ($e:expr) => { $e }; }\nfn f() {\n");
    for i in 0..40 {
        file_level.push_str(&format!("    wrap!(format!(\"{i}\"));\n"));
    }
    file_level.push_str("}\n");
    let file_level_sites = trusted_macro_binding_sites(
        &file_level,
        &BTreeSet::new(),
        &["assert_eq", "assert", "format"],
        &|_, _| true,
        &|_| false,
    );
    assert_eq!(sites, file_level_sites);
    assert!(sites.is_empty(), "{sites:?}");
    // A call past the module that bounds the definition is outside its
    // textual scope, so the remembered reach must still refuse it.
    let outside = "mod inner {\n    macro_rules! wrap { ($e:expr) => { $e }; }\n    fn f() { wrap!(format!(\"0\")); }\n}\nfn g() { wrap!(format!(\"1\")); }\n";
    let outside_sites = trusted_macro_binding_sites(
        outside,
        &BTreeSet::new(),
        &["assert_eq", "assert", "format"],
        &|_, _| true,
        &|_| false,
    );
    assert!(
        !outside_sites.is_empty(),
        "a call outside the wrapper's scope must stay a site"
    );
}
