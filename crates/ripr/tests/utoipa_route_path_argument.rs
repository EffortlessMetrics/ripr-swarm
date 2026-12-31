//! A `path = ".."` argument of an attribute other than `path` moves no module,
//! so it takes no test's credit away (#23145). A real `#[path]` still does.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "mod routes;\n\npub fn size(n: u32) -> u32 {\n    if n >= 5 {\n        1\n    } else {\n        0\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn at_limit() {\n        assert_eq!(size(5), 1);\n        assert_eq!(size(4), 0);\n    }\n}\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,3 +3,3 @@\n pub fn size(n: u32) -> u32 {\n-    if n > 5 {\n+    if n >= 5 {\n         1\n";

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-path-argument-{}-{}",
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

/// The class of the edit when `src/routes.rs` holds `routes`.
fn class_with(routes: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    scratch.write(
        "Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )?;
    scratch.write("src/lib.rs", LIB)?;
    scratch.write("src/routes.rs", routes)?;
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
    report["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {text}"))
}

#[test]
fn a_path_argument_of_another_attribute_keeps_the_credit() -> Result<(), String> {
    for routes in [
        "fn pets() {}\n",
        "#[utoipa::path(get, path = \"/pets\")]\nfn pets() {}\n",
        "#[derive(Template)]\n#[template(path = \"x.html\")]\nstruct Page;\n",
        "#[cfg_attr(feature = \"docs\", utoipa::path(get, path = \"/pets\"))]\nfn pets() {}\n",
    ] {
        assert_eq!(class_with(routes)?, "exposed", "{routes}");
    }
    Ok(())
}

#[test]
fn a_path_attribute_still_takes_it() -> Result<(), String> {
    for routes in [
        "#[path = \"moved.rs\"]\nmod pets;\n",
        "#[cfg_attr(unix, path = \"moved.rs\")]\nmod pets;\n",
        "#[r#cfg_attr(unix, path = \"moved.rs\")]\nmod pets;\n",
        "#[path/* c */= \"moved.rs\"]\nmod pets;\n",
        "#[cfg_attr(not(feature = \"a]\"), path = \"moved.rs\")]\nmod pets;\n",
    ] {
        assert_ne!(class_with(routes)?, "exposed", "{routes}");
    }
    Ok(())
}
