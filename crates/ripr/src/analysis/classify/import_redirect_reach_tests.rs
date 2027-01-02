#![cfg(not(ripr_lib_test_skip = "analysis::classify::import_redirect_reach_tests"))]
#![cfg(test)]

use crate::domain::{ExposureClass, Finding};
use crate::{CheckInput, Mode, OutputFormat, check_workspace};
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

fn findings(root: &Path, diff_text: &str) -> Result<Vec<Finding>, String> {
    write(root, "diff.patch", diff_text)?;
    let output = check_workspace(CheckInput {
        root: root.to_path_buf(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output.findings)
}

fn scale_return_finding(findings: &[Finding]) -> Option<&Finding> {
    rates_scale_return_finding(findings, 2)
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
fn deleted_src_module_beside_redirect_and_scale_change_is_not_exposed() -> Result<(), String> {
    let root = temp_root("deleted-mod")?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, "src/rates.rs", &rates_body(5))?;
    write(
        &root,
        "src/lib.rs",
        "pub mod rates;\npub use self::rates::scale;\n",
    )?;
    write(
        &root,
        "tests/t.rs",
        "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n",
    )?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,2 @@\n pub mod rates;\n-pub mod tw;\n-pub use self::tw::scale;\n+pub use self::rates::scale;\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n\ndiff --git a/src/tw.rs b/src/tw.rs\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/src/tw.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-pub static scale: fn(u32) -> u32 = |n| n * 5;\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "deleted module plus re-export turn must not read exposed"
    );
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

#[test]
fn changed_constant_with_unrelated_re_export_turn_still_classifies_scale() -> Result<(), String> {
    let root = temp_root("const-plus-redirect")?;
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(&root, "src/limits.rs", "pub const LIMIT: u32 = 10;\n")?;
    write(
        &root,
        "src/rates.rs",
        "pub fn scale(n: u32) -> u32 {\n    n * 5\n}\n",
    )?;
    write(
        &root,
        "src/tw.rs",
        "pub static scale: fn(u32) -> u32 = |n| n * 5;\n",
    )?;
    write(
        &root,
        "src/lib.rs",
        "pub mod limits;\npub mod rates;\npub mod tw;\npub use self::rates::scale;\n",
    )?;
    write(
        &root,
        "tests/t.rs",
        "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n",
    )?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n pub mod limits;\n pub mod rates;\n pub mod tw;\n-pub use self::tw::scale;\n+pub use self::rates::scale;\n\ndiff --git a/src/limits.rs b/src/limits.rs\n--- a/src/limits.rs\n+++ b/src/limits.rs\n@@ -1 +1 @@\n-pub const LIMIT: u32 = 8;\n+pub const LIMIT: u32 = 10;\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs scale return".to_string())?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "unrelated const change must not break redirect handling for scale"
    );
    Ok(())
}

fn rates_scale_return_finding(findings: &[Finding], line: usize) -> Option<&Finding> {
    findings.iter().find(|finding| {
        finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
            .ends_with("src/rates.rs")
            && finding.probe.location.line == line
    })
}

fn write_scale_fixture(root: &Path, test_body: &str) -> Result<(), String> {
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(root, "src/rates.rs", &rates_body(5))?;
    write(
        root,
        "src/tw.rs",
        "pub static scale: fn(u32) -> u32 = |n| n * 5;\n",
    )?;
    write(
        root,
        "src/lib.rs",
        "pub mod rates;\npub mod tw;\npub use self::rates::scale;\n",
    )?;
    write(
        root,
        "tests/t.rs",
        &format!("use fx::scale;\n\n#[test]\nfn scales() {{\n    {test_body}\n}}\n"),
    )
}

#[test]
fn re_export_turn_with_call_bound_to_local_is_not_exposed() -> Result<(), String> {
    let root = temp_root("local-call-redirect")?;
    write_scale_fixture(&root, "let got = scale(2);\n    assert_eq!(got, 10);")?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub mod rates;\n pub mod tw;\n-pub use self::tw::scale;\n+pub use self::rates::scale;\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn local_call_without_import_turn_stays_exposed() -> Result<(), String> {
    let root = temp_root("local-call-control")?;
    write_scale_fixture(&root, "let got = scale(2);\n    assert_eq!(got, 10);")?;
    let diff = "diff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

fn write_indirect_scale_fixture(root: &Path, include_gone_module: bool) -> Result<(), String> {
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(root, "src/rates.rs", &rates_body(5))?;
    let lib = if include_gone_module {
        "pub mod gone;\npub mod rates;\n\npub fn total(n: u32) -> u32 {\n    rates::scale(n)\n}\n"
    } else {
        "pub mod rates;\n\npub fn total(n: u32) -> u32 {\n    rates::scale(n)\n}\n"
    };
    write(root, "src/lib.rs", lib)?;
    if include_gone_module {
        write(root, "src/gone.rs", "pub fn stub() -> u32 { 1 }\n")?;
    }
    write(
        root,
        "tests/t.rs",
        "#[test]\nfn via_total() {\n    assert_eq!(fx::total(2), 10);\n}\n",
    )
}

#[test]
fn deleted_module_with_indirect_test_does_not_drop_reach_to_no_static_path() -> Result<(), String> {
    let root = temp_root("gone-indirect")?;
    write_indirect_scale_fixture(&root, false)?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-pub mod gone;\n pub mod rates;\n\ndiff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/src/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-pub fn stub() -> u32 { 1 }\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(
        finding.class,
        ExposureClass::NoStaticPath,
        "indirect tests must not lose all reach when a module file is deleted"
    );
    Ok(())
}

#[test]
fn scale_change_without_deleted_module_stays_exposed_for_indirect_test() -> Result<(), String> {
    let root = temp_root("gone-control")?;
    write_indirect_scale_fixture(&root, true)?;
    let diff = "diff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

fn write_qualified_scale_fixture(root: &Path, re_export_from_rates: bool) -> Result<(), String> {
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(root, "src/rates.rs", &rates_body(5))?;
    write(
        root,
        "src/tw.rs",
        "pub fn scale(n: u32) -> u32 {\n    n * 5\n}\n",
    )?;
    let lib = if re_export_from_rates {
        "pub mod rates;\npub mod tw;\npub use self::rates::scale;\n"
    } else {
        "pub mod rates;\npub mod tw;\npub use self::tw::scale;\n"
    };
    write(root, "src/lib.rs", lib)?;
    write(
        root,
        "tests/t.rs",
        "#[test]\nfn qualified() {\n    assert_eq!(fx::rates::scale(2), 10);\n}\n",
    )
}

#[test]
fn added_rates_reexport_with_qualified_call_is_not_no_static_path() -> Result<(), String> {
    let root = temp_root("added-reexport")?;
    write_qualified_scale_fixture(&root, true)?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,4 @@\n pub mod rates;\n pub mod tw;\n+pub use self::rates::scale;\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn reexport_turn_with_qualified_call_is_not_exposed() -> Result<(), String> {
    let root = temp_root("qualified-turn")?;
    write_qualified_scale_fixture(&root, true)?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub mod rates;\n pub mod tw;\n-pub use self::tw::scale;\n+pub use self::rates::scale;\n\ndiff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n";
    let output = findings(&root, diff)?;
    let finding = scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/rates.rs line 2".to_string())?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(
        finding.class,
        ExposureClass::NoStaticPath,
        "qualified paths keep reach credit even when a crate-root re-export turns"
    );
    Ok(())
}

fn write_method_scale_fixture(root: &Path, include_gone_module: bool) -> Result<(), String> {
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(root, "src/demo/mod.rs", "pub mod rates;\n")?;
    write(
        root,
        "src/demo/rates.rs",
        "pub struct R(pub u32);\n\nimpl R {\n    pub fn scale(&self) -> u32 {\n        self.0 * 5\n    }\n}\n",
    )?;
    let lib = if include_gone_module {
        "pub mod demo;\npub mod gone;\n"
    } else {
        "pub mod demo;\n"
    };
    write(root, "src/lib.rs", lib)?;
    if include_gone_module {
        write(root, "src/gone.rs", "pub fn stub() -> u32 { 1 }\n")?;
    }
    write(
        root,
        "tests/t.rs",
        "use demo::rates::R;\n\n#[test]\nfn via_receiver() {\n    assert_eq!(R(2).scale(), 10);\n}\n",
    )
}

fn demo_rates_scale_return_finding(findings: &[Finding]) -> Option<&Finding> {
    findings.iter().find(|finding| {
        finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
            .ends_with("src/demo/rates.rs")
            && finding.probe.location.line == 5
    })
}

#[test]
fn deleted_module_does_not_drop_method_scale_exposure() -> Result<(), String> {
    let root = temp_root("method-gone")?;
    write_method_scale_fixture(&root, false)?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1 @@\n pub mod demo;\n-pub mod gone;\n\ndiff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/src/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-pub fn stub() -> u32 { 1 }\n\ndiff --git a/src/demo/rates.rs b/src/demo/rates.rs\n--- a/src/demo/rates.rs\n+++ b/src/demo/rates.rs\n@@ -3,5 +3,5 @@\n impl R {\n     pub fn scale(&self) -> u32 {\n-        self.0 * 3\n+        self.0 * 5\n     }\n }\n";
    let output = findings(&root, diff)?;
    let finding = demo_rates_scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/demo/rates.rs scale return".to_string())?;
    assert_ne!(
        finding.class,
        ExposureClass::NoStaticPath,
        "method receiver tests must not lose all reach when an unrelated module line is removed"
    );
    Ok(())
}

#[test]
fn method_scale_without_deleted_module_matches_deleted_module_control() -> Result<(), String> {
    let root = temp_root("method-gone-control")?;
    write_method_scale_fixture(&root, true)?;
    let diff = "diff --git a/src/demo/rates.rs b/src/demo/rates.rs\n--- a/src/demo/rates.rs\n+++ b/src/demo/rates.rs\n@@ -3,5 +3,5 @@\n impl R {\n     pub fn scale(&self) -> u32 {\n-        self.0 * 3\n+        self.0 * 5\n     }\n }\n";
    let output = findings(&root, diff)?;
    let control = demo_rates_scale_return_finding(&output)
        .ok_or_else(|| "expected a finding on src/demo/rates.rs scale return".to_string())?;
    let root_unrelated = temp_root("method-gone-compare")?;
    write_method_scale_fixture(&root_unrelated, false)?;
    let diff_with_gone = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1 @@\n pub mod demo;\n-pub mod gone;\n\ndiff --git a/src/gone.rs b/src/gone.rs\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/src/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-pub fn stub() -> u32 { 1 }\n\ndiff --git a/src/demo/rates.rs b/src/demo/rates.rs\n--- a/src/demo/rates.rs\n+++ b/src/demo/rates.rs\n@@ -3,5 +3,5 @@\n impl R {\n     pub fn scale(&self) -> u32 {\n-        self.0 * 3\n+        self.0 * 5\n     }\n }\n";
    let unrelated_output = findings(&root_unrelated, diff_with_gone)?;
    let with_gone = demo_rates_scale_return_finding(&unrelated_output)
        .ok_or_else(|| "expected a finding on src/demo/rates.rs scale return".to_string())?;
    assert_eq!(
        with_gone.class, control.class,
        "removing an unrelated module must not change the method scale verdict"
    );
    Ok(())
}

/// A manifest that the diff adds moves no library root (#22119).
#[test]
fn a_crate_the_diff_adds_keeps_the_reach_of_its_tests() -> Result<(), String> {
    let root = temp_root("added-crate")?;
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".to_string(),
        ),
        ("src/lib.rs", rates_body(5)),
        (
            "tests/t.rs",
            "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n"
                .to_string(),
        ),
    ];
    let mut diff = String::new();
    for (path, text) in &files {
        write(&root, path, text)?;
        diff.push_str(&format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
            text.lines().count()
        ));
        for line in text.lines() {
            diff.push_str(&format!("+{line}\n"));
        }
    }
    let output = findings(&root, &diff)?;
    let finding = output
        .iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| "expected a finding on src/lib.rs line 2".to_string())?;
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

/// `n * 5` in place of `n * 3` in a file that also moved, as `git diff -M`
/// writes it.
fn moved_rates(old: &str, new: &str) -> String {
    format!(
        "diff --git a/{old} b/{new}\nsimilarity index 80%\nrename from {old}\nrename to {new}\n--- a/{old}\n+++ b/{new}\n@@ -1,3 +1,3 @@\n pub fn scale(n: u32) -> u32 {{\n-    n * 3\n+    n * 5\n }}\n"
    )
}

/// The file of the changed function got another name. The test ran the function
/// before too, unless its import led to another one then.
#[test]
fn a_renamed_file_keeps_the_tests_that_ran_it_before() -> Result<(), String> {
    let test = "use fx::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    let by_module =
        "use fx::rates::scale;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n";
    let tw = "pub static scale: fn(u32) -> u32 = |n| n * 5;\n";
    let file = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-pub mod old;\n-pub use old::scale;\n+pub mod rates;\n+pub use rates::scale;\n";
    let turned = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n-pub mod old;\n+pub mod rates;\n pub mod tw;\n-pub use tw::scale;\n+pub use rates::scale;\n";
    let folder = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-pub mod v1;\n-pub use v1::rates::scale;\n+pub mod v2;\n+pub use v2::rates::scale;\ndiff --git a/src/v1/mod.rs b/src/v2/mod.rs\nsimilarity index 100%\nrename from src/v1/mod.rs\nrename to src/v2/mod.rs\n";
    let updated = "diff --git a/tests/t.rs b/tests/t.rs\n--- a/tests/t.rs\n+++ b/tests/t.rs\n@@ -1,1 +1,1 @@\n-use fx::old::scale;\n+use fx::rates::scale;\n";
    for (label, library, others, test, diff, moved, credited) in [
        (
            "file",
            "pub mod rates;\npub use rates::scale;\n",
            None,
            test,
            file.to_string(),
            ("src/old.rs", "src/rates.rs"),
            true,
        ),
        (
            "folder",
            "pub mod v2;\npub use v2::rates::scale;\n",
            Some(("src/v2/mod.rs", "pub mod rates;\n")),
            test,
            folder.to_string(),
            ("src/v1/rates.rs", "src/v2/rates.rs"),
            true,
        ),
        (
            "updated-test",
            "pub mod rates;\npub use rates::scale;\n",
            None,
            by_module,
            format!("{file}{updated}"),
            ("src/old.rs", "src/rates.rs"),
            true,
        ),
        (
            "turned",
            "pub mod rates;\npub mod tw;\npub use rates::scale;\n",
            Some(("src/tw.rs", tw)),
            test,
            turned.to_string(),
            ("src/old.rs", "src/rates.rs"),
            false,
        ),
    ] {
        let root = temp_root(&format!("renamed-{label}"))?;
        write(
            &root,
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(&root, "src/lib.rs", library)?;
        write(&root, moved.1, &rates_body(5))?;
        if let Some((path, text)) = others {
            write(&root, path, text)?;
        }
        write(&root, "tests/t.rs", test)?;
        let diff = format!("{diff}{}", moved_rates(moved.0, moved.1));
        let output = findings(&root, &diff)?;
        let finding = output
            .iter()
            .find(|finding| {
                finding.probe.location.file.ends_with("rates.rs")
                    && finding.probe.location.line == 2
            })
            .ok_or_else(|| format!("{label}: expected a finding on {} line 2", moved.1))?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            credited,
            "{label}: {:?}",
            finding.class
        );
    }
    Ok(())
}

/// The crate of the tests above with two functions behind turned
/// re-exports, each with a test of its own, and a third function no test
/// reaches through a turned name.
fn crate_with_an_untouched_path(root: &Path) -> Result<(), String> {
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        root,
        "src/rates.rs",
        "pub fn scale(n: u32) -> u32 {\n    n * 5\n}\npub fn shift(n: u32) -> u32 {\n    n + 5\n}\n",
    )?;
    write(
        root,
        "src/tw.rs",
        "pub static scale: fn(u32) -> u32 = |n| n * 5;\npub static shift: fn(u32) -> u32 = |n| n + 5;\n",
    )?;
    write(
        root,
        "src/other.rs",
        "pub fn bump(n: u32) -> u32 {\n    n + 2\n}\n",
    )?;
    write(
        root,
        "src/lib.rs",
        "pub mod other;\npub mod rates;\npub mod tw;\npub use self::rates::scale;\npub use self::rates::shift;\n",
    )?;
    write(
        root,
        "tests/t.rs",
        "use fx::scale;\nuse fx::shift;\n\n#[test]\nfn scales() {\n    assert_eq!(scale(2), 10);\n}\n\n#[test]\nfn shifts() {\n    assert_eq!(shift(2), 7);\n}\n",
    )?;
    write(
        root,
        "tests/o.rs",
        "#[test]\nfn bumps() {\n    assert_eq!(fx::other::bump(1), 3);\n}\n",
    )
}

const TURNED_RE_EXPORT: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,5 +1,5 @@\n pub mod other;\n pub mod rates;\n pub mod tw;\n-pub use self::tw::scale;\n-pub use self::tw::shift;\n+pub use self::rates::scale;\n+pub use self::rates::shift;\n";

/// Both functions behind the turned re-exports change.
const BOTH_RATES_CHANGED: &str = "diff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,6 +1,6 @@\n pub fn scale(n: u32) -> u32 {\n-    n * 3\n+    n * 5\n }\n pub fn shift(n: u32) -> u32 {\n-    n + 3\n+    n + 5\n }\n";

/// The findings in `src/rates.rs`, which must cover both changed functions.
fn both_rates_findings(findings: &[Finding]) -> Result<Vec<&Finding>, String> {
    let in_rates = findings
        .iter()
        .filter(|finding| finding.probe.location.file.ends_with("src/rates.rs"))
        .collect::<Vec<_>>();
    for line in [2, 5] {
        if !in_rates
            .iter()
            .any(|finding| finding.probe.location.line == line)
        {
            return Err(format!(
                "fixture premise: no finding on src/rates.rs:{line}: {findings:?}"
            ));
        }
    }
    Ok(in_rates)
}

/// #23812: a diff that turns a re-export wants the project as it was, but
/// the index of that project is built only by a question that reads it. A
/// changed function no test reaches through the turned name asks nothing of
/// it, so the run builds no second index.
#[test]
fn the_old_project_is_not_indexed_when_no_test_goes_through_the_turned_name() -> Result<(), String>
{
    use super::const_flow::old_projects_wanted_and_built;

    let root = temp_root("old-index-unread")?;
    crate_with_an_untouched_path(&root)?;
    let diff = format!(
        "{TURNED_RE_EXPORT}\ndiff --git a/src/other.rs b/src/other.rs\n--- a/src/other.rs\n+++ b/src/other.rs\n@@ -1,3 +1,3 @@\n pub fn bump(n: u32) -> u32 {{\n-    n + 1\n+    n + 2\n }}\n"
    );
    let findings = findings(&root, &diff)?;
    let counts = old_projects_wanted_and_built(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert!(
        findings.iter().any(|finding| {
            finding.probe.location.file.ends_with("src/other.rs")
                && finding
                    .related_tests
                    .iter()
                    .any(|test| test.name == "bumps")
        }),
        "fixture premise: the changed function is probed and `bumps` is related to it: {findings:?}"
    );
    assert_eq!(
        counts,
        (1, 0),
        "the turned re-export wants the old project; nothing reads it"
    );
    Ok(())
}

/// #23812: the same re-exports turned beside a change to the functions tests
/// reach through them is the #22119 case. The question is asked more than
/// once, the index is built once, every asker reads it, and no test is
/// credited.
#[test]
fn the_old_project_is_indexed_once_when_a_test_goes_through_the_turned_name() -> Result<(), String>
{
    use super::const_flow::{old_project_reads, old_projects_wanted_and_built};

    let root = temp_root("old-index-read")?;
    crate_with_an_untouched_path(&root)?;
    let diff = format!("{TURNED_RE_EXPORT}\n{BOTH_RATES_CHANGED}");
    let findings = findings(&root, &diff)?;
    let counts = old_projects_wanted_and_built(&root);
    let reads = old_project_reads(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    for finding in both_rates_findings(&findings)? {
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "the test ran the `tw` function before the diff: {finding:?}"
        );
        assert_ne!(
            finding.class,
            ExposureClass::StaticUnknown,
            "every question reads the one index that was built: {finding:?}"
        );
    }
    assert!(
        reads >= 2,
        "fixture premise: more than one question reads the old project: {reads}"
    );
    assert_eq!(counts, (1, 1), "{reads} questions, one index");
    Ok(())
}

/// #23812: a build of the old project that fails must not read as "there is
/// no old project": every probe that asks it is unknown, instead of keeping
/// the test the old project would have ruled out.
#[test]
fn a_failed_old_project_build_fails_every_probe_that_asks() -> Result<(), String> {
    use super::const_flow::{
        fail_old_project_build, old_project_reads, old_projects_wanted_and_built,
    };

    let root = temp_root("old-index-fails")?;
    crate_with_an_untouched_path(&root)?;
    fail_old_project_build(&root);
    let diff = format!("{TURNED_RE_EXPORT}\n{BOTH_RATES_CHANGED}");
    let findings = findings(&root, &diff)?;
    let counts = old_projects_wanted_and_built(&root);
    let reads = old_project_reads(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(counts, (1, 0), "the old project is wanted and never built");
    assert!(
        reads >= 2,
        "fixture premise: a question asks after the one whose build failed: {reads}"
    );
    for finding in both_rates_findings(&findings)? {
        assert_eq!(
            finding.class,
            ExposureClass::StaticUnknown,
            "a probe that asked the failed old project is unknown: {finding:?}"
        );
    }
    Ok(())
}
