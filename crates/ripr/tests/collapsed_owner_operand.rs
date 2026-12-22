//! An exact assertion on a method of the owner's value observes the change
//! only when that method keeps the old and the new value apart (#17872;
//! RIPR-SPEC-0197). `size(100)` moves from 1 to 2; `.max(5)`, `* 0` and
//! `.is_positive()` read the same for both, so those tests pass on both
//! sides of the change. `.max(1)` and the bare call keep their credit, and
//! so does an operand the fold cannot evaluate. An equality over a boolean
//! `is_*()` test reads as its `assert!` twin does.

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
    ] {
        assert_eq!(
            class_with(assertion)?,
            ExposureClass::Exposed,
            "the operand differs between the two versions: {assertion}"
        );
    }
    // #17712: on the public history join the #12010 identity gate has no
    // route for arithmetic around the owner call, so this row reads
    // `weakly_exposed` (swarm main: `exposed`).
    assert_eq!(
        class_with("assert_eq!(size(100) * 3, 6);")?,
        ExposureClass::WeaklyExposed
    );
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

#[test]
fn a_sign_test_that_separates_old_and_new_is_credited() -> Result<(), String> {
    // #18183: `(size(100) - 2)` is -1 on the old version and 0 on the new
    // one, so `is_negative()` answers true then false; `(size(100) - 1)`
    // gives the opposite split for `is_positive()`. Both the `assert!` and
    // the `assert_eq!(.., true)` forms pass on one version and fail on the
    // other.
    for assertion in [
        "assert!((size(100) - 2).is_negative());",
        "assert_eq!((size(100) - 2).is_negative(), true);",
        "assert!((size(100) - 1).is_positive());",
        "assert_eq!((size(100) - 1).is_positive(), true);",
    ] {
        assert_eq!(
            class_with(assertion)?,
            ExposureClass::Exposed,
            "the sign test differs between the two versions: {assertion}"
        );
    }
    Ok(())
}

#[test]
fn a_sign_test_that_passes_on_both_versions_stays_weak() -> Result<(), String> {
    // #18183 control: 1 and 2 are both positive, and `(size(100) - 2)` is
    // positive on neither version, so these pass (or fail) identically on
    // both versions and must not be promoted.
    for assertion in [
        "assert!(size(100).is_positive());",
        "assert_eq!(size(100).is_positive(), true);",
        "assert!((size(100) - 2).is_positive());",
        "assert_eq!((size(100) - 2).is_positive(), false);",
    ] {
        assert_eq!(
            class_with(assertion)?,
            ExposureClass::WeaklyExposed,
            "the sign test is the same for both versions: {assertion}"
        );
    }
    Ok(())
}

#[test]
fn an_operand_the_fold_cannot_evaluate_keeps_its_credit() -> Result<(), String> {
    // `abs` is not a method the fold evaluates, so nothing shows the two
    // versions agree and the exact reading stands.
    assert_eq!(
        class_with("assert_eq!(size(100).abs(), 2);")?,
        ExposureClass::Exposed
    );
    Ok(())
}

const OPTION_LIBRARY: &str =
    "pub fn pick(n: i32) -> Option<i32> {\n    if n >= 10 { Some(n) } else { None }\n}\n";

const OPTION_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn pick(n: i32) -> Option<i32> {\n-    if n > 10 { Some(n) } else { None }\n+    if n >= 10 { Some(n) } else { None }\n }\n";

fn option_class_with(assertion: &str) -> Result<ExposureClass, String> {
    let test = format!("use chan::pick;\n\n#[test]\nfn picks() {{\n    {assertion}\n}}\n");
    class_of(OPTION_LIBRARY, OPTION_DIFF, &test, ProbeFamily::Predicate)
}

#[test]
fn a_boolean_test_the_fold_cannot_evaluate_keeps_its_reading() -> Result<(), String> {
    // `pick(10)` moves from `None` to `Some(10)`, so `is_some()` is the bit
    // that tells the versions apart. The fold does not evaluate an `Option`
    // owner, so nothing is capped: the equality keeps the exact reading its
    // spelling earns, like the value pin beside it. The foldable boolean
    // tests (`size(100).is_positive()`) are capped by the fold alone, in
    // `an_operand_that_collapses_old_and_new_is_not_credited`.
    for assertion in [
        "assert_eq!(pick(10).is_some(), true);",
        "assert_eq!(pick(10).is_none(), false);",
        "assert_eq!(pick(10), Some(10));",
    ] {
        assert_eq!(
            option_class_with(assertion)?,
            ExposureClass::Exposed,
            "{assertion}"
        );
    }
    Ok(())
}
