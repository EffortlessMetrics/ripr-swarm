//! An `include!` of generated code may define a macro of its own, but it hides
//! no other binding of `assert_eq!` in the file that holds it (#23157).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "pub fn size(n: u32) -> u32 {\n    if n >= 5 {\n        1\n    } else {\n        0\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn at_limit() {\n        assert_eq!(size(5), 1);\n        assert_eq!(size(4), 0);\n    }\n}\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -OFF,3 +OFF,3 @@\n pub fn size(n: u32) -> u32 {\n-    if n > 5 {\n+    if n >= 5 {\n         1\n";

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-include-macro-{}-{}",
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

/// The computed include a build script's output is read through.
const INCLUDE: &str = "mod g {\n    include!(concat!(env!(\"OUT_DIR\"), \"/g.rs\"));\n}\n";

/// The class of the edit when `src/lib.rs` starts with `prefix`.
fn class_after(prefix: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nother = \"1\"\n",
    )?;
    scratch.write("src/lib.rs", &format!("{prefix}{LIB}"))?;
    let line = prefix.lines().count() + 1;
    scratch.write("change.diff", &DIFF.replace("OFF", &line.to_string()))?;
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&output, &OutputFormat::Json)?;
    let report: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    report["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {text}"))
}

#[test]
fn an_include_does_not_hide_another_binding_of_the_assertion() -> Result<(), String> {
    for binding in [
        "macro_rules! assert_eq {\n    ($a:expr, $b:expr) => {};\n}\n",
        "use other::assert_eq;\n",
        "#[macro_use]\nextern crate other;\n",
    ] {
        assert_ne!(class_after(binding)?, "exposed", "{binding}");
        for prefix in [
            format!("{binding}{INCLUDE}"),
            format!("{INCLUDE}{binding}"),
            format!("{binding}include!(concat!(env!(\"OUT_DIR\"), \"/g.rs\"));\n"),
        ] {
            assert_ne!(class_after(&prefix)?, "exposed", "{prefix}");
        }
    }
    Ok(())
}

#[test]
fn an_include_alone_keeps_the_credit() -> Result<(), String> {
    for prefix in ["", INCLUDE] {
        assert_eq!(class_after(prefix)?, "exposed", "{prefix}");
    }
    Ok(())
}
