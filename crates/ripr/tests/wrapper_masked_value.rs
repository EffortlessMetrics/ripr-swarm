//! #20202: a test that calls the changed function through a wrapper that
//! only forwards it (`fn checkout(p: u32) -> u32 { discount(p) }`) and then
//! masks the result (`checkout(100).min(1)`) passes on both versions. It now
//! reads like the same mask on a direct call, `weakly_exposed`, instead of
//! `exposed`. Assertions that do see the change keep `exposed`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-wrapper-masked-value-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        std::fs::create_dir(path.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir(path.join("tests")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const LIB: &str = "pub fn discount(price: u32) -> u32 {\n    if price >= 100 { price - 10 } else { price }\n}\npub fn checkout(price: u32) -> u32 {\n    discount(price)\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn discount(price: u32) -> u32 {\n-    if price > 100 { price - 10 } else { price }\n+    if price >= 100 { price - 10 } else { price }\n }\n";

fn predicate_class(body: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    let test = format!("use demo::{{checkout, discount}};\n\n#[test]\nfn t() {{\n    {body}\n}}\n");
    std::fs::write(scratch.0.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let classes: Vec<String> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| {
            finding["probe"]["family"] == "predicate"
                && finding["probe"]["line"].as_u64() == Some(2)
        })
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect();
    match classes.as_slice() {
        [class] => Ok(class.clone()),
        other => Err(format!(
            "premise: one predicate finding on line 2, got {other:?}: {json}"
        )),
    }
}

#[test]
fn a_masked_value_through_a_forwarding_wrapper_is_not_exposed() -> Result<(), String> {
    for body in [
        "assert_eq!(checkout(100).min(1), 1);",
        "assert_eq!(1, checkout(100).min(1));",
        "assert_eq!(checkout(100) * 0, 0);",
        "assert_eq!(checkout(100) / 1000, 0);",
        "assert_eq!(u32::min(checkout(100), 1), 1);",
    ] {
        let class = predicate_class(body)?;
        if class == "exposed" {
            return Err(format!("{body}: passes on both versions; got {class}"));
        }
    }
    Ok(())
}

#[test]
fn a_masked_wrapper_value_reads_like_the_masked_direct_call() -> Result<(), String> {
    let wrapper = predicate_class("assert_eq!(checkout(100).min(1), 1);")?;
    let direct = predicate_class("assert_eq!(discount(100).min(1), 1);")?;
    if wrapper != direct {
        return Err(format!(
            "the forwarding wrapper and the direct call must read alike: {wrapper} vs {direct}"
        ));
    }
    Ok(())
}

#[test]
fn a_wrapper_assertion_that_sees_the_change_keeps_its_credit() -> Result<(), String> {
    // Each fails on the old version.
    for body in [
        "assert_eq!(checkout(100), 90);",
        "assert_eq!(checkout(100) + 1, 91);",
        "assert_eq!(checkout(100) as u8, 90);",
        "assert_eq!(checkout(100).min(95), 90);",
        "assert_eq!(checkout(100).clamp(1, 95), 90);",
    ] {
        let class = predicate_class(body)?;
        if class != "exposed" {
            return Err(format!(
                "{body}: the boundary value pins the change; got {class}"
            ));
        }
    }
    Ok(())
}
