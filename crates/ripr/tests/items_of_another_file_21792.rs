//! #21792: an exact check kept `exposed` where both versions return one value
//! as soon as the changed function used a constant, a function or a struct of
//! another file of the crate, though the same code in one file did not.
//!
//! Each row is one function in a file of its own and one test. `cargo test` ran
//! every row on both versions when the table was written: the `Alike` and the
//! `Unread` tests pass on both, and the `Apart` tests fail on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The test passes on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
    /// The test passes on both versions, but the item is not carried over.
    Unread,
}
use Reading::{Alike, Apart, Unread};

/// The import (`old|kept` when the diff takes the first one away), the owner's parameters and return type, its body before and
/// after, and the test statements with `F` for the owner's name.
type Row = (
    Reading,
    &'static str,
    &'static str,
    [&'static str; 2],
    &'static str,
);

const ROWS: &[Row] = &[
    (
        Alike,
        "use crate::limits::STEP;",
        "(n: u32) -> u32",
        ["n * STEP", "n + STEP"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Apart,
        "use crate::limits::STEP;",
        "(n: u32) -> u32",
        ["n * STEP", "n + STEP"],
        "assert_eq!(F(3), 5);",
    ),
    (
        Alike,
        "use crate::limits::*;",
        "(n: u32) -> u32",
        ["n * STEP", "n + STEP"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Apart,
        "use crate::limits::*;",
        "(n: u32) -> u32",
        ["n * STEP", "n + STEP"],
        "assert_eq!(F(3), 5);",
    ),
    (
        Alike,
        "use super::limits::{STEP, WIDE};",
        "(n: u32) -> u32",
        ["n * STEP", "n + STEP"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "use crate::limits;",
        "(n: u32) -> u32",
        ["n * limits::STEP", "n + limits::STEP"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Apart,
        "use crate::limits;",
        "(n: u32) -> u32",
        ["n * limits::STEP", "n + limits::STEP"],
        "assert_eq!(F(3), 5);",
    ),
    (
        Alike,
        "use crate::limits::deep::DEEP;",
        "(n: u32) -> u32",
        ["n * DEEP", "n + DEEP"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "use crate::limits::DOUBLE;",
        "(n: u32) -> u32",
        ["n * DOUBLE", "n + DOUBLE + 2"],
        "assert_eq!(F(2), 8);",
    ),
    (
        Apart,
        "use crate::limits::DOUBLE;",
        "(n: u32) -> u32",
        ["n * DOUBLE", "n + DOUBLE + 2"],
        "assert_eq!(F(1), 7);",
    ),
    (
        Alike,
        "use crate::limits::half;",
        "(n: u32) -> u32",
        ["half(n) * 2", "half(n) + 2"],
        "assert_eq!(F(4), 4);",
    ),
    (
        Apart,
        "use crate::limits::half;",
        "(n: u32) -> u32",
        ["half(n) * 2", "half(n) + 2"],
        "assert_eq!(F(6), 5);",
    ),
    (
        Alike,
        "use crate::limits::Part;",
        "(p: &Part) -> u32",
        ["p.size * 2", "p.size + 2"],
        "assert_eq!(F(&Part { size: 2 }), 4);",
    ),
    (
        Apart,
        "use crate::limits::Part;",
        "(p: &Part) -> u32",
        ["p.size * 2", "p.size + 2"],
        "assert_eq!(F(&Part { size: 3 }), 5);",
    ),
    (
        Alike,
        "use crate::limits::WIDE;",
        "(n: u32) -> bool",
        ["n > WIDE", "n >= WIDE"],
        "assert!(F(90));",
    ),
    (
        Apart,
        "use crate::moved::MOVED;",
        "(n: u32) -> u32",
        ["n * MOVED", "n + MOVED"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Apart,
        "use crate::other::STEP;|use crate::limits::*;",
        "(n: u32) -> u32",
        ["n * STEP", "n + STEP"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Apart,
        "use crate::moved::*;",
        "(n: u32) -> u32",
        ["n * MOVED", "n + MOVED"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Unread,
        "use crate::limits::TWIN;",
        "(n: u32) -> u32",
        ["n * TWIN", "n + TWIN"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Unread,
        "use crate::limits::Shown;",
        "(n: u32) -> u32",
        ["n * Shown::GAP", "n + Shown::GAP"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Unread,
        "use crate::limits::STEP as WIDTH;",
        "(n: u32) -> u32",
        ["n * WIDTH", "n + WIDTH"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Unread,
        "use crate::limits::FIXED;",
        "(n: u32) -> u32",
        ["n * FIXED", "n + FIXED"],
        "assert_eq!(F(2), 4);",
    ),
];

/// Files the diff leaves alone.
const LIMITS: &str = "pub mod deep;

pub const STEP: u32 = 2;
pub const WIDE: u32 = 80;
pub const DOUBLE: u32 = BASE * 2;
const BASE: u32 = 2;
#[cfg(unix)]
pub const TWIN: u32 = 2;
#[cfg(not(unix))]
pub const TWIN: u32 = 2;

pub fn half(n: u32) -> u32 {
    n / 2
}

pub static FIXED: u32 = 2;

pub struct Part {
    pub size: u32,
}

pub struct Shown;
impl Shown {
    pub const GAP: u32 = 2;
}
";
const OTHER: &str = "pub const STEP: u32 = 3;\n";
const DEEP: &str = "pub const DEEP: u32 = 2;\n";

/// The files of one version whose lines the diff may change.
fn files(version: usize) -> Vec<(String, String)> {
    let mut library = String::from("pub mod limits;\npub mod moved;\npub mod other;\n");
    let mut files = vec![(
        "src/moved.rs".to_string(),
        format!("pub const MOVED: u32 = {};\n", 3 - version),
    )];
    for (index, (_, import, signature, body, test)) in ROWS.iter().enumerate() {
        library.push_str(&format!("pub mod row_{index};\n"));
        let test = test.replace("F(", &format!("owner_{index}("));
        let import = match import.split_once('|') {
            Some((gone, kept)) => format!("{}\n{kept}", [gone, "// One name less."][version]),
            None => import.to_string(),
        };
        files.push((
            format!("src/row_{index}.rs"),
            format!(
                "{import}\n\npub fn owner_{index}{signature} {{\n    {}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn row() {{\n        {test}\n    }}\n}}\n",
                body[version]
            ),
        ));
    }
    files.push(("src/lib.rs".to_string(), library));
    files
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A unified diff of the changed lines of `path`, without context.
fn patch(path: &str, before: &str, after: &str) -> String {
    let mut patch = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
    let heading = patch.len();
    for (at, (old, new)) in before.lines().zip(after.lines()).enumerate() {
        if old != new {
            let line = at + 1;
            patch.push_str(&format!("@@ -{line} +{line} @@\n-{old}\n+{new}\n"));
        }
    }
    if patch.len() == heading {
        patch.clear();
    }
    patch
}

#[test]
fn an_item_of_another_file_is_read_as_one_of_the_same_file() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-other-file-items-{}", std::process::id()));
    let (before, after) = (files(0), files(1));
    let mut change = String::new();
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/limits.rs"), LIMITS)?;
    write(&root.join("src/limits/deep.rs"), DEEP)?;
    write(&root.join("src/other.rs"), OTHER)?;
    for ((path, old), (_, new)) in before.iter().zip(&after) {
        write(&root.join(path), new)?;
        change.push_str(&patch(path, old, new));
    }
    write(&root.join("change.patch"), &change)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"));
    let _ = std::fs::remove_dir_all(&root);
    let output = output?;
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
    let mut wrong = Vec::new();
    for (index, (reading, import, .., test)) in ROWS.iter().enumerate() {
        let owner = format!("owner_{index}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                let owner_of = finding.pointer("/canonical_gap/owner");
                owner_of.and_then(Value::as_str) == Some(owner.as_str())
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let credited = classes.contains(&"exposed");
        if classes.is_empty() || credited != (*reading != Alike) {
            wrong.push(format!(
                "{owner} {import} {test}: {classes:?}, expected {reading:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
