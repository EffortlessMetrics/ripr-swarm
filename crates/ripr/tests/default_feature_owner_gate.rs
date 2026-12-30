//! Public-API acceptance for #20462: `#[cfg(feature = "x")]` on the changed
//! function, with `x` in the package's default features, is compiled by a
//! plain `cargo test`. An exact pin on its changed tail gets the credit the
//! ungated function earns.
//!
//! Controls that keep the withheld credit: a feature outside the default
//! set, no feature table, a `cfg_attr`, a gate that also needs an undecided
//! target or `test`, the default-off twin, and an assertion whose input does
//! not separate the two versions.

use ripr::ExposureClass;
use ripr::{CheckInput, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-default-feature-owner-gate-{}-{}",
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

const DEFAULT_ON: &str =
    "\n[features]\ndefault = [\"alloc\"]\nalloc = [\"core\"]\ncore = []\nother = []\n";
const DEFAULT_OFF: &str = "\n[features]\ndefault = []\nalloc = []\n";
const PIN: &str = "assert_eq!(f(5), 10);";

/// The class of the one changed tail when `gate` (one line) stands above
/// `f`, `twin` follows it and an integration test runs `assertion`.
fn class_with(
    features: &str,
    gate: &str,
    twin: &str,
    assertion: &str,
) -> Result<ExposureClass, String> {
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{features}\n[workspace]\n"
    );
    let findings = TempRepo::create(&[
        ("Cargo.toml", manifest),
        (
            "src/lib.rs",
            format!("{gate}\npub fn f(a: u32) -> u32 {{\n    a * 2\n}}\n{twin}"),
        ),
        (
            "tests/t.rs",
            format!("use app::*;\n\n#[test]\nfn t() {{\n    {assertion}\n}}\n"),
        ),
        (
            "diff.patch",
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n {gate}\n pub fn f(a: u32) -> u32 {{\n-    a + 2\n+    a * 2\n }}\n"
            ),
        ),
    ])?
    .findings()?;
    let mut matching = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 3
    });
    match (matching.next(), matching.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: exactly one return_value finding on line 3 for {gate}, got {other:?} in {findings:?}"
        )),
    }
}

#[test]
fn a_default_feature_gate_keeps_the_ungated_credit() -> Result<(), String> {
    assert_eq!(
        class_with(DEFAULT_ON, "// no gate", "", PIN)?,
        ExposureClass::Exposed,
        "premise: the ungated owner is credited"
    );
    for gate in [
        "#[cfg(feature = \"alloc\")]",
        "#[cfg(feature = \"core\")]",
        "#[cfg(any(feature = \"alloc\", feature = \"other\"))]",
        "#[cfg(all(feature = \"alloc\", feature = \"core\"))]",
    ] {
        assert_eq!(
            class_with(DEFAULT_ON, gate, "", PIN)?,
            ExposureClass::Exposed,
            "{gate}"
        );
    }
    Ok(())
}

#[test]
fn a_gate_the_default_build_does_not_settle_earns_no_credit() -> Result<(), String> {
    for (features, gate) in [
        (DEFAULT_OFF, "#[cfg(feature = \"alloc\")]"),
        ("", "#[cfg(feature = \"alloc\")]"),
        (DEFAULT_ON, "#[cfg(feature = \"other\")]"),
        (DEFAULT_ON, "#[cfg_attr(feature = \"alloc\", cfg(unix))]"),
        (DEFAULT_ON, "#[cfg(all(feature = \"alloc\", unix))]"),
        (DEFAULT_ON, "#[cfg(any(test, feature = \"other\"))]"),
    ] {
        assert_ne!(
            class_with(features, gate, "", PIN)?,
            ExposureClass::Exposed,
            "{features}{gate}"
        );
    }
    Ok(())
}

#[test]
fn the_twin_a_default_build_leaves_out_earns_no_credit() -> Result<(), String> {
    let twin = "#[cfg(feature = \"alloc\")]\npub fn f(a: u32) -> u32 {\n    a + 5\n}\n";
    assert_ne!(
        class_with(DEFAULT_ON, "#[cfg(not(feature = \"alloc\"))]", twin, PIN)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_input_both_versions_agree_on_earns_no_credit() -> Result<(), String> {
    assert_ne!(
        class_with(
            DEFAULT_ON,
            "#[cfg(feature = \"alloc\")]",
            "",
            "assert_eq!(f(2), 4);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
