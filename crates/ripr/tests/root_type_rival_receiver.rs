//! A bare tuple-constructor receiver (`Wrap(4).doubled()`) is the owner's
//! type only when the test's file does not declare its own root type of
//! that name (#18930; RIPR-SPEC-0005).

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
    "[package]\nname = \"twins\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const OWNER: &str = "pub struct Wrap(pub u32);\n\nimpl Wrap {\n    pub fn doubled(&self) -> u32 {\n        self.0 + 2\n    }\n}\n";

const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -2,6 +2,6 @@\n \n impl Wrap {\n     pub fn doubled(&self) -> u32 {\n-        self.0 * 2\n+        self.0 + 2\n     }\n }\n";

/// The class of the one return-value finding for the change to
/// `a::Wrap::doubled` when `src/a.rs` and `src/b.rs` hold these texts.
fn class_of(a: &str, b: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-root-type-rival-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", "pub mod a;\npub mod b;\n"),
        ("src/a.rs", a),
        ("src/b.rs", b),
        ("diff.patch", DIFF),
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
        .filter(|finding| finding.probe.family == ProbeFamily::ReturnValue);
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err(format!("expected one return-value finding for:\n{b}"));
    };
    Ok(finding.class)
}

fn test_module(imports: &str, expected: u32) -> String {
    format!(
        "#[cfg(test)]\nmod tests {{\n    {imports}\n    #[test]\n    fn doubles() {{\n        assert_eq!(Wrap(4).doubled(), {expected});\n    }}\n}}\n"
    )
}

const TWIN: &str = "pub struct Wrap(pub u32);\n\nimpl Wrap {\n    pub fn doubled(&self) -> u32 {\n        self.0 * 3\n    }\n}\n\n";

#[test]
fn a_test_on_its_own_files_same_named_type_does_not_reach_the_owner() -> Result<(), String> {
    // `b::Wrap(4).doubled()` is 12 on both versions of `a::Wrap::doubled`.
    let b = format!("{TWIN}{}", test_module("use super::*;", 12));
    assert_eq!(
        class_of(OWNER, &b)?,
        ExposureClass::ReachableUnrevealed,
        "the test calls its own file's `Wrap`"
    );
    Ok(())
}

#[test]
fn a_bare_head_keeps_its_reading_without_a_rival_root_type() -> Result<(), String> {
    // Control: `b` re-exports `a::Wrap` and declares no type of its own, so
    // the glob brings in the owner's type; 6 is the changed value at 4.
    let reexport = format!(
        "pub use crate::a::*;\n\n{}",
        test_module("use super::*;", 6)
    );
    assert_eq!(class_of(OWNER, &reexport)?, ExposureClass::Exposed);
    // Control: the owner's own file tests it while `b` declares a twin. The
    // test still reaches the owner; with two types of the name the finding
    // read `weakly_exposed` before this rule and still does.
    let local = format!("{OWNER}\n{}", test_module("use super::*;", 6));
    assert_eq!(class_of(&local, TWIN)?, ExposureClass::WeaklyExposed);
    Ok(())
}
