//! `#[tokio::test]` runs the body only while `tokio` is the crate
//! (#23036). RIPR read that from the test's own file, so a derive, another
//! crate's macro or a glob import beside the tested code voided every async
//! test there, although no source of the workspace names anything else
//! `tokio`. The name is now settled over the whole workspace.
//!
//! Each case writes a small crate, changes the owner's boundary and reads
//! the finding through `check_workspace`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-settled-test-crates-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"settled\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
const LIB: &str = "pub mod feat;\npub mod helpers;\n";
const DIFF: &str = "diff --git a/src/feat.rs b/src/feat.rs\n--- a/src/feat.rs\n+++ b/src/feat.rs\n@@ -1,3 +1,3 @@\n pub fn over(qty: u32) -> bool {\n-    qty > 10\n+    qty >= 10\n }\n";

/// The class of the changed comparison. `beside` stands beside the owner,
/// `imports` in the test module, and `helpers` is another file.
fn class(attribute: &str, beside: &str, imports: &str, helpers: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    let keyword = if attribute.contains("tokio") {
        "async fn"
    } else {
        "fn"
    };
    let feat = format!(
        "pub fn over(qty: u32) -> bool {{\n    qty >= 10\n}}\n{beside}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{imports}\n    #[{attribute}]\n    {keyword} boundary() {{\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);\n    }}\n}}\n"
    );
    for (file, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", LIB),
        ("src/feat.rs", &feat),
        ("src/helpers.rs", helpers),
        ("src/pasted.inc", "pub mod tokio {}\n"),
        ("src/large.inc", &"// too long to be read\n".repeat(20_000)),
        ("change.diff", DIFF),
    ] {
        std::fs::write(scratch.0.join(file), text).map_err(|error| error.to_string())?;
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
        .into_iter()
        .flatten()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

const PLAIN_HELPERS: &str = "pub struct Client;\npub fn start() { tokio::spawn(async {}); }\n";

#[test]
fn what_stands_beside_the_test_does_not_void_it() -> Result<(), String> {
    for (beside, imports) in [
        ("", ""),
        ("#[derive(serde::Serialize)]\npub struct Order;", ""),
        (
            "use serde::Serialize;\n#[derive(Debug, Serialize)]\npub struct Order;",
            "",
        ),
        ("thread_local! { static A: u32 = 1; }", ""),
        ("#[tracing::instrument]\npub fn log() {}", ""),
        ("#[cfg_attr(docsrs, doc(cfg(x)))]\npub struct Order;", ""),
        ("use rayon::prelude::*;", ""),
        ("", "    use crate::helpers::*;"),
        ("", "    use std::collections::*;"),
    ] {
        assert_eq!(
            class("tokio::test", beside, imports, PLAIN_HELPERS)?,
            "exposed",
            "{beside}{imports}"
        );
    }
    Ok(())
}

#[test]
fn a_sync_test_under_another_test_crate_reads_the_same() -> Result<(), String> {
    for attribute in ["test_log::test", "serial_test::serial]\n    #[test"] {
        assert_eq!(
            class(
                attribute,
                "#[derive(serde::Serialize)]\npub struct Order;",
                "",
                PLAIN_HELPERS
            )?,
            "exposed",
            "{attribute}"
        );
    }
    Ok(())
}

/// Once some source of the workspace gives the name to something else, the
/// test's own file decides, as before.
#[test]
fn a_workspace_that_names_something_else_keeps_the_strict_reading() -> Result<(), String> {
    for helpers in [
        "pub mod tokio {}\n",
        "pub use fake as tokio;\n",
        "pub use crate::fake::tokio;\n",
        "macro_rules! make { () => { pub mod tokio {} } }\nmake!();\n",
        "macro_rules! make { ($name:ident) => { pub mod $name {} } }\nmake!(tokio);\n",
        "include!(\"pasted.inc\");\n",
        "include /* the same */ !(\"pasted.inc\");\n",
        "include!(\"large.inc\");\n",
    ] {
        for (beside, imports) in [
            ("", "    use crate::helpers::*;"),
            ("#[derive(serde::Serialize)]\npub struct Order;", ""),
        ] {
            assert_eq!(
                class("tokio::test", beside, imports, helpers)?,
                "static_unknown",
                "{helpers}{beside}{imports}"
            );
        }
        assert_eq!(
            class("tokio::test", "", "", helpers)?,
            "exposed",
            "{helpers}"
        );
    }
    Ok(())
}
