#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

use super::*;
use crate::analysis::facts::{SourceRoleProvenance, compose_fixture_source_roles};
use crate::analysis::rust_index::summarize_file;
use std::path::{Path, PathBuf};

fn summarize_index(files: &[(&str, &str)], package: &str) -> RustIndex {
    let mut index = RustIndex::default();
    index.package_names.insert(package.to_string());
    index.package_names.insert(package.replace('-', "_"));
    for (path, text) in files {
        let facts = summarize_file(PathBuf::from(path), (*text).to_string());
        index.extend_tests(facts.tests.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    compose_fixture_source_roles(&mut index, Path::new(""));
    index
}

fn admits(index: &RustIndex, name: &str, test_file: &str) -> Option<bool> {
    let test = index
        .tests()
        .iter()
        .find(|test| test.file == Path::new(test_file))?;
    Some(unit_struct_value(
        name,
        test,
        index,
        &OwnerPinSyntax::default(),
    ))
}

#[test]
fn integration_use_paths_name_the_library_unit_struct() {
    let lib = "pub struct Request;\nimpl Request {\n    pub fn provide(&self, x: u32) -> u32 { x + 7 }\n}\n";
    for (tests, case) in [
        (
            "use demo::Request;\n#[test]\nfn calls() { assert_eq!(Request.provide(1), 8); }\n",
            "use_binding",
        ),
        (
            "use demo::Request;\n#[test]\nfn calls() { assert_eq!(demo::Request.provide(1), 8); }\n",
            "qualified_call",
        ),
        (
            "use demo::Request;\n#[test]\nfn calls() { let r = Request; assert_eq!(r.provide(1), 8); }\n",
            "let_binding",
        ),
    ] {
        let index = summarize_index(&[(LIB, lib), (TESTS, tests)], "demo");
        assert_eq!(admits(&index, "Request", TESTS), Some(true), "{case}");
    }
}

#[test]
fn unit_struct_in_pub_mod_is_imported_by_module_path() {
    let lib = "pub mod m {\n    pub struct Request;\n    impl Request {\n        pub fn provide(&self, x: u32) -> u32 { x + 7 }\n    }\n}\n";
    let tests =
        "use demo::m::Request;\n#[test]\nfn calls() { assert_eq!(Request.provide(1), 8); }\n";
    let index = summarize_index(&[(LIB, lib), (TESTS, tests)], "demo");
    assert_eq!(admits(&index, "Request", TESTS), Some(true));
}

#[test]
fn inline_test_module_super_imports_still_resolve() {
    for import in ["use super::*;", "use super::Unit;"] {
        let lib = format!(
            "pub struct Unit;\nimpl Unit {{ pub fn tick(&self) -> u32 {{ 1 }} }}\n#[cfg(test)]\nmod tests {{\n    {import}\n    #[test]\n    fn calls() {{ assert_eq!(Unit.tick(), 1); }}\n}}\n"
        );
        let index = summarize_index(&[(LIB, &lib)], "demo");
        assert_eq!(admits(&index, "Unit", LIB), Some(true), "{import}");
    }
}

#[test]
fn unrelated_workspace_glob_does_not_block_integration_credit() {
    let lib =
        "pub struct Request;\nimpl Request { pub fn provide(&self, x: u32) -> u32 { x + 7 } }\n";
    let noise = "use std::io::*;\nmacro_rules! m { ($t:tt) => {}; }\ninclude!(\"noise.in\");\n";
    let tests = "use demo::Request;\n#[test]\nfn calls() { assert_eq!(Request.provide(1), 8); }\n";
    let index = summarize_index(
        &[(LIB, lib), (TESTS, tests), ("src/noise.rs", noise)],
        "demo",
    );
    assert_eq!(admits(&index, "Request", TESTS), Some(true));
}

#[test]
fn refusal_cases_stay_closed() {
    let lib =
        "pub struct Request;\nimpl Request { pub fn provide(&self, x: u32) -> u32 { x + 7 } }\n";
    let cases = [
        (
            "use demo::Request;\n#[test]\nfn calls() { let Request = 1; assert_eq!(Request, 1); }\n",
            "local_shadow",
        ),
        (
            "use demo::Request;\nmake!(Request);\n#[test]\nfn calls() { assert_eq!(Request.provide(1), 8); }\n",
            "item_macro_in_test_file",
        ),
        (
            "use other::Request;\n#[test]\nfn calls() { assert_eq!(Request.provide(1), 8); }\n",
            "foreign_crate",
        ),
        (
            "use demo::*;\n#[test]\nfn calls() { assert_eq!(Request.provide(1), 8); }\n",
            "unverified_glob",
        ),
    ];
    for (tests, case) in cases {
        let index = summarize_index(&[(LIB, lib), (TESTS, tests)], "demo");
        assert_ne!(admits(&index, "Request", TESTS), Some(true), "{case}");
    }
    let tuple_lib = "pub struct Request(u32);\nimpl Request { pub fn provide(&self, x: u32) -> u32 { x + 7 } }\n";
    let tests = "use demo::Request;\n#[test]\nfn calls() { assert_eq!(Request.provide(1), 8); }\n";
    let index = summarize_index(&[(LIB, tuple_lib), (TESTS, tests)], "demo");
    assert_ne!(admits(&index, "Request", TESTS), Some(true), "tuple_struct");
}

#[test]
fn same_module_unit_struct_without_import_still_resolves() {
    let lib = "pub struct Unit;\nimpl Unit { pub fn tick(&self) -> u32 { 1 } }\n#[test]\nfn calls() { assert_eq!(Unit.tick(), 1); }\n";
    let index = summarize_index(&[(LIB, lib)], "demo");
    assert_eq!(admits(&index, "Unit", LIB), Some(true));
}

#[test]
fn out_of_line_test_module_super_import_resolves_parent_unit_struct() {
    for import in ["use super::*;", "use super::Unit;"] {
        let lib = "pub struct Unit;\nimpl Unit { pub fn tick(&self) -> u32 { 1 } }\n\n#[cfg(test)]\nmod tests;\n";
        let tests = format!("{import}\n\n#[test]\nfn calls() {{ assert_eq!(Unit.tick(), 1); }}\n");
        let index = index_with_provenance(
            &[(LIB, lib), ("src/tests.rs", &tests)],
            &[(
                "src/tests.rs",
                SourceRoleProvenance {
                    edges: vec![module_edge(LIB, "src/tests.rs", "tests", 6, true)],
                    earliest_unresolved_reason: None,
                    ..Default::default()
                },
            )],
        );
        assert_eq!(
            admits(&index, "Unit", "src/tests.rs"),
            Some(true),
            "{import}"
        );
    }
}

#[test]
fn let_initializer_unit_struct_requires_declaring_site_in_test_file() {
    let lib = "pub struct Request;\nimpl Request { pub fn tick(&self) -> u32 { 1 } }\n";
    let tests = "use demo::Request;\n#[test]\nfn calls() { let _r = Request; }\n";
    let index = summarize_index(&[(LIB, lib), (TESTS, tests)], "demo");
    let test = index
        .tests()
        .iter()
        .find(|test| test.file == Path::new(TESTS))
        .unwrap();
    assert_eq!(admits(&index, "Request", TESTS), Some(true));
    assert!(
        !unit_struct_let_initializer_value(
            "Request",
            test,
            &index,
            &OwnerPinSyntax::default(),
        )
    );
    let lib_inline =
        "pub struct Unit;\nimpl Unit { pub fn tick(&self) -> u32 { 1 } }\n#[test]\nfn calls() { let _u = Unit; }\n";
    let index = summarize_index(&[(LIB, lib_inline)], "demo");
    let test = index.tests().iter().find(|test| test.file == Path::new(LIB)).unwrap();
    assert!(unit_struct_let_initializer_value(
        "Unit",
        test,
        &index,
        &OwnerPinSyntax::default(),
    ));
}

#[test]
fn destructure_field_rename_in_body_refuses() {
    let lib = "pub struct Unit;\nimpl Unit { pub fn tick(&self) -> u32 { 1 } }\npub struct Kind { pub a: Unit }\n";
    let tests = "use demo::{Kind, Unit};\n#[test]\nfn calls() {\n    let kind = Kind { a: Unit };\n    let Kind { a: Unit } = kind;\n    assert_eq!(Unit.tick(), 1);\n}\n";
    let index = summarize_index(&[(LIB, lib), (TESTS, tests)], "demo");
    assert_ne!(admits(&index, "Unit", TESTS), Some(true));
}

#[test]
fn body_use_of_the_name_refuses_module_level_binding() {
    let lib = "pub struct Request;\nimpl Request { pub fn tick(&self) -> u32 { 1 } }\npub mod fixtures {\n    pub struct Request;\n    impl Request { pub fn tick(&self) -> u32 { 7 } }\n}\n";
    let tests = "use demo::Request;\n#[test]\nfn calls() { use demo::fixtures::Request; assert_eq!(Request.tick(), 7); }\n";
    let index = summarize_index(&[(LIB, lib), (TESTS, tests)], "demo");
    assert_ne!(admits(&index, "Request", TESTS), Some(true));
}

#[test]
fn mutually_exclusive_reexport_cycle_does_not_overflow() {
    let lib = "\
pub mod a {\n\
    #[cfg(unix)]\n\
    pub use crate::b::api;\n\
    #[cfg(not(unix))]\n\
    pub mod api { pub struct Request; impl Request { pub fn tick(&self) -> u32 { 1 } } }\n\
}\n\
pub mod b {\n\
    #[cfg(not(unix))]\n\
    pub use crate::a::api;\n\
    #[cfg(unix)]\n\
    pub mod api { pub struct Request; impl Request { pub fn tick(&self) -> u32 { 1 } } }\n\
}\n";
    let tests =
        "use demo::a::api::Request;\n#[test]\nfn calls() { assert_eq!(Request.tick(), 1); }\n";
    let index = summarize_index(&[(LIB, lib), (TESTS, tests)], "demo");
    let _ = admits(&index, "Request", TESTS);
}
