//! #19481: a returned comparison spelled with its literal on the left
//! (`input >= 10` -> `10 < input`) skipped the returned-comparison view, so
//! the far pin `assert_eq!(gate(100), true)`, which returns `true` under both
//! lines, read the `return_value` finding `exposed`. The plain spelling
//! (`input > 10`) already read `weakly_exposed`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-mirrored-returned-comparison-{}-{}",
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

/// The class of the `return_value` finding for `gate` changed from `before`
/// to `after`, under a `boundary` test that discards `gate(10)` and `gate(9)`
/// and a `far` test holding `far`.
fn returned_class(before: &str, after: &str, far: &str) -> Result<ExposureClass, String> {
    let tests = format!(
        "#[cfg(test)]\nmod tests {{\n    use super::gate;\n    #[test]\n    fn boundary() {{\n        gate(10);\n        gate(9);\n    }}\n    #[test]\n    fn far() {{\n        {far}\n    }}\n}}\n"
    );
    let lib = format!("pub fn gate(input: u32) -> bool {{ {after} }}\n{tests}");
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-pub fn gate(input: u32) -> bool {{ {before} }}\n+pub fn gate(input: u32) -> bool {{ {after} }}\n #[cfg(test)]\n"
    );
    let repo = TempRepo::create(&lib, &patch)?;
    let report = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let returned: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .collect();
    match returned.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("{after}: {} return findings", other.len())),
    }
}

const FAR: &str = "assert_eq!(gate(100), true);";

#[test]
fn a_mirrored_comparison_reads_as_its_plain_spelling() -> Result<(), String> {
    // `gate(100)` is `true` under every version below.
    let plain = returned_class("input >= 10", "input > 10", FAR)?;
    assert_ne!(plain, ExposureClass::Exposed);
    for after in ["10 < input", "10 <= input"] {
        assert_eq!(returned_class("input >= 10", after, FAR)?, plain, "{after}");
    }
    Ok(())
}

#[test]
fn a_pin_that_separates_the_mirrored_comparison_keeps_its_credit() -> Result<(), String> {
    // `gate(10)` is `true` before and `false` after.
    assert_eq!(
        returned_class("input >= 10", "10 < input", "assert_eq!(gate(10), true);")?,
        ExposureClass::Exposed
    );
    Ok(())
}
