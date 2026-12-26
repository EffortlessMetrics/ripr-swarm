//! Work-counter regression for the non-Rust diff path (#10338).
use crate::app::{CheckInput, Mode, check_workspace_with_config};
use crate::config::RiprConfig;
use crate::domain::LanguageId;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

const RUST_SOURCE: &str = "pub fn work_counter_fixture_10338(value: u32) -> u32 { value + 1 }\n";
static PARSES: AtomicUsize = AtomicUsize::new(0);

// Indexing and classification can parse on different workers. Count only this
// fixture's exact source so unrelated tests can run concurrently.
pub(super) fn record_parse(source: &str) {
    if source == RUST_SOURCE {
        PARSES.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn python_only_diff_skips_rust_fixture_parse() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    fs::write(root.join("src/lib.rs"), RUST_SOURCE)?;
    fs::write(root.join("src/other.rs"), "pub fn other() {}\n")?;
    fs::write(
        root.join("tools.py"),
        "def bump(value):\n    return value + 1\n",
    )?;

    let diff = root.join("change.diff");
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Rust, LanguageId::Python];
    let check = |patch: &str| {
        fs::write(&diff, patch).map_err(|error| error.to_string())?;
        check_workspace_with_config(
            CheckInput {
                root: root.to_owned(),
                diff_file: Some(diff.clone()),
                mode: Mode::Draft,
                ..CheckInput::default()
            },
            &config,
        )
    };

    let python = check(
        "diff --git a/tools.py b/tools.py\n--- a/tools.py\n+++ b/tools.py\n@@ -2 +2 @@\n-    return value\n+    return value + 1\n",
    )?;
    assert!(
        python
            .findings
            .iter()
            .any(|finding| finding.language == Some(LanguageId::Python))
    );
    assert_eq!(
        PARSES.load(Ordering::Relaxed),
        0,
        "Python-only check parsed src/lib.rs"
    );

    let rust = check(&format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn work_counter_fixture_10338(value: u32) -> u32 {{ value }}\n+{RUST_SOURCE}"
    ))?;
    assert_eq!(rust.summary.changed_rust_files, 1);
    assert!(
        PARSES.load(Ordering::Relaxed) > 0,
        "Rust edit did not parse the observed source"
    );
    Ok(())
}
