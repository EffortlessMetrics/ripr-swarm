//! A file beside the packages of a `members = ["crates/*"]` glob is no
//! package, so it costs no other package its place (#23284; RIPR-SPEC-0197).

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
const DIFF: &str = "diff --git a/crates/app/src/lib.rs b/crates/app/src/lib.rs
--- a/crates/app/src/lib.rs
+++ b/crates/app/src/lib.rs
@@ -2 +2 @@
-    if n > 5 { 1 } else { 0 }
+    if n >= 5 { 1 } else { 0 }
diff --git a/crates/tool/src/lib.rs b/crates/tool/src/lib.rs
--- a/crates/tool/src/lib.rs
+++ b/crates/tool/src/lib.rs
@@ -2 +2 @@
-pub fn y() -> u32 { 1 }
+pub fn y() -> u32 { 2 }
";

/// The class of the change in `app`, whose workspace has a `tool` with an
/// `assert_eq!` of its own and `beside` in the globbed directory.
fn class(beside: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-member-glob-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let manifest =
        |name: &str| format!("[package]\nname = '{name}'\nversion = '0.0.0'\nedition = '2021'\n");
    for (name, text) in [
        (
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['crates/*']\n".to_string(),
        ),
        ("crates/app/Cargo.toml", manifest("app")),
        ("crates/app/src/lib.rs", LIBRARY.to_string()),
        ("crates/tool/Cargo.toml", manifest("tool")),
        (
            "crates/tool/src/lib.rs",
            "mod fmt;\npub fn y() -> u32 { 2 }\n".to_string(),
        ),
        (
            "crates/tool/src/fmt.rs",
            "#![macro_use]\nmacro_rules! assert_eq { ($($t:tt)*) => {}; }\n".to_string(),
        ),
        (beside, manifest("beside")),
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
        .output()
        .map_err(|error| error.to_string())?;
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr)))?;
    json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|finding| {
            finding["probe"]["file"]
                .as_str()
                .is_some_and(|file| file.contains("app"))
        })
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {json}"))
}

#[test]
fn a_file_the_member_glob_matches_is_no_package() -> Result<(), String> {
    assert_eq!(class("crates/README.md")?, "exposed");
    // A package whose sources ripr cannot find may compile any file.
    assert_ne!(class("crates/beside/Cargo.toml")?, "exposed");
    Ok(())
}
