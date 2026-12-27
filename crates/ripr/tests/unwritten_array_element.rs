//! #20189 item 1: `let p = [owner(100, 100), 7]; assert_eq!(p[1], 7);`
//! compares an array element the owner call did not fill. The test passes on
//! both versions of the owner and must not read `exposed`, like its tuple
//! twin `p.1`. Selecting the owner's own element keeps its credit.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-unwritten-array-element-{}-{}",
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

const LIB: &str = "pub fn owner(a: i32, t: i32) -> i32 {\n    if a >= t { a - 10 } else { a }\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn owner(a: i32, t: i32) -> i32 {\n-    if a > t { a - 10 } else { a }\n+    if a >= t { a - 10 } else { a }\n }\n";

fn predicate_class(body: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), LIB).map_err(|error| error.to_string())?;
    let test = format!("use demo::owner;\n\n#[test]\nfn t() {{\n    {body}\n}}\n");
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
fn an_array_element_the_owner_did_not_fill_is_not_exposed() -> Result<(), String> {
    for body in [
        "let p = [owner(100, 100), 7];\n    assert_eq!(p[1], 7);",
        "assert_eq!([owner(100, 100), 7][1], 7);",
        "let p = [7, owner(100, 100)];\n    assert_eq!(p[0], 7);",
    ] {
        let class = predicate_class(body)?;
        if class == "exposed" {
            return Err(format!(
                "{body}: the compared element never holds the owner's value; got {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn an_array_element_reads_like_its_tuple_twin() -> Result<(), String> {
    let array = predicate_class("let p = [owner(100, 100), 7];\n    assert_eq!(p[1], 7);")?;
    let tuple = predicate_class("let p = (owner(100, 100), 7);\n    assert_eq!(p.1, 7);")?;
    if array != tuple {
        return Err(format!(
            "the unwritten array element and tuple element must read alike: {array} vs {tuple}"
        ));
    }
    Ok(())
}

#[test]
fn the_owners_own_element_keeps_its_credit() -> Result<(), String> {
    // Control: element 0 holds the owner's value at the boundary.
    // History-sync join (#17712): the joined oracle-identity gate does not
    // resolve an indexed element, so both rows read weakly exposed here. Main
    // reads them exposed.
    for body in [
        "let p = [owner(100, 100), 7];\n    assert_eq!(p[0], 90);",
        "assert_eq!([7, owner(100, 100)][1], 90);",
    ] {
        let class = predicate_class(body)?;
        if class != "weakly_exposed" {
            return Err(format!("{body}: pinned under-credit; got {class}"));
        }
    }
    Ok(())
}
