//! Public-API acceptance for #23087: an exact assertion whose expected value
//! is the changed function's own result confirms no change, however the test
//! holds that value.
//!
//! Every test of the first two groups passes on both versions of the changed
//! line; each control fails on the change.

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
            "ripr-computed-behind-local-{}-{}",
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

const NUMBER: (&str, &str, &str) = (
    "pub fn next(n: u32) -> u32 {\n    n + 2\n}\npub fn first() -> u32 {\n    next(1)\n}\npub fn other() -> u32 {\n    3\n}\n",
    "n + 1",
    "n + 2",
);
const RECORD: (&str, &str, &str) = (
    "pub struct Acc { pub n: u32, pub parts: u32 }\nimpl Acc {\n    pub fn make(n: u32) -> Acc {\n        Acc { n: n + 2, parts: 3 }\n    }\n}\n",
    "n: n + 1",
    "n: n + 2",
);
const TEXT: (&str, &str, &str) = (
    "pub fn label(n: u32) -> String {\n    format!(\"item-{n}\")\n}\npub fn first_label() -> String {\n    label(1)\n}\n",
    "item {n}",
    "item-{n}",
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

fn expect_class(
    change: (&str, &str, &str),
    bodies: &[&str],
    expected: ExposureClass,
) -> Result<(), String> {
    for body in bodies {
        assert_eq!(class_of(change, body)?, expected, "{body}");
    }
    Ok(())
}

#[test]
fn the_owners_result_behind_a_local_or_a_template_earns_no_credit() -> Result<(), String> {
    expect_class(
        NUMBER,
        &[
            "let want = first();\nassert_eq!(next(1), want);",
            "let want = first();\nlet got = next(1);\nassert_eq!(got, want);",
        ],
        ExposureClass::WeaklyExposed,
    )?;
    expect_class(
        RECORD,
        &["let want = Acc::make(1);\nassert_eq!(Acc::make(1).n, want.n);"],
        ExposureClass::WeaklyExposed,
    )?;
    expect_class(
        TEXT,
        &[
            "let want = first_label();\nassert_eq!(label(1), want);",
            "let k = label(1);\nassert_eq!(label(1), format!(\"{k}\"));",
            "let k = label(1);\nassert_eq!(label(1), format!(\"{}\", k));",
            "let k = label(1);\nlet want = format!(\"{k}\");\nassert_eq!(label(1), want);",
            "assert_eq!(label(1), format!(\"{}\", label(1)));",
            "let f = |n| label(n);\nassert_eq!(label(1), format!(\"{}\", f(1)));",
            "let mut k = label(2);\nk.pop();\nassert_eq!(label(1), format!(\"{k}{}\", 1));",
        ],
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn the_length_of_an_equally_long_text_earns_no_credit() -> Result<(), String> {
    expect_class(
        TEXT,
        &[
            "assert_eq!(label(1).len(), \"item 1\".len());",
            "assert_eq!(label(1).len(), format!(\"item {}\", 1).len());",
            "let got = label(1);\nassert_eq!(got.chars().count(), 6);",
        ],
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn a_value_of_the_tests_own_keeps_its_credit() -> Result<(), String> {
    expect_class(
        NUMBER,
        &[
            "assert_eq!(next(1), 3);",
            "let want = 3;\nassert_eq!(next(1), want);",
            "let want = other();\nassert_eq!(next(1), want);",
            "let want = first();\nassert_eq!(next(1), want);\nassert_eq!(next(1), 3);",
        ],
        ExposureClass::Exposed,
    )?;
    expect_class(
        TEXT,
        &[
            "assert_eq!(label(1), \"item-1\");",
            "assert_eq!(label(1), format!(\"item-{}\", 1));",
            "let n = 1;\nassert_eq!(label(n), format!(\"item-{n}\"));",
            "let want = format!(\"item-{}\", 1);\nassert_eq!(label(1), want);",
        ],
        ExposureClass::Exposed,
    )?;
    // Two fields of one result can disagree.
    expect_class(
        RECORD,
        &[
            "let got = Acc::make(1);\nassert_eq!(got.n, 3);",
            "let got = Acc::make(1);\nassert_eq!(got.n, got.parts);",
        ],
        ExposureClass::Exposed,
    )?;
    // One more letter changes the length.
    expect_class(
        (TEXT.0, "item{n}", "item-{n}"),
        &["assert_eq!(label(1).len(), \"item-1\".len());"],
        ExposureClass::Exposed,
    )
}
