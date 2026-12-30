//! #20969: a changed method that returns text, an `Option`, a tuple or a struct
//! read `exposed` from an assertion on a receiver for which both versions
//! return one value (`self.k * 2` changed to `self.k + 2`, asserted on
//! `C { k: 2 }`). The test passes on both, so it observes nothing of the
//! change. A receiver that separates the versions keeps its credit.
//!
//! Each row is one method and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The owner builds one value on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owner's parameters and return type, its body with `@` for the changed
/// expression, that expression before and after, and the test statements with
/// `F` for the owner's name.
type Row = (
    Reading,
    &'static str,
    &'static str,
    [&'static str; 2],
    &'static str,
);

/// One value on `k` 2, another on 5.
const DOUBLED: [&str; 2] = ["self.k * 2", "self.k + 2"];

const ROWS: &[Row] = &[
    (
        Alike,
        "(&self) -> String",
        "format!(\"{}{}\", self.tag, @)",
        DOUBLED,
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), \"t4\");",
    ),
    (
        Alike,
        "(&self) -> String",
        "(@).to_string()",
        DOUBLED,
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), \"4\");",
    ),
    (
        Alike,
        "(&self) -> Option<u64>",
        "Some(@)",
        DOUBLED,
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), Some(4));",
    ),
    (
        Alike,
        "(self) -> Result<u64, String>",
        "Ok(@)",
        DOUBLED,
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), Ok(4));",
    ),
    (
        Alike,
        "(&self) -> (u64, u64)",
        "(@, 1)",
        DOUBLED,
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), (4, 1));",
    ),
    (
        Alike,
        "(&self) -> Meters",
        "Meters(@)",
        DOUBLED,
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), Meters(4));",
    ),
    (
        Alike,
        "(&self, n: u64) -> Option<u64>",
        "Some(@)",
        ["self.k * n", "self.k + n"],
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(2), Some(4));",
    ),
    (
        Alike,
        "(&self) -> &'static str",
        "if self.k > 3 {\n            \"big\"\n        } else {\n            @\n        }",
        ["\"low\"", "\"small\""],
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), \"big\");",
    ),
    (
        Alike,
        "(&self) -> Option<u64>",
        "Some(@)",
        DOUBLED,
        "let c = C::new(2);\n        assert_eq!(c.F(), Some(4));",
    ),
    (
        Alike,
        "(&self) -> Option<u64>",
        "Some(@)",
        DOUBLED,
        "assert_eq!(C::with_tag(1, \"t\").F(), Some(4));",
    ),
    (
        Apart,
        "(&self) -> String",
        "format!(\"{}{}\", self.tag, @)",
        DOUBLED,
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), \"t7\");",
    ),
    (
        Apart,
        "(&self) -> String",
        "(@).to_string()",
        DOUBLED,
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), \"7\");",
    ),
    (
        Apart,
        "(&self) -> Option<u64>",
        "Some(@)",
        DOUBLED,
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), Some(7));",
    ),
    (
        Apart,
        "(self) -> Result<u64, String>",
        "Ok(@)",
        DOUBLED,
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), Ok(7));",
    ),
    (
        Apart,
        "(&self) -> (u64, u64)",
        "(@, 1)",
        DOUBLED,
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), (7, 1));",
    ),
    (
        Apart,
        "(&self) -> Meters",
        "Meters(@)",
        DOUBLED,
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), Meters(7));",
    ),
    (
        Apart,
        "(&self, n: u64) -> Option<u64>",
        "Some(@)",
        ["self.k * n", "self.k + n"],
        "let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(2), Some(7));",
    ),
    (
        Apart,
        "(&self) -> &'static str",
        "if self.k > 3 {\n            \"big\"\n        } else {\n            @\n        }",
        ["\"low\"", "\"small\""],
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), \"small\");",
    ),
    (
        Apart,
        "(&self) -> String",
        "format!(\"{}{}\", self.tag, @)",
        DOUBLED,
        "let c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), \"t4\");\n        let c = C { k: 5, tag: \"t\" };\n        assert_eq!(c.F(), \"t7\");",
    ),
    (
        Apart,
        "(&self) -> Option<u64>",
        "Some(@)",
        DOUBLED,
        "let c = C::new(5);\n        assert_eq!(c.F(), Some(7));",
    ),
    (
        Apart,
        "(&self) -> Option<u64>",
        "Some(@)",
        DOUBLED,
        "assert_eq!(C::with_tag(4, \"t\").F(), Some(7));",
    ),
    // A derived `Default` is not read, so the reading stays as it was.
    (
        Apart,
        "(&self) -> Option<u64>",
        "Some(@)",
        DOUBLED,
        "let c = C::default();\n        assert_eq!(c.F(), Some(2));",
    ),
    // Neither is a receiver the method changes.
    (
        Apart,
        "(&mut self) -> Option<u64>",
        "self.k += 3;\n        Some(@)",
        DOUBLED,
        "let mut c = C { k: 2, tag: \"t\" };\n        assert_eq!(c.F(), Some(7));",
    ),
    // The changed function takes no receiver: `C::owner(2)` is the call itself.
    (
        Alike,
        "(n: u64) -> Option<u64>",
        "Some(@)",
        ["n * 2", "n + 2"],
        "assert_eq!(C::F(2), Some(4));",
    ),
    (
        Apart,
        "(n: u64) -> Option<u64>",
        "Some(@)",
        ["n * 2", "n + 2"],
        "assert_eq!(C::F(5), Some(7));",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "@",
        ["n * 1000", "n * 1024"],
        "assert_eq!(C::F(2), 2048);",
    ),
    (
        Alike,
        "(n: u64) -> Self",
        "Self { k: @, tag: \"t\" }",
        ["n * 2", "n + 2"],
        "assert_eq!(C::F(2), C { k: 4, tag: \"t\" });",
    ),
    (
        Apart,
        "(n: u64) -> Self",
        "Self { k: @, tag: \"t\" }",
        ["n * 2", "n + 2"],
        "assert_eq!(C::F(5), C { k: 7, tag: \"t\" });",
    ),
    (
        Apart,
        "(n: u64) -> C",
        "C { k: @, tag: \"t\" }",
        ["n * 1000", "n * 1024"],
        "assert_eq!(C::F(2), C { k: 2048, tag: \"t\" });",
    ),
    (
        Apart,
        "() -> C",
        "C { k: @, tag: \"t\" }",
        ["3", "4"],
        "assert_eq!(C::F(), C { k: 4, tag: \"t\" });",
    ),
];

const TYPES: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct Meters(pub u64);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct C {
    pub k: u64,
    pub tag: &'static str,
}

impl C {
    pub fn new(k: u64) -> Self {
        Self { k, tag: \"t\" }
    }

    #[must_use]
    pub fn with_tag(k: u64, tag: &'static str) -> C {
        let next = k + 1;
        C { k: next, tag }
    }
}

";

fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
    for (index, (_, signature, body, change, _)) in ROWS.iter().enumerate() {
        let body = body.replace('@', change[version]);
        source.push_str(&format!(
            "impl C {{\n    pub fn owner_{index}{signature} {{\n        {body}\n    }}\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for (index, (.., test)) in ROWS.iter().enumerate() {
        let test = test.replace("F(", &format!("owner_{index}("));
        source.push_str(&format!(
            "    #[test]\n    fn row_{index}() {{\n        {test}\n    }}\n\n"
        ));
    }
    source.push_str("}\n");
    source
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

#[test]
fn a_receiver_both_versions_agree_on_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-receiver-20969-{}", std::process::id()));
    let (before, after) = (library(0), library(1));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &after)?;
    write(&root.join("change.patch"), &patch(&before, &after))?;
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
    // A row changes one line. A finding is matched by it: one whose verdict is
    // unknown names no owner.
    let changed: Vec<u64> = (1u64..)
        .zip(before.lines().zip(after.lines()))
        .filter(|(_, (old, new))| old != new)
        .map(|(line, _)| line)
        .collect();
    assert_eq!(changed.len(), ROWS.len(), "one changed line per row");
    let mut wrong = Vec::new();
    for (index, (reading, .., test)) in ROWS.iter().enumerate() {
        let owner = format!("owner_{index}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
                matches!(text("/probe/family"), Some("return_value" | "match_arm"))
                    && finding.pointer("/probe/line").and_then(Value::as_u64)
                        == Some(changed[index])
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        // `(self.k * 2, 1)`: which part of a pinned tuple the change builds is
        // not worked out, which claims neither a gap nor credit.
        let expected: &[&str] = match reading {
            Alike => &["weakly_exposed", "static_unknown"],
            Apart => &["exposed"],
        };
        if classes.is_empty() || classes.iter().any(|class| !expected.contains(class)) {
            wrong.push(format!(
                "{owner} {test}: {classes:?}, expected {expected:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
