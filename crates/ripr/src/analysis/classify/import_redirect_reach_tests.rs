#![cfg(not(ripr_lib_test_skip = "import_redirect_reach"))]
#![cfg(test)]

use crate::analysis::diff::parse_unified_diff;
use crate::analysis::language::LanguageAdapter;
use crate::analysis::language::RustAdapter;
use crate::analysis::{AnalysisMode, AnalysisOptions};
use crate::config::OraclePolicy;
use crate::domain::{ExposureClass, Finding};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn temp_root(label: &str) -> Result<PathBuf, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "ripr-import-redirect-{label}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    Ok(path)
}

fn write(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, contents).map_err(|error| error.to_string())
}

fn rates_body(factor: u32) -> String {
    format!("pub fn scale(n: u32) -> u32 {{\n    n * {factor}\n}}\n")
}

fn options(root: PathBuf) -> AnalysisOptions {
    AnalysisOptions {
        root,
        base: None,
        diff_file: None,
        mode: AnalysisMode::Ready,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    }
}

fn findings(root: &Path, diff_text: &str) -> Result<Vec<Finding>, String> {
    let changed_files = parse_unified_diff(diff_text);
    RustAdapter
        .analyze_diff(
            &options(root.to_path_buf()),
            &OraclePolicy::default(),
            &changed_files,
        )
        .map(|result| result.findings)
}

fn scale_return_finding(findings: &[Finding]) -> Option<&Finding> {
    findings.iter().find(|finding| {
        finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
            .ends_with("src/rates.rs")
            && finding.probe.location.line == 2
    })
}

#[test]
fn re_export_turned_beside_changed_scale_is_not_exposed() -> Result<(), String> {
    let root = temp_root("not-exposed")?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, "src/rates.rs", &rates_body(5))?;
    write(
        &root,
        "src/tw.rs",
        "pub static scale: fn(u32) -> u32 = |n| n * 5;\n",
    )?;
    write(
        &root,
        "src/lib.rs",
        "pub mod rates;\npub mod tw;\npub use self::rates::scale;\n",
    )?;
    write(
        &root,
        "tests/t.rs",
        "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n",
    )?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub mod rates;\n pub mod tw;\n-pub use self::tw::scale;\n+pub use self::rates::scale;\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "redirected import must not read exposed: {:?}",
        finding.class
    );
    Ok(())
}

#[test]
fn dropped_path_attribute_beside_changed_scale_is_not_exposed() -> Result<(), String> {
    let root = temp_root("path-turn")?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, "src/rates.rs", &rates_body(5))?;
    write(
        &root,
        "src/tw.rs",
        "pub static scale: fn(u32) -> u32 = |n| n * 5;\n",
    )?;
    write(&root, "src/lib.rs", "pub mod rates;\npub mod tw;\n")?;
    write(
        &root,
        "tests/t.rs",
        "#[test]\nfn scales() {\n    assert_eq!(fx::rates::scale(2), 10);\n}\n",
    )?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-#[path = \"tw.rs\"]\n pub mod rates;\n+pub mod tw;\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn cargo_lib_root_moved_beside_changed_scale_is_not_exposed() -> Result<(), String> {
    let root = temp_root("cargo-lib")?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\npath = \"src/lib.rs\"\n",
    )?;
    write(
        &root,
        "src/old.rs",
        "pub mod rates;\npub mod tw;\npub use tw::scale;\n",
    )?;
    write(
        &root,
        "src/lib.rs",
        "pub mod rates;\npub use rates::scale;\n",
    )?;
    write(&root, "src/rates.rs", &rates_body(5))?;
    write(
        &root,
        "src/tw.rs",
        "pub static scale: fn(u32) -> u32 = |n| n * 5;\n",
    )?;
    write(
        &root,
        "tests/t.rs",
        "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n",
    )?;
    let diff = "diff --git a/Cargo.toml b/Cargo.toml\n--- a/Cargo.toml\n+++ b/Cargo.toml\n@@ -4,3 +4,3 @@\n edition = \"2024\"\n \n [lib]\n-path = \"src/old.rs\"\n+path = \"src/lib.rs\"\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn changed_scale_without_import_turn_stays_exposed() -> Result<(), String> {
    let root = temp_root("stays-exposed")?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, "src/rates.rs", &rates_body(5))?;
    write(
        &root,
        "src/tw.rs",
        "pub static scale: fn(u32) -> u32 = |n| n * 5;\n",
    )?;
    write(
        &root,
        "src/lib.rs",
        "pub mod rates;\npub mod tw;\npub use self::rates::scale;\n",
    )?;
    write(
        &root,
        "tests/t.rs",
        "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n",
    )?;
    let diff = "diff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "without an import turn the test discriminates the scale change"
    );
    Ok(())
}
