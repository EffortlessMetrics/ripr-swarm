//! A test behind a plain `#[cfg(feature = "..")]` gate is compiled by a plain
//! `cargo test` exactly when the package's own default features switch the
//! gate on. Such a test's exact assertion is read like any other test's
//! (#8780, the rule RIPR-SPEC-0279 uses for doc examples); a gate the
//! defaults do not settle keeps the test's assertion uncredited.

use ripr::domain::OracleStrength;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "pub fn discount(amount: i32) -> i32 {\n    if amount >= 100 { amount - 10 } else { amount }\n}\n";

const DIFF_HEAD: &str = "@@ -1,3 +1,3 @@\n pub fn discount(amount: i32) -> i32 {\n-    if amount > 100 { amount - 10 } else { amount }\n+    if amount >= 100 { amount - 10 } else { amount }\n }\n";

const PIN_BODY: &str = "#[test]\nfn discount_boundary() {\n    assert_eq!(demo::discount(101), 91);\n    assert_eq!(demo::discount(100), 90);\n}\n";

fn manifest(features: &str) -> String {
    format!(
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\n{features}\n[workspace]\n"
    )
}

fn diff(lib: &str) -> String {
    format!("diff --git a/{lib} b/{lib}\n--- a/{lib}\n+++ b/{lib}\n{DIFF_HEAD}")
}

struct Fixture(PathBuf);

impl Fixture {
    fn with_files(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let fixture = Self(std::env::temp_dir().join(format!(
            "ripr-default-feature-test-gate-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        std::fs::create_dir_all(&fixture.0)
            .map_err(|error| format!("create fixture root {}: {error}", fixture.0.display()))?;
        for (relative, text) in files {
            let path = fixture.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create directory {}: {error}", parent.display()))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write file {}: {error}", path.display()))?;
        }
        Ok(fixture)
    }

    /// The changed-predicate finding in `lib`, after checking the gated test
    /// is its related test.
    fn changed_predicate(&self, lib: &str, test: &str) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let finding = output
            .findings
            .into_iter()
            .find(|finding| {
                finding.probe.location.file.ends_with(lib)
                    && finding.probe.family == ProbeFamily::Predicate
            })
            .ok_or_else(|| format!("missing changed predicate probe in {lib}"))?;
        assert!(
            finding
                .related_tests
                .iter()
                .any(|related| related.name == "discount_boundary"
                    && related.file.as_path() == Path::new(test)),
            "the gated test must be the related test under {test}: {finding:?}"
        );
        Ok(finding)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed predicate in a single-package fixture whose
/// integration test is `gate` followed by the pinning test.
fn class_with(features: &str, gate: &str) -> Result<ExposureClass, String> {
    let fixture = Fixture::with_files(&[
        ("Cargo.toml", &manifest(features)),
        ("src/lib.rs", LIB),
        ("tests/pin.rs", &format!("{gate}{PIN_BODY}")),
        ("diff.patch", &diff("src/lib.rs")),
    ])?;
    Ok(fixture
        .changed_predicate("src/lib.rs", "tests/pin.rs")?
        .class)
}

#[test]
fn a_test_behind_a_default_enabled_feature_gate_pins_like_an_ungated_one() -> Result<(), String> {
    // Control: the same test with no gate is credited.
    assert_eq!(
        class_with("slow = []\n", "")?,
        ExposureClass::Exposed,
        "the ungated test is the control"
    );
    for (features, gate) in [
        // The file gate names a default feature directly.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#![cfg(feature = \"slow\")]\n",
        ),
        // The default closure reaches the feature through another one.
        (
            "default = [\"std\"]\nstd = [\"slow\"]\nslow = []\n",
            "#![cfg(feature = \"slow\")]\n",
        ),
        // The gate sits on the test function itself.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n",
        ),
        (
            "default = [\"slow\"]\nslow = []\n",
            "#![cfg(all(test, feature = \"slow\"))]\n",
        ),
    ] {
        assert_eq!(
            class_with(features, gate)?,
            ExposureClass::Exposed,
            "a plain `cargo test` compiles this test: {features:?} {gate:?}"
        );
    }
    Ok(())
}

#[test]
fn a_gate_the_default_features_do_not_settle_keeps_the_assertion_uncredited() -> Result<(), String>
{
    for (features, gate) in [
        // The feature exists but is off by default.
        ("slow = []\n", "#![cfg(feature = \"slow\")]\n"),
        (
            "default = [\"std\"]\nstd = []\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n",
        ),
        // A negation is never resolved, whichever way the defaults point.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#![cfg(not(feature = \"absent\"))]\n",
        ),
        // A second, unresolved atom keeps the whole gate unresolved.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#![cfg(all(feature = \"slow\", target_os = \"none\"))]\n",
        ),
    ] {
        assert_ne!(
            class_with(features, gate)?,
            ExposureClass::Exposed,
            "the default run is not known to compile this test: {features:?} {gate:?}"
        );
    }
    Ok(())
}

/// The feature set is the gated file's own package's: a workspace sibling's
/// defaults say nothing about it.
#[test]
fn the_default_features_are_read_from_the_gated_files_own_package() -> Result<(), String> {
    let member = |features: &str| {
        format!(
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\n{features}"
        )
    };
    let root = |features: &str| {
        format!(
            "[package]\nname = \"root\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\n{features}\n[workspace]\nmembers = [\"demo\"]\n"
        )
    };
    let class = |root_features: &str, member_features: &str| -> Result<ExposureClass, String> {
        let fixture = Fixture::with_files(&[
            ("Cargo.toml", &root(root_features)),
            ("src/lib.rs", "pub fn unrelated() {}\n"),
            ("demo/Cargo.toml", &member(member_features)),
            ("demo/src/lib.rs", LIB),
            (
                "demo/tests/pin.rs",
                &format!("#![cfg(feature = \"slow\")]\n{PIN_BODY}"),
            ),
            ("diff.patch", &diff("demo/src/lib.rs")),
        ])?;
        Ok(fixture
            .changed_predicate("demo/src/lib.rs", "demo/tests/pin.rs")?
            .class)
    };
    assert_eq!(
        class("slow = []\n", "default = [\"slow\"]\nslow = []\n")?,
        ExposureClass::Exposed,
        "the member's own default switches its gate on"
    );
    assert_ne!(
        class("default = [\"slow\"]\nslow = []\n", "slow = []\n")?,
        ExposureClass::Exposed,
        "the root package's default is not the member's"
    );
    Ok(())
}

/// #17399: a member naming its workspace root explicitly
/// (`[package] workspace = ".."`, as regex-syntax does) still owns its test
/// files and its own default feature closure. The explicit path only says
/// which workspace the package joins; a `[features]` table is never
/// inherited from it. The pinning test is a unit test in the member's
/// library, as regex-syntax's `word_char` is.
#[test]
fn a_member_naming_its_workspace_explicitly_reads_its_own_default_features() -> Result<(), String> {
    let class = |member_features: &str, gate: &str| -> Result<ExposureClass, String> {
        let fixture = Fixture::with_files(&[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"demo\"]\nresolver = \"2\"\n",
            ),
            (
                "demo/Cargo.toml",
                &format!(
                    "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nworkspace = \"..\"\nedition = \"2024\"\n\n[features]\n{member_features}"
                ),
            ),
            (
                "demo/src/lib.rs",
                &format!(
                    "{LIB}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    {gate}#[test]\n    fn discount_boundary() {{\n        assert_eq!(discount(101), 91);\n        assert_eq!(discount(100), 90);\n    }}\n}}\n"
                ),
            ),
            ("diff.patch", &diff("demo/src/lib.rs")),
        ])?;
        Ok(fixture
            .changed_predicate("demo/src/lib.rs", "demo/src/lib.rs")?
            .class)
    };
    assert_eq!(
        class("slow = []\n", "")?,
        ExposureClass::Exposed,
        "the ungated test is the control"
    );
    for (features, gate) in [
        // Directly default.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n    ",
        ),
        // Reached through another default feature, as regex-syntax's
        // `unicode-perl` is through `unicode`.
        (
            "default = [\"std\", \"unicode\"]\nstd = []\nunicode = [\"slow\"]\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n    ",
        ),
        // One provably true operand settles `any(..)`.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(any(feature = \"absent\", feature = \"slow\"))]\n    ",
        ),
    ] {
        assert_eq!(
            class(features, gate)?,
            ExposureClass::Exposed,
            "a plain `cargo test` compiles this test: {features:?} {gate:?}"
        );
    }
    for (features, gate) in [
        // Off by default.
        (
            "default = [\"std\"]\nstd = []\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n    ",
        ),
        // No default list at all.
        ("slow = []\n", "#[cfg(feature = \"slow\")]\n    "),
        // A negation is never resolved, whichever way the defaults point.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(not(feature = \"slow\"))]\n    ",
        ),
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(not(feature = \"absent\"))]\n    ",
        ),
        // One unresolved operand keeps `all(..)` unresolved.
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(all(feature = \"slow\", feature = \"absent\"))]\n    ",
        ),
    ] {
        assert_ne!(
            class(features, gate)?,
            ExposureClass::Exposed,
            "the default run is not known to compile this test: {features:?} {gate:?}"
        );
    }
    Ok(())
}

/// The class of the changed predicate when the pinning test sits in a unit
/// test module of `src/gated.rs`, mounted from `src/lib.rs` by
/// `{declaration_gate}mod gated;` (#14116).
fn class_with_gated_module(
    features: &str,
    declaration_gate: &str,
) -> Result<ExposureClass, String> {
    class_with_gated_module_asserting(features, declaration_gate, "assert_eq")
}

/// [`class_with_gated_module`] with the pinning test spelling its assertion
/// macro as `assertion` (for example the root-qualified `std::assert_eq`).
fn class_with_gated_module_asserting(
    features: &str,
    declaration_gate: &str,
    assertion: &str,
) -> Result<ExposureClass, String> {
    let fixture = Fixture::with_files(&[
        ("Cargo.toml", &manifest(features)),
        (
            "src/lib.rs",
            &format!("{LIB}\n{declaration_gate}mod gated;\n"),
        ),
        (
            "src/gated.rs",
            &format!(
                "#[cfg(test)]\nmod tests {{\n    #[test]\n    fn discount_boundary() {{\n        {assertion}!(crate::discount(101), 91);\n        {assertion}!(crate::discount(100), 90);\n    }}\n}}\n"
            ),
        ),
        ("diff.patch", &diff("src/lib.rs")),
    ])?;
    Ok(fixture
        .changed_predicate("src/lib.rs", "src/gated.rs")?
        .class)
}

/// #14116: the same rule holds one level up, on the `mod` declaration that
/// mounts the test's file. `#[cfg(feature = "lang-python")] mod python;`
/// with `lang-python` on by default is compiled by a plain `cargo test`, so
/// the tests under it are read like any other test's.
#[test]
fn a_module_mounted_behind_a_default_enabled_feature_gate_pins_like_an_ungated_one()
-> Result<(), String> {
    assert_eq!(
        class_with_gated_module("slow = []\n", "")?,
        ExposureClass::Exposed,
        "the ungated module is the control"
    );
    for (features, gate) in [
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n",
        ),
        (
            "default = [\"std\"]\nstd = [\"slow\"]\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n",
        ),
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(any(test, feature = \"slow\"))]\n",
        ),
    ] {
        assert_eq!(
            class_with_gated_module(features, gate)?,
            ExposureClass::Exposed,
            "a plain `cargo test` compiles this module: {features:?} {gate:?}"
        );
    }
    Ok(())
}

/// The root-qualified spelling takes the targeted source-provenance route,
/// which must admit the default-enabled declaration gate too (#15402 review).
#[test]
fn a_qualified_assertion_under_a_default_enabled_module_gate_pins_like_an_ungated_one()
-> Result<(), String> {
    assert_eq!(
        class_with_gated_module_asserting("slow = []\n", "", "std::assert_eq")?,
        ExposureClass::Exposed,
        "the ungated module is the control"
    );
    assert_eq!(
        class_with_gated_module_asserting(
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n",
            "std::assert_eq",
        )?,
        ExposureClass::Exposed,
        "a plain `cargo test` compiles this module"
    );
    assert_ne!(
        class_with_gated_module_asserting(
            "slow = []\n",
            "#[cfg(feature = \"slow\")]\n",
            "std::assert_eq",
        )?,
        ExposureClass::Exposed,
        "the default run is not known to compile this module"
    );
    Ok(())
}

#[test]
fn a_module_gate_the_default_features_do_not_settle_keeps_the_assertion_uncredited()
-> Result<(), String> {
    for (features, gate) in [
        ("slow = []\n", "#[cfg(feature = \"slow\")]\n"),
        (
            "default = [\"std\"]\nstd = []\nslow = []\n",
            "#[cfg(feature = \"slow\")]\n",
        ),
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(not(feature = \"absent\"))]\n",
        ),
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg(all(feature = \"slow\", target_os = \"none\"))]\n",
        ),
        (
            "default = [\"slow\"]\nslow = []\n",
            "#[cfg_attr(feature = \"slow\", path = \"gated.rs\")]\n",
        ),
    ] {
        assert_ne!(
            class_with_gated_module(features, gate)?,
            ExposureClass::Exposed,
            "the default run is not known to compile this module: {features:?} {gate:?}"
        );
    }
    Ok(())
}

const PYTHON_GATED_DIFF: &str = "diff --git a/src/python.rs b/src/python.rs\n--- a/src/python.rs\n+++ b/src/python.rs\n@@ -1,5 +1,5 @@\n pub fn gate(value: u32) -> bool {\n-    10 <= value\n+    11 <= value\n }\n \n #[cfg(test)]\n";

/// #14613 / #14537: predicate boundary inside a `lang-python` gated module with
/// the pinning assertion spelled as `assertion` (`assert_eq` or `std::assert_eq`).
fn predicate_in_cfg_gated_python_module(lib: &str, assertion: &str) -> Result<Finding, String> {
    let python = format!(
        "pub fn gate(value: u32) -> bool {{\n    10 <= value\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn pins() {{\n        {assertion}!(gate(10), true);\n    }}\n}}\n"
    );
    let fixture = Fixture::with_files(&[
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nlang-python = []\n\n[workspace]\n",
        ),
        ("src/lib.rs", lib),
        ("src/python.rs", &python),
        ("diff.patch", PYTHON_GATED_DIFF),
    ])?;
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    output
        .findings
        .into_iter()
        .find(|finding| {
            finding.probe.location.file.ends_with("src/python.rs")
                && finding.probe.family == ProbeFamily::Predicate
        })
        .ok_or_else(|| "missing changed predicate probe in src/python.rs".to_string())
}

/// #14613: qualified `std::assert_eq!` must credit the equality oracle on the
/// same terms as bare `assert_eq!` for the #14537 gated-`mod` shape.
#[test]
fn a_qualified_std_assert_eq_in_a_cfg_gated_mod_matches_bare_assert_eq_admission()
-> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n";
    let bare = predicate_in_cfg_gated_python_module(lib, "assert_eq")?;
    let qualified = predicate_in_cfg_gated_python_module(lib, "std::assert_eq")?;
    let bare_test = bare
        .related_tests
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("bare run: missing related test `pins`")?;
    let qualified_test = qualified
        .related_tests
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("qualified run: missing related test `pins`")?;
    assert_eq!(
        bare_test.oracle_strength,
        OracleStrength::Strong,
        "bare control must credit the strong equality oracle"
    );
    assert_eq!(
        qualified_test.oracle_strength,
        OracleStrength::Strong,
        "qualified std::assert_eq! must match bare assert_eq! admission"
    );
    assert_eq!(
        qualified.class, bare.class,
        "classification must match between spellings"
    );
    assert_eq!(
        qualified.class,
        ExposureClass::PropagationUnknown,
        "the gated-module propagation limit is unchanged"
    );
    Ok(())
}

/// #14613: `#[cfg(any())]` modules still refuse the qualified spelling.
#[test]
fn a_qualified_std_assert_eq_in_a_cfg_any_module_stays_uncredited() -> Result<(), String> {
    let lib =
        "#[cfg(any())]\nmod python;\n\npub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let python = format!(
        "#[cfg(test)]\nmod tests {{\n    #[test]\n    fn pins() {{\n        std::assert_eq!(crate::gate(10), true);\n    }}\n}}\n"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,5 +3,5 @@ mod python;\n \n pub fn gate(value: u32) -> bool {\n-    10 <= value\n+    11 <= value\n }\n";
    let fixture = Fixture::with_files(&[
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", lib),
        ("src/python.rs", &python),
        ("diff.patch", diff),
    ])?;
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .into_iter()
        .find(|finding| {
            finding.probe.location.file.ends_with("src/lib.rs")
                && finding.probe.family == ProbeFamily::Predicate
        })
        .ok_or_else(|| "missing changed predicate probe in src/lib.rs".to_string())?;
    assert!(
        !finding
            .related_tests
            .iter()
            .any(|test| test.oracle_strength == OracleStrength::Strong),
        "a provably-disabled module must not credit any strong qualified equality oracle"
    );
    Ok(())
}
