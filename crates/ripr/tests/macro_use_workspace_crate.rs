//! `#[macro_use] extern crate NAME;` of a package in the same repository keeps
//! the credit of the tests beside it, unless that package may hand over a macro
//! named like the assertion (#23184; RIPR-SPEC-0197).

use ripr::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The library of the package `driver`; line 4 holds the change.
const DRIVER: &str = "#[macro_use]
extern crate db_core;
pub fn rate(n: u32) -> u32 {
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

const OWN: &str = "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\n";

/// The class of `n > 5` to `n >= 5` in `driver`, which takes its macros from
/// `db-core`, whose root is `root` and whose module `ext` is `ext`.
fn class(dependency: &str, root: &str, ext: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-macro-use-workspace-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let driver = format!(
        "[package]\nname = 'driver'\nversion = '0.0.0'\nedition = '2021'\n[dependencies]\n{dependency}\n"
    );
    for (name, text) in [
        (
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['core', 'driver']\n",
        ),
        (
            "core/Cargo.toml",
            "[package]\nname = 'db-core'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        ("core/src/lib.rs", root),
        ("core/src/ext.rs", ext),
        ("driver/Cargo.toml", driver.as_str()),
        ("driver/src/lib.rs", DRIVER),
        (
            "change.diff",
            "diff --git a/driver/src/lib.rs b/driver/src/lib.rs\n--- a/driver/src/lib.rs\n+++ b/driver/src/lib.rs\n@@ -4 +4 @@\n-    if n > 5 { 1 } else { 0 }\n+    if n >= 5 { 1 } else { 0 }\n",
        ),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    json["findings"][0]["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class in {text}"))
}

const CORE: &str = "db-core = { path = '../core' }";
const ROOT: &str = "#[macro_use]\npub mod ext;\npub use ext::*;\n";
const EXT: &str = "#[macro_export]\nmacro_rules! emit { () => {} }\npub enum Kind { A }\n";

#[test]
fn macros_of_a_workspace_crate_leave_the_assertion_alone() -> Result<(), String> {
    assert_eq!(class(CORE, ROOT, EXT)?, "exposed");
    // What the other package's own tests import stays in that package.
    let tested =
        format!("{EXT}#[cfg(test)]\nmod tests {{\n    use pretty_assertions::assert_eq;\n}}\n");
    assert_eq!(class(CORE, ROOT, &tested)?, "exposed");
    Ok(())
}

#[test]
fn a_crate_that_may_hand_over_the_assertion_keeps_the_doubt() -> Result<(), String> {
    for (root, ext) in [
        (ROOT, OWN),
        ("pub mod ext;\npub use pretty_assertions::assert_eq;\n", EXT),
        ("pub mod ext;\npub use pretty_assertions::*;\n", EXT),
        ("pub mod ext;\ninclude!(\"made.rs\");\n", EXT),
        ("#[path = \"../../shared.rs\"]\npub mod ext;\n", EXT),
    ] {
        assert_ne!(class(CORE, root, ext)?, "exposed", "{root}{ext}");
    }
    // A crate of the same name that is not in this repository.
    assert_ne!(class("db-core = '1'", ROOT, EXT)?, "exposed");
    Ok(())
}
