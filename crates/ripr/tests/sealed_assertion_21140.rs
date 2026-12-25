//! Public-API acceptance for #21140: an assertion on a value the test wrote
//! itself confirms no change.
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
            "ripr-sealed-assertion-{}-{}",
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

const CLAMP: (&str, &str, &str) = (
    "pub fn owner(a: i32, t: i32) -> i32 {\n    if a >= t {\n        a - 10\n    } else {\n        a\n    }\n}\npub fn first(a: i32, _b: i32) -> i32 { a }\n",
    "a > t",
    "a >= t",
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
                "use app::*;\nstruct P {{ v: i32, w: i32 }}\n#[test]\nfn t() {{\n    {}\n}}\n",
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

const HIDDEN: &str = "let v = first(7, owner(100, 100));\nassert_eq!(v, 7);";

#[test]
fn an_assertion_on_the_tests_own_value_adds_no_credit() -> Result<(), String> {
    assert_eq!(class_of(CLAMP, HIDDEN)?, ExposureClass::WeaklyExposed);
    for own in [
        "let k = 7;\nassert_eq!(k, 7);",
        "let q = P { v: 0, w: 7 };\nassert_eq!(q.w, 7);",
        "let k = 7;\nlet j = &k;\nassert!(*j == 7);",
    ] {
        for body in [format!("{own}\n{HIDDEN}"), format!("{HIDDEN}\n{own}")] {
            assert_eq!(
                class_of(CLAMP, &body)?,
                ExposureClass::WeaklyExposed,
                "{body}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_assertion_the_change_can_reach_keeps_its_credit() -> Result<(), String> {
    for body in [
        "let k = 7;\nassert_eq!(k, 7);\nassert_eq!(owner(100, 100), 90);",
        "let want = 90;\nassert_eq!(owner(100, 100), want);",
        "let p = P { v: owner(100, 100), w: 7 };\nassert_eq!(p.v, 90);",
    ] {
        assert_eq!(class_of(CLAMP, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}
