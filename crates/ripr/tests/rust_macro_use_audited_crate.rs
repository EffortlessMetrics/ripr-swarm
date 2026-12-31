//! #21534 (async Rust set, static-web-server #870): `#[macro_use] extern
//! crate anyhow;` at the crate root made every assertion in the crate read as
//! possibly rebound, so no test in it was credited. A registry crate whose
//! exported macros were audited at the locked version exports no trusted
//! name, so its `#[macro_use]` no longer refuses. An unaudited version, a
//! path dependency, a renamed import and an attributed import keep the
//! refusal.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-macro-use-audit-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        // The guard owns only a directory this call created.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `a * b` changed to `a + b` on line 4; `total(2, 3)` is 6 on the old
/// version and 5 on the new, so the test tells them apart.
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,1 +4,1 @@\n-    a * b\n+    a + b\n";

fn source(import: &str) -> String {
    format!(
        "{import}\npub fn total(a: u32, b: u32) -> u32 {{\n    a + b\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn two_and_three_make_five() {{\n        assert_eq!(total(2, 3), 5);\n    }}\n}}\n"
    )
}

/// The finding on the changed line of a crate whose manifest declares
/// `dependency` and whose lock pins `locked` from the crates.io registry.
fn finding(import: &str, dependency: &str, locked: &[(&str, &str)]) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\n{dependency}\n"
    );
    let mut lock =
        String::from("version = 3\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n");
    for (name, version) in locked {
        lock.push_str(&format!(
            "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        ));
    }
    let source = source(import);
    // The import takes one line or two, so line 4 must still be the change.
    if source.lines().nth(3) != Some("    a + b") {
        return Err(format!("the changed line moved:\n{source}"));
    }
    for (relative, text) in [
        ("Cargo.toml", manifest.as_str()),
        ("Cargo.lock", lock.as_str()),
        ("change.diff", DIFF),
        ("src/lib.rs", source.as_str()),
    ] {
        std::fs::write(scratch.0.join(relative), text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["line"] == 4)
        .cloned()
        .ok_or_else(|| format!("no finding on line 4: {json}"))
}

fn class(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or_default()
}

fn names_macro_use(finding: &Value) -> bool {
    finding["evidence"].as_array().is_some_and(|evidence| {
        evidence
            .iter()
            .filter_map(Value::as_str)
            .any(|line| line.contains("`#[macro_use]") && line.contains("assert_eq!"))
    })
}

#[test]
fn an_audited_registry_crate_keeps_the_assertion_credited() -> Result<(), String> {
    for (import, dependency, locked) in [
        (
            "#[macro_use]\nextern crate anyhow;",
            "anyhow = \"1\"",
            ("anyhow", "1.0.105"),
        ),
        (
            "#[macro_use]\nextern crate log;",
            "log = \"0.4\"",
            ("log", "0.4.35"),
        ),
        (
            "#[macro_use]\nextern crate serde;",
            "serde = \"1\"",
            ("serde", "1.0.228"),
        ),
        (
            "#[macro_use]\nextern crate lazy_static;",
            "lazy_static = \"1\"",
            ("lazy_static", "1.5.0"),
        ),
        (
            "#[macro_use]\nextern crate doc_comment;",
            "doc-comment = \"0.3\"",
            ("doc-comment", "0.3.3"),
        ),
        (
            "#[macro_use]\nextern crate serde_derive;",
            "serde_derive = \"1\"",
            ("serde_derive", "1.0.228"),
        ),
        (
            "#[macro_use]\nextern crate thiserror;",
            "thiserror = \"1\"",
            ("thiserror", "1.0.69"),
        ),
        (
            "#[macro_use]\nextern crate thiserror;",
            "thiserror = \"2\"",
            ("thiserror", "2.0.20"),
        ),
        (
            "#[macro_use]\nextern crate tracing;",
            "tracing = \"0.1\"",
            ("tracing", "0.1.44"),
        ),
        (
            "#[macro_use]\nextern crate cfg_if;",
            "cfg-if = \"1\"",
            ("cfg-if", "1.0.4"),
        ),
        (
            "#[macro_use]\nextern crate bitflags;",
            "bitflags = \"1\"",
            ("bitflags", "1.3.2"),
        ),
        // Only some of its macros, still none of them trusted.
        (
            "#[macro_use(bail, ensure)]\nextern crate anyhow;",
            "anyhow = \"1\"",
            ("anyhow", "1.0.100"),
        ),
    ] {
        let finding = finding(import, dependency, &[locked])?;
        if class(&finding) != "exposed" || names_macro_use(&finding) {
            return Err(format!("`{import}` at {locked:?}: {finding}"));
        }
    }
    Ok(())
}

#[test]
fn an_unproven_macro_use_crate_keeps_the_refusal() -> Result<(), String> {
    for (import, dependency, locked) in [
        // A release nobody audited.
        (
            "#[macro_use]\nextern crate anyhow;",
            "anyhow = \"1\"",
            &[("anyhow", "1.0.99")][..],
        ),
        (
            "#[macro_use]\nextern crate thiserror;",
            "thiserror = \"2\"",
            &[("thiserror", "2.0.3")][..],
        ),
        // One of two locked majors was never read.
        (
            "#[macro_use]\nextern crate thiserror;",
            "thiserror = \"1\"",
            &[("thiserror", "1.0.69"), ("thiserror", "2.0.3")][..],
        ),
        // A version the manifest does not allow, though the lock names an
        // audited one.
        (
            "#[macro_use]\nextern crate anyhow;",
            "anyhow = \"=1.0.99\"",
            &[("anyhow", "1.0.105")][..],
        ),
        // A local crate under the same name may export its own `assert_eq!`.
        (
            "#[macro_use]\nextern crate anyhow;",
            "anyhow = { path = \"vendor/anyhow\" }",
            &[][..],
        ),
        // Another package behind the name.
        (
            "#[macro_use]\nextern crate anyhow;",
            "anyhow = { package = \"assert-shadow\", version = \"1\" }",
            &[("assert-shadow", "1.0.105")][..],
        ),
        // A crate with no audit row.
        (
            "#[macro_use]\nextern crate claims;",
            "claims = \"0.8\"",
            &[("claims", "0.8.0")][..],
        ),
        // A renamed or further attributed import keeps its refusal.
        (
            "#[macro_use]\nextern crate anyhow as errors;",
            "anyhow = \"1\"",
            &[("anyhow", "1.0.105")][..],
        ),
        (
            "#[macro_use] #[cfg(test)]\nextern crate anyhow;",
            "anyhow = \"1\"",
            &[("anyhow", "1.0.105")][..],
        ),
    ] {
        let finding = finding(import, dependency, locked)?;
        if class(&finding) == "exposed" || !names_macro_use(&finding) {
            return Err(format!("`{import}` with `{dependency}`: {finding}"));
        }
    }
    Ok(())
}

/// Large workspaces lock two majors of one crate side by side (#23214).
#[test]
fn two_locked_majors_that_were_both_read_keep_the_credit() -> Result<(), String> {
    let locked = [("thiserror", "1.0.69"), ("thiserror", "2.0.20")];
    for dependency in ["thiserror = \"1.0.69\"", "thiserror = \"2\""] {
        let finding = finding("#[macro_use]\nextern crate thiserror;", dependency, &locked)?;
        assert_eq!(class(&finding), "exposed", "{dependency}: {finding}");
    }
    Ok(())
}
