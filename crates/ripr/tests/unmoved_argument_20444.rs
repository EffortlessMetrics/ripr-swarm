//! Public-API acceptance for #20444: a cleaning method added to an argument no
//! test passes in need of cleaning.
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
            "ripr-unmoved-argument-{}-{}",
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

const TRIM: (&str, &str, &str) = (
    "pub fn slug(s: &str) -> String {\n    inner(s.trim())\n}\nfn inner(s: &str) -> String { s.replace(' ', \"-\") }\n",
    "inner(s)",
    "inner(s.trim())",
);
const LOWER: (&str, &str, &str) = (
    "pub fn slug(s: &str) -> String {\n    inner(&s.to_lowercase())\n}\nfn inner(s: &str) -> String { s.replace(' ', \"-\") }\n",
    "inner(s)",
    "inner(&s.to_lowercase())",
);
const ABS: (&str, &str, &str) = (
    "pub fn slug(n: i32) -> i32 {\n    twice(n.abs())\n}\nfn twice(n: i32) -> i32 { n * 2 }\n",
    "twice(n)",
    "twice(n.abs())",
);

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
fn an_input_the_method_gives_back_does_not_confirm() -> Result<(), String> {
    for (change, body) in [
        (TRIM, "assert_eq!(slug(\"a b\"), \"a-b\");"),
        (TRIM, "let r = slug(\"a b\");\nassert_eq!(r, \"a-b\");"),
        (
            TRIM,
            "let input = \"a b\";\nassert_eq!(slug(input), \"a-b\");",
        ),
        (LOWER, "assert_eq!(slug(\"a b\"), \"a-b\");"),
        (ABS, "assert_eq!(slug(3), 6);"),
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
fn an_input_the_method_changes_keeps_the_credit() -> Result<(), String> {
    for (change, body) in [
        (TRIM, "assert_eq!(slug(\" a b\"), \"a-b\");"),
        (
            TRIM,
            "assert_eq!(slug(\"a b\"), \"a-b\");\nassert_eq!(slug(\"a \"), \"a\");",
        ),
        (LOWER, "assert_eq!(slug(\"A b\"), \"a-b\");"),
        (ABS, "assert_eq!(slug(-3), 6);"),
    ] {
        assert_eq!(class_of(change, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}
