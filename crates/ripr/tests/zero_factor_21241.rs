//! Public-API acceptance for #21241: a changed factor of a product the test
//! expects to be zero.
//!
//! The tests of the first group pass on both versions of the changed line; the
//! tests of the second fail on the change.

use ripr::ExposureClass;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-zero-factor-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = root.join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {path} directory failed: {error}"))?;
            }
            std::fs::write(&full, text).map_err(|error| format!("write {path} failed: {error}"))?;
        }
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

/// A method that returns `new`, changed from `old`.
fn meter(new: &str) -> String {
    format!(
        "pub struct Meter {{ pub n: u32 }}\nimpl Meter {{\n    pub fn new(n: u32) -> Self {{ Meter {{ n }} }}\n    pub fn tw(&self) -> u32 {{\n        {new}\n    }}\n}}\n"
    )
}

/// The class of the change from `old` to `new` in `source` under a test with
/// the statements `body`.
fn class_of((source, old, new): (&str, &str, &str), body: &str) -> Result<ExposureClass, String> {
    let line = source
        .lines()
        .position(|line| line.contains(new))
        .ok_or("premise: the source holds the changed line")?;
    let after = source.lines().nth(line).unwrap_or_default();
    let before = after.replace(new, old);
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-{before}\n+{after}\n",
        at = line + 1
    );
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source.to_string()),
        (
            "tests/t.rs",
            format!(
                "use app::*;\n#[test]\nfn t() {{\n    {}\n}}\n",
                body.replace('\n', "\n    ")
            ),
        ),
        ("diff.patch", patch),
    ])?
    .findings()?;
    findings
        .iter()
        .find(|finding| finding.probe.location.line == line + 1)
        .map(|finding| finding.class.clone())
        .ok_or_else(|| "premise: the changed line has a finding".to_string())
}

#[test]
fn zero_does_not_confirm_a_changed_factor() -> Result<(), String> {
    let source = meter("self.n * 3");
    let change = (source.as_str(), "self.n * 2", "self.n * 3");
    for body in [
        "let m = Meter { n: 0 };\nassert_eq!(m.tw(), 0);",
        "assert_eq!(Meter::new(0).tw(), 0);",
        "let mut m = Meter::new(2);\nm.n = 0;\nassert_eq!(m.tw(), 0);",
        "let got = Meter::new(0).tw();\nassert_eq!(got, 0);",
    ] {
        assert_eq!(
            class_of(change, body)?,
            ExposureClass::WeaklyExposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_function_that_calls_itself_keeps_its_reading() -> Result<(), String> {
    let source = "pub fn cut(n: u32) -> u32 {
    if n == 0 {
        return 0;
    }
    if n == 1 {
        return 1;
    }
    3 * cut(n - 2)
}
";
    let change = (source, "2 * cut(n - 2)", "3 * cut(n - 2)");
    assert_eq!(
        class_of(change, "assert_eq!(cut(26), 0);")?,
        ExposureClass::Exposed
    );
    let plain = "pub fn cut(n: u32) -> u32 {\n    n * 3\n}\n";
    assert_eq!(
        class_of((plain, "n * 2", "n * 3"), "assert_eq!(cut(0), 0);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_value_the_factor_moves_keeps_the_credit() -> Result<(), String> {
    for (old, new, body) in [
        (
            "self.n * 2",
            "self.n * 3",
            "assert_eq!(Meter::new(2).tw(), 6);",
        ),
        (
            "self.n * 2",
            "self.n * 3",
            "assert_eq!(Meter::new(0).tw(), 0);\nassert_eq!(Meter::new(1).tw(), 3);",
        ),
        (
            "self.n * 2",
            "self.n * 0",
            "assert_eq!(Meter::new(4).tw(), 0);",
        ),
    ] {
        let source = meter(new);
        assert_eq!(
            class_of((&source, old, new), body)?,
            ExposureClass::Exposed,
            "{old} to {new}: {body}"
        );
    }
    Ok(())
}
