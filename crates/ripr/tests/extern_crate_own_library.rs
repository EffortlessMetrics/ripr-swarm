//! `extern crate app;` in an integration test (#20440) binds the library
//! under the name it has anyway, so it does not lower the reading of a test
//! that calls it. A rename or a local module of that name still does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of `n > 8` to `n >= 8` when the one integration test's file holds
/// `support` and the test's body is `body`.
fn class_with(support: &str, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-extern-crate-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("{support}\n#[test]\nfn pins() {{\n    {body}\n}}\n");
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        (
            "src/lib.rs",
            "pub fn over(n: usize) -> bool {\n    n >= 8\n}\n",
        ),
        ("tests/pins.rs", test.as_str()),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn over(n: usize) -> bool {\n-    n > 8\n+    n >= 8\n }\n",
        ),
    ] {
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
    output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .map(|finding| finding.class.clone())
        .ok_or_else(|| "missing changed comparison probe".to_string())
}

#[test]
fn a_plain_extern_crate_keeps_the_reading() -> Result<(), String> {
    for (support, body) in [
        ("", "assert!(app::over(8));"),
        ("extern crate app;", "assert!(app::over(8));"),
        ("extern crate app;\nuse app::over;", "assert!(over(8));"),
    ] {
        assert_eq!(
            class_with(support, body)?,
            ExposureClass::Exposed,
            "{support} {body}"
        );
    }
    Ok(())
}

#[test]
fn a_rename_a_local_module_or_an_agreeing_input_earns_no_credit() -> Result<(), String> {
    for (support, body) in [
        ("extern crate other as app;", "assert!(app::over(8));"),
        (
            "extern crate other as app;\nuse app::over;",
            "assert!(over(8));",
        ),
        (
            "mod app { pub fn over(_: usize) -> bool { true } }",
            "assert!(app::over(8));",
        ),
        ("extern crate app;", "assert!(app::over(9));"),
    ] {
        assert_ne!(
            class_with(support, body)?,
            ExposureClass::Exposed,
            "{support} {body}"
        );
    }
    Ok(())
}
