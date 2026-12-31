//! A Cargo alias or build profile that names a crate, or a vendored registry,
//! replaces no package of the workspace, so the tests of that crate keep their
//! credit (#23652).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub struct Cap {\n    limit: u32,\n}\n\nimpl Cap {\n    pub fn new(limit: u32) -> Self {\n        Self { limit }\n    }\n\n    pub fn over(&self, n: u32) -> bool {\n        n >= self.limit\n    }\n}\n";
const TEST: &str = "use xtask::Cap;\n\n#[test]\nfn over_is_strict() {\n    let cap = Cap::new(5);\n    assert!(!cap.over(5));\n    assert!(cap.over(6));\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether every finding of the edit from `n > self.limit` to
/// `n >= self.limit` reads `exposed` with `config` as `.cargo/config.toml`.
fn exposed(config: &str) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-cargo-alias-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    for (name, text) in [
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/xtask\"]\n"),
        (".cargo/config.toml", config),
        (
            "crates/xtask/Cargo.toml",
            "[package]\nname = \"xtask\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("crates/xtask/src/lib.rs", OWNER),
        ("crates/xtask/tests/cap.rs", TEST),
        (
            "change.diff",
            "--- a/crates/xtask/src/lib.rs\n+++ b/crates/xtask/src/lib.rs\n@@ -11 +11 @@\n-        n > self.limit\n+        n >= self.limit\n",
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
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let findings = json["findings"]
        .as_array()
        .filter(|findings| !findings.is_empty())
        .ok_or_else(|| format!("no findings in {text}"))?;
    Ok(findings
        .iter()
        .all(|finding| finding["classification"] == "exposed"))
}

#[test]
fn a_table_that_replaces_no_package_leaves_the_credit() -> Result<(), String> {
    let mut lost = Vec::new();
    for config in [
        "",
        "[alias]\nxtask = \"run --package xtask --\"\n",
        "[alias]\nxtask = [\"run\", \"--package\", \"xtask\", \"--\"]\n[build]\njobs = 2\n",
        "[profile.dev.package.xtask]\nopt-level = 3\n",
        "# cargo xtask builds the docs\n[net]\noffline = true\n",
        "[build]\nrustflags = [\"--cfg\", \"xtask_unstable\"]\n",
        "[source.crates-io]\nreplace-with = \"vendored\"\n[source.vendored]\ndirectory = \"vendor\"\n",
    ] {
        if !exposed(config)? {
            lost.push(config);
        }
    }
    assert_eq!(lost, Vec::<&str>::new());
    Ok(())
}

#[test]
fn a_configuration_that_may_replace_the_crate_gives_no_credit() -> Result<(), String> {
    let mut credited = Vec::new();
    for config in [
        "paths = [\"vendor/x\"]\n[alias]\nxtask = \"run\"\n",
        "include = \"other.toml\"\n",
        "[patch.crates-io]\nother = { path = \"other\" }\n",
        "[build]\nrustflags = [\"--extern\", \"xtask=other.rlib\"]\n",
        "[alias\nxtask = \"run\"\n",
    ] {
        if exposed(config)? {
            credited.push(config);
        }
    }
    assert_eq!(credited, Vec::<&str>::new());
    Ok(())
}
