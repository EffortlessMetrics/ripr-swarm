//! An expected value the test takes from the owner is not an independent
//! expectation (#17876; RIPR-SPEC-0197). `let want = if want == 0 { want }
//! else { size(n) }; assert_eq!(size(n), want);` compares the owner with
//! itself on the branch that runs, so the test passes on both sides of the
//! change. A plain `#[case]` column or literal keeps its credit.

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
        "ripr-owner-selected-expected-{}-{}",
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

fn class_with(test: &str) -> Result<ExposureClass, String> {
    let test = format!("use chan::size;\nuse rstest::rstest;\n\n{test}");
    class_of(LIBRARY, DIFF, &test, ProbeFamily::Predicate)
}

#[test]
fn an_independent_expected_value_is_credited() -> Result<(), String> {
    for test in [
        "#[rstest]\n#[case(100, 2)]\n#[case(101, 2)]\nfn sizes(#[case] n: i32, #[case] want: i32) {\n    assert_eq!(size(n), want);\n}\n",
        "#[test]\nfn sizes() {\n    let want = 2;\n    assert_eq!(size(100), want);\n}\n",
        // A rebinding that never reads the owner keeps the column's value.
        "#[rstest]\n#[case(100, 2)]\nfn sizes(#[case] n: i32, #[case] want: i32) {\n    let want = want + 0;\n    assert_eq!(size(n), want);\n}\n",
    ] {
        assert_eq!(
            class_with(test)?,
            ExposureClass::Exposed,
            "the expected value does not come from the owner:\n{test}"
        );
    }
    Ok(())
}

#[test]
fn an_expected_value_rebound_from_the_owner_is_not_credited() -> Result<(), String> {
    for test in [
        "#[rstest]\n#[case(100, 1)]\n#[case(101, 2)]\nfn sizes(#[case] n: i32, #[case] want: i32) {\n    let want = if want == 0 { want } else { size(n) };\n    assert_eq!(size(n), want);\n}\n",
        "#[test]\nfn sizes() {\n    let want = 1;\n    let want = if want == 0 { want } else { size(100) };\n    assert_eq!(size(100), want);\n}\n",
        "#[test]\nfn sizes() {\n    let mut want = 1;\n    if want != 0 {\n        want = size(100);\n    }\n    assert_eq!(size(100), want);\n}\n",
        "#[test]\nfn sizes() {\n    let want = match 1 {\n        0 => 1,\n        _ => size(100),\n    };\n    assert_eq!(size(100), want);\n}\n",
    ] {
        assert_ne!(
            class_with(test)?,
            ExposureClass::Exposed,
            "the expected value is the owner's own result:\n{test}"
        );
    }
    Ok(())
}
