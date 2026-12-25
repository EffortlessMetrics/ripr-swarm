//! A test behind `#[cfg(not(target_family = "wasm"))]` (or a `wasm32` /
//! `wasm64` arch negation) is compiled by every plain `cargo test` that
//! builds for the host, so its exact assertion is read like an ungated
//! test's (#17399). A Cargo configuration that may select another build
//! target, and any other target negation, keep the assertion uncredited.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"chan\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

const LIB: &str = "pub fn is_full(cap: usize, len: usize) -> bool {\n    len >= cap\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn is_full(cap: usize, len: usize) -> bool {\n-    len > cap\n+    len >= cap\n }\n";

const PIN: &str = "#[test]\nfn full_channel_reports_full() {\n    assert_eq!(chan::is_full(4, 4), true);\n    assert_eq!(chan::is_full(4, 3), false);\n}\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed predicate when the pinning test carries `gate`
/// and the root holds `cargo_config` as `.cargo/config.toml`.
fn class_with(gate: &str, cargo_config: Option<&str>) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-native-host-test-gate-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("{gate}{PIN}");
    let mut files = vec![
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", LIB),
        ("tests/bounded.rs", test.as_str()),
        ("diff.patch", DIFF),
    ];
    if let Some(config) = cargo_config {
        files.push((".cargo/config.toml", config));
    }
    for (relative, text) in files {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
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
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or("missing changed predicate probe")?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "full_channel_reports_full"),
        "the gated test must be the related test: {finding:?}"
    );
    Ok(finding.class)
}

#[test]
fn a_test_gated_off_only_for_wasm_pins_like_an_ungated_one() -> Result<(), String> {
    assert_eq!(
        class_with("", None)?,
        ExposureClass::Exposed,
        "the ungated test is the control"
    );
    for gate in [
        "#[cfg(not(target_family = \"wasm\"))]\n",
        "#![cfg(not(target_arch = \"wasm32\"))]\n",
        "#[cfg(not(any(target_arch = \"wasm32\", target_arch = \"wasm64\")))]\n",
        "#[cfg(all(test, not(target_family = \"wasm\")))]\n",
    ] {
        assert_eq!(
            class_with(gate, None)?,
            ExposureClass::Exposed,
            "a native host `cargo test` compiles this test: {gate:?}"
        );
    }
    // Configuration that does not choose a target changes nothing.
    assert_eq!(
        class_with(
            "#[cfg(not(target_family = \"wasm\"))]\n",
            Some("[env]\nTMPDIR = { value = \"target\", relative = true }\n")
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_target_gate_a_native_host_does_not_settle_keeps_the_assertion_uncredited() -> Result<(), String>
{
    for gate in [
        "#[cfg(target_family = \"wasm\")]\n",
        "#[cfg(not(unix))]\n",
        "#[cfg(not(target_os = \"linux\"))]\n",
        "#[cfg(not(any(target_arch = \"wasm32\", unix)))]\n",
    ] {
        assert_ne!(
            class_with(gate, None)?,
            ExposureClass::Exposed,
            "a native host is not known to compile this test: {gate:?}"
        );
    }
    for config in [
        "[build]\ntarget = \"wasm32-unknown-unknown\"\n",
        "[build]\ntarget = [\"x86_64-unknown-linux-gnu\", \"wasm32-wasip1\"]\n",
        "[build\n",
        // #17877: Cargo merges an included file, which may set the target.
        // The file need not exist here: the key alone leaves the build
        // target unread.
        "include = [\"wasm.toml\"]\n",
        "include = \"wasm.toml\"\n",
        "include = [{ path = \"wasm.toml\", optional = true }]\n",
        "include = []\n\n[env]\nTMPDIR = { value = \"target\", relative = true }\n",
    ] {
        assert_ne!(
            class_with("#[cfg(not(target_family = \"wasm\"))]\n", Some(config))?,
            ExposureClass::Exposed,
            "the configured build may not be the host's: {config:?}"
        );
    }
    Ok(())
}

/// fixedbitset's shape: every test carries
/// `#[cfg_attr(target_family = "wasm", wasm_bindgen_test)]`. rustc drops the
/// attribute in a host build, so the test is a plain `#[test]` there.
#[test]
fn a_cfg_attr_that_only_a_wasm_build_applies_leaves_the_test_plain() -> Result<(), String> {
    for attribute in [
        "#[cfg_attr(target_family = \"wasm\", wasm_bindgen_test)]\n",
        "#[cfg_attr(target_arch = \"wasm32\", wasm_bindgen_test::wasm_bindgen_test)]\n",
        "#[cfg_attr(all(target_family = \"wasm\", not(target_os = \"wasi\")), wasm_bindgen_test)]\n",
        // Whatever the attribute would do, a host build never applies it.
        "#[cfg_attr(target_family = \"wasm\", ignore)]\n",
        "#[cfg(target_family = \"wasm\")]\nuse wasm_bindgen_test::*;\n#[cfg_attr(target_family = \"wasm\", wasm_bindgen_test)]\n",
    ] {
        assert_eq!(
            class_with(attribute, None)?,
            ExposureClass::Exposed,
            "a native host `cargo test` drops this attribute: {attribute:?}"
        );
    }
    Ok(())
}

#[test]
fn a_cfg_attr_a_native_host_may_apply_keeps_the_assertion_uncredited() -> Result<(), String> {
    for attribute in [
        "#[cfg_attr(unix, wasm_bindgen_test)]\n",
        "#[cfg_attr(not(target_family = \"wasm\"), should_panic)]\n",
        "#[cfg_attr(not(target_family = \"wasm\"), ignore)]\n",
        "#[cfg_attr(any(target_family = \"wasm\", unix), ignore)]\n",
        "#[cfg_attr(feature = \"browser\", wasm_bindgen_test)]\n",
        "#[wasm_bindgen_test]\n",
    ] {
        assert_ne!(
            class_with(attribute, None)?,
            ExposureClass::Exposed,
            "a native host may apply this attribute: {attribute:?}"
        );
    }
    // A configured build target may be WebAssembly, where the attribute
    // applies.
    for config in [
        "[build]\ntarget = \"wasm32-unknown-unknown\"\n",
        "include = [\"wasm.toml\"]\n",
    ] {
        assert_ne!(
            class_with(
                "#[cfg_attr(target_family = \"wasm\", should_panic)]\n",
                Some(config)
            )?,
            ExposureClass::Exposed,
            "the configured build may not be the host's: {config:?}"
        );
    }
    Ok(())
}
