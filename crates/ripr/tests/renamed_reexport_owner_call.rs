//! #20212: a test that calls the changed function through a renamed
//! re-export (`pub use price as cost;`) calls the function itself, so its
//! exact assertion counts like one on the original name. A `cost` that is
//! a different function earns no credit.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn price(q: u32, r: u32) -> u32 {\n-    q * r + 1\n+    q + r + 1\n }\n";

/// The class of the one finding on line 2 of `src/lib.rs`, given the rest
/// of the library after `price` and the body of `tests/y.rs`.
fn class(lib_rest: &str, y: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "ripr-renamed-reexport-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&path).map_err(|error| error.to_string())?;
    let scratch = Scratch(path);
    let root = &scratch.0;
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/lib.rs"),
        format!("pub fn price(q: u32, r: u32) -> u32 {{\n    q + r + 1\n}}\n{lib_rest}"),
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("tests/x.rs"),
        "use demo::price;\n\n#[test]\nfn a() {\n    assert_eq!(price(2, 2), 5);\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/y.rs"), y).map_err(|error| error.to_string())?;
    let diff_file = root.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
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
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(2))
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect();
    match classes.as_slice() {
        [class] => Ok(class.clone()),
        other => Err(format!(
            "premise: one finding on line 2, got {other:?}: {json}"
        )),
    }
}

const Y_COST: &str = "use demo::cost;\n\n#[test]\nfn z() {\n    assert_eq!(cost(3, 3), 7);\n}\n";

#[test]
fn a_call_through_a_renamed_reexport_reads_like_the_original_name() -> Result<(), String> {
    let direct = class(
        "pub use price as cost;\n",
        "use demo::price;\n\n#[test]\nfn z() {\n    assert_eq!(price(3, 3), 7);\n}\n",
    )?;
    if direct != "exposed" {
        return Err(format!(
            "premise: the original name reads exposed, got {direct}"
        ));
    }
    for lib_rest in [
        "pub use price as cost;\n",
        "pub use self::price as cost;\n",
        "pub use crate::price as cost;\n",
        "pub use crate::{price as cost};\n",
    ] {
        let renamed = class(lib_rest, Y_COST)?;
        if renamed != direct {
            return Err(format!("{lib_rest}: expected {direct}, got {renamed}"));
        }
    }
    Ok(())
}

#[test]
fn a_cost_the_reexport_does_not_provably_bind_earns_no_credit() -> Result<(), String> {
    for lib_rest in [
        // A different function of that name.
        "pub fn cost(q: u32, r: u32) -> u32 {\n    q * r - 2\n}\n",
        // A re-export that may be compiled out.
        "#[cfg(test)]\npub use price as cost;\npub fn cost(q: u32, r: u32) -> u32 {\n    q * r - 2\n}\n",
    ] {
        let class = class(lib_rest, Y_COST)?;
        if class == "exposed" {
            return Err(format!(
                "{lib_rest}: `cost` is not provably `price`; got {class}"
            ));
        }
    }
    Ok(())
}
