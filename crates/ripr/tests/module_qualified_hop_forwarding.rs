//! A public wrapper whose whole tail is a module-qualified call of the
//! changed helper (`pub fn is_big(v: u32) -> bool { eval::big(v) }`) forwards
//! the helper's result exactly like the bare spelling `big(v)` (#5330). The
//! module-qualified hop (#8999) already proved the callee's identity; before
//! #5330 it carried reach only, so an integration test pinning the wrapper's
//! return read `propagation_unknown` for the qualified spelling and `exposed`
//! for the bare one.
//!
//! Each case writes a small package whose integration test under `tests/`
//! calls only the public wrapper, changes the helper's boundary line, and
//! reads every finding through `check_workspace`. Each refusal differs from a
//! positive by one stated thing in the wrapper's tail.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir();
        // The workspace redirects the temp directory into `target/`, which a
        // fresh worktree may not hold yet.
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let path = root.join(format!(
            "ripr-module-qualified-forwarding-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Exclusive creation: a colliding directory is never reused or deleted.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, content).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "[package]\nname = \"qual_forward\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const EVAL: &str = "pub(crate) fn big(v: u32) -> bool {\n    10 <= v\n}\n";

/// The diff changing the helper's `v >= 10` body line in `src/eval.rs`.
const DIFF: &str = "diff --git a/src/eval.rs b/src/eval.rs\n--- a/src/eval.rs\n+++ b/src/eval.rs\n@@ -1,3 +1,3 @@\n pub(crate) fn big(v: u32) -> bool {\n-    v >= 10\n+    10 <= v\n }\n";

/// Exact assertions on both sides of the boundary, through the wrapper only.
const TEST: &str = "#[test]\nfn big_boundary() {\n    assert_eq!(qual_forward::is_big(10), true);\n    assert_eq!(qual_forward::is_big(9), false);\n}\n";

/// Every finding's class on the changed line, sorted, for a package whose
/// `src/lib.rs` declares `mod eval;`, then `prelude`, then `pub fn is_big`
/// with `tail`.
fn classes_with(prelude: &str, tail: &str) -> Result<Vec<String>, String> {
    let scratch = Scratch::create()?;
    scratch.write("Cargo.toml", MANIFEST)?;
    scratch.write(
        "src/lib.rs",
        &format!("mod eval;\n{prelude}\npub fn is_big(v: u32) -> bool {{\n    {tail}\n}}\n"),
    )?;
    scratch.write("src/eval.rs", EVAL)?;
    scratch.write("tests/api.rs", TEST)?;
    scratch.write("change.diff", DIFF)?;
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
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let mut classes = Vec::new();
    for finding in findings {
        if finding["probe"]["expression"].as_str() == Some("10 <= v") {
            classes.push(
                finding["classification"]
                    .as_str()
                    .ok_or("missing classification")?
                    .to_string(),
            );
        }
    }
    classes.sort();
    Ok(classes)
}

fn classes(tail: &str) -> Result<Vec<String>, String> {
    classes_with("", tail)
}

#[test]
fn bare_tail_call_is_the_baseline() -> Result<(), String> {
    // The bare spelling needs an import; it is the shape the qualified one
    // must now match.
    let classes = classes_with("use eval::big;\n", "big(v)")?;
    assert_eq!(classes, ["exposed", "exposed"], "bare tail");
    Ok(())
}

#[test]
fn module_qualified_tail_call_forwards_the_result() -> Result<(), String> {
    for tail in ["eval::big(v)", "crate::eval::big(v)", "self::eval::big(v)"] {
        let classes = classes(tail)?;
        assert_eq!(classes, ["exposed", "exposed"], "{tail}");
    }
    Ok(())
}

#[test]
fn reshaped_or_wrapped_qualified_tail_is_not_credited() -> Result<(), String> {
    // Each tail contains the one qualified call but is not exactly it, so the
    // hop keeps reach without forwarding.
    for tail in [
        "!eval::big(v)",
        "eval::big(v) || v > 5",
        "eval::big(v) && v != 3",
        "Some(eval::big(v)).unwrap_or(false)",
    ] {
        let classes = classes(tail)?;
        assert!(
            classes.iter().all(|class| class != "exposed"),
            "{tail}: {classes:?}"
        );
        assert!(
            !classes.is_empty(),
            "{tail}: no finding on the changed line"
        );
    }
    Ok(())
}

#[test]
fn qualifier_naming_another_module_relates_nothing() -> Result<(), String> {
    // `other::big` names a function of the same name in another module, so
    // `big` is no longer unique and no qualified hop binds at all.
    let classes = classes(
        "other::big(v)\n}\nmod other {\n    pub(crate) fn big(v: u32) -> bool { v > 100 }",
    )?;
    assert!(
        classes.iter().all(|class| class != "exposed"),
        "{classes:?}"
    );
    Ok(())
}
