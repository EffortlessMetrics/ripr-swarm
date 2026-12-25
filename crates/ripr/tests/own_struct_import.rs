//! `E(3).five()` where the test module imports the owner's tuple struct `E`
//! by a path of this crate. The call runs the owner, so the test is related to
//! it and can be credited; a function or a second type called `E` keeps the
//! relation out.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// Whether the changed `* 5` in `src/enc.rs` reads `exposed` in a crate with
/// these other files.
fn reads_exposed(name: &str, enc: &str, others: &[(&str, String)]) -> Result<bool, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("own_struct_import")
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
    let new = enc.replace("* 5", "* 6");
    write("src/enc.rs", &new)?;
    for (path, text) in others {
        write(path, text)?;
    }
    let (index, (old, new)) = enc
        .lines()
        .zip(new.lines())
        .enumerate()
        .find(|(_, (old, new))| old != new)
        .ok_or("no changed line")?;
    let line = index + 1;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/enc.rs b/src/enc.rs\n--- a/src/enc.rs\n+++ b/src/enc.rs\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
        ),
    )?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report
        .findings
        .iter()
        .any(|finding| finding.class.as_str() == "exposed"))
}

const ENC: &str = "pub struct E(pub u32);\nimpl E {\n    pub fn five(&self) -> u32 {\n        self.0 * 5\n    }\n}\n";

fn library(items: &str, import: &str) -> String {
    format!(
        "{items}\n#[cfg(test)]\nmod tests {{\n    {import}\n    #[test]\n    fn t() {{\n        assert_eq!(E(3).five(), 15);\n    }}\n}}\n"
    )
}

#[test]
fn an_imported_tuple_struct_builds_the_receiver() -> Result<(), String> {
    for (name, items, import) in [
        ("root", "mod enc;\npub use enc::E;", "use crate::E;"),
        ("module", "mod enc;\npub use enc::E;", "use crate::enc::E;"),
        (
            "module_glob",
            "mod enc;\npub use enc::E;",
            "use crate::enc::*;",
        ),
        (
            "super_named",
            "mod enc;\npub use self::enc::E;",
            "use super::{E};",
        ),
    ] {
        let lib = library(items, import);
        assert!(
            reads_exposed(name, ENC, &[("src/lib.rs", lib)])?,
            "{name}: this test fails on the changed line"
        );
    }
    Ok(())
}

#[test]
fn another_item_of_the_name_is_not_the_struct() -> Result<(), String> {
    let twin = ENC.replace("* 5", "+ 12");
    let function = "pub struct F(pub u32);\nimpl F {\n    pub fn five(&self) -> u32 {\n        self.0 + 12\n    }\n}\n#[allow(non_snake_case)]\npub fn E(x: u32) -> F {\n    F(x)\n}\n".to_string();
    let renamed = "pub struct F(pub u32);\nimpl F {\n    pub fn five(&self) -> u32 {\n        self.0 + 12\n    }\n}\npub mod names {\n    pub use super::F as E;\n}\n".to_string();
    let constant = "pub struct F(pub u32);\nimpl F {\n    pub fn five(&self) -> u32 {\n        self.0 + 12\n    }\n}\npub const E: fn(u32) -> F = F;\n".to_string();
    for (name, other, import) in [
        ("second_struct", twin, "use crate::other::E;"),
        ("function", function, "use crate::other::E;"),
        ("rename", renamed, "use crate::other::names::E;"),
        ("constant", constant, "use crate::other::E;"),
    ] {
        let lib = library("mod enc;\nmod other;", import);
        assert!(
            !reads_exposed(name, ENC, &[("src/lib.rs", lib), ("src/other.rs", other)])?,
            "{name}: the test never runs the changed line"
        );
    }
    Ok(())
}
