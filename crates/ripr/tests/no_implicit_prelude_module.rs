//! `no_implicit_prelude` takes the standard macros from the module that carries
//! it and the modules below, and from no other test of the crate (#23308;
//! RIPR-SPEC-0197). PyO3 has it in one test module of its library.

use ripr::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `src/rate.rs`, whose line 2 changed.
const RATE: &str = "pub fn rate(n: u32) -> u32 {
    if n >= 5 { 1 } else { 0 }
}
";

/// A test of `rate` that brings nothing in by a glob.
const TEST: &str = "#[test]
fn boundary() {
    assert_eq!(crate::rate::rate(5), 1);
    assert_eq!(crate::rate::rate(4), 0);
}
";

/// The class of `n > 5` to `n >= 5` in a library of `files`.
fn class(files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-no-implicit-prelude-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let shared = [
        (
            "Cargo.toml",
            "[package]\nname = 'app'\nversion = '0.0.0'\nedition = '2021'\n",
        ),
        ("src/rate.rs", RATE),
        (
            "change.diff",
            "diff --git a/src/rate.rs b/src/rate.rs\n--- a/src/rate.rs\n+++ b/src/rate.rs\n@@ -2 +2 @@\n-    if n > 5 { 1 } else { 0 }\n+    if n >= 5 { 1 } else { 0 }\n",
        ),
    ];
    for (name, text) in shared.iter().chain(files) {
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

const LIBRARY: &str = "pub mod rate;\n#[cfg(test)]\nmod hygiene;\n#[cfg(test)]\nmod tests;\n";
const BARE: &str = "#![no_implicit_prelude]\n";

#[test]
fn a_test_outside_the_module_keeps_its_credit() -> Result<(), String> {
    for hygiene in [
        "",
        BARE,
        "#[no_implicit_prelude]\nmod inner {}\n",
        "#![no_implicit_prelude]\nmod below;\n",
    ] {
        let files = [
            ("src/lib.rs", LIBRARY),
            ("src/tests.rs", TEST),
            ("src/hygiene/mod.rs", hygiene),
            ("src/hygiene/below.rs", "fn quiet() {}\n"),
        ];
        assert_eq!(class(&files)?, "exposed", "{hygiene}");
    }
    Ok(())
}

#[test]
fn a_test_in_the_module_or_below_it_does_not() -> Result<(), String> {
    let own = format!("{BARE}{TEST}");
    let above = format!("{BARE}mod below;\n");
    let two_above = format!("{BARE}mod middle;\n");
    let root = format!("{BARE}{LIBRARY}");
    for files in [
        vec![("src/hygiene/mod.rs", own.as_str())],
        vec![
            ("src/hygiene/mod.rs", above.as_str()),
            ("src/hygiene/below.rs", TEST),
        ],
        vec![
            ("src/hygiene/mod.rs", two_above.as_str()),
            ("src/hygiene/middle.rs", "mod below;\n"),
            ("src/hygiene/middle/below.rs", TEST),
        ],
        vec![
            ("src/lib.rs", root.as_str()),
            ("src/hygiene/mod.rs", ""),
            ("src/tests.rs", TEST),
        ],
    ] {
        let mut all = vec![("src/lib.rs", LIBRARY), ("src/tests.rs", "")];
        all.extend(files.clone());
        assert_ne!(class(&all)?, "exposed", "{files:?}");
        // Premise: the same files without the attribute credit the test.
        let plain: Vec<(&str, String)> = all
            .iter()
            .map(|(name, text)| (*name, text.replace(BARE, "")))
            .collect();
        let plain: Vec<(&str, &str)> = plain
            .iter()
            .map(|(name, text)| (*name, text.as_str()))
            .collect();
        assert_eq!(class(&plain)?, "exposed", "{files:?}");
    }
    Ok(())
}
