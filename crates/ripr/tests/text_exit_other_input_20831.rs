//! #20831: a changed `return "0sec"` read `exposed` from a test of another
//! input whose answer has the same text (`assert_eq!(f(3), "0sec")`). That test
//! passes on both versions, so the shared text is no evidence that the call
//! took the changed exit. A test whose call takes that exit keeps its credit.
//!
//! Each row is one owner whose first `"0s"` becomes `"0sec"` and one test of
//! it in `tests/`. `cargo test` ran every row on both versions when the table
//! was written: the `Alike` tests pass on both and the `Apart` tests fail on
//! the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The test's calls return one value on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owner's return type, its old body, and the test statements with `F` for
/// the owner's name.
type Row = (Reading, &'static str, &'static str, &'static str);

const TEXT: &str =
    "if n == 0 {\n        return \"0s\";\n    }\n    if n > 2 { \"0sec\" } else { \"0s\" }";
const SOME: &str = "if n == 0 {\n        return Some(\"0s\");\n    }\n    if n > 2 { Some(\"0sec\") } else { Some(\"0s\") }";
const BRANCH: &str = "if n > 2 {\n        \"0s\"\n    } else {\n        \"0sec\"\n    }";

const ROWS: &[Row] = &[
    (Alike, "&'static str", TEXT, "assert_eq!(F(3), \"0sec\");"),
    (
        Alike,
        "&'static str",
        TEXT,
        "let got = F(3);\n    assert_eq!(got, \"0sec\");",
    ),
    (
        Alike,
        "&'static str",
        TEXT,
        "assert_eq!(F(3), \"0sec\");\n    assert_eq!(F(1), \"0s\");",
    ),
    (Alike, "&'static str", TEXT, "assert_eq!(\"0sec\", F(3));"),
    (
        Alike,
        "String",
        "if n == 0 {\n        return \"0s\".to_string();\n    }\n    if n > 2 { \"0sec\".to_string() } else { \"0s\".to_string() }",
        "assert_eq!(F(3), \"0sec\");",
    ),
    (
        Alike,
        "Option<&'static str>",
        SOME,
        "assert_eq!(F(3), Some(\"0sec\"));",
    ),
    (
        Alike,
        "Result<&'static str, String>",
        "if n == 0 {\n        return Ok(\"0s\");\n    }\n    if n > 2 { Ok(\"0sec\") } else { Ok(\"0s\") }",
        "assert_eq!(F(3), Ok(\"0sec\"));",
    ),
    (Alike, "&'static str", BRANCH, "assert_eq!(F(1), \"0sec\");"),
    (
        Alike,
        "&'static str",
        "if n == 0 {\n        return \"0s\";\n    }\n    if n == 1 {\n        return \"0sec\";\n    }\n    \"many\"",
        "assert_eq!(F(1), \"0sec\");",
    ),
    (
        Alike,
        "&'static str",
        "if n == 0 {\n        return \"0s\";\n    }\n    match n {\n        1 => \"one\",\n        _ => \"0sec\",\n    }",
        "assert_eq!(F(3), \"0sec\");",
    ),
    (Apart, "&'static str", TEXT, "assert_eq!(F(0), \"0sec\");"),
    (
        Apart,
        "&'static str",
        TEXT,
        "let got = F(0);\n    assert_eq!(got, \"0sec\");",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "assert_eq!(F(3), \"0sec\");\n    assert_eq!(F(0), \"0sec\");",
    ),
    (
        Apart,
        "Option<&'static str>",
        SOME,
        "assert_eq!(F(0), Some(\"0sec\"));",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "assert_eq!((F(3), F(0)), (\"0sec\", \"0sec\"));",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "const ZERO: u64 = 0;\n    assert_eq!(F(ZERO), \"0sec\");",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "for n in [0, 3] {\n        assert_eq!(F(n), \"0sec\");\n    }",
    ),
    (Apart, "&'static str", BRANCH, "assert_eq!(F(3), \"0sec\");"),
];

fn library(changed: bool) -> String {
    let mut source = String::new();
    for (index, (_, returned, body, _)) in ROWS.iter().enumerate() {
        let body = if changed {
            body.replacen("\"0s\"", "\"0sec\"", 1)
        } else {
            body.to_string()
        };
        source.push_str(&format!(
            "pub fn owner_{index}(n: u64) -> {returned} {{\n    {body}\n}}\n\n"
        ));
    }
    source
}

fn tests() -> String {
    let mut source = String::from("use app::*;\n");
    for (index, (.., test)) in ROWS.iter().enumerate() {
        let test = test.replace("F(", &format!("owner_{index}("));
        source.push_str(&format!("\n#[test]\nfn row_{index}() {{\n    {test}\n}}\n"));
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

/// The classes of the changed returned values of each owner, by its number.
fn classes(name: &str, before: &str, after: &str, tests: &str) -> Result<Vec<Vec<String>>, String> {
    let root = std::env::temp_dir().join(format!("ripr-{name}-20831-{}", std::process::id()));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), after)?;
    write(&root.join("tests/rows.rs"), tests)?;
    write(&root.join("change.patch"), &patch(before, after))?;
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
    let mut classes = vec![Vec::new(); after.matches("pub fn owner_").count()];
    for finding in findings {
        let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
        let owner = text("/canonical_gap/owner").and_then(|owner| owner.strip_prefix("owner_"));
        if text("/probe/family") == Some("return_value")
            && let Some(of) = owner
                .and_then(|index| index.parse::<usize>().ok())
                .and_then(|index| classes.get_mut(index))
        {
            of.extend(text("/classification").map(str::to_string));
        }
    }
    Ok(classes)
}

#[test]
fn a_text_shared_with_another_exit_does_not_credit_a_changed_return() -> Result<(), String> {
    let found = classes("text-exit", &library(false), &library(true), &tests())?;
    let mut wrong = Vec::new();
    for (index, ((reading, .., test), classes)) in ROWS.iter().zip(found).enumerate() {
        let expected = match reading {
            Alike => "weakly_exposed",
            Apart => "exposed",
        };
        if classes != [expected] {
            wrong.push(format!(
                "owner_{index} {test}: {classes:?}, expected {expected}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// A rewrite that no input tells apart takes nothing from the test that pins
/// the value, and one test that tells the versions apart is enough, also where
/// it runs the function through a helper or another name, or checks the result
/// without an exact assertion.
#[test]
fn a_rewrite_and_a_change_another_test_notices_keep_their_credit() -> Result<(), String> {
    let source = |[doubled, more, zero]: [&str; 3]| {
        let mut source = format!(
            "pub fn owner_0(n: u64) -> String {{\n    ({doubled}).to_string()\n}}\n\npub fn owner_1(n: u64) -> &'static str {{\n    if {more} {{ \"many\" }} else {{ \"few\" }}\n}}\n\n"
        );
        for index in 2..10 {
            source.push_str(&format!(
                "pub fn owner_{index}(n: u64) -> &'static str {{\n    if n == 0 {{\n        return \"{zero}\";\n    }}\n    \"0sec\"\n}}\n\n"
            ));
        }
        source
            .push_str("pub fn padded(n: u64) -> String {\n    format!(\"{:>5}\", owner_5(n))\n}\n");
        source
    };
    let mut tests = String::from(
        "use app::*;\nuse app::owner_4 as renamed;\n\nfn pins(n: u64) {\n    assert_eq!(owner_3(n), \"0sec\");\n}\n",
    );
    for (index, body) in [
        "assert_eq!(owner_0(4), \"8\");",
        "assert_eq!(owner_1(4), \"many\");",
        "assert_eq!(owner_2(3), \"0sec\");",
        "assert_eq!(owner_2(0), \"0sec\");",
        "assert_eq!(owner_3(3), \"0sec\");",
        "pins(0);",
        "assert_eq!(owner_4(3), \"0sec\");",
        "assert_eq!(renamed(0), \"0sec\");",
        "assert_eq!(owner_5(3), \"0sec\");",
        "assert_eq!(padded(0), \" 0sec\");",
        "assert_eq!(owner_6(3), \"0sec\");",
        "if owner_6(0) != \"0sec\" {\n        panic!(\"no\");\n    }",
        "assert_eq!(owner_7(3), \"0sec\");",
        "let got = owner_7(0);\n    if got != \"0sec\" {\n        panic!(\"no\");\n    }",
        "assert_eq!(owner_8(3), \"0sec\");",
        "assert!(owner_8(0).len() > 2);",
        "assert_eq!(owner_9(3), \"0sec\");",
        "match owner_9(0) {\n        \"0sec\" => {}\n        other => panic!(\"{other}\"),\n    }",
    ]
    .iter()
    .enumerate()
    {
        tests.push_str(&format!("\n#[test]\nfn t_{index}() {{\n    {body}\n}}\n"));
    }
    let found = classes(
        "rewrite",
        &source(["n * 2", "n > 2", "0s"]),
        &source(["2 * n", "2 < n", "0sec"]),
        &tests,
    )?;
    let exposed = ["exposed".to_string()];
    assert_eq!(found[0], exposed, "a rewrite");
    assert!(
        found[1].iter().all(|class| class == "exposed"),
        "a turned comparison: {found:?}"
    );
    assert!(
        found[2..].iter().all(|classes| classes == &exposed),
        "a change another test notices: {found:?}"
    );
    Ok(())
}
