//! #23146: a changed line that reads a field (`self.size + self.cap`) read
//! `exposed` from a test that passes on both versions, as soon as the assertion
//! spelled the field's name for another reason. Each such test has to read as
//! the same test with another name does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-field-name-another-reason-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(repo)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class of the one finding on `line` for `lib` changed by `patch`.
fn class_at(lib: &str, patch: &str, line: usize, label: &str) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(lib, patch)?;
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
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    match changed.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("{label}: {} findings on line {line}", other.len())),
    }
}

/// The class of the line in `total` changed from `old` to `new` under a unit test.
fn class_of(old: &str, new: &str, test: &str) -> Result<ExposureClass, String> {
    let lib = format!(
        "pub struct Item {{\n    pub size: u32,\n    pub cap: u32,\n}}\nimpl Item {{\n    \
         pub fn total(&self) -> u32 {{\n        {new}\n    }}\n}}\n#[cfg(test)]\nmod tests {{\n    \
         use super::*;\n    #[test]\n    fn checks() {{\n        {test}\n    }}\n}}\n"
    );
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,3 +6,3 @@\n     \
         pub fn total(&self) -> u32 {{\n-        {old}\n+        {new}\n     }}\n"
    );
    class_at(&lib, &patch, 7, test)
}

const PRODUCT: &str = "self.size * self.cap";
const SUM: &str = "self.size + self.cap";

#[test]
fn the_field_name_spelled_for_another_reason_reads_as_another_name_does() -> Result<(), String> {
    for (test, renamed) in [
        (
            "let v = Item { size: 9, cap: 5 }; let size = v.total().to_string().len(); assert_eq!(size, 2);",
            "let v = Item { size: 9, cap: 5 }; let digits = v.total().to_string().len(); assert_eq!(digits, 2);",
        ),
        (
            "assert_eq!(Item { size: 9, cap: 5 }.total().to_string().len(), 2);",
            "let v = Item { size: 9, cap: 5 }; assert_eq!(v.total().to_string().len(), 2);",
        ),
        (
            "let v = Item { size: 9, cap: 5 }; let size = v.total(); let _ = size; let size = 2; assert_eq!(size, 2);",
            "let v = Item { size: 9, cap: 5 }; let got = v.total(); let _ = got; let got = 2; assert_eq!(got, 2);",
        ),
    ] {
        let named = class_of(PRODUCT, SUM, test)?;
        let other = class_of(PRODUCT, SUM, renamed)?;
        if named != other || named == ExposureClass::Exposed {
            return Err(format!("{test}: {named:?}, renamed {other:?}"));
        }
    }
    Ok(())
}

#[test]
fn an_assertion_that_sees_the_change_keeps_its_credit() -> Result<(), String> {
    for test in [
        "assert_eq!(Item { size: 9, cap: 5 }.total(), 14);",
        "let size = Item { size: 9, cap: 5 }.total(); assert_eq!(size, 14);",
        "let v = Item { size: 9, cap: 5 }; let size = v.total(); assert_eq!(size, 14);",
    ] {
        let class = class_of(PRODUCT, SUM, test)?;
        if class != ExposureClass::Exposed {
            return Err(format!("{test}: {class:?}"));
        }
    }
    Ok(())
}
