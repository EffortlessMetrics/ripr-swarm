//! Public-API acceptance for #17464: the `#[cfg(not(feature = "x"))]` twin
//! of a `#[cfg(feature = "x")]` function is the one a default `cargo test`
//! compiles when nothing in the tree may enable `x`. An exact pin on its
//! changed constant tail then gets the credit the same function earns with
//! no twin at all, instead of `propagation_unknown` (`cfg_gated_owner`).
//!
//! Every control that leaves `x` possibly on, or the gate undecided, keeps
//! the abstention: `x` is a default feature or reached from one, a self
//! dev-dependency or a workspace member requests it, the feature table
//! cannot be read, a build script may emit any `cfg`, a target atom sits
//! beside the feature, or the edit is to the `feature = "x"` twin itself.

use ripr::ExposureClass::{self, PropagationUnknown as PU};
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
            "ripr-not-feature-cfg-twin-{}-{}",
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

const PACKAGE: &str = "[package]\nname = \"cfg-twin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";

/// `[package]` plus `rest`, as a standalone workspace root.
fn manifest(rest: &str) -> String {
    format!("{PACKAGE}{rest}\n[workspace]\n")
}

const PLAIN_FEATURES: &str = "\n[features]\ndefault = []\nextra = []\n";

/// The gates of the two twins, `on` first (lines 1-4) and the changed
/// `off` twin second (lines 5-8, its tail on line 7).
const TWINS: (&str, &str) = (
    "#[cfg(feature = \"extra\")]",
    "#[cfg(not(feature = \"extra\"))]",
);

fn twins_lib(on: &str, off: &str) -> String {
    format!(
        "{on}\npub fn cfg_limit() -> i32 {{\n    200\n}}\n{off}\npub fn cfg_limit() -> i32 {{\n    101\n}}\n"
    )
}

const TWIN_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,3 +6,3 @@\n pub fn cfg_limit() -> i32 {\n-    100\n+    101\n }\n";

/// The same function with no twin: its tail on line 2.
const PLAIN_LIB: &str = "pub fn cfg_limit() -> i32 {\n    101\n}\n";

const PLAIN_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn cfg_limit() -> i32 {\n-    100\n+    101\n }\n";

const TEST_FILE: &str = "use cfg_twin::cfg_limit;\n\n#[test]\nfn cfg_limit_default() {\n    assert_eq!(cfg_limit(), 101);\n}\n";

/// The class of the one changed `return_value` tail on `src/lib.rs:line`.
fn class_of(files: Vec<(&str, String)>, line: usize) -> Result<ExposureClass, String> {
    let findings = TempRepo::create(&files)?.findings()?;
    let mut matching = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue
            && finding.probe.location.file.ends_with("src/lib.rs")
            && finding.probe.location.line == line
    });
    match (matching.next(), matching.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: exactly one return_value finding on src/lib.rs:{line}, got {other:?} in {findings:?}"
        )),
    }
}

/// The twins with `manifest_text` as `Cargo.toml`, plus `extra` files.
fn twin_class(
    manifest_text: String,
    gates: (&str, &str),
    extra: Vec<(&'static str, String)>,
) -> Result<ExposureClass, String> {
    let mut files = vec![
        ("Cargo.toml", manifest_text),
        ("src/lib.rs", twins_lib(gates.0, gates.1)),
        ("tests/limit.rs", TEST_FILE.to_string()),
        ("diff.patch", TWIN_PATCH.to_string()),
    ];
    files.extend(extra);
    class_of(files, 7)
}

/// What the function earns with no twin and no gate.
fn plain_class() -> Result<ExposureClass, String> {
    class_of(
        vec![
            ("Cargo.toml", manifest(PLAIN_FEATURES)),
            ("src/lib.rs", PLAIN_LIB.to_string()),
            ("tests/limit.rs", TEST_FILE.to_string()),
            ("diff.patch", PLAIN_PATCH.to_string()),
        ],
        2,
    )
}

#[test]
fn the_default_build_not_feature_twin_gets_the_plain_owner_credit() -> Result<(), String> {
    let plain = plain_class()?;
    assert_ne!(plain, PU, "premise: the plain owner is credited");
    for (name, rest) in [
        ("default = [] beside extra", PLAIN_FEATURES),
        (
            "default lacks extra",
            "\n[features]\ndefault = [\"fast\"]\nfast = []\nextra = []\n",
        ),
        ("no features table", ""),
    ] {
        assert_eq!(
            twin_class(manifest(rest), TWINS, Vec::new())?,
            plain,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn a_feature_that_may_be_on_keeps_the_twin_undecided() -> Result<(), String> {
    let member = "[package]\nname = \"user\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ncfg-twin = { path = \"..\", features = [\"extra\"] }\n";
    for (name, manifest_text, extra) in [
        (
            "extra is a default feature",
            manifest("\n[features]\ndefault = [\"extra\"]\nextra = []\n"),
            Vec::new(),
        ),
        (
            "default reaches extra through another feature",
            manifest("\n[features]\ndefault = [\"full\"]\nfull = [\"extra\"]\nextra = []\n"),
            Vec::new(),
        ),
        (
            "a self dev-dependency requests extra",
            manifest(&format!(
                "{PLAIN_FEATURES}\n[dev-dependencies]\ncfg-twin = {{ path = \".\", features = [\"extra\"] }}\n"
            )),
            Vec::new(),
        ),
        (
            "a workspace member requests extra",
            format!("{PACKAGE}{PLAIN_FEATURES}\n[workspace]\nmembers = [\"user\"]\n"),
            vec![
                ("user/Cargo.toml", member.to_string()),
                ("user/src/lib.rs", "pub fn user() {}\n".to_string()),
            ],
        ),
        (
            "a workspace member's feature enables extra",
            format!("{PACKAGE}{PLAIN_FEATURES}\n[workspace]\nmembers = [\"user\"]\n"),
            vec![
                (
                    "user/Cargo.toml",
                    "[package]\nname = \"user\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ncfg-twin = { path = \"..\" }\n\n[features]\nall = [\"cfg-twin/extra\"]\n".to_string(),
                ),
                ("user/src/lib.rs", "pub fn user() {}\n".to_string()),
            ],
        ),
        (
            "a member inherits a workspace dependency requesting extra",
            format!(
                "{PACKAGE}{PLAIN_FEATURES}\n[workspace]\nmembers = [\"user\"]\n\n[workspace.dependencies]\ncfg-twin = {{ path = \".\", features = [\"extra\"] }}\n"
            ),
            vec![
                (
                    "user/Cargo.toml",
                    "[package]\nname = \"user\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ncfg-twin = { workspace = true }\n".to_string(),
                ),
                ("user/src/lib.rs", "pub fn user() {}\n".to_string()),
            ],
        ),
        (
            "an unreadable feature table",
            manifest("\n[features]\ndefault = \"extra\"\nextra = []\n"),
            Vec::new(),
        ),
        (
            "a build script may emit any cfg",
            manifest(PLAIN_FEATURES),
            vec![("build.rs", "fn main() {}\n".to_string())],
        ),
    ] {
        assert_eq!(twin_class(manifest_text, TWINS, extra)?, PU, "{name}");
    }
    Ok(())
}

#[test]
fn gates_the_feature_proof_cannot_decide_keep_the_abstention() -> Result<(), String> {
    assert_eq!(
        twin_class(
            manifest(PLAIN_FEATURES),
            (
                "#[cfg(any(feature = \"extra\", unix))]",
                "#[cfg(not(any(feature = \"extra\", unix)))]",
            ),
            Vec::new(),
        )?,
        PU,
        "a target atom beside the feature"
    );
    assert_eq!(
        twin_class(
            manifest(PLAIN_FEATURES),
            ("#[cfg(test)]", "#[cfg(not(test))]"),
            Vec::new(),
        )?,
        PU,
        "a test gate"
    );
    Ok(())
}

#[test]
fn the_feature_on_twin_is_not_credited() -> Result<(), String> {
    // The changed function is the `feature = "extra"` one: swap the gates so
    // it sits at lines 5-8.
    let class = twin_class(manifest(PLAIN_FEATURES), (TWINS.1, TWINS.0), Vec::new())?;
    let plain = plain_class()?;
    assert_ne!(class, plain, "the feature-on twin is not the tested one");
    assert!(
        matches!(class, PU | ExposureClass::InfectionUnknown),
        "the feature-on twin abstains, got {class:?}"
    );
    Ok(())
}
