//! An exact assertion on a method of the owner's value observes the change
//! only when that method keeps the old and the new value apart (#17872;
//! RIPR-SPEC-0197). `size(100)` moves from 1 to 2; `.max(5)`, `* 0` and
//! `.is_positive()` read the same for both, so those tests pass on both
//! sides of the change. `.max(1)` and the bare call keep their credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"chan\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// The class of the one changed-line finding of `family` when the workspace
/// holds `library`, the integration test file `test` and the change `diff`.
fn class_of(
    library: &str,
    diff: &str,
    test: &str,
    family: ProbeFamily,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-collapsed-owner-operand-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", library),
        ("tests/probe.rs", test),
        ("diff.patch", diff),
    ] {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut findings = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family == family);
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err(format!("expected one {family:?} finding for:\n{test}"));
    };
    Ok(finding.class)
}

const LIBRARY: &str = "pub fn size(n: i32) -> i32 {\n    if n >= 100 { 2 } else { 1 }\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn size(n: i32) -> i32 {\n-    if n > 100 { 2 } else { 1 }\n+    if n >= 100 { 2 } else { 1 }\n }\n";

fn class_with(assertion: &str) -> Result<ExposureClass, String> {
    let test = format!("use chan::size;\n\n#[test]\nfn sizes() {{\n    {assertion}\n}}\n");
    class_of(LIBRARY, DIFF, &test, ProbeFamily::Predicate)
}

#[test]
fn an_operand_that_keeps_old_and_new_apart_is_credited() -> Result<(), String> {
    for assertion in [
        "assert_eq!(size(100), 2);",
        "assert_eq!(size(100).max(1), 2);",
        "assert_eq!(size(100) * 3, 6);",
    ] {
        assert_eq!(
            class_with(assertion)?,
            ExposureClass::Exposed,
            "the operand differs between the two versions: {assertion}"
        );
    }
    Ok(())
}

#[test]
fn an_operand_that_collapses_old_and_new_is_not_credited() -> Result<(), String> {
    for assertion in [
        "assert_eq!(size(100).max(5), 5);",
        "assert_eq!(size(100).min(1), 1);",
        "assert_eq!(size(100).clamp(5, 9), 5);",
        "assert_eq!(size(100) * 0, 0);",
        "assert_eq!(size(100) / 10, 0);",
        "assert_eq!(size(100).pow(0), 1);",
        "assert_eq!(size(100).is_positive(), true);",
    ] {
        assert_ne!(
            class_with(assertion)?,
            ExposureClass::Exposed,
            "the operand is the same for both versions: {assertion}"
        );
    }
    Ok(())
}

/// The fold has no reading for `.abs()`, a test local or a string
/// conversion. An operand it cannot evaluate keeps its credit: withholding
/// needs both versions folded to one value.
#[test]
fn an_operand_the_fold_cannot_evaluate_keeps_its_credit() -> Result<(), String> {
    for assertion in [
        "assert_eq!(size(100).abs(), 2);",
        "assert_eq!(size(100).to_string(), \"2\");",
        "let floor = 1; assert_eq!(size(100).max(floor), 2);",
    ] {
        assert_eq!(
            class_with(assertion)?,
            ExposureClass::Exposed,
            "the fold does not evaluate this operand: {assertion}"
        );
    }
    Ok(())
}

const OPTION_LIBRARY: &str =
    "pub fn pick(n: i32) -> Option<i32> {\n    if n >= 10 { Some(n) } else { None }\n}\n";

const OPTION_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn pick(n: i32) -> Option<i32> {\n-    if n > 10 { Some(n) } else { None }\n+    if n >= 10 { Some(n) } else { None }\n }\n";

/// A boolean test is capped by the fold, never by its `is_*` spelling.
/// `pick(10)` is `None` on the baseline and `Some(10)` on the change, so
/// `.is_some()` is the bit that tells the versions apart; the fold does not
/// evaluate it and the equality keeps the reading it has without the cap.
#[test]
fn a_boolean_test_that_separates_the_versions_is_not_capped_by_spelling() -> Result<(), String> {
    let class_of_assertion = |assertion: &str| {
        let test = format!("use chan::pick;\n\n#[test]\nfn picks() {{\n    {assertion}\n}}\n");
        class_of(OPTION_LIBRARY, OPTION_DIFF, &test, ProbeFamily::Predicate)
    };
    let exact = class_of_assertion("assert_eq!(pick(10), Some(10));")?;
    assert_eq!(exact, ExposureClass::Exposed);
    for assertion in [
        "assert_eq!(pick(10).is_some(), true);",
        "assert_eq!(pick(10).is_none(), false);",
    ] {
        assert_eq!(
            class_of_assertion(assertion)?,
            exact,
            "the boolean test differs between the two versions: {assertion}"
        );
    }
    Ok(())
}
