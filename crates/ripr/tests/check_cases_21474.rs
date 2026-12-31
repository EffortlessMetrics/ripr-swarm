//! #21474: a test hands its inputs to a check (`check(12, true)`) or runs over a
//! table of them (`for (x, want) in [(5, 5), (3, 3)]`), and every input gives the
//! same value on both versions. The assertion names a parameter or a loop's name
//! there, which ripr did not follow to its values, so the test kept `exposed`.
//! One input that tells the versions apart keeps the credit, and so does a test
//! that runs the check in a place ripr does not write out.
//!
//! The last rows are an `Option` argument and a comparison of texts, which were
//! not read either.
//!
//! Each row is one function and one test module. `cargo test` ran every row on
//! both versions when the table was written: the `Alike` modules pass on both and
//! the `Apart` modules fail on one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// Every input has one value on both versions.
    Alike,
    /// Some input tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owner's parameters and return type, its returned expression before and
/// after, and the test module with `F` for the owner. `check` and `outer` get
/// the row's number too, because one name declared twice in a file is not read.
type Row = (Reading, &'static str, [&'static str; 2], &'static str);

const ROWS: &[Row] = &[
    (
        Alike,
        "(n: i64) -> bool",
        ["n % 3 == 0", "n % 4 == 0"],
        "fn check(a0: i64, want: bool) {\n    assert_eq!(F(a0), want);\n}\n#[test]\nfn t() {\n    check(12, true);\n}",
    ),
    (
        Apart,
        "(n: i64) -> bool",
        ["n % 3 == 0", "n % 4 == 0"],
        "fn check(a0: i64, want: bool) {\n    assert_eq!(F(a0), want);\n}\n#[test]\nfn t() {\n    check(3, true);\n}",
    ),
    (
        Alike,
        "(n: i64) -> i64",
        ["n * 10 / 100", "n * 20 / 100"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    check(0, 0);\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n * 10 / 100", "n * 20 / 100"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    check(0, 0);\n    check(100, 10);\n}",
    ),
    (
        Alike,
        "(s: &str) -> String",
        ["s.trim().to_string()", "s.trim_start().to_string()"],
        "fn check(a0: &str, want: &str) {\n    assert_eq!(F(a0), want);\n}\n#[test]\nfn t() {\n    check(\"a\", \"a\");\n    check(\" b\", \"b\");\n}",
    ),
    (
        Apart,
        "(s: &str) -> String",
        ["s.trim().to_string()", "s.trim_start().to_string()"],
        "fn check(a0: &str, want: &str) {\n    assert_eq!(F(a0), want);\n}\n#[test]\nfn t() {\n    check(\" a \", \"a\");\n}",
    ),
    (
        Alike,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for (x, want) in [(5, 5), (3, 3)] {\n        assert_eq!(F(x), want);\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for (x, want) in [(5, 5), (15, 10)] {\n        assert_eq!(F(x), want);\n    }\n}",
    ),
    (
        Alike,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for x in [1, 2, 3] {\n        assert_eq!(F(x), x);\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for x in [11, 12] {\n        assert_eq!(F(x), 10);\n    }\n}",
    ),
    (
        Alike,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    for (x, want) in &[(5, 5), (3, 3)] {\n        check(*x, *want);\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    for (x, want) in &[(5, 5), (13, 10)] {\n        check(*x, *want);\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    check(5, 5);\n}\n#[test]\nfn u() {\n    check(50, 10);\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    check(5, 5);\n}\n#[test]\nfn u() {\n    assert_eq!(F(50), 10);\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    check(5, 5);\n    if std::env::args().count() > 0 {\n        check(50, 10);\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    check(5, 5);\n    (1..60).step_by(20).filter(|n| *n > 20).for_each(|n| check(n, 10));\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    let mut at = 5;\n    for step in [0, 45] {\n        at += step;\n        check(at, at.min(10));\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\nfn outer(n: i64) {\n    check(n + 40, 10);\n}\n#[test]\nfn t() {\n    check(5, 5);\n    outer(5);\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for (x, want) in [(5, 5), (3, 3)] {\n        assert_eq!(F(x), want);\n        assert_eq!(F(x * 10), 10);\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for a in [1, 5] {\n        for b in [1, 5] {\n            assert_eq!(F(a * b), [1, 5, 10][usize::from(a > 1) + usize::from(b > 1)]);\n        }\n    }\n}",
    ),
    (
        Alike,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for a in [1, 2] {\n        for b in [3, 4] {\n            assert_eq!(F(a * b), a * b);\n        }\n    }\n}",
    ),
    (
        Alike,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[track_caller]\nfn check(n: i64, want: i64) {\n    let got = F(n);\n    assert_eq!(got, want);\n    assert!(got == want);\n}\n#[test]\nfn t() {\n    check(5, 5);\n    check(-3, -3);\n}",
    ),
    // Another module's test of the same name runs the check on another input.
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "pub fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    check(5, 5);\n}\nmod more {\n    #[test]\n    fn t() {\n        super::check(50, 10);\n    }\n}",
    ),
    (
        Alike,
        "(n: i64, rate: Option<i64>) -> i64",
        [
            "n * rate.unwrap_or(10) / 100",
            "n * rate.unwrap_or(20) / 100",
        ],
        "#[test]\nfn t() {\n    assert_eq!(F(100, Some(10)), 10);\n}",
    ),
    (
        Apart,
        "(n: i64, rate: Option<i64>) -> i64",
        [
            "n * rate.unwrap_or(10) / 100",
            "n * rate.unwrap_or(20) / 100",
        ],
        "#[test]\nfn t() {\n    assert_eq!(F(100, None), 20);\n}",
    ),
    (
        Alike,
        "(s: &str) -> bool",
        ["s.to_lowercase() == \"yes\"", "s == \"yes\""],
        "#[test]\nfn t() {\n    assert_eq!(F(\"yes\"), true);\n}",
    ),
    (
        Apart,
        "(s: &str) -> bool",
        ["s.to_lowercase() == \"yes\"", "s == \"yes\""],
        "#[test]\nfn t() {\n    assert_eq!(F(\"YES\"), false);\n}",
    ),
    (
        Alike,
        "(s: &str) -> bool",
        ["s.to_lowercase() == \"yes\"", "s == \"yes\""],
        "#[test]\nfn t() {\n    assert!(F(\"yes\"));\n    assert!(!F(\"no\"));\n}",
    ),
    (
        Apart,
        "(s: &str) -> String",
        ["s.trim().to_lowercase()", "s.to_lowercase()"],
        "#[test]\nfn t() {\n    assert_eq!(F(\" Ab\"), \" ab\");\n}",
    ),
    (
        Alike,
        "(s: &str) -> String",
        ["s.trim().to_lowercase()", "s.to_lowercase()"],
        "#[test]\nfn t() {\n    assert_eq!(F(\"Ab\"), \"ab\");\n}",
    ),
    (
        Alike,
        "(s: Option<&str>) -> String",
        [
            "s.unwrap_or(\"none\").to_string()",
            "s.unwrap_or(\"nobody\").to_string()",
        ],
        "#[test]\nfn t() {\n    assert_eq!(F(Some(\"Bo\")), \"Bo\");\n}",
    ),
    (
        Apart,
        "(s: Option<&str>) -> String",
        [
            "s.unwrap_or(\"none\").to_string()",
            "s.unwrap_or(\"nobody\").to_string()",
        ],
        "#[test]\nfn t() {\n    assert_eq!(F(Some(\"Bo\")), \"Bo\");\n    assert_eq!(F(None), \"nobody\");\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "#[test]\nfn t() {\n    for x in [5, 50] {\n        if F(x) != x.min(10) {\n            panic!(\"{x}\");\n        }\n        assert_eq!(F(5), 5);\n    }\n}",
    ),
    (
        Apart,
        "(n: i64) -> i64",
        ["n.min(10)", "n.min(20)"],
        "fn check(n: i64, want: i64) {\n    assert_eq!(F(n), want);\n}\n#[test]\nfn t() {\n    let n = 45;\n    check(5, 5);\n    check(n + 5, 10);\n}",
    ),
];

fn library(version: usize) -> String {
    let mut source = String::new();
    for (index, (_, signature, change, tests)) in ROWS.iter().enumerate() {
        let tests = tests
            .replace("F(", &format!("owner_{index}("))
            .replace("check(", &format!("check_{index}("))
            .replace("outer(", &format!("outer_{index}("));
        source.push_str(&format!(
            "pub fn owner_{index}{signature} {{\n    {}\n}}\n#[cfg(test)]\nmod tests_{index} {{\nuse super::*;\n{tests}\n}}\n\n",
            change[version]
        ));
    }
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
fn a_check_or_a_table_whose_inputs_agree_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-check-cases-21474-{}", std::process::id()));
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
        .env("RIPR_CHECK_FINDINGS_BYTES", "0")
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
    for (index, (reading, _, [old, new], tests)) in ROWS.iter().enumerate() {
        let owner = format!("pub fn owner_{index}(");
        let line = after
            .lines()
            .position(|line| line.starts_with(&owner))
            .ok_or("every row has its function")?
            + 2;
        // Every finding of an `Alike` row loses the credit, a deleted call and a
        // changed condition too. In an `Apart` row the returned value keeps it.
        let (expected, family) = match reading {
            Alike => ("weakly_exposed", None),
            Apart => ("exposed", Some("return_value")),
        };
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                let probe = |field: &str| finding.pointer(field);
                probe("/probe/line").and_then(Value::as_u64) == Some(line as u64)
                    && family.is_none_or(|family| {
                        probe("/probe/family").and_then(Value::as_str) == Some(family)
                    })
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .filter(|class| *class != "infection_unknown")
            .collect();
        if classes.is_empty() || classes.iter().any(|class| *class != expected) {
            wrong.push(format!(
                "{old} to {new} in {tests}: {classes:?}, expected {expected}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
