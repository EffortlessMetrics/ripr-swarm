//! A crate that puts `#[macro_use] extern crate ..;` inside a wrapper macro
//! (as gitoxide does) binds macros in that crate only, so the tests
//! of the other workspace members keep credit for their assertions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const DIFF: &str = "diff --git a/b/src/lib.rs b/b/src/lib.rs
index 1111111..2222222 100644
--- a/b/src/lib.rs
+++ b/b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn fee(total: u32) -> u32 {
-    total + 4
+    total + 5
 }
";

/// The class of `b`'s changed line, beside a member `a` that depends on `b`
/// and wraps `item` in its own macro.
fn class(name: &str, item: &str) -> Result<ExposureClass, String> {
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-macro-use-crate-{name}-{}",
        std::process::id()
    )));
    let wrapper = "macro_rules! wrap {\n    ($($item:item)*) => { $($item)* }\n}\n";
    for (path, text) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n".to_string(),
        ),
        (
            "a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nb = { path = \"../b\" }\ndoc-comment = \"0.3\"\n"
                .to_string(),
        ),
        ("a/src/lib.rs", format!("{wrapper}\nwrap! {{\n    {item}\n}}\n")),
        ("a/src/client.rs", "pub fn get() -> u32 { 1 }\n".to_string()),
        (
            "b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".to_string(),
        ),
        (
            "b/src/lib.rs",
            "pub fn fee(total: u32) -> u32 {\n    total + 5\n}\n".to_string(),
        ),
        (
            "b/tests/fee.rs",
            "use b::fee;\n\n#[test]\nfn adds_the_fee() {\n    assert_eq!(fee(10), 15);\n}\n"
                .to_string(),
        ),
        ("diff.patch", DIFF.to_string()),
    ] {
        let path = repo.0.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| format!("{path:?}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding] => Ok(finding.class.clone()),
        findings => Err(format!("one finding expected, got {}", findings.len())),
    }
}

#[test]
fn a_wrapped_extern_crate_leaves_other_members_credited() -> Result<(), String> {
    assert_eq!(
        class("module-only", "pub mod client;")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class(
            "extern-crate",
            "#[cfg(test)]\n    #[macro_use]\n    extern crate doc_comment;\n\n    pub mod client;"
        )?,
        ExposureClass::Exposed
    );
    // A module's macros may be exported, so this one still reaches `b`.
    assert_ne!(
        class("module", "#[macro_use]\n    pub mod client;")?,
        ExposureClass::Exposed
    );
    Ok(())
}
