//! #21161: tests in `lib.rs` that reach an item through `mod enc; use enc::..`.
//! The bare path means what `self::enc::..` means, so both read alike; a
//! same-named item of another module or of a test crate earns nothing.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const FREE: &str = "pub fn five(x: u32) -> u32 {\n    x * 5\n}\n";
const METHOD: &str = "pub struct E(pub u32);\nimpl E {\n    pub fn five(&self) -> u32 {\n        self.0 * 5\n    }\n}\n";

/// Whether the changed `* 5` in `src/enc.rs` reads `exposed` in a crate with
/// these other files.
fn reads_exposed(name: &str, enc: &str, others: &[(&str, String)]) -> Result<bool, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("sibling_module_import")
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

fn library(imports: &str, assertion: &str) -> String {
    format!(
        "{imports}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {assertion}\n    }}\n}}\n"
    )
}

#[test]
fn a_test_beside_a_sibling_module_import_is_credited() -> Result<(), String> {
    let free = "assert_eq!(five(3), 15);";
    let method = "assert_eq!(E(3).five(), 15);";
    for (name, enc, imports, assertion) in [
        ("free", FREE, "mod enc;\npub use enc::five;", free),
        ("list", FREE, "mod enc;\npub use enc::{five};", free),
        ("private", FREE, "mod enc;\nuse enc::five;", free),
        ("method", METHOD, "mod enc;\npub use enc::E;", method),
        // The spelling that was always read.
        (
            "self_path",
            METHOD,
            "mod enc;\npub use self::enc::E;",
            method,
        ),
    ] {
        let lib = library(imports, assertion);
        assert!(
            reads_exposed(name, enc, &[("src/lib.rs", lib)])?,
            "{name}: this test fails on the changed line"
        );
    }
    Ok(())
}

#[test]
fn a_same_named_item_of_another_module_is_not_credited() -> Result<(), String> {
    let other_free = "pub fn five(x: u32) -> u32 {\n    x + 12\n}\n".to_string();
    let other_method = METHOD.replace("* 5", "+ 12");
    let free = library(
        "mod enc;\nmod other;\npub use other::five;",
        "assert_eq!(five(3), 15);",
    );
    let method = library(
        "mod enc;\nmod other;\npub use other::E;",
        "assert_eq!(E(3).five(), 15);",
    );
    let foreign = library("mod enc;\npub use dep::five;", "assert_eq!(five(3), 15);");
    // `::enc` is a crate, whatever modules the file declares.
    let crate_path = library("mod enc;\npub use ::enc::five;", "assert_eq!(five(3), 15);");
    let integration =
        "mod common;\nuse common::five;\n#[test]\nfn t() {\n    assert_eq!(five(3), 15);\n}\n"
            .to_string();
    let public = "pub mod enc;\npub use enc::five;\n".to_string();
    for (name, enc, others) in [
        (
            "twin_free",
            FREE,
            vec![("src/lib.rs", free), ("src/other.rs", other_free.clone())],
        ),
        (
            "twin_method",
            METHOD,
            vec![("src/lib.rs", method), ("src/other.rs", other_method)],
        ),
        ("foreign", FREE, vec![("src/lib.rs", foreign)]),
        ("crate_path", FREE, vec![("src/lib.rs", crate_path)]),
        (
            "test_crate_module",
            FREE,
            vec![
                ("src/lib.rs", public),
                ("tests/it.rs", integration),
                ("tests/common/mod.rs", other_free),
            ],
        ),
    ] {
        assert!(
            !reads_exposed(name, enc, &others)?,
            "{name}: the test never runs the changed line"
        );
    }
    Ok(())
}
