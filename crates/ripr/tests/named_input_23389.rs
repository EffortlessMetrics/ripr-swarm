//! #23389, #23364, #23612: a test whose input or expected value is a constant that stands
//! beside it (`const ZERO: u32 = 0;` in its module) read `exposed` although both
//! versions give one value there. So did a counted filter that casts its element
//! (`**x as f64 >= 10.0`) on a list without a 10, and a condition that a later
//! `return` hides at the tested input. #23612: so did a sum that a negative element
//! brings to one value on both versions.
//!
//! Each row is one package. `cargo test` ran every row on both versions when the
//! table was written: the `Alike` tests pass on both and the `Apart` tests fail
//! on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The assertion holds on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

struct Row {
    reading: Reading,
    why: &'static str,
    /// The library, with `@` for the changed text.
    library: &'static str,
    change: [&'static str; 2],
    /// The items beside the test.
    beside: &'static str,
    test: &'static str,
    /// Whether the test stands in `tests/` and not in the library.
    integration: bool,
}

const COST: &str = "pub fn owner(k: bool, n: u32) -> u32 {\n    match k {\n        true => @,\n        false => 1,\n    }\n}\n";

const ROWS: &[Row] = &[
    Row {
        reading: Alike,
        why: "a constant of the test module",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const ZERO: u32 = 0;",
        test: "assert_eq!(owner(true, ZERO), 0);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "a constant of the test module that separates",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const TWO: u32 = 2;",
        test: "assert_eq!(owner(true, TWO), 6);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "a computed constant",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const NONE: u32 = 4 - 2 * 2;",
        test: "assert_eq!(owner(true, NONE), 0);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "a computed constant that separates",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const SOME: u32 = 4 - 2;",
        test: "assert_eq!(owner(true, SOME), 6);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "a constant for the expected value",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const NONE: u32 = 0;",
        test: "assert_eq!(owner(true, 0), NONE);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "a local made from the constant",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const ZERO: u32 = 0;",
        test: "let n = ZERO;\n        assert_eq!(owner(true, n), 0);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "an integration test's constant",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const ZERO: u32 = 0;",
        test: "assert_eq!(owner(true, ZERO), 0);",
        integration: true,
    },
    Row {
        reading: Apart,
        why: "an integration test's constant that separates",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const TWO: u32 = 2;",
        test: "assert_eq!(owner(true, TWO), 6);",
        integration: true,
    },
    Row {
        reading: Apart,
        why: "the owner's file has another constant of the name",
        library: "const STEP: u32 = 0;\n\npub fn scaled(k: bool, n: u32) -> u32 {\n    match k {\n        true => @,\n        false => 1,\n    }\n}\n\npub fn owner(k: bool, n: u32) -> u32 {\n    scaled(k, n + STEP)\n}\n",
        change: ["n * 2", "n * 3"],
        beside: "const STEP: u32 = 2;",
        test: "assert_eq!(app::scaled(true, STEP), 6);",
        integration: true,
    },
    Row {
        reading: Apart,
        why: "the name is the file's constant, and the module's stands in another module",
        library: "pub fn owner(k: bool, n: u32) -> u32 {\n    match k {\n        true => @,\n        false => 1,\n    }\n}\n\n#[cfg(test)]\nmod other {\n    pub const START: u32 = 0;\n}\n\npub const START: u32 = 2;\n",
        change: ["n * 2", "n * 3"],
        beside: "",
        test: "assert_eq!(owner(true, START), 6);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "an imported constant of the name",
        library: "pub fn owner(k: bool, n: u32) -> u32 {\n    match k {\n        true => @,\n        false => 1,\n    }\n}\n\npub mod limits {\n    pub const START: u32 = 2;\n}\n",
        change: ["n * 2", "n * 3"],
        beside: "use crate::limits::START;",
        test: "assert_eq!(owner(true, START), 6);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "a local under the constant's name",
        library: COST,
        change: ["n * 2", "n * 3"],
        beside: "const START: u32 = 0;",
        test: "let n = START + 2;\n        assert_eq!(owner(true, n), 6);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "a counted filter that casts, away from the edge",
        library: "pub fn owner(v: &[i32]) -> usize {\n    v.iter().filter(|x| **x as f64 @ 10.0).count()\n}\n",
        change: [">", ">="],
        beside: "",
        test: "assert_eq!(owner(&[3, 17]), 1);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "a counted filter that casts, at the edge",
        library: "pub fn owner(v: &[i32]) -> usize {\n    v.iter().filter(|x| **x as f64 @ 10.0).count()\n}\n",
        change: [">", ">="],
        beside: "",
        test: "assert_eq!(owner(&[3, 10]), 1);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "a later return hides the change",
        library: "pub fn owner(n: i32, stop: bool) -> i32 {\n    let mut out = 1;\n    if n @ 5 {\n        out = 2;\n    }\n    if n == 5 && stop {\n        return 9;\n    }\n    out\n}\n",
        change: [">=", ">"],
        beside: "",
        test: "assert_eq!(owner(5, true), 9);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "no later return on this input",
        library: "pub fn owner(n: i32, stop: bool) -> i32 {\n    let mut out = 1;\n    if n @ 5 {\n        out = 2;\n    }\n    if n == 5 && stop {\n        return 9;\n    }\n    out\n}\n",
        change: [">=", ">"],
        beside: "",
        test: "assert_eq!(owner(5, false), 1);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "a sum that a negative element brings to zero",
        library: "pub fn owner(v: &[i32]) -> i32 {\n    v.iter().map(|x| @).sum()\n}\n",
        change: ["x * 2", "x * 3"],
        beside: "",
        test: "assert_eq!(owner(&[1, -1]), 0);",
        integration: false,
    },
    Row {
        reading: Alike,
        why: "a sum of three that comes to zero",
        library: "pub fn owner(v: &[i32]) -> i32 {\n    v.iter().map(|x| @).sum()\n}\n",
        change: ["x * 2", "x * 3"],
        beside: "",
        test: "assert_eq!(owner(&[2, 3, -5]), 0);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "a sum with a negative element that separates",
        library: "pub fn owner(v: &[i32]) -> i32 {\n    v.iter().map(|x| @).sum()\n}\n",
        change: ["x * 2", "x * 3"],
        beside: "",
        test: "assert_eq!(owner(&[2, -1]), 3);",
        integration: false,
    },
    Row {
        reading: Apart,
        why: "a sum that leaves the range on the way, on the old version only",
        library: "pub fn owner(v: &[i8]) -> i8 {\n    v.iter().map(|x| @).sum()\n}\n",
        change: ["x * 3", "x * 2"],
        beside: "",
        test: "assert_eq!(owner(&[50, -50]), 0);",
        integration: false,
    },
];

fn library(row: &Row, version: usize) -> String {
    let library = row.library.replace('@', row.change[version]);
    if row.integration {
        return library;
    }
    format!(
        "{library}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    {}\n\n    #[test]\n    fn row() {{\n        {}\n    }}\n}}\n",
        row.beside, row.test
    )
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A unified diff of the changed lines, without context.
fn patch(before: &str, after: &str) -> String {
    let mut patch =
        String::from("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n");
    for (at, (old, new)) in before.lines().zip(after.lines()).enumerate() {
        if old != new {
            let line = at + 1;
            patch.push_str(&format!("@@ -{line} +{line} @@\n-{old}\n+{new}\n"));
        }
    }
    patch
}

/// The classes of the findings on `row`, without the condition inside a filter:
/// its finding asks which element reaches the edge, not what the test sees.
fn classes(row: &Row, root: &Path) -> Result<Vec<String>, String> {
    let (before, after) = (library(row, 0), library(row, 1));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &after)?;
    if row.integration {
        let test = format!(
            "use app::owner;\n\n{}\n\n#[test]\nfn row() {{\n    {}\n}}\n",
            row.beside, row.test
        );
        write(&root.join("tests/rows.rs"), &test)?;
    }
    write(&root.join("change.patch"), &patch(&before, &after))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse check report: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("report has no findings")?;
    let in_a_filter = row.library.contains(".filter(");
    Ok(findings
        .iter()
        .filter(|finding| {
            let family = finding.pointer("/probe/family").and_then(Value::as_str);
            !(in_a_filter && family == Some("predicate"))
        })
        .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

#[test]
fn an_input_named_beside_the_test_that_hides_the_change_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-named-23389-{}", std::process::id()));
    let mut wrong = Vec::new();
    for (index, row) in ROWS.iter().enumerate() {
        let read = classes(row, &root.join(index.to_string()));
        if read.is_err() {
            let _ = std::fs::remove_dir_all(&root);
        }
        let read = read?;
        let expected = match row.reading {
            Alike => "weakly_exposed",
            Apart => "exposed",
        };
        if read.is_empty() || read.iter().any(|class| class != expected) {
            wrong.push(format!("{}: {read:?}, expected {expected}", row.why));
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
