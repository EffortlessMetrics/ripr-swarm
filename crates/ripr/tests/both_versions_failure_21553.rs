//! An assertion that never runs fails on no version (#21553). It must not
//! stand for the failure of one version, which hid the live check of a test
//! that notices the change, and it must not hide that the live checks fail on
//! both versions, which credited such a test.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;

/// The finding of `a >= 10` to `a > 10` when `t` has the body `body`. The old
/// version gives 20 for `g(10)` and the new one 17.
fn finding(name: &str, body: &str) -> Result<Finding, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("both_versions_{name}"));
    let lib = format!(
        "pub fn g(a: i32) -> i32 {{\n    if a > 10 {{\n        a * 2\n    }} else {{\n        a + 7\n    }}\n}}\n\n#[test]\nfn t() {{\n    {body}\n}}\n"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn g(a: i32) -> i32 {\n-    if a >= 10 {\n+    if a > 10 {\n         a * 2\n";
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"sample\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", lib.as_str()),
        ("diff.patch", diff),
    ] {
        std::fs::write(root.join(relative), text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or_else(|| format!("no predicate finding for `{body}`"))
}

/// Whether the finding says that a related test fails on both versions.
fn says_fails_on_both(finding: &Finding) -> bool {
    finding
        .ripr
        .infect
        .summary
        .contains("Activation credit withheld")
}

#[test]
fn a_dead_assertion_does_not_hide_the_live_check() -> Result<(), String> {
    for (name, body) in [
        ("live20", "assert_eq!(g(10), 20);"),
        (
            "live20_dead17",
            "assert_eq!(g(10), 20);\n    if false {\n        assert_eq!(g(10), 17);\n    }",
        ),
        (
            "dead17_first",
            "if false {\n        assert_eq!(g(10), 17);\n    }\n    assert_eq!(g(10), 20);",
        ),
        (
            "live20_dead_bool",
            "assert_eq!(g(10), 20);\n    if false {\n        assert!(g(10) == 17);\n    }",
        ),
        (
            "live17_dead20",
            "assert_eq!(g(10), 17);\n    if false {\n        assert_eq!(g(10), 20);\n    }",
        ),
        (
            "live20_after_return",
            "assert_eq!(g(10), 20);\n    return;\n    assert_eq!(g(10), 17);",
        ),
    ] {
        let finding = finding(name, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
        assert!(!says_fails_on_both(&finding), "{body}: {finding:?}");
    }
    Ok(())
}

#[test]
fn a_dead_assertion_does_not_excuse_checks_that_fail_on_both_versions() -> Result<(), String> {
    for (name, body) in [
        ("live99", "assert_eq!(g(10), 99);"),
        (
            "live99_dead88",
            "assert_eq!(g(10), 99);\n    if false {\n        assert_eq!(g(10), 88);\n    }",
        ),
        (
            "live99_dead17",
            "assert_eq!(g(10), 99);\n    if false {\n        assert_eq!(g(10), 17);\n    }",
        ),
        (
            "live20_live17",
            "assert_eq!(g(10), 20);\n    assert_eq!(g(10), 17);",
        ),
    ] {
        let finding = finding(name, body)?;
        assert_eq!(finding.class, ExposureClass::InfectionUnknown, "{body}");
        assert!(says_fails_on_both(&finding), "{body}: {finding:?}");
    }
    Ok(())
}
