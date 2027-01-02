//! #16968: a changed value arm of a one-line tail `if`
//! (`if n > 9 { 2 } else { 1 }` -> `if n > 9 { 3 } else { 1 }`) read
//! `weakly_exposed` when an integration test pinned the owner through the
//! package's own library path (`assert_eq!(pkg::oneline(50), 2)`), while the
//! same arm on a line of its own was `exposed`. Only the owner-return pin may
//! confirm a one-line arm (#15274), and it reads a bare owner call only.
//!
//! The reached-tail pin now establishes the own-crate spelling and runs the
//! owner into the changed arm, and the owner pin's closed reader must still
//! show that the pinned value is one of the two versions' results there.
//! A pin on the other arm, or on a value neither version returns there,
//! stays below `exposed`.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "pub fn oneline(n: u32) -> u32 {
    if n > 9 { 3 } else { 1 }
}
";

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn oneline(n: u32) -> u32 {
-    if n > 9 { 2 } else { 1 }
+    if n > 9 { 3 } else { 1 }
 }
";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(tests: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-inline-arm-qualified-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root };
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"pkg\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        repo.write("src/lib.rs", LIB)?;
        repo.write("tests/oneline.rs", tests)?;
        repo.write("diff.patch", PATCH)?;
        Ok(repo)
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
        }
        std::fs::write(&path, content)
            .map_err(|error| format!("write {} failed: {error}", path.display()))
    }

    fn arm_finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut arm = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::ReturnValue
                && finding.probe.location.line == 2
                && finding.probe.expression == "3"
        });
        match (arm.next(), arm.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one return_value finding for `3` on line 2, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn class_of(prelude: &str, body: &str) -> Result<ExposureClass, String> {
    let tests = format!("{prelude}#[test]\nfn pins() {{\n    {body}\n}}\n");
    Ok(TempRepo::create(&tests)?.arm_finding()?.class)
}

#[test]
fn premise_the_patch_changes_only_the_inline_arm() {
    assert_eq!(LIB.lines().nth(1), Some("    if n > 9 { 3 } else { 1 }"));
    assert!(PATCH.contains("-    if n > 9 { 2 } else { 1 }\n+    if n > 9 { 3 } else { 1 }\n"));
}

#[test]
fn a_crate_qualified_pin_on_the_changed_arm_is_exposed() -> Result<(), String> {
    for body in [
        // The old value: the test fails on the new code.
        "assert_eq!(pkg::oneline(50), 2);",
        // The new value: the test fails on the old code.
        "assert_eq!(pkg::oneline(50), 3);",
        // The issue's test: one assertion per arm.
        "assert_eq!(pkg::oneline(50), 2);\n    assert_eq!(pkg::oneline(5), 1);",
        "let got = pkg::oneline(50);\n    assert_eq!(got, 2);",
    ] {
        assert_eq!(class_of("", body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn the_bare_imported_spelling_keeps_its_credit() -> Result<(), String> {
    assert_eq!(
        class_of("use pkg::oneline;\n", "assert_eq!(oneline(50), 2);")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_crate_qualified_pin_that_cannot_tell_the_versions_apart_stays_below_exposed()
-> Result<(), String> {
    for body in [
        // The input takes the other arm, which both versions return.
        "assert_eq!(pkg::oneline(5), 1);",
        // The pinned value is neither version's result on the changed arm.
        "assert_eq!(pkg::oneline(50), 7);",
    ] {
        assert_eq!(class_of("", body)?, ExposureClass::WeaklyExposed, "{body}");
    }
    for body in [
        // The argument is not a literal the closed reader folds.
        "let n = 50;\n    assert_eq!(pkg::oneline(n), 2);",
        // Not an exact pin.
        "assert!(pkg::oneline(50) > 1);",
        "assert_ne!(pkg::oneline(50), 1);",
    ] {
        assert_ne!(class_of("", body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

/// A test-local rebinding of the owner's name is not the owner. These
/// bare spellings never reach the inline-arm credit (it needs a
/// crate-qualified owner call); the older owner-pin routes refuse them.
/// A crate-qualified call beside such a rebinding is pinned by
/// `a_crate_qualified_pin_in_a_body_that_rebinds_the_owner_name_is_credited`.
#[test]
fn a_test_local_namesake_of_the_owner_is_not_credited() -> Result<(), String> {
    for (prelude, body) in [
        // A closure rebinding the owner's name.
        (
            "",
            "let oneline = |n: u32| -> u32 { if n > 9 { 2 } else { 1 } };\n    assert_eq!(oneline(50), 2);",
        ),
        // A nested fn rebinding the owner's name.
        (
            "",
            "fn oneline(n: u32) -> u32 { if n > 9 { 2 } else { 1 } }\n    assert_eq!(oneline(50), 2);",
        ),
        // The owner is imported, then rebound by a closure in the body.
        (
            "use pkg::oneline;\n",
            "let oneline = |n: u32| -> u32 { if n > 9 { 2 } else { 1 } };\n    assert_eq!(oneline(50), 2);",
        ),
        // The owner is imported, then rebound by a nested fn in the body.
        (
            "use pkg::oneline;\n",
            "fn oneline(n: u32) -> u32 { if n > 9 { 2 } else { 1 } }\n    assert_eq!(oneline(50), 2);",
        ),
        // A same-named function of another module, imported by name.
        (
            "mod other {\n    pub fn oneline(n: u32) -> u32 { if n > 9 { 2 } else { 1 } }\n}\nuse other::oneline;\n",
            "assert_eq!(oneline(50), 2);",
        ),
    ] {
        assert_eq!(
            class_of(prelude, body)?,
            ExposureClass::ReachableUnrevealed,
            "{prelude}{body}"
        );
    }
    Ok(())
}

/// A closure or a nested function with the owner's name does not change what
/// `pkg::oneline(..)` calls, so both versions run for the pin and it is
/// credited (#23479). The inline-arm route alone still refuses such a body.
#[test]
fn a_crate_qualified_pin_in_a_body_that_rebinds_the_owner_name_is_credited() -> Result<(), String> {
    for rebinding in [
        "let oneline = |n: u32| -> u32 { n };",
        "fn oneline(n: u32) -> u32 { n }",
    ] {
        for (assertion, class) in [
            ("assert_eq!(pkg::oneline(50), 3);", ExposureClass::Exposed),
            // The other arm: both versions answer 1.
            (
                "assert_eq!(pkg::oneline(5), 1);",
                ExposureClass::WeaklyExposed,
            ),
        ] {
            let body = format!("{rebinding}\n    {assertion}");
            assert_eq!(class_of("", &body)?, class, "{body}");
        }
    }
    Ok(())
}

/// A file-level item with the owner's name is not the owner, even when
/// another statement calls the owner through the crate path; and a `let mut`
/// binding may be rewritten (`(got,) = ..`, `got.clone_from(..)`) before
/// the assertion, and a `for got` loop shadows the binding, so in neither
/// case is the initializer the compared value.
#[test]
fn a_bare_namesake_or_a_rewritable_binding_is_not_credited() -> Result<(), String> {
    for (prelude, body) in [
        (
            "#[allow(non_upper_case_globals)]\nconst oneline: fn(u32) -> u32 = |_| 2;\n",
            "let _ = pkg::oneline(5);\n    assert_eq!(oneline(50), 2);",
        ),
        (
            "",
            "let mut got = pkg::oneline(50);\n    (got,) = (2,);\n    assert_eq!(got, 2);",
        ),
        (
            "",
            "let mut got = pkg::oneline(50);\n    got.clone_from(&2);\n    assert_eq!(got, 2);",
        ),
        (
            "",
            "let got = pkg::oneline(50);\n    for got in [2u32] {\n        assert_eq!(got, 2);\n    }",
        ),
    ] {
        assert_ne!(
            class_of(prelude, body)?,
            ExposureClass::Exposed,
            "{prelude}{body}"
        );
    }
    // The immutable binding keeps its credit.
    assert_eq!(
        class_of("", "let got = pkg::oneline(50);\n    assert_eq!(got, 2);")?,
        ExposureClass::Exposed
    );
    Ok(())
}
