//! #20115: a test whose top-level statement fails on every run cannot notice
//! a wrong value, whichever crate its assertion macros come from. With a
//! verified `pretty_assertions` import the always-failing reading used to
//! switch itself off for the whole file, so the pin beside the failing
//! statement read `exposed`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(dependency: &str, lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-drop-in-always-failing-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            format!(
                "[package]\nname = \"drop-in-always-failing\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dev-dependencies]\n{dependency}\n"
            ),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), PATCH).map_err(|e| e.to_string())?;
        Ok(repo)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn weight(input: u32) -> u32 {
-    input * 2
+    input * 3
 }
";

const REGISTRY: &str = "pretty_assertions = \"1\"";

/// The class of the changed return value under a test module with the given
/// imports and test body.
fn class_of(dependency: &str, imports: &str, body: &str) -> Result<ExposureClass, String> {
    let lib = format!(
        "pub fn weight(input: u32) -> u32 {{\n    input * 3\n}}\n#[cfg(test)]\nmod tests {{\n    use super::weight;\n    {imports}\n    #[test]\n    fn checks() {{\n        {body}\n    }}\n}}\n"
    );
    let repo = TempRepo::create(dependency, &lib)?;
    let report = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let changed: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 2
        })
        .collect();
    match changed.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!(
            "{imports} / {body}: {} changed return values",
            other.len()
        )),
    }
}

const PIN: &str = "assert_eq!(weight(4), 12);";

#[test]
fn a_failing_statement_beside_the_pin_is_read_through_a_drop_in_import() -> Result<(), String> {
    let single = "use pretty_assertions::assert_eq;";
    let both = "use pretty_assertions::{assert_eq, assert_ne};";
    // Each test fails on the old source and on the changed one.
    for (imports, body) in [
        (single, format!("assert_eq!(1, 2);\n        {PIN}")),
        (single, format!("{PIN}\n        assert_eq!(1, 2);")),
        (single, format!("assert_eq!(true, false);\n        {PIN}")),
        (single, format!("assert_eq!(\"a\", \"b\");\n        {PIN}")),
        (both, format!("assert_ne!(1, 1);\n        {PIN}")),
        // The crate replaces neither `assert!` nor a rooted standard macro.
        (single, format!("assert!(false);\n        {PIN}")),
        (single, format!("std::assert_eq!(1, 2);\n        {PIN}")),
        (
            "use ::pretty_assertions::assert_eq;",
            format!("assert_eq!(1, 2);\n        {PIN}"),
        ),
        (
            "use pretty_assertions::{self, assert_eq};",
            format!("assert_eq!(1, 2);\n        {PIN}"),
        ),
    ] {
        assert_eq!(
            class_of(REGISTRY, imports, &body)?,
            ExposureClass::ReachableUnrevealed,
            "{imports} / {body}"
        );
    }
    Ok(())
}

#[test]
fn a_discriminating_pin_keeps_its_credit_under_the_drop_in_import() -> Result<(), String> {
    let single = "use pretty_assertions::assert_eq;";
    let both = "use pretty_assertions::{assert_eq, assert_ne};";
    // Each test passes on the changed source and fails on the old one.
    for (imports, body) in [
        (single, PIN.to_string()),
        (single, format!("assert_eq!(1, 1);\n        {PIN}")),
        (both, format!("assert_ne!(1, 2);\n        {PIN}")),
        (
            single,
            format!(
                "if weight(1) > 100 {{\n            assert_eq!(1, 2);\n        }}\n        {PIN}"
            ),
        ),
    ] {
        assert_eq!(
            class_of(REGISTRY, imports, &body)?,
            ExposureClass::Exposed,
            "{imports} / {body}"
        );
    }
    Ok(())
}

#[test]
fn a_dependency_renamed_onto_another_package_keeps_the_binding_refusal() -> Result<(), String> {
    // Under another package `assert_eq!(1, 2)` may not fail at all, so the
    // statement is not called always-failing: the unsettled binding stays
    // the reason, and no gap is claimed.
    let renamed = "pretty_assertions = { package = \"fake-assertions\", path = \"../fake\" }";
    for body in [
        format!("assert_eq!(1, 2);\n        {PIN}"),
        "assert_eq!(1, 2);\n        std::assert_eq!(weight(4), 12);".to_string(),
    ] {
        assert_eq!(
            class_of(renamed, "use pretty_assertions::assert_eq;", &body)?,
            ExposureClass::StaticUnknown,
            "{body}"
        );
    }
    Ok(())
}
