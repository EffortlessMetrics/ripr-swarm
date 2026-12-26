//! #21297: `src/lib.rs` declares the type and a child module holds the
//! changed `impl` beside its own unit tests. The parent's declaration is the
//! type the `impl` is written for, so the tests call the changed function. A
//! same-named type from anywhere else still keeps them apart.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const OLD: &str = "x + 1";
const NEW: &str = "x + 2";
const PART: &str = "src/part.rs";
const DECLARED: &str = "pub struct Unit(pub u32);\nmod part;\n";
const OWNER: &str = "impl Unit {\n    pub fn make(x: u32) -> u32 {\n        x + 1\n    }\n    pub fn add(&self, x: u32) -> u32 {\n        x + 1\n    }\n}\n";
const OTHER: &str = "pub mod other {\n    pub struct Unit(pub u32);\n    impl Unit {\n        pub fn make(_: u32) -> u32 {\n            4\n        }\n        pub fn add(&self, _: u32) -> u32 {\n            4\n        }\n    }\n}\n";

fn tests(imports: &str) -> String {
    format!(
        "#[cfg(test)]\nmod tests {{\n{imports}\n    #[test]\n    fn made() {{\n        assert_eq!(Unit::make(3), 4);\n    }}\n    #[test]\n    fn added() {{\n        let unit = Unit(1);\n        assert_eq!(unit.add(3), 4);\n    }}\n}}\n"
    )
}

/// How many of the two changed lines (`make`, `add`) read `exposed`.
fn exposed(name: &str, files: &[(&str, String)]) -> Result<usize, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("type_declared_in_parent")
        .join(name);
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )?;
    let mut diff = String::new();
    for (path, text) in files {
        write(path, &text.replace(OLD, NEW))?;
        for (at, line) in text.lines().enumerate() {
            if line.contains(OLD) {
                if diff.is_empty() {
                    diff = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
                }
                let (at, new) = (at + 1, line.replace(OLD, NEW));
                diff.push_str(&format!("@@ -{at},1 +{at},1 @@\n-{line}\n+{new}\n"));
            }
        }
    }
    write("diff.patch", &diff)?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut changed: Vec<usize> = report
        .findings
        .iter()
        .map(|finding| finding.probe.location.line)
        .collect();
    changed.sort_unstable();
    changed.dedup();
    if changed.len() != 2 {
        return Err(format!(
            "{name}: findings on lines {changed:?}, expected two"
        ));
    }
    let mut lines: Vec<usize> = report
        .findings
        .iter()
        .filter(|finding| finding.class.as_str() == "exposed")
        .map(|finding| finding.probe.location.line)
        .collect();
    lines.sort_unstable();
    lines.dedup();
    Ok(lines.len())
}

fn child(name: &str, library: &str, imports: &str, test_imports: &str) -> Result<usize, String> {
    exposed(
        name,
        &[
            ("src/lib.rs", library.to_string()),
            (PART, format!("{imports}\n{OWNER}{}", tests(test_imports))),
        ],
    )
}

#[test]
fn a_child_module_tests_the_type_its_parent_declares() -> Result<(), String> {
    for (name, imports) in [
        ("crate_path", "use crate::Unit;"),
        ("super_path", "use super::Unit;"),
        ("braces", "use crate::{other, Unit};"),
        ("glob", "use super::*;"),
        ("generic_beside", "use crate::Unit;\nuse std::fmt::*;"),
    ] {
        let library = format!("{DECLARED}pub mod other {{}}\n");
        let found = child(name, &library, imports, "    use super::*;")?;
        assert_eq!(found, 2, "{name}");
    }
    Ok(())
}

#[test]
fn a_grandchild_module_climbs_to_the_declaring_file() -> Result<(), String> {
    let deep = |name: &str, imports: &str| {
        exposed(
            name,
            &[
                ("src/lib.rs", "mod middle;\n".to_string()),
                ("src/middle.rs", DECLARED.to_string()),
                (
                    "src/middle/part.rs",
                    format!("mod low;\n{imports}\n{OWNER}{}", tests("    use super::*;")),
                ),
                ("src/middle/part/low.rs", String::new()),
            ],
        )
    };
    assert_eq!(deep("grandchild", "use super::Unit;")?, 2);
    Ok(())
}

#[test]
fn a_test_that_names_another_type_gets_no_credit() -> Result<(), String> {
    let library = format!("{DECLARED}{OTHER}");
    // The test's own type.
    let own = "    struct Unit(u32);\n    impl Unit {\n        fn make(_: u32) -> u32 {\n            4\n        }\n        fn add(&self, _: u32) -> u32 {\n            4\n        }\n    }";
    assert_eq!(child("own_type", DECLARED, "use crate::Unit;", own)?, 0);
    // A type of the same name from another module.
    let import = "    use crate::other::Unit;";
    assert_eq!(child("imported", &library, "use crate::Unit;", import)?, 0);
    let rename = "    use crate::other::Unit as Unit;";
    assert_eq!(child("renamed", &library, "use crate::Unit;", rename)?, 0);
    Ok(())
}

#[test]
fn an_owner_of_another_type_keeps_the_parents_type_apart() -> Result<(), String> {
    // The changed `impl` is for `other::Unit`; the tests call the type of the
    // same name that `src/lib.rs` declares.
    let library = "pub struct Unit(pub u32);\nimpl Unit {\n    pub fn make(_: u32) -> u32 {\n        4\n    }\n    pub fn add(&self, _: u32) -> u32 {\n        4\n    }\n}\npub mod other {\n    pub struct Unit(pub u32);\n}\nmod part;\n";
    let found = child(
        "owner_elsewhere",
        library,
        "use crate::other::Unit;",
        "    use crate::Unit;",
    )?;
    assert_eq!(found, 0, "the tests call the parent's type");
    Ok(())
}
