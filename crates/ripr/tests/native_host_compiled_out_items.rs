//! An item only a WebAssembly build compiles does not exist in the host
//! build a plain `cargo test` runs (#17829): a `use .. as test` under a
//! positive wasm gate does not rebind `#[test]`, and an item macro call
//! under one splices nothing into the test file. Any other gate, and a Cargo
//! configuration that may select another build target, keep the refusals.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"chan\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

const LIB: &str = "pub struct Meter(usize);\n\nimpl Meter {\n    pub fn new() -> Meter {\n        Meter(4)\n    }\n\n    pub fn is_full(&self, len: usize) -> bool {\n        len >= 4\n    }\n}\n\npub fn is_full(cap: usize, len: usize) -> bool {\n    len >= cap\n}\n";

const FREE_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -11,5 +11,5 @@\n }\n \n pub fn is_full(cap: usize, len: usize) -> bool {\n-    len > cap\n+    len >= cap\n }\n";

const METHOD_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,7 +6,7 @@\n     }\n \n     pub fn is_full(&self, len: usize) -> bool {\n-        len > 4\n+        len >= 4\n     }\n }\n \n";

const FREE_PIN: &str = "#[test]\nfn full_channel_reports_full() {\n    assert_eq!(chan::is_full(4, 4), true);\n    assert_eq!(chan::is_full(4, 3), false);\n}\n";

const METHOD_PIN: &str = "#[test]\nfn full_channel_reports_full() {\n    let meter = chan::Meter::new();\n    assert_eq!(meter.is_full(4), true);\n    assert_eq!(meter.is_full(3), false);\n}\n";

const WASM_ONLY: &str = "#[cfg(all(target_family = \"wasm\", not(target_os = \"wasi\")))]\n";

const REBIND: &str = "use wasm_bindgen_test::wasm_bindgen_test as test;\n";

const CONFIGURE: &str = "wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed predicate when `header` precedes the pinning
/// test `pin` and the root holds `cargo_config` as `.cargo/config.toml`.
fn class_with(
    header: &str,
    pin: &str,
    diff: &str,
    cargo_config: Option<&str>,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-native-host-compiled-out-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("{header}{pin}");
    let mut files = vec![
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", LIB),
        ("tests/bounded.rs", test.as_str()),
        ("diff.patch", diff),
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
    Ok(finding.class)
}

#[test]
fn a_wasm_only_test_rebinding_import_does_not_rebind_test_on_a_native_host() -> Result<(), String> {
    assert_eq!(
        class_with("", FREE_PIN, FREE_DIFF, None)?,
        ExposureClass::Exposed,
        "the test with no import is the control"
    );
    for gate in [
        WASM_ONLY,
        "#[cfg(target_family = \"wasm\")]\n",
        "#[cfg(target_arch = \"wasm32\")]\n",
        "#[cfg(any(target_arch = \"wasm32\", target_arch = \"wasm64\"))]\n",
    ] {
        assert_eq!(
            class_with(&format!("{gate}{REBIND}\n"), FREE_PIN, FREE_DIFF, None)?,
            ExposureClass::Exposed,
            "a native host build does not compile this import: {gate:?}"
        );
    }
    Ok(())
}

#[test]
fn a_test_rebinding_import_a_native_host_may_compile_keeps_the_refusal() -> Result<(), String> {
    for gate in [
        "",
        "#[cfg(unix)]\n",
        "#[cfg(test)]\n",
        "#[cfg(feature = \"wasm\")]\n",
        "#[cfg(target_os = \"wasi\")]\n",
        "#[cfg(not(target_family = \"wasm\"))]\n",
        "#[cfg(any(target_family = \"wasm\", unix))]\n",
        "#[cfg_attr(target_family = \"wasm\", doc(hidden))]\n",
    ] {
        assert_ne!(
            class_with(&format!("{gate}{REBIND}\n"), FREE_PIN, FREE_DIFF, None)?,
            ExposureClass::Exposed,
            "a native host build may compile this import: {gate:?}"
        );
    }
    // `extern crate .. as test` is not read through the gate.
    assert_ne!(
        class_with(
            "#[cfg(target_family = \"wasm\")]\nextern crate wasm_bindgen_test as test;\n\n",
            FREE_PIN,
            FREE_DIFF,
            None
        )?,
        ExposureClass::Exposed
    );
    for config in ["[build]\ntarget = \"wasm32-unknown-unknown\"\n", "[build\n"] {
        assert_ne!(
            class_with(
                &format!("{WASM_ONLY}{REBIND}\n"),
                FREE_PIN,
                FREE_DIFF,
                Some(config)
            )?,
            ExposureClass::Exposed,
            "the configured build may not be the host's: {config:?}"
        );
    }
    Ok(())
}

/// The pin is a `&self` method call, which this composed tree's identity gate
/// keeps at `weakly_exposed` (under-credit tracked in #17712; every row here is
/// `exposed` without it). The rows still require the macro to change nothing.
#[test]
fn a_wasm_only_item_macro_splices_nothing_into_a_native_host_test_file() -> Result<(), String> {
    assert_eq!(
        class_with("", METHOD_PIN, METHOD_DIFF, None)?,
        ExposureClass::WeaklyExposed,
        "the test file with no macro is the control"
    );
    for header in [
        format!("{WASM_ONLY}{CONFIGURE}\n"),
        // The fastrand `tests/smoke.rs` header: both lines together.
        format!("{WASM_ONLY}{REBIND}\n{WASM_ONLY}{CONFIGURE}\n"),
        "#[cfg(target_family = \"wasm\")]\nmacro_rules! shim { () => {}; }\n\n".to_string(),
    ] {
        assert_eq!(
            class_with(&header, METHOD_PIN, METHOD_DIFF, None)?,
            ExposureClass::WeaklyExposed,
            "a native host build does not expand this macro: {header:?}"
        );
    }
    Ok(())
}

#[test]
fn an_item_macro_a_native_host_may_expand_keeps_the_receiver_untyped() -> Result<(), String> {
    for header in [
        CONFIGURE.to_string(),
        format!("#[cfg(unix)]\n{CONFIGURE}\n"),
        format!("#[cfg(not(target_family = \"wasm\"))]\n{CONFIGURE}\n"),
        format!("#[cfg(feature = \"wasm\")]\n{CONFIGURE}\n"),
        // `include!` is refused by its text whatever gates it.
        "#[cfg(target_family = \"wasm\")]\ninclude!(\"generated.rs\");\n\n".to_string(),
        // A compiled-out macro beside a module that rebinds the crate name.
        format!("{WASM_ONLY}{CONFIGURE}mod chan {{ pub use ::chan::*; }}\n\n"),
    ] {
        assert_ne!(
            class_with(&header, METHOD_PIN, METHOD_DIFF, None)?,
            ExposureClass::Exposed,
            "the test file may hold items this scan does not read: {header:?}"
        );
    }
    assert_ne!(
        class_with(
            &format!("{WASM_ONLY}{CONFIGURE}\n"),
            METHOD_PIN,
            METHOD_DIFF,
            Some("[build]\ntarget = \"wasm32-unknown-unknown\"\n")
        )?,
        ExposureClass::Exposed,
        "a configured wasm target compiles the macro call"
    );
    Ok(())
}
