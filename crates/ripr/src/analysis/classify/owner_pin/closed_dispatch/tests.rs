#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_pin"))]
use super::{
    attribute_path_is_builtin, derive_list_is_builtin, fn_definitions, manifest_is_proc_macro,
    source_attributes_are_builtin,
};

#[test]
fn counts_every_written_definition_of_the_method() {
    let source = "trait Shape { fn area(&self) -> u32; }\n\
                      impl Shape for Square { fn  area(&self) -> u32 { 1 } }\n\
                      trait Ext { fn r#area(&self) -> u32 { 7 } }\n\
                      fn areas() {}\n\
                      fn größe() {}\n";
    assert_eq!(fn_definitions(source, "area"), 3);
    assert_eq!(fn_definitions(source, "areas"), 1);
    assert_eq!(fn_definitions(source, "größe"), 1);
    assert_eq!(fn_definitions("let fnx = area;", "area"), 0);
}

#[test]
fn only_compiler_derives_and_attributes_are_builtin() {
    for source in [
        "#[derive(Debug, Clone, PartialEq)]\nstruct S;",
        "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}",
        "#[cfg_attr(test, derive(Debug))]\nstruct S;",
        "#![warn(missing_docs)]\n#[rustfmt::skip]\nfn f() {}",
        "/// docs\n#[doc = \"x\"]\nfn f() {}",
        "fn f() {}",
    ] {
        assert!(source_attributes_are_builtin(source), "{source}");
    }
    for source in [
        "#[derive(Ext)]\nstruct Marker;",
        "#[derive(Debug, serde::Serialize)]\nstruct S;",
        "#[path = \"../../shared/ext.rs\"]\nmod ext;",
        "#[cfg_attr(test, path = \"x.rs\")]\nmod ext;",
        "#[tokio::test]\nasync fn t() {}",
        "#[my_attribute]\nfn f() {}",
        "#[derive(Debug)\nstruct S;",
    ] {
        assert!(!source_attributes_are_builtin(source), "{source}");
    }
    assert!(attribute_path_is_builtin("clippy::too_many_arguments"));
    assert!(!attribute_path_is_builtin("path"));
    assert!(derive_list_is_builtin("(Debug, Clone,)"));
    assert!(!derive_list_is_builtin("(Debug, std::hash::Hash)"));
}

#[test]
fn a_proc_macro_manifest_is_detected() -> Result<(), toml::de::Error> {
    let proc_macro: toml::Table =
        "[package]\nname = \"mac\"\n[lib]\nproc-macro = true\n".parse()?;
    let underscore: toml::Table = "[lib]\nproc_macro = true\n".parse()?;
    let plain: toml::Table =
        "[package]\nname = \"probe\"\n[lib]\npath = \"src/lib.rs\"\n".parse()?;
    assert!(manifest_is_proc_macro(&proc_macro));
    assert!(manifest_is_proc_macro(&underscore));
    assert!(!manifest_is_proc_macro(&plain));
    Ok(())
}
