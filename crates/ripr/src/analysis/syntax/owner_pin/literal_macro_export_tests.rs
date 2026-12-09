#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

const EXPORT: &str = "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n";

#[test]
fn only_a_plain_unconditional_root_declaration_supplies_an_export_witness() {
    assert_eq!(
        literal_root_macro_exports(EXPORT).get("assert_eq"),
        Some(&2)
    );
    assert!(
        literal_root_macro_exports(&EXPORT.replace("assert_eq", "r#assert_eq"))
            .contains_key("assert_eq")
    );
    for source in [
        EXPORT.replace("#[macro_export]", ""),
        format!("#[cfg(all())]\n{EXPORT}"),
        format!("#![cfg(all())]\n{EXPORT}"),
        format!("mod nested {{ {EXPORT} }}"),
        format!("#[custom]\n{EXPORT}"),
        EXPORT.replace("#[macro_export]", "#[cfg_attr(all(), macro_export)]"),
        EXPORT.replace("#[macro_export]", "#[macro_export(local_inner_macros)]"),
        "pub use other::assert_eq;".to_string(),
        format!("macro_rules! emit {{ () => {{ {EXPORT} }}; }}"),
        format!("{EXPORT} fn broken("),
    ] {
        assert!(literal_root_macro_exports(&source).is_empty(), "{source}");
    }
}

#[test]
fn macro_use_records_the_source_crate_only_for_selected_plain_imports() {
    for (source, selected) in [
        ("#[macro_use] extern crate other;", true),
        ("#[macro_use] extern crate other as renamed;", true),
        (
            "#[macro_use(r#assert_eq, unrelated,)] extern crate r#other;",
            true,
        ),
        ("#[macro_use(unrelated)] extern crate other;", false),
        ("#[cfg(all())] #[macro_use] extern crate other;", false),
        ("#[cfg_attr(all(), macro_use)] extern crate other;", false),
        (
            "#[macro_use(assert_eq)] #[macro_use(unrelated)] extern crate other;",
            false,
        ),
        ("mod inner { #[macro_use] extern crate other; }", false),
        ("#[macro_use] mod other;", false),
    ] {
        let sites = trusted_macro_binding_sites(
            source,
            &BTreeSet::new(),
            &["assert_eq"],
            &|_, _| false,
            &|_| false,
        );
        assert!(
            !sites.is_empty(),
            "the original ambiguity must remain: {source}"
        );
        assert_eq!(
            sites.iter().any(|(_, site)| matches!(
                &site.kind,
                MacroBindingKind::ExternMacroUse { krate, .. } if krate == "other"
            )),
            selected,
            "{source}"
        );
    }
}
