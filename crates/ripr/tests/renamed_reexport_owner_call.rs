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

const PRICE: &str = "pub fn price(q: u32, r: u32) -> u32 {\n    q + r + 1\n}\n";

/// The class of the one finding on line 2 of `src/lib.rs`, given the rest
/// of the library after `price` and the body of `tests/y.rs`.
fn class(lib_rest: &str, y: &str) -> Result<String, String> {
    finding(lib_rest, y).map(|(class, _)| class)
}

/// The class of that finding and the names of its related tests.
fn finding(lib_rest: &str, y: &str) -> Result<(String, Vec<String>), String> {
    finding_in(
        &format!("{PRICE}{lib_rest}"),
        DIFF,
        &[
            (
                "x.rs",
                "use demo::price;\n\n#[test]\nfn a() {\n    assert_eq!(price(2, 2), 5);\n}\n",
            ),
            ("y.rs", y),
        ],
    )
}

/// The class and related tests of the one finding on line 2 of `lib`.
fn finding_in(
    lib: &str,
    diff: &str,
    tests: &[(&str, &str)],
) -> Result<(String, Vec<String>), String> {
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
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    for (name, text) in tests {
        std::fs::write(root.join("tests").join(name), text).map_err(|error| error.to_string())?;
    }
    let diff_file = root.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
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
    let findings: Vec<(String, Vec<String>)> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(2))
        .filter_map(|finding| {
            let class = finding["classification"].as_str()?.to_string();
            let related = finding["related_tests"]
                .as_array()?
                .iter()
                .filter_map(|test| test["name"].as_str().map(str::to_string))
                .collect();
            Some((class, related))
        })
        .collect();
    match findings.as_slice() {
        [found] => Ok(found.clone()),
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
        // A group under another module renames that module's `price`.
        "pub use other::{price as cost};\npub mod other {\n    pub fn price(q: u32, r: u32) -> u32 {\n        q * r - 2\n    }\n}\n",
    ] {
        // `tests/x.rs` alone may read `exposed` once `price` has a namesake
        // elsewhere, so check that `z`, which calls `cost`, is not related.
        let (class, related) = finding(lib_rest, Y_COST)?;
        if related.iter().any(|name| name == "z") {
            return Err(format!(
                "{lib_rest}: `cost` is not provably `price`; got {class} with {related:?}"
            ));
        }
    }
    Ok(())
}

const TAX_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn tax(n: i32) -> i32 {\n-    n - 1\n+    n + 1\n }\n";

/// A call through the re-export beside another function's check leaves that
/// check's answer alone.
#[test]
fn a_renamed_reexport_call_keeps_the_answer_of_the_tests_other_checks() -> Result<(), String> {
    let lib = "pub fn tax(n: i32) -> i32 {\n    n + 1\n}\npub fn price(n: i32) -> i32 {\n    n * 5\n}\npub use price as cost;\n";
    for line in [
        "assert_eq!(NAME(1), 5);",
        "let n = NAME(1);\n    assert_eq!(n, 5);",
    ] {
        let read = |name: &str| {
            let line = line.replace("NAME", name);
            let test = format!(
                "use demo::{{tax, {name}}};\n\n#[test]\nfn t() {{\n    assert_eq!(tax(2), 3);\n    {line}\n}}\n"
            );
            finding_in(lib, TAX_DIFF, &[("t.rs", &test)])
        };
        let (direct, renamed) = (read("price")?, read("cost")?);
        if direct.0 != "exposed" || renamed != direct {
            return Err(format!("{line}: price {direct:?}, cost {renamed:?}"));
        }
    }
    Ok(())
}

/// With no other test in the workspace, the re-exported name reads like the
/// original one: credited when the values differ, not when both versions of
/// `price` agree on them.
#[test]
fn a_renamed_reexport_call_alone_reads_like_the_original_name() -> Result<(), String> {
    let lib = format!("{PRICE}pub use price as cost;\n");
    for (check, exposed) in [("(3, 3), 7", true), ("(2, 2), 5", false)] {
        let class = |name: &str| {
            let test = format!(
                "use demo::{name};\n\n#[test]\nfn z() {{\n    assert_eq!({name}{check});\n}}\n"
            );
            finding_in(&lib, DIFF, &[("z.rs", &test)]).map(|(class, _)| class)
        };
        let (direct, renamed) = (class("price")?, class("cost")?);
        if renamed != direct || (renamed == "exposed") != exposed {
            return Err(format!("{check}: price {direct}, cost {renamed}"));
        }
    }
    Ok(())
}

/// A lone test of a `cost` that is another function, or may be one, earns
/// nothing for `price`.
#[test]
fn a_lone_test_of_another_cost_earns_no_credit() -> Result<(), String> {
    let other = "pub fn other(q: u32, r: u32) -> u32 {\n    q * r - 2\n}\n";
    let own = "pub fn cost(q: u32, r: u32) -> u32 {\n    q * r - 2\n}\n".to_string();
    let twins = format!(
        "{other}#[cfg(any())]\npub use price as cost;\n#[cfg(not(any()))]\npub use other as cost;\n"
    );
    let shadowed = "pub use price as cost;\n".to_string();
    let local = "use demo::cost;\n\n#[test]\nfn z() {\n    fn cost(q: u32, r: u32) -> u32 {\n        q * r - 2\n    }\n    assert_eq!(cost(3, 3), 7);\n}\n";
    for (lib_rest, test) in [(own, Y_COST), (twins, Y_COST), (shadowed, local)] {
        let (class, related) = finding_in(&format!("{PRICE}{lib_rest}"), DIFF, &[("z.rs", test)])?;
        if class != "no_static_path" || !related.is_empty() {
            return Err(format!("{lib_rest}: got {class} with {related:?}"));
        }
    }
    Ok(())
}
