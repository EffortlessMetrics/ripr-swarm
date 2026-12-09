#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

#[test]
fn scope_lists_top_level_definitions_and_plain_module_declarations() {
    let scope = macro_scope(
        "// header\n#[macro_use]\nmod macros;\n#[path = \"x.rs\"]\nmod odd;\nmod cases;\nmacro_rules! t {\n    // a comment\n    ($n:ident) => { #[test] fn $n() {} };\n}\nmod inline { macro_rules! hidden { () => {} } }\n",
    );
    assert!(scope.is_some(), "premise: the file parses");
    let scope = scope.unwrap_or_default();
    assert_eq!(
        scope
            .modules
            .iter()
            .map(|module| (module.name.as_str(), module.macro_use, module.plain))
            .collect::<Vec<_>>(),
        vec![
            ("macros", true, true),
            ("odd", false, false),
            ("cases", false, true)
        ]
    );
    assert_eq!(
        scope.macros.len(),
        1,
        "an inline module's macro is not top level"
    );
    assert_eq!(
        scope.macros[0].text,
        "macro_rules! t { ($n:ident) => { #[test] fn $n() {} }; }"
    );
}

#[test]
fn a_definition_with_a_multiline_token_is_not_flattened() {
    let scope = macro_scope("macro_rules! t {\n    () => { \"a\nb\" };\n}\n");
    assert_eq!(
        scope.map(|scope| (scope.macros.len(), scope.opaque)),
        Some((0, true))
    );
}

#[test]
fn an_inline_macro_use_module_makes_the_scope_opaque() {
    let scope = macro_scope("#[macro_use]\nmod inner { macro_rules! t { () => {} } }\n");
    assert_eq!(scope.map(|scope| scope.opaque), Some(true));
    let plain = macro_scope("mod inner { macro_rules! t { () => {} } }\n");
    assert_eq!(plain.map(|scope| scope.opaque), Some(false));
}

#[test]
fn a_call_is_a_name_and_a_bang_in_code() {
    let names: std::collections::BTreeSet<String> = ["t".to_string()].into();
    assert_eq!(first_macro_call("assert!(x); t!(a);", &names), Some(12));
    assert_eq!(first_macro_call("fn f() { /* t!(x) */ }", &names), None);
    let inert =
        "macro_rules! unused { () => { t!(earlier); } }\n#[macro_use] mod macros;\nt!(x);\n";
    assert_eq!(first_macro_call(inert, &names), inert.rfind("t!(x)"));
    assert_eq!(first_macro_call("const S: &str = \"t!(x)\";", &names), None);
    // Text that names a generator only inside a longer identifier passes
    // the prefilter and is still rejected by the token walk.
    assert_eq!(first_macro_call("fn tt() { tt!(a); }", &names), None);
    // A file that mentions no generator and one that does not parse both
    // yield nothing.
    assert_eq!(first_macro_call("fn f() { g!(a); }", &names), None);
    assert_eq!(first_macro_call("t!(", &names), None);
}

fn calls_of(source: &str, name: &str) -> GeneratorCalls {
    let names: std::collections::BTreeSet<String> = [name.to_string()].into();
    generator_calls(source, &names)
        .and_then(|mut calls| calls.remove(name))
        .unwrap_or_default()
}

#[test]
fn a_path_import_reaches_only_top_level_calls() {
    let top = calls_of("use crate::t;\nt!(a);\nt!(b);\n", "t");
    assert!(top.bare && !top.nested_bare);
    assert!(calls_of("use crate::t;\nmod tests { t!(a); }\n", "t").nested_bare);
    assert!(calls_of("use crate::t;\nfn f() { t!(a); }\n", "t").nested_bare);
    assert_eq!(
        calls_of("use crate::t;\nu!(a);\n", "t"),
        GeneratorCalls::default()
    );
}

#[test]
fn crate_path_calls_record_the_prefix_only_at_top_level() {
    let source = "crate::t!(a);\ncrate :: t!(b);\nother::t!(c);\nself::t!(d);\nfn f() { crate::t!(e); }\ncrate::x::t!(f);\n";
    let calls = calls_of(source, "t");
    assert!(!calls.bare, "no bare call: {calls:?}");
    let prefixes: Vec<&str> = calls
        .crate_prefixes
        .iter()
        .filter_map(|&(start, end)| source.get(start..end))
        .collect();
    assert_eq!(prefixes, vec!["crate::", "crate :: "]);
}

fn uses_of(source: &str) -> Vec<Vec<String>> {
    macro_scope(source)
        .map(|scope| scope.uses.into_iter().map(|import| import.names).collect())
        .unwrap_or_default()
}

#[test]
fn a_group_of_plain_crate_names_is_a_path_import() {
    let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!(uses_of("use crate::{a, b};\n"), vec![names(&["a", "b"])]);
    assert_eq!(uses_of("use crate::{a, b,};\n"), vec![names(&["a", "b"])]);
    assert_eq!(uses_of("use crate::a;\n"), vec![names(&["a"])]);
    for refused in [
        "use crate::{a, b as c};\n",
        "use crate::{a, nested::b};\n",
        "use crate::{a, *};\n",
        "use crate::{a, self};\n",
        "use crate::{a, a};\n",
        "use crate::{};\n",
        "pub use crate::{a, b};\n",
        "#[cfg(test)]\nuse crate::{a, b};\n",
        "use other::{a, b};\n",
        "use crate::m::{a, b};\n",
    ] {
        assert!(uses_of(refused).is_empty(), "{refused}");
    }
}

#[test]
fn blanking_one_group_member_keeps_the_rest_valid() {
    let source = "use crate::{t, helper, u};\nt!(a);\nu!(b);\n";
    let imported = |names: &[&str]| ImportedMacros {
        definitions: "macro_rules! t { () => {} } macro_rules! u { () => {} }".to_string(),
        path_imports: names.iter().map(|n| n.to_string()).collect(),
        ..ImportedMacros::default()
    };
    let both = splice_imported_macros(source, &imported(&["t", "u"])).unwrap_or_default();
    assert!(both.contains("use crate::{   helper,  "), "{both}");
    assert!(parse_clean_source_file(&both).is_some());
    let first = splice_imported_macros(source, &imported(&["t"])).unwrap_or_default();
    assert!(first.contains("use crate::{   helper, u};"), "{first}");
    let all = "use crate::{t, u,};\nt!(a);\n";
    let blanked = splice_imported_macros(all, &imported(&["t", "u"])).unwrap_or_default();
    assert!(!blanked.contains("use crate"), "{blanked}");
    assert_eq!(
        blanked.len(),
        all.len() + imported(&[]).definitions.len() + 1
    );
}

#[test]
fn blanking_a_crate_prefix_leaves_a_bare_call() {
    let source = "crate::t!(a);\nfn f() {}\n";
    let calls = calls_of(source, "t");
    let imported = ImportedMacros {
        definitions: "macro_rules! t { () => {} }".to_string(),
        blanked_prefixes: calls.crate_prefixes,
        ..ImportedMacros::default()
    };
    let spliced = splice_imported_macros(source, &imported).unwrap_or_default();
    assert_eq!(
        spliced,
        "macro_rules! t { () => {} }\n       t!(a);\nfn f() {}\n"
    );
}

#[test]
fn blanking_a_path_import_keeps_byte_ranges_with_multibyte_text() {
    let source = "use crate::t; // é\nuse crate::u; // ü€\nt!(a);\nu!(b);\n";
    let imported = ImportedMacros {
        definitions: "macro_rules! t { () => {} } macro_rules! u { () => {} }".to_string(),
        path_imports: vec!["t".to_string(), "u".to_string()],
        ..ImportedMacros::default()
    };
    let spliced = splice_imported_macros(source, &imported).unwrap_or_default();
    assert!(
        !spliced.is_empty(),
        "premise: the source parses and splices"
    );
    assert_eq!(
        spliced.matches('\n').count(),
        source.matches('\n').count() + 1
    );
    assert!(!spliced.contains("use crate"), "{spliced}");
    assert!(spliced.ends_with("t!(a);\nu!(b);\n"), "{spliced}");
}

#[test]
fn splicing_lands_after_inner_attributes_and_adds_one_line() {
    let source = "#![no_std]\n\nfn first() {}\nfn second() {}\n";
    let imported = ImportedMacros {
        definitions: "macro_rules! m { () => {} }".to_string(),
        path_imports: Vec::new(),
        ..ImportedMacros::default()
    };
    let spliced = splice_imported_macros(source, &imported);
    assert_eq!(
        spliced.as_deref(),
        Some("#![no_std]\n\nmacro_rules! m { () => {} }\nfn first() {}\nfn second() {}\n")
    );
    let single = |definitions: &str| ImportedMacros {
        definitions: definitions.to_string(),
        path_imports: Vec::new(),
        ..ImportedMacros::default()
    };
    assert_eq!(
        splice_imported_macros("", &single("x")),
        None,
        "no item to precede"
    );
    assert_eq!(splice_imported_macros(source, &single("a\nb")), None);
}
