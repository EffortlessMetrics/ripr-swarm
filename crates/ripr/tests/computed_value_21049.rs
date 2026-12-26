//! #21049: a changed line that reads a value the owner computes (`let text =
//! value.trim();`, then `text.len() <= 3`) is credited when an assertion states
//! what only one of the two versions returns.
//!
//! `F` stands for the owner and `N` for the test. `cargo test` ran every row
//! on both versions when the table was written: each `CREDITED` test passes on
//! one version and fails on the other. The `KEPT` tests pass on both, fail on
//! both or need something the reading leaves out (a loop, another function).

use serde_json::Value;
use std::path::Path;
use std::process::Command;

struct Row {
    name: &'static str,
    /// The owner, with `@@` for the changed expression.
    owner: &'static str,
    old: &'static str,
    new: &'static str,
    test: &'static str,
}

const CREDITED: &[Row] = &[
    Row {
        name: "trim old",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(" abc "), "short");
    }
"#,
    },
    Row {
        name: "trim new",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(" abc "), "ABC");
    }
"#,
    },
    Row {
        name: "trim swapped",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!("short", F(" abc "));
    }
"#,
    },
    Row {
        name: "flag local",
        owner: r#"pub fn F(n: u32, limit: u32) -> u32 {
    let scaled = n * 2;
    let over = @@;
    if over { scaled - limit } else { 0 }
}"#,
        old: r#"scaled > limit"#,
        new: r#"scaled >= limit + 2"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(3, 5), 1);
    }
"#,
    },
    Row {
        name: "suffix",
        owner: r#"pub fn F(name: &str, count: u32) -> String {
    let suffix = @@;
    format!("{}{}", name, suffix)
}"#,
        old: r#"if count == 1 { "" } else { "s" }"#,
        new: r#"if count <= 1 { "" } else { "s" }"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F("item", 0), "items");
    }
"#,
    },
    Row {
        name: "option",
        owner: r#"pub fn F(n: u32) -> Option<u32> {
    let half = n / 2;
    if @@ { Some(half) } else { None }
}"#,
        old: r#"half > 3"#,
        new: r#"half >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(6), None);
    }
"#,
    },
    Row {
        name: "option some",
        owner: r#"pub fn F(n: u32) -> Option<u32> {
    let half = n / 2;
    if @@ { Some(half) } else { None }
}"#,
        old: r#"half > 3"#,
        new: r#"half >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(6), Some(3));
    }
"#,
    },
    Row {
        name: "result ok",
        owner: r#"pub fn F(n: u32) -> Result<u32, String> {
    let half = n / 2;
    if @@ { Ok(half) } else { Err(String::from("small")) }
}"#,
        old: r#"half > 3"#,
        new: r#"half >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(6), Ok(3));
    }
"#,
    },
    Row {
        name: "result is_ok",
        owner: r#"pub fn F(n: u32) -> Result<u32, String> {
    let half = n / 2;
    if @@ { Ok(half) } else { Err(String::from("small")) }
}"#,
        old: r#"half > 3"#,
        new: r#"half >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(6).is_ok(), true);
    }
"#,
    },
    Row {
        name: "bool assert",
        owner: r#"pub fn F(value: &str) -> bool {
    let text = value.trim();
    @@
}"#,
        old: r#"text.len() > 3"#,
        new: r#"text.len() >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert!(F(" abc "));
    }
"#,
    },
    Row {
        name: "bool negated",
        owner: r#"pub fn F(value: &str) -> bool {
    let text = value.trim();
    @@
}"#,
        old: r#"text.len() > 3"#,
        new: r#"text.len() >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F(" abc "));
    }
"#,
    },
    Row {
        name: "let result",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        let got = F(" abc ");
        assert_eq!(got, "short");
    }
"#,
    },
    Row {
        name: "a set of different numbers",
        owner: r#"pub fn F(ids: &[u32]) -> bool {
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    @@
}"#,
        old: r#"unique.len() > 2"#,
        new: r#"unique.len() > 3"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F(&[4, 5, 6]));
    }
"#,
    },
    Row {
        name: "the bytes of a collected text",
        owner: r#"pub fn F(word: &str) -> bool {
    let text = word.chars().collect::<String>();
    @@
}"#,
        old: r#"text.len() >= 2"#,
        new: r#"text.len() > 2"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F("é"));
    }
"#,
    },
    Row {
        name: "a collected vector",
        owner: r#"pub fn F(ids: &[u32]) -> bool {
    let large: Vec<_> = ids.iter().filter(|id| **id > 3).collect();
    @@
}"#,
        old: r#"large.len() > 1"#,
        new: r#"large.len() > 2"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F(&[4, 4, 1]));
    }
"#,
    },
];

const KEPT: &[Row] = &[
    Row {
        name: "trim off boundary",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(" ab "), "short");
    }
"#,
    },
    Row {
        name: "trim wrong pin",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(" abc "), "other");
    }
"#,
    },
    Row {
        name: "flag local agree",
        owner: r#"pub fn F(n: u32, limit: u32) -> u32 {
    let scaled = n * 2;
    let over = @@;
    if over { scaled - limit } else { 0 }
}"#,
        old: r#"scaled > limit"#,
        new: r#"scaled >= limit + 2"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(5, 3), 7);
    }
"#,
    },
    Row {
        name: "suffix other",
        owner: r#"pub fn F(name: &str, count: u32) -> String {
    let suffix = @@;
    format!("{}{}", name, suffix)
}"#,
        old: r#"if count == 1 { "" } else { "s" }"#,
        new: r#"if count <= 1 { "" } else { "s" }"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F("item", 2), "items");
    }
"#,
    },
    Row {
        name: "option away",
        owner: r#"pub fn F(n: u32) -> Option<u32> {
    let half = n / 2;
    if @@ { Some(half) } else { None }
}"#,
        old: r#"half > 3"#,
        new: r#"half >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(9), Some(4));
    }
"#,
    },
    Row {
        name: "result is_ok away",
        owner: r#"pub fn F(n: u32) -> Result<u32, String> {
    let half = n / 2;
    if @@ { Ok(half) } else { Err(String::from("small")) }
}"#,
        old: r#"half > 3"#,
        new: r#"half >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(8).is_ok(), true);
    }
"#,
    },
    Row {
        name: "bool away",
        owner: r#"pub fn F(value: &str) -> bool {
    let text = value.trim();
    @@
}"#,
        old: r#"text.len() > 3"#,
        new: r#"text.len() >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F(" ab "));
    }
"#,
    },
    Row {
        name: "len hides",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(" abc ").is_empty(), false);
    }
"#,
    },
    Row {
        name: "under an if",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        if std::env::var("X").is_ok() { assert_eq!(F(" abc "), "short"); }
    }
"#,
    },
    Row {
        name: "after return",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        if std::env::var("X").is_err() { return; }
        assert_eq!(F(" abc "), "short");
    }
"#,
    },
    Row {
        name: "ignored",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    #[ignore]
    fn N() {
        assert_eq!(F(" abc "), "short");
    }
"#,
    },
    Row {
        name: "should panic",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    #[should_panic]
    fn N() {
        assert_eq!(F(" abc "), "other");
        assert_eq!(F(" abc "), "short");
    }
"#,
    },
    Row {
        name: "not equal",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_ne!(F(" abc "), "other");
    }
"#,
    },
    Row {
        name: "loop",
        owner: r#"pub fn F(value: &str) -> u32 {
    let mut count = 0;
    for letter in value.chars() {
        if letter == 'a' { count += 1; }
    }
    if @@ { 1 } else { 0 }
}"#,
        old: r#"count > 1"#,
        new: r#"count >= 1"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F("a"), 0);
    }
"#,
    },
    Row {
        name: "helper",
        owner: r#"pub fn F(value: &str) -> u32 {
    let size = measure(value);
    if @@ { 1 } else { 0 }
}"#,
        old: r#"size > 3"#,
        new: r#"size >= 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F("abc"), 0);
    }
"#,
    },
    Row {
        name: "local shadows",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        fn F(_: &str) -> String { "short".to_string() }
        assert_eq!(F(" abc "), "short");
    }
"#,
    },
    Row {
        name: "contradicted by its neighbour",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(" abc "), "short");
        assert_eq!(F(" abc "), "ABC");
    }
"#,
    },
    Row {
        name: "contradicted by an inequality",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_ne!(F(" abc "), "short");
        assert_eq!(F(" abc "), "short");
    }
"#,
    },
    Row {
        name: "beside a statement that always fails",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        assert_eq!(F(" abc "), "short");
        assert_eq!(1, 2);
    }
"#,
    },
    Row {
        name: "overwritten through a method",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        let mut got = F(" abc ");
        got.clone_from(&"short".to_string());
        assert_eq!(got, "short");
    }
"#,
    },
    Row {
        name: "inside another function",
        owner: r#"pub fn F(value: &str) -> String {
    let text = value.trim();
    if @@ {
        return "short".to_string();
    }
    text.to_uppercase()
}"#,
        old: r#"text.len() <= 3"#,
        new: r#"text.len() < 3"#,
        test: r#"    #[test]
    fn N() {
        #[test]
        fn inner() {
            assert_eq!(F(" abc "), "short");
        }
        let _ = F(" abc ");
    }
"#,
    },
    Row {
        name: "a number that overflows its inferred type",
        owner: r#"pub fn F(high: bool, bound: u8) -> bool {
    let half = ((if high { 255 } else { 0 }) + 1) / 2;
    @@
}"#,
        old: r#"half < bound"#,
        new: r#"half <= bound"#,
        test: r#"    #[test]
    fn N() {
        assert!(F(true, 128));
    }
"#,
    },
    Row {
        name: "a set that drops a duplicate",
        owner: r#"pub fn F(ids: &[u32]) -> bool {
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    @@
}"#,
        old: r#"unique.len() > 2"#,
        new: r#"unique.len() > 3"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F(&[4, 4, 5]));
    }
"#,
    },
    Row {
        name: "a sorted set that drops a duplicate",
        owner: r#"pub fn F(ids: &[u32]) -> bool {
    let count = ids.iter().collect::<std::collections::BTreeSet<_>>().len();
    @@
}"#,
        old: r#"count > 2"#,
        new: r#"count > 3"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F(&[4, 4, 5]));
    }
"#,
    },
    Row {
        name: "a set behind another name",
        owner: r#"type Unique = std::collections::BTreeSet<u32>;
pub fn F(ids: &[u32]) -> bool {
    let unique: Unique = ids.iter().copied().collect();
    @@
}"#,
        old: r#"unique.len() > 2"#,
        new: r#"unique.len() > 3"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F(&[4, 4, 5]));
    }
"#,
    },
    Row {
        name: "a letter wider than one byte",
        owner: r#"pub fn F(word: &str) -> bool {
    let text = word.chars().collect::<String>();
    @@
}"#,
        old: r#"text.len() < 2"#,
        new: r#"text.len() < 1"#,
        test: r#"    #[test]
    fn N() {
        assert!(!F("é"));
    }
"#,
    },
];

/// The library on one version, and the line each row changes.
fn library(rows: &[Row], new: bool) -> (String, Vec<usize>) {
    let mut source = String::from("fn measure(value: &str) -> usize {\n    value.len()\n}\n\n");
    let mut lines = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let owner = row.owner.replace("F(", &format!("owner_{index}("));
        let above = source.lines().count();
        lines.extend(
            owner
                .lines()
                .position(|line| line.contains("@@"))
                .map(|at| above + at + 1),
        );
        source.push_str(&owner.replace("@@", if new { row.new } else { row.old }));
        source.push_str("\n\n");
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for (index, row) in rows.iter().enumerate() {
        source.push_str(
            &row.test
                .replace("fn N()", &format!("fn case_{index}()"))
                .replace("F(", &format!("owner_{index}(")),
        );
        source.push('\n');
    }
    source.push_str("}\n");
    (source, lines)
}

fn write(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|err| format!("{}: {err}", path.display()))
}

/// The findings of one run over every row, and the line of each row.
fn check(rows: &[Row]) -> Result<(Vec<Value>, Vec<usize>), String> {
    let (old, lines) = library(rows, false);
    let (new, _) = library(rows, true);
    if lines.len() != rows.len() {
        return Err("a row changes no line".to_string());
    }
    Ok((report(&old, &new, &lines)?, lines))
}

/// The findings of one run over a library whose `lines` differ.
fn report(old: &str, new: &str, lines: &[usize]) -> Result<Vec<Value>, String> {
    let mut diff =
        String::from("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n");
    for line in lines {
        let at = |source: &str| source.lines().nth(line - 1).map(str::to_string);
        let (before, after) = at(old).zip(at(new)).ok_or("the line is in both")?;
        diff.push_str(&format!("@@ -{line} +{line} @@\n-{before}\n+{after}\n"));
    }
    let dir = tempfile::tempdir().map_err(|err| format!("temp dir: {err}"))?;
    write(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(dir.path(), "src/lib.rs", new)?;
    write(dir.path(), "change.diff", &diff)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(dir.path())
        .arg("--diff")
        .arg(dir.path().join("change.diff"))
        .output()
        .map_err(|err| format!("run ripr: {err}"))?;
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("{err}: {}", String::from_utf8_lossy(&output.stderr)))?;
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("the report has findings")?;
    Ok(findings.clone())
}

/// The rows whose findings are not all credited, or not all uncredited.
fn misread(rows: &[Row], credited: bool) -> Result<Vec<String>, String> {
    let (findings, lines) = check(rows)?;
    Ok(rows
        .iter()
        .zip(lines)
        .filter_map(|(row, line)| {
            let classes: Vec<&str> = findings
                .iter()
                .filter(|finding| {
                    finding.pointer("/probe/line").and_then(Value::as_u64)
                        == u64::try_from(line).ok()
                })
                .filter_map(|finding| finding.get("classification")?.as_str())
                .collect();
            let as_wanted = !classes.is_empty()
                && classes
                    .iter()
                    .all(|class| (*class == "exposed") == credited);
            (!as_wanted).then(|| format!("{}: {classes:?}", row.name))
        })
        .collect())
}

#[test]
fn an_assertion_that_states_one_versions_value_is_credited() -> Result<(), String> {
    assert_eq!(misread(CREDITED, true)?, Vec::<String>::new());
    Ok(())
}

#[test]
fn an_assertion_that_does_not_is_left_alone() -> Result<(), String> {
    assert_eq!(misread(KEPT, false)?, Vec::<String>::new());
    Ok(())
}

/// Two changed lines in one function, and which of them the test notices. The
/// line it does not run must stay uncredited whichever of the two it is.
#[test]
fn a_test_credits_only_the_changed_line_it_notices() -> Result<(), String> {
    let source = |high: &str, low: &str, test: &str| {
        format!(
            "pub fn f(n: u32) -> u32 {{\n    if n > 5 {{\n        {high}\n    }} else {{\n        {low}\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {test}\n    }}\n}}\n"
        )
    };
    for (test, credited) in [
        ("assert_eq!(f(9), 11);", [true, false]),
        ("assert_eq!(f(2), 8);", [false, true]),
    ] {
        let old = source("n + 1", "n * 3 + 1", test);
        let new = source("n + 2", "n * 3 + 2", test);
        let findings = report(&old, &new, &[3, 5])?;
        for (line, credited) in [3, 5].into_iter().zip(credited) {
            let classes: Vec<&str> = findings
                .iter()
                .filter(|finding| {
                    finding.pointer("/probe/line").and_then(Value::as_u64) == Some(line)
                })
                .filter_map(|finding| finding.get("classification")?.as_str())
                .collect();
            if classes.is_empty()
                || classes
                    .iter()
                    .any(|class| (*class == "exposed") != credited)
            {
                return Err(format!("{test} line {line}: {classes:?}"));
            }
        }
    }
    Ok(())
}

#[test]
fn the_finding_names_the_assertion_and_both_results() -> Result<(), String> {
    let (findings, _) = check(CREDITED.get(..1).ok_or("no row")?)?;
    let report = Value::from(findings).to_string().replace('\\', "");
    let wanted = "The exact assertion at src/lib.rs:19 tells the two versions of `owner_0` apart: `\"short\"` with the old line and `\"ABC\"` with the new one";
    if report.contains(wanted) {
        Ok(())
    } else {
        Err(report)
    }
}
