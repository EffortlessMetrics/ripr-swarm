#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]

use super::*;
use crate::analysis::facts::build_index;
use std::path::PathBuf;

fn write_temp(
    name: &str,
    files: &[(&str, &str)],
) -> Result<(std::path::PathBuf, Vec<PathBuf>), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let root = std::env::temp_dir().join(format!("ripr-trybuild-pass-{name}-{stamp}"));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let mut paths = Vec::new();
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, contents).map_err(|error| error.to_string())?;
        paths.push(PathBuf::from(relative));
    }
    Ok((root, paths))
}

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\ntrybuild = \"1\"\n";

const LIB: &str = "pub fn parity_bit(word: u32) -> u8 { (word.count_ones() & 1) as u8 }\n";

#[test]
fn selected_pass_file_main_assertions_register_as_tests() -> Result<(), String> {
    let (root, paths) = write_temp(
        "positive",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", LIB),
            (
                "tests/ui.rs",
                r#"#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass_*.rs");
}
"#,
            ),
            (
                "tests/ui/pass_parity.rs",
                "fn main() {\n    assert_eq!(demo::parity_bit(0b1011), 1);\n}\n",
            ),
        ],
    )?;
    let index = build_index(&root, &paths)?;
    let pass_tests: Vec<_> = index
        .tests()
        .iter()
        .filter(|test| test.file == Path::new("tests/ui/pass_parity.rs"))
        .collect();
    if pass_tests.len() != 1 {
        return Err(format!(
            "expected one synthetic pass test, got {pass_tests:?}"
        ));
    }
    if pass_tests[0].assertions.is_empty() {
        return Err("pass fixture assertions must be extracted".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn unselected_pass_fixture_does_not_register() -> Result<(), String> {
    let (root, paths) = write_temp(
        "unselected",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", LIB),
            (
                "tests/ui.rs",
                r#"#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass_parity.rs");
}
"#,
            ),
            (
                "tests/ui/pass_other.rs",
                "fn main() {\n    assert_eq!(demo::parity_bit(0b1011), 1);\n}\n",
            ),
        ],
    )?;
    let index = build_index(&root, &paths)?;
    if index
        .tests()
        .iter()
        .any(|test| test.file == Path::new("tests/ui/pass_other.rs"))
    {
        return Err("unselected pass fixture must not register".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn dynamic_pass_selection_records_a_named_limitation() -> Result<(), String> {
    let (root, paths) = write_temp(
        "dynamic_pass",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", LIB),
            (
                "tests/ui.rs",
                r#"#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass(glob);
}
"#,
            ),
        ],
    )?;
    let index = build_index(&root, &paths)?;
    let Some(limit) = index.trybuild_pass_limitations.iter().find(|row| {
        row.code == "trybuild_unresolved_pass_selection"
            && row.detail.contains("not a literal path or glob")
    }) else {
        return Err(format!(
            "expected non-literal pass limitation, got {:?}",
            index.trybuild_pass_limitations
        ));
    };
    let _ = limit;
    let limitations = super::analysis_limitations_from(&index.trybuild_pass_limitations)?;
    if limitations.is_empty() {
        return Err("limitations must project to analysis outcome".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn workspace_member_trybuild_runner_is_discovered() -> Result<(), String> {
    let member_manifest = "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\ntrybuild = \"1\"\n";
    let (root, paths) = write_temp(
        "workspace_member",
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"member\"]\nresolver = \"2\"\n",
            ),
            ("member/Cargo.toml", member_manifest),
            ("member/src/lib.rs", "pub fn id(x: u8) -> u8 { x }\n"),
            (
                "member/tests/ui.rs",
                r#"#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass_*.rs");
}
"#,
            ),
            (
                "member/tests/ui/pass_id.rs",
                "fn main() {\n    assert_eq!(member::id(1), 1);\n}\n",
            ),
        ],
    )?;
    let index = build_index(&root, &paths)?;
    if !index
        .tests()
        .iter()
        .any(|test| test.file == Path::new("member/tests/ui/pass_id.rs"))
    {
        return Err("workspace-member trybuild pass fixture must register".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn compile_fail_selection_does_not_register_pass_fixtures() -> Result<(), String> {
    let (root, paths) = write_temp(
        "compile_fail_only",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", LIB),
            (
                "tests/ui.rs",
                r#"#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/fail_*.rs");
}
"#,
            ),
            (
                "tests/ui/fail_type.rs",
                "fn main() {\n    let _: &str = demo::parity_bit(0);\n}\n",
            ),
        ],
    )?;
    let index = build_index(&root, &paths)?;
    if index
        .tests()
        .iter()
        .any(|test| test.file == Path::new("tests/ui/fail_type.rs"))
    {
        return Err("compile-fail fixtures must not register as pass tests".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn zero_match_pass_glob_projects_a_named_limitation() -> Result<(), String> {
    let (root, paths) = write_temp(
        "zero_match",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", LIB),
            (
                "tests/ui.rs",
                r#"#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/missing_*.rs");
}
"#,
            ),
        ],
    )?;
    let index = build_index(&root, &paths)?;
    if index.trybuild_pass_limitations.is_empty() {
        return Err(format!(
            "expected a zero-match limitation, got {:?}",
            index.trybuild_pass_limitations
        ));
    }
    let limitations = super::analysis_limitations_from(&index.trybuild_pass_limitations)?;
    if limitations.is_empty() {
        return Err("limitations must project to analysis outcome".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Every integration test file is a possible runner. The files of one package
/// share its manifest, so more of them read it no more often (#8629).
#[test]
fn a_package_manifest_is_read_once_for_all_its_integration_tests() -> Result<(), String> {
    let reads = |files: usize| -> Result<usize, String> {
        let names: Vec<String> = (0..files).map(|at| format!("tests/t{at}.rs")).collect();
        let mut sources = vec![("Cargo.toml", MANIFEST), ("src/lib.rs", LIB)];
        sources.extend(
            names
                .iter()
                .map(|name| (name.as_str(), "#[test]\nfn t() {\n    assert!(true);\n}\n")),
        );
        let (root, paths) = write_temp(&format!("manifest-{files}"), &sources)?;
        let mut index = build_index(&root, &paths)?;
        let before = crate::analysis::trybuild_fixtures::manifest_reads();
        register_trybuild_pass_tests(&mut index, &root)?;
        let reads = crate::analysis::trybuild_fixtures::manifest_reads() - before;
        let _ = std::fs::remove_dir_all(&root);
        Ok(reads)
    };
    assert_eq!(reads(1)?, 1);
    assert_eq!(reads(6)?, 1, "six files, one manifest");
    Ok(())
}
