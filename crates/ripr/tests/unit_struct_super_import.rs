//! Public-API controls for a unit-struct receiver imported by name (#17538).
//!
//! `Large.size(100)` names the receiver's type when `Large` is a workspace
//! unit struct. A test module that imports it as `use super::Large;` (rather
//! than `use super::*;`) still names that one struct, so the test reaches
//! `Large::size` and not a same-named method of another type.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-unit-struct-super-import-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"units\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const LARGE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -7,1 +7,1 @@
-    pub fn size(&self, n: i32) -> i32 { if n >= 100 { 2 } else { 1 } }
+    pub fn size(&self, n: i32) -> i32 { if n > 100 { 2 } else { 1 } }
";

const SMALL_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,1 +4,1 @@
-    pub fn size(&self, n: i32) -> i32 { if n >= 100 { 2 } else { 1 } }
+    pub fn size(&self, n: i32) -> i32 { if n > 100 { 2 } else { 1 } }
";

fn lib(import: &str) -> String {
    format!(
        "pub struct Small;\npub struct Large;\nimpl Small {{\n    pub fn size(&self, n: i32) -> i32 {{ if n > 100 {{ 2 }} else {{ 1 }} }}\n}}\nimpl Large {{\n    pub fn size(&self, n: i32) -> i32 {{ if n > 100 {{ 2 }} else {{ 1 }} }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    {import}\n\n    #[test]\n    fn large_boundary() {{\n        assert_eq!(Large.size(100), 2);\n    }}\n}}\n"
    )
}

fn classes(import: &str, diff: &str, line: usize) -> Result<Vec<ExposureClass>, String> {
    classes_in_source(&lib(import), diff, line)
}

fn classes_in_source(source: &str, diff: &str, line: usize) -> Result<Vec<ExposureClass>, String> {
    let found: Vec<ExposureClass> = TempRepo::create(source, diff)?
        .findings()?
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .map(|finding| finding.class)
        .collect();
    if found.is_empty() {
        return Err(format!("premise: a finding on line {line}"));
    }
    Ok(found)
}

#[test]
fn a_unit_struct_imported_by_name_from_super_is_the_receiver() -> Result<(), String> {
    // #17712: `Large.size(100)` is the assertion's compared operand and its
    // receiver is the owner's unit value, so the #12010 identity gate credits
    // it. The relative-import reader resolves a re-export and a braced
    // import to the same item (each kills the change when run).
    for import in [
        "use super::Large;",
        "use super::*;",
        "pub use super::Large;",
        "use super::{Large};",
    ] {
        let found = classes(import, LARGE_DIFF, 7)?;
        if found != [ExposureClass::Exposed] {
            return Err(format!("{import}: Large::size must be exposed: {found:?}"));
        }
    }
    Ok(())
}

#[test]
fn the_other_types_method_is_not_credited() -> Result<(), String> {
    for import in ["use super::Large;", "use super::*;"] {
        let found = classes(import, SMALL_DIFF, 4)?;
        if found.contains(&ExposureClass::Exposed) {
            return Err(format!(
                "{import}: Small::size must not be credited: {found:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_rename_or_crate_path_still_refuses_the_name() -> Result<(), String> {
    for import in ["use super::Large as Large;", "use crate::Large;"] {
        let found = classes(import, LARGE_DIFF, 7)?;
        if found.contains(&ExposureClass::Exposed) {
            return Err(format!("{import}: must stay unresolved: {found:?}"));
        }
    }
    Ok(())
}

/// #17712: a call on the owner's receiver beside an assertion on the other
/// type's receiver relates the test and supplies no identity. Each body
/// passes on both sides of the change when run.
#[test]
fn a_call_beside_an_assertion_that_does_not_compare_it_supplies_no_identity() -> Result<(), String>
{
    for body in [
        "let _ = Large.size(100);\n        assert_eq!(Small.size(100), 1);",
        // The owner's call is an argument of the compared expression, not
        // the compared value.
        "assert_eq!(Small.size(Large.size(100)), 1);",
        "assert_eq!(Large.size(100) * 0, 0);",
    ] {
        let source = lib("use super::*;").replace("assert_eq!(Large.size(100), 2);", body);
        if !source.contains(body) {
            return Err("premise: the test body was replaced".to_string());
        }
        let found = classes_in_source(&source, LARGE_DIFF, 7)?;
        if found.contains(&ExposureClass::Exposed) {
            return Err(format!(
                "{body}: only another value was asserted: {found:?}"
            ));
        }
    }
    Ok(())
}
