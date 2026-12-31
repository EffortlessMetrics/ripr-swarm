//! A macro call in one crate's `tests/<name>/main.rs` stays in that test
//! crate, so another crate's unit test keeps its credit (#22636;
//! RIPR-SPEC-0005).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIBRARY: &str = "pub fn count(n: &[u32]) -> usize {\n    let n = n.len();\n    n + 2\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn counts() {\n        let values = vec![7];\n        assert_eq!(count(&values), 3);\n    }\n}\n";
const CALL: &str = "#[test]\nfn q() {\n    insta::with_settings!({ filters => vec![(1, 2)] }, { let _x = 1; });\n}\n";
const DEPENDENT: &str = "[package]\nname = 'b'\nversion = '0.0.0'\nedition = '2021'\n[dependencies]\na = { path = '../a' }\n[dev-dependencies]\ninsta = '1'\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `n + 2` in `a`, with `b_manifest` and `b_files`
/// making up the dependent crate `b`.
fn class(b_manifest: &str, b_files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-main-rs-test-target-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let shared = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['a', 'b']\nresolver = '2'\n",
        ),
        (
            "a/Cargo.toml",
            "[package]\nname = 'a'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        ("a/src/lib.rs", LIBRARY),
        ("b/Cargo.toml", b_manifest),
        ("b/src/lib.rs", "pub fn g() {}\n"),
        (
            "change.diff",
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -3 +3 @@\n-    n + 1\n+    n + 2\n",
        ),
    ];
    for (name, source) in shared.iter().chain(b_files) {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, source).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    match json["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
        _ => Err(format!("expected one finding: {json}")),
    }
}

#[test]
fn a_directory_style_test_target_keeps_its_macros_to_itself() -> Result<(), String> {
    for (label, files) in [
        ("root file", vec![("b/tests/q/main.rs", CALL)]),
        (
            "module of the target",
            vec![("b/tests/q/main.rs", "mod m;\n"), ("b/tests/q/m.rs", CALL)],
        ),
        ("flat twin", vec![("b/tests/q.rs", CALL)]),
    ] {
        assert_eq!(class(DEPENDENT, &files)?, "exposed", "{label}");
    }
    Ok(())
}

#[test]
fn a_macro_call_of_another_crate_keeps_to_itself_whatever_target_holds_it() -> Result<(), String> {
    let files = [("b/tests/q/main.rs", CALL)];
    let undiscovered = DEPENDENT.replace("edition", "autotests = false\nedition");
    // `vec` in the call cannot become the `vec!` of crate `a`, even where the
    // file is no test target (#23459).
    assert_eq!(class(&undiscovered, &files)?, "exposed", "discovery off");
    let library = format!("{DEPENDENT}[lib]\npath = 'tests/q/main.rs'\n");
    assert_eq!(class(&library, &files)?, "exposed", "used as a library");
    Ok(())
}
