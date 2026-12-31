//! #21263: an added call whose value a test sees only as part of something else:
//! through a caller of the function, a closure's result, `vec![got]`. The
//! function and its callers are run with and without the call, so a test that
//! sees the same value both times does not credit the call, and one that sees
//! two keeps the credit even when a weak test beside it sees none.
//!
//! `cargo test` ran every row with and without the line marked `// added` when
//! the table was written: the tests of an `Alike` row pass both times, and one
//! of an `Apart` row fails without it.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The tests pass with and without the call.
    Alike,
    /// A test fails without the call.
    Apart,
}
use Reading::{Alike, Apart};

struct Row {
    reading: Reading,
    shape: &'static str,
    /// The function `limit`, with the added line marked, and its callers.
    items: &'static str,
    /// The statements of each test.
    tests: &'static [&'static str],
}

const ROWS: &[Row] = &[
    Row {
        reading: Alike,
        shape: "a helper of the test takes the result",
        items: "pub fn limit(items: &[u32]) -> Option<usize> {\n    let max = items\n        .len()\n        .min(1000) // added\n        .max(0);\n    if max > 5 { None } else { Some(max) }\n}\n\npub fn spans(len: usize) -> Vec<Span> {\n    vec![Span { len, at: 0 }]\n}\n\n",
        tests: &[
            "let got = limit(&[1, 2, 3]);\n        assert_eq!(got.map(spans), Some(vec![Span { len: 3, at: 0 }]));",
        ],
    },
    Row {
        reading: Alike,
        shape: "a caller that picks by the result",
        items: "pub fn limit(items: &[u32]) -> Option<usize> {\n    let max = items\n        .len()\n        .min(1000) // added\n        .max(0);\n    if max > 5 { None } else { Some(max) }\n}\n\npub fn all(items: &[u32]) -> Vec<Span> {\n    match limit(items) {\n        Some(len) => vec![Span { len, at: 0 }],\n        None => vec![],\n    }\n}\n\n",
        tests: &[
            "assert!(limit(&[1; 30]).is_none());",
            "assert_eq!(all(&[1, 2, 3]), vec![Span { len: 3, at: 0 }]);",
        ],
    },
    Row {
        reading: Alike,
        shape: "a value that reaches the struct and is the same",
        items: "pub fn limit(items: &[u32]) -> Span {\n    let max = items\n        .len()\n        .min(40) // added\n        .min(50);\n    Span { len: max, at: 0 }\n}\n\n",
        tests: &["assert_eq!(limit(&[1, 2]), Span { len: 2, at: 0 });"],
    },
    Row {
        reading: Alike,
        shape: "a caller with an early return",
        items: "pub fn limit(items: &[u32]) -> Span {\n    let max = items\n        .len()\n        .min(2) // added\n        .min(50);\n    Span { len: max, at: 0 }\n}\n\npub fn all(items: &[u32]) -> Vec<Span> {\n    let got = limit(items);\n    if got.len > 3 {\n        return vec![];\n    }\n    vec![got]\n}\n\n",
        tests: &[
            "let got = all(&[1, 1]);\n        assert_eq!(got, vec![Span { len: 2, at: 0 }]);",
            "assert!(limit(&[1, 1]).at < 100);",
        ],
    },
    Row {
        reading: Alike,
        shape: "a dropped result beside a compared one",
        items: "pub fn limit(items: &[u32]) -> Span {\n    let max = items\n        .len()\n        .saturating_sub(1) // added\n        .min(50);\n    if items.len() > max { Span { len: 0, at: 9 } } else { Span { len: items.len(), at: 1 } }\n}\n\n",
        tests: &[
            "let got = limit(&[]);\n        assert_eq!(vec![got], vec![Span { len: 0, at: 1 }]);",
            "let _ = limit(&[]);",
        ],
    },
    Row {
        reading: Apart,
        shape: "a result compared inside `vec!`, beside a weak test",
        items: "pub fn limit(items: &[u32]) -> Span {\n    let max = items\n        .len()\n        .saturating_add(1) // added\n        .min(50);\n    Span { len: max, at: 0 }\n}\n\n",
        tests: &[
            "let got = limit(&[1, 1, 1]);\n        assert_eq!(vec![got], vec![Span { len: 4, at: 0 }]);",
            "assert!(limit(&[1, 1, 1]).at < 100);",
        ],
    },
    Row {
        reading: Apart,
        shape: "an array of one value",
        items: "pub fn limit(items: &[u32]) -> Span {\n    let max = items\n        .len()\n        .saturating_sub(9) // added\n        .min(50);\n    Span { len: max, at: 0 }\n}\n\n",
        tests: &[
            "assert_eq!(limit(&[7; 6]), Span { len: 0, at: 0 });",
            "assert!(limit(&[7; 6]).at < 100);",
        ],
    },
    Row {
        reading: Apart,
        shape: "a caller of one line, beside a weak test",
        items: "pub fn limit(items: &[u32]) -> Span {\n    let max = items\n        .len()\n        .div_ceil(2) // added\n        .min(50);\n    if items.len() > max { Span { len: 0, at: 9 } } else { Span { len: items.len(), at: 1 } }\n}\n\npub fn all(items: &[u32]) -> Vec<Span> {\n    vec![limit(items)]\n}\n\n",
        tests: &[
            "let got = all(&[1, 1, 1, 1]);\n        assert_eq!(vec![got], vec![vec![Span { len: 0, at: 9 }]]);",
            "assert!(limit(&[1, 1, 1, 1]).at < 100);",
        ],
    },
    Row {
        reading: Apart,
        shape: "a caller with an early return, beside a weak test",
        items: "pub fn limit(items: &[u32]) -> Span {\n    let max = items\n        .len()\n        .div_ceil(8) // added\n        .min(50);\n    if items.len() > max { Span { len: 0, at: 9 } } else { Span { len: items.len(), at: 1 } }\n}\n\npub fn all(items: &[u32]) -> Vec<Span> {\n    let got = limit(items);\n    if got.len > 3 {\n        return vec![];\n    }\n    vec![got]\n}\n\n",
        tests: &[
            "assert_eq!(all(&[1, 1]), vec![Span { len: 0, at: 9 }]);",
            "assert!(limit(&[1, 1]).at < 100);",
        ],
    },
];

const SPAN: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub len: usize,
    pub at: usize,
}

";

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The crate of a row, a diff that adds its marked line, and that line's number.
fn library(row: &Row) -> Result<(String, String, usize), String> {
    let mut source = format!(
        "{SPAN}{}#[cfg(test)]\nmod tests {{\n    use super::*;\n",
        row.items
    );
    for (index, test) in row.tests.iter().enumerate() {
        source.push_str(&format!(
            "\n    #[test]\n    fn row_{index}() {{\n        {test}\n    }}\n"
        ));
    }
    source.push_str("}\n");
    let source = source.replace(" // added", "@");
    let above = source
        .lines()
        .position(|line| line.ends_with('@'))
        .ok_or("no added line")?;
    let source = source.replace('@', "");
    let added = source.lines().nth(above).unwrap_or_default();
    let line = above + 1;
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{above},0 +{line} @@\n+{added}\n"
    );
    Ok((source, patch, line))
}

/// The classes of the `call_deletion` findings on the added line.
fn classes(index: usize, row: &Row) -> Result<Vec<String>, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-limit-callers-21263-{}-{index}",
        std::process::id()
    ));
    let (source, patch, line) = library(row)?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &source)?;
    write(&root.join("change.patch"), &patch)?;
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
    Ok(report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("report has no findings")?
        .iter()
        .filter(|finding| {
            finding.pointer("/probe/line").and_then(Value::as_u64) == Some(line as u64)
                && finding.pointer("/probe/family").and_then(Value::as_str) == Some("call_deletion")
        })
        .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

#[test]
fn an_added_call_is_credited_only_by_a_test_that_sees_it_through_its_callers() -> Result<(), String>
{
    let mut wrong = Vec::new();
    for (index, row) in ROWS.iter().enumerate() {
        let expected = match row.reading {
            Alike => "weakly_exposed",
            Apart => "exposed",
        };
        let classes = classes(index, row)?;
        if classes.is_empty() || classes.iter().any(|class| class != expected) {
            wrong.push(format!("{}: {classes:?}, expected {expected}", row.shape));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
