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
    let mut source = String::from("//- tests/rows.rs\nuse app::*;\n");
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

/// The classes of the changed returned values of each owner, by its number. Each
/// file of `tests` starts with `//- ` and its path.
fn classes(name: &str, before: &str, after: &str, tests: &str) -> Result<Vec<Vec<String>>, String> {
    let root = std::env::temp_dir().join(format!("ripr-{name}-20831-{}", std::process::id()));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), after)?;
    for file in tests.split("//- ").skip(1) {
        let (path, text) = file.split_once('\n').ok_or("a file without a text")?;
        write(&root.join(path), text)?;
    }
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
        // #21796 reads a bare text at another exit, so the last five hold a `Some`.
        let forms = [
            ["&'static str", "", ""],
            ["Option<&'static str>", "Some(", ")"],
        ];
        for index in 2..10 {
            let [of, some, end] = forms[usize::from(index > 4)];
            source.push_str(&format!(
                "pub fn owner_{index}(n: u64) -> {of} {{\n    if n == 0 {{\n        return {some}\"{zero}\"{end};\n    }}\n    {some}\"0sec\"{end}\n}}\n\n"
            ));
        }
        source.push_str("pub fn padded(n: u64) -> String {\n    format!(\"{:>5}\", owner_5(n).unwrap_or(\"\"))\n}\n");
        source
    };
    let mut tests = String::from(
        "//- tests/rows.rs\nuse app::*;\nuse app::owner_4 as renamed;\n\nfn pins(n: u64) {\n    assert_eq!(owner_3(n), \"0sec\");\n}\n",
    );
    // #20277 reads a call with a plain literal as one that leaves before the
    // changed line and counts only assertions on the function beside it, so the
    // last five hand over a computed number, which that reading leaves alone.
    for (index, body) in [
        "assert_eq!(owner_0(4), \"8\");",
        "assert_eq!(owner_1(4), \"many\");",
        "assert_eq!(owner_2(3), \"0sec\");",
        "assert_eq!(owner_2(0), \"0sec\");",
        "assert_eq!(owner_3(3), \"0sec\");",
        "pins(0);",
        "assert_eq!(owner_4(3), \"0sec\");",
        "assert_eq!(renamed(0), \"0sec\");",
        "assert_eq!(owner_5(1 + 2), Some(\"0sec\"));",
        "assert_eq!(padded(0), \" 0sec\");",
        "assert_eq!(owner_6(1 + 2), Some(\"0sec\"));",
        "if owner_6(0) != Some(\"0sec\") {\n        panic!(\"no\");\n    }",
        "assert_eq!(owner_7(1 + 2), Some(\"0sec\"));",
        "let got = owner_7(0);\n    if got != Some(\"0sec\") {\n        panic!(\"no\");\n    }",
        "assert_eq!(owner_8(1 + 2), Some(\"0sec\"));",
        "assert!(owner_8(0).unwrap_or(\"\").len() > 2);",
        "assert_eq!(owner_9(1 + 2), Some(\"0sec\"));",
        "match owner_9(0) {\n        Some(\"0sec\") => {}\n        other => panic!(\"{other:?}\"),\n    }",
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

/// What stands beside an owner in `src/lib.rs`, and the other files. A test in
/// `tests/t.rs` names the owner, `owner_0(2)`, and passes on both versions.
type Caller = (Reading, &'static str, &'static str);

const CALLERS: &[Caller] = &[
    // The caller stands beside the owner, its test in a file of its own.
    (
        Apart,
        "pub fn total(n: u32) -> u32 { owner_0(n) + 1 }\n",
        "//- tests/u.rs\nuse app::total;\n#[test]\nfn u() { assert_eq!(total(3), 6); }\n",
    ),
    // Both stand elsewhere.
    (
        Apart,
        "pub mod sums;\n",
        "//- src/sums.rs\npub fn total(n: u32) -> u32 { crate::owner_0(n) + 1 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn u() { assert_eq!(super::total(3), 6); }\n}\n",
    ),
    // Two callers in two files.
    (
        Apart,
        "pub mod sums;\npub mod bill;\n",
        "//- src/sums.rs\npub fn total(n: u32) -> u32 { crate::owner_0(n) + 1 }\n//- src/bill.rs\npub fn due(n: u32) -> u32 { crate::sums::total(n) * 2 }\n//- tests/u.rs\nuse app::bill::due;\n#[test]\nfn u() { assert_eq!(due(3), 12); }\n",
    ),
    // The import renames the caller.
    (
        Apart,
        "pub mod sums;\n",
        "//- src/sums.rs\npub fn total(n: u32) -> u32 { crate::owner_0(n) + 1 }\n//- tests/u.rs\nuse app::sums::total as sum;\n#[test]\nfn u() { assert_eq!(sum(3), 6); }\n",
    ),
    // A method runs the owner.
    (
        Apart,
        "pub mod cart;\n",
        "//- src/cart.rs\npub struct Cart(pub u32);\nimpl Cart {\n    pub fn total(&self) -> u32 { crate::owner_0(self.0) }\n}\n//- tests/u.rs\nuse app::cart::Cart;\n#[test]\nfn u() { assert_eq!(Cart(3).total(), 5); }\n",
    ),
    // An operator runs the owner.
    (
        Apart,
        "pub mod cart;\n",
        "//- src/cart.rs\npub struct Cart(pub u32);\nimpl std::ops::Neg for Cart {\n    type Output = u32;\n    fn neg(self) -> u32 { crate::owner_0(self.0) }\n}\n//- tests/u.rs\nuse app::cart::Cart;\n#[test]\nfn u() { assert_eq!(-Cart(3), 5); }\n",
    ),
    // A constant holds the owner.
    (
        Apart,
        "pub mod table;\n",
        "//- src/table.rs\npub const PAD: fn(u32) -> u32 = crate::owner_0;\n//- tests/u.rs\nuse app::table::PAD;\n#[test]\nfn u() { assert_eq!(PAD(3), 5); }\n",
    ),
    // A format text captures the local that holds the result.
    (
        Apart,
        "",
        "//- tests/u.rs\nuse app::owner_0;\n#[test]\nfn u() {\n    let end = owner_0(3);\n    assert_eq!(format!(\"{end}\"), \"5\");\n}\n",
    ),
    // `cargo test` runs the example of a type.
    (
        Apart,
        "pub mod guide;\n",
        "//- src/guide.rs\n/// ```\n/// assert_eq!(app::owner_0(3), 5);\n/// ```\npub struct Guide;\n",
    ),
    (
        Apart,
        "pub mod guide;\n",
        "//- src/guide.rs\n#[doc = \"```\\nassert_eq!(app::owner_0(3), 5);\\n```\"]\npub struct Guide;\n",
    ),
    // Nothing runs this one, and prose is no example.
    (
        Alike,
        "pub mod guide;\n",
        "//- src/guide.rs\n/// See `owner_0(3)`.\n/// ```text\n/// owner_0(3) is 5\n/// ```\npub struct Guide;\n",
    ),
    // Nothing else runs the owner.
    (Alike, "", ""),
    // Another function has a test of its own.
    (
        Alike,
        "pub mod sums;\n",
        "//- src/sums.rs\npub fn total(n: u32) -> u32 { n + 1 }\n//- tests/u.rs\nuse app::sums::total;\n#[test]\nfn u() { assert_eq!(total(3), 4); }\n",
    ),
    // A caller no test runs.
    (
        Alike,
        "pub mod sums;\n",
        "//- src/sums.rs\npub fn total(n: u32) -> u32 { crate::owner_0(n) + 1 }\n",
    ),
    // The name is a parameter, a local and a field there.
    (
        Alike,
        "pub mod view;\n",
        "//- src/view.rs\npub struct View { pub owner_0: u32 }\npub fn width(owner_0: u32) -> u32 { owner_0 + 1 }\npub fn area(view: &View) -> u32 {\n    let owner_0 = view.owner_0;\n    owner_0 * 3\n}\n//- tests/u.rs\nuse app::view::{width, area, View};\n#[test]\nfn u() {\n    assert_eq!(width(3), 4);\n    assert_eq!(area(&View { owner_0: 2 }), 6);\n}\n",
    ),
    // A check of this name runs the owner in a file that no test of it is in.
    (
        Alike,
        "pub mod sums;\n",
        "//- src/sums.rs\npub fn total(n: u32) -> u32 { n + 1 }\n//- tests/checked.rs\nuse app::owner_0;\nfn check(n: u32, want: u32) { assert_eq!(owner_0(n), want); }\n//- tests/u.rs\nuse app::sums::total;\nfn check(n: u32, want: u32) { assert_eq!(total(n), want); }\n#[test]\nfn u() { check(3, 4); }\n",
    ),
    // A module below the file of a private caller tests it.
    (
        Apart,
        "pub mod sums;\n",
        "//- src/sums.rs\nfn total(n: u32) -> u32 { crate::owner_0(n) + 1 }\npub fn twice(n: u32) -> u32 { n + n }\n#[cfg(test)]\nmod tests;\n//- src/sums/tests.rs\n#[test]\nfn u() { assert_eq!(super::total(3), 6); }\n",
    ),
];

/// #20956: a test of another function that runs the owner may fail on the old
/// version, wherever the two stand. A file that only spells the owner's name
/// for a parameter, a local or a field runs nothing.
#[test]
fn a_test_of_a_caller_in_another_file_keeps_the_credit() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (index, (reading, beside, files)) in CALLERS.iter().enumerate() {
        let source = |change: &str| {
            format!("pub fn owner_0(n: u32) -> u32 {{\n    return n {change} 2;\n}}\n{beside}")
        };
        let tests = format!(
            "//- tests/t.rs\nuse app::owner_0;\n#[test]\nfn t() {{ assert_eq!(owner_0(2), 4); }}\n{files}"
        );
        let found = classes(
            &format!("caller-{index}"),
            &source("*"),
            &source("+"),
            &tests,
        )?;
        let expected = match reading {
            Alike => "weakly_exposed",
            Apart => "exposed",
        };
        if found != [[expected]] {
            wrong.push(format!("caller {index}: {found:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
