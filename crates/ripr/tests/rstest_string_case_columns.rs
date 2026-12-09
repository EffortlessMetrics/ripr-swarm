//! Public-API controls for rstest string case columns.
//!
//! rstest hands a string literal to a `#[case]` parameter typed `&str`
//! unchanged (its magic conversion's `ViaIdent` impl), so a table such as
//! `#[case(100, "big")] fn t(#[case] n: i32, #[case] want: &str)` runs its
//! body with literal values exactly like an all-scalar row. For any other
//! parameter type the literal goes through that type's `FromStr`, which is
//! user code that may call the owner, so it stays unread.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-rstest-str-columns-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"rows\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), DIFF)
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

/// The owner's predicate sits on line 2; the edit moves its boundary at 100.
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -2,1 +2,1 @@
-    if n >= 100 { \"big\" } else { \"small\" }
+    if n > 100 { \"big\" } else { \"small\" }
";

fn lib(rows: &str, want_type: &str) -> String {
    format!(
        "pub fn size(n: i32) -> &'static str {{\n    if n > 100 {{ \"big\" }} else {{ \"small\" }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    use rstest::rstest;\n\n    #[rstest]\n{rows}    fn sizes(#[case] n: i32, #[case] want: {want_type}) {{\n        assert_eq!(size(n), want);\n    }}\n}}\n"
    )
}

fn classes(rows: &str, want_type: &str) -> Result<Vec<ExposureClass>, String> {
    let found: Vec<ExposureClass> = TempRepo::create(&lib(rows, want_type))?
        .findings()?
        .into_iter()
        .filter(|finding| finding.probe.location.line == 2)
        .map(|finding| finding.class)
        .collect();
    if found.is_empty() {
        return Err("premise: a finding on the changed predicate".to_string());
    }
    Ok(found)
}

const AT_BOUNDARY: &str = "    #[case(100, \"big\")]\n    #[case(99, \"small\")]\n";

#[test]
fn a_str_column_at_the_changed_boundary_is_credited() -> Result<(), String> {
    for want_type in ["&str", "&'static str"] {
        let found = classes(AT_BOUNDARY, want_type)?;
        if !found.contains(&ExposureClass::Exposed) {
            return Err(format!("{want_type} column must be exposed: {found:?}"));
        }
    }
    Ok(())
}

#[test]
fn str_rows_off_the_boundary_are_not_credited() -> Result<(), String> {
    let found = classes(
        "    #[case(500, \"big\")]\n    #[case(1, \"small\")]\n",
        "&str",
    )?;
    if found.contains(&ExposureClass::Exposed) {
        return Err(format!(
            "rows off the boundary must not be credited: {found:?}"
        ));
    }
    // The rows are read, so the missing boundary is named, not unknown.
    if !found.contains(&ExposureClass::WeaklyExposed) {
        return Err(format!(
            "rows off the boundary must read weakly exposed: {found:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_string_literal_parsed_into_another_type_stays_unread() -> Result<(), String> {
    // `Label: FromStr` runs user code on every row, and `&mut str` is not
    // the type rstest passes a literal to unchanged.
    for want_type in ["Label", "String", "&mut str"] {
        let found = classes(AT_BOUNDARY, want_type)?;
        if found.contains(&ExposureClass::Exposed) {
            return Err(format!(
                "a {want_type} column must not be credited: {found:?}"
            ));
        }
    }
    Ok(())
}
