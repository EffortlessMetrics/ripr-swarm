//! A run that names its dependent files leaves the others unread, but counts
//! the macros they bring in. Those of a test crate stay in it, unless a file
//! may compile it into another crate (#23263; RIPR-SPEC-0197).

use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{path::PathBuf, process::Command};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LIBRARY: &str = "pub fn rate(n: u32) -> u32 {
    if n >= 5 { 1 } else { 0 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundary() {
        assert_eq!(rate(5), 1);
        assert_eq!(rate(4), 0);
    }
}
";
const DIFF: &str = "diff --git a/app/src/lib.rs b/app/src/lib.rs
--- a/app/src/lib.rs
+++ b/app/src/lib.rs
@@ -2 +2 @@
-    if n > 5 { 1 } else { 0 }
+    if n >= 5 { 1 } else { 0 }
";

/// The class of the change in `app`. `tool` and `util` depend on it: `tool` has
/// a test crate that imports foreign macros, `util` holds `attribute`.
fn class(attribute: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-named-test-crate-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let manifest = |name: &str, dependency: &str| {
        format!(
            "[package]\nname = '{name}'\nversion = '0.0.0'\nedition = '2021'\n[dependencies]\n{dependency}"
        )
    };
    let on_app = "app = { path = '../app' }\n";
    for (name, text) in [
        (
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['app', 'tool', 'util', 'lone']\n".to_string(),
        ),
        ("app/Cargo.toml", manifest("app", "")),
        ("app/src/lib.rs", LIBRARY.to_string()),
        ("tool/Cargo.toml", manifest("tool", on_app)),
        ("tool/src/lib.rs", "pub fn y() {}\n".to_string()),
        (
            "tool/tests/it.rs",
            "#[macro_use]\nextern crate other;\n\n#[test]\nfn t() {}\n".to_string(),
        ),
        ("util/Cargo.toml", manifest("util", on_app)),
        ("util/src/lib.rs", format!("{attribute}\npub mod z;\n")),
        ("util/src/z.rs", "pub fn w() {}\n".to_string()),
        ("lone/Cargo.toml", manifest("lone", "")),
        ("lone/src/lib.rs", "pub fn q() {}\n".to_string()),
        ("change.diff", DIFF.to_string()),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--json", "--root"])
        .arg(&scratch.0)
        .arg("--diff")
        .arg(scratch.0.join("change.diff"))
        .env("RIPR_DIFF_DEPENDENT_SCOPE", "named")
        .output()
        .map_err(|error| error.to_string())?;
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr)))?;
    json["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {json}"))
}

#[test]
fn an_attribute_that_loads_no_file_keeps_a_test_crate_to_itself() -> Result<(), String> {
    for attribute in ["", "#[cfg_attr(ci, serial)]"] {
        assert_eq!(class(attribute)?, "exposed", "{attribute}");
    }
    // This one may load `tool/tests/it.rs`, for all ripr reads of it.
    let computed = "#[cfg_attr(ci, path = concat!(\"it\", \".r\", \"s\"))]";
    assert_ne!(class(computed)?, "exposed");
    Ok(())
}
