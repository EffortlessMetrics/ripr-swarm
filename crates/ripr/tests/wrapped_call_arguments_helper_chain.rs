//! A call whose argument list rustfmt wrapped over several lines still links
//! the helper chain above a free-function owner (#18009). A call fact carries
//! only its source line, so the wrapped spelling used to drop the call site
//! and the chain stopped at the owner. Each case writes a small crate, changes
//! the owner's boundary line, and reads the predicate finding through
//! `check_workspace` (the production path), pairing every wrapped spelling
//! with its one-line control and with shapes that must stay unlinked.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-wrapped-args-{}-{}",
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

const MANIFEST: &str = "[package]\nname = \"wrapped_args\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// The changed owner line is `qty + extra >= 10` (line 2).
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n fn over(qty: u32, extra: u32) -> bool {\n-    qty + extra > 10\n+    qty + extra >= 10\n }\n";
const OWNER: &str = "fn over(qty: u32, extra: u32) -> bool {\n    qty + extra >= 10\n}\n";

fn source(hops: &str, test_body: &str) -> String {
    format!(
        "{OWNER}{hops}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn subject() {{\n{test_body}\n    }}\n}}\n"
    )
}

/// The relation the `subject` test earns for the owner change.
fn relation(hops: &str, test_body: &str) -> Result<Option<String>, String> {
    let finding = predicate_finding(&source(hops, test_body))?;
    Ok(relation_of(&finding, "subject").map(str::to_string))
}

fn predicate_finding(source: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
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
        .find(|finding| finding["probe"]["family"] == "predicate")
        .cloned()
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

fn relation_of<'a>(finding: &'a Value, test: &str) -> Option<&'a str> {
    finding["related_tests"]
        .as_array()?
        .iter()
        .find(|related| related["name"] == test)
        .and_then(|related| related["relation_reason"].as_str())
}

const CALL_ONE_LINE: &str = "fn hop(qty: u32) -> bool {\n    over(qty, 2)\n}\n";
const CALL_WRAPPED: &str =
    "fn hop(qty: u32) -> bool {\n    over(\n        qty,\n        2,\n    )\n}\n";
const CALL_COMMENT_PAREN: &str = "fn hop(qty: u32) -> bool {\n    over(\n        qty, // see over(qty)\n        2, /* a, b) */\n    )\n}\n";
const TEST_HOP: &str = "        assert_eq!(hop(8), true);";

#[test]
fn wrapped_direct_call_links_like_the_one_line_spelling() -> Result<(), String> {
    for (label, hops) in [
        ("one-line", CALL_ONE_LINE),
        ("wrapped", CALL_WRAPPED),
        ("wrapped with comment parens", CALL_COMMENT_PAREN),
    ] {
        assert_eq!(
            relation(hops, TEST_HOP)?.as_deref(),
            Some("helper_owner_call"),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn wrapped_two_hop_chain_links() -> Result<(), String> {
    let hops = "fn mid(qty: u32) -> bool {\n    over(\n        qty,\n        2,\n    )\n}\nfn hop(qty: u32) -> bool {\n    mid(\n        qty,\n    )\n}\n";
    assert_eq!(
        relation(hops, TEST_HOP)?.as_deref(),
        Some("helper_owner_call")
    );
    Ok(())
}

#[test]
fn unclosed_wrapped_list_does_not_link() -> Result<(), String> {
    // The list never closes (the next item is not part of it), so it is not
    // a call site and the test only shares the owner's file.
    let hops = "fn hop(qty: u32) -> bool {\n    over(\n        qty,\n        2,\n}\n";
    let unclosed = relation(hops, TEST_HOP)?;
    assert_eq!(unclosed.as_deref(), Some("same_test_file"), "{unclosed:?}");
    Ok(())
}
