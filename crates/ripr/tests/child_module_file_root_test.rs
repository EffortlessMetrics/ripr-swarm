//! #22255: a unit test written directly in a child module file, not inside
//! `mod tests`, is credited when the file imports the owner's type from its
//! declaring ancestor. Competing imports, aliases, shadowing and rival types
//! must not gain credit.
#[path = "support/edited_line.rs"]
mod edited_line;

const OLD: &str = "x + 1";
const NEW: &str = "x + 2";
const LIB: &str = "pub struct Unit(pub u32);\nmod make;\n";
const MAKE: &str = "src/make.rs";
const OWNER: &str = "impl Unit {\n    pub fn make(x: u32) -> u32 {\n        x + 1\n    }\n    pub fn add(&self, x: u32) -> u32 {\n        x + 1\n    }\n}\n";
const TESTS: &str = "#[test]\nfn made() {\n    assert_eq!(Unit::make(3), 4);\n}\n#[test]\nfn added() {\n    let unit = Unit(1);\n    assert_eq!(unit.add(3), 4);\n}\n";
const OTHER: &str = "pub mod other {\n    pub struct Unit(pub u32);\n    impl Unit {\n        pub fn make(_: u32) -> u32 {\n            4\n        }\n        pub fn add(&self, _: u32) -> u32 {\n            4\n        }\n    }\n}\n";

fn exposed(name: &str, files: &[(&str, String)]) -> Result<usize, String> {
    let found = edited_line::findings("child_module_file_root_test", name, files, (OLD, NEW))?;
    let lines = found
        .iter()
        .filter(|finding| finding.class.as_str() == "exposed")
        .map(|finding| finding.probe.location.line)
        .collect::<std::collections::BTreeSet<_>>();
    Ok(lines.len())
}

fn make_file(imports: &str, extra: &str) -> String {
    format!("{imports}\n{OWNER}{extra}{TESTS}")
}

#[test]
fn a_child_module_file_tests_the_imported_parent_type() -> Result<(), String> {
    for (name, imports) in [
        ("super_path", "use super::Unit;"),
        ("braced_super", "use super::{Unit};"),
        ("crate_path", "use crate::Unit;"),
        ("braced_crate", "use crate::{Unit};"),
        ("generic_beside", "use super::Unit;\nuse std::fmt::*;"),
    ] {
        let files = [
            ("src/lib.rs", LIB.to_string()),
            (MAKE, make_file(imports, "")),
        ];
        assert_eq!(exposed(name, &files)?, 2, "{name}");
    }
    Ok(())
}

#[test]
fn a_grandchild_module_file_climbs_to_the_declaring_ancestor() -> Result<(), String> {
    for (name, imports) in [
        ("super_super", "use super::super::Unit;"),
        ("crate_from_grandchild", "use crate::Unit;"),
    ] {
        let files = [
            (
                "src/lib.rs",
                "pub struct Unit(pub u32);\nmod middle;\n".to_string(),
            ),
            ("src/middle.rs", "mod make;\n".to_string()),
            ("src/middle/make.rs", make_file(imports, "")),
        ];
        assert_eq!(exposed(name, &files)?, 2, "{name}");
    }
    Ok(())
}

#[test]
fn a_competing_or_shadowing_import_gets_no_credit() -> Result<(), String> {
    let library = format!("{LIB}{OTHER}");
    let cases = [
        ("sibling_unit", "use crate::other::Unit;", ""),
        ("aliased_other", "use crate::other::Unit as Unit;", ""),
        (
            "local_struct",
            "use crate::Unit;",
            "struct Unit(u32);\nimpl Unit {\n    fn make(_: u32) -> u32 {\n        4\n    }\n    fn add(&self, _: u32) -> u32 {\n        4\n    }\n}\n",
        ),
        ("test_body_struct", "use super::Unit;", ""),
    ];
    for (name, imports, extra) in cases {
        let mut body = TESTS.to_string();
        if name == "test_body_struct" {
            body = "#[test]\nfn made() {\n    struct Unit;\n    impl Unit {\n        fn make(_: u32) -> u32 {\n            4\n        }\n    }\n    assert_eq!(Unit::make(3), 4);\n}\n".to_string();
        }
        let files = [
            ("src/lib.rs", library.clone()),
            (MAKE, format!("{imports}\n{OWNER}{extra}{body}")),
        ];
        assert_eq!(exposed(name, &files)?, 0, "{name}");
    }
    Ok(())
}

#[test]
fn an_impl_for_another_module_type_keeps_tests_apart() -> Result<(), String> {
    let library = "pub struct Unit(pub u32);\nimpl Unit {\n    pub fn make(_: u32) -> u32 {\n        4\n    }\n    pub fn add(&self, _: u32) -> u32 {\n        4\n    }\n}\npub mod other {\n    pub struct Unit(pub u32);\n}\nmod make;\n";
    let files = [
        ("src/lib.rs", library.to_string()),
        (
            MAKE,
            format!(
                "use crate::other::Unit;\n{OWNER}{}",
                TESTS.replace(
                    "assert_eq!(unit.add(3), 4);",
                    "assert_eq!(Unit::make(3), 4);"
                )
            ),
        ),
    ];
    assert_eq!(exposed("owner_elsewhere", &files)?, 0);
    Ok(())
}
