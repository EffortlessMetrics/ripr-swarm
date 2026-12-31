//! A code template saved as `.rs` (Askama, Tera) is never compiled, so it is
//! no doubt about which `assert_eq!` a test runs (#23142). A file that fails
//! to parse for another reason keeps that doubt.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TEMPLATE: &str = "{%- for f in ci.functions() %}\n#[no_mangle]\npub extern \"C\" fn {{ f.name() }}() {}\n{%- endfor %}\n";
const BROKEN: &str = "macro_rules! assert_eq { () => {} }\nfn a( {\n";
const LIFETIME: &str =
    "macro_rules! assert_eq { () => {} }\ntrait Owned: Send + 'static {}\nfn a( {\n";
const LIB: &str = "pub fn size(n: u32) -> u32 {\n    if n >= 5 {\n        1\n    } else {\n        0\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn at_limit() {\n        assert_eq!(size(5), 1);\n        assert_eq!(size(4), 0);\n    }\n}\n";
const DIFF: &str = "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn size(n: u32) -> u32 {\n-    if n > 5 {\n+    if n >= 5 {\n         1\n";

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-code-template-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let full = self.0.join(relative);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&full, content).map_err(|error| format!("write {relative}: {error}"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the edit in package `a`, and the finding's text, with `files`
/// beside it. Package `b` depends on `a`.
fn check(files: &[(&str, &str)]) -> Result<(String, String), String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n",
    )?;
    scratch.write(
        "a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )?;
    scratch.write(
        "b/Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\na = { path = \"../a\" }\n",
    )?;
    scratch.write("a/src/lib.rs", LIB)?;
    scratch.write("b/src/lib.rs", "pub fn b() {}\n")?;
    for (path, text) in files {
        scratch.write(path, text)?;
    }
    scratch.write("change.diff", DIFF)?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&output, &OutputFormat::Json)?;
    let report: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let finding = &report["findings"][0];
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("no class in {text}"))?;
    Ok((class.to_string(), finding.to_string()))
}

#[test]
fn a_code_template_does_not_cast_doubt_on_assert_eq() -> Result<(), String> {
    for (label, files) in [
        ("control", &[][..]),
        ("own-package", &[("a/src/templates/x.rs", TEMPLATE)]),
        ("dependent-package", &[("b/src/templates/x.rs", TEMPLATE)]),
        ("outside-src", &[("a/templates/x.rs", TEMPLATE)]),
    ] {
        let (class, text) = check(files)?;
        assert_eq!(class, "exposed", "{label}: {text}");
    }
    Ok(())
}

#[test]
fn a_file_that_is_no_template_keeps_the_doubt() -> Result<(), String> {
    for source in [BROKEN, LIFETIME] {
        let (class, text) = check(&[("a/src/templates/x.rs", source)])?;
        assert_ne!(class, "exposed", "{text}");
        assert!(
            text.contains("a/src/templates/x.rs did not parse cleanly"),
            "{text}"
        );
    }
    Ok(())
}
