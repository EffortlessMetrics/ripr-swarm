//! #20422: an expected value a helper builds through the changed owner moves
//! with the asserted one, so the test passes on both versions. The plain
//! comparison was not credited; the same comparison through `.to_vec()`,
//! `[..]`, `.contains(..)` or an inline `format!("{got:?}")` was.
//!
//! `cargo test` ran every row on both versions when the table was written:
//! the `Together` tests pass on both, the `Apart` tests fail after the edit.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The changed owner builds both sides.
    Together,
    /// The expected side does not run the owner.
    Apart,
}
use Reading::{Apart, Together};

/// The statements after `c.add(20)`, which pushes `21` and after the edit
/// `20`. `make_bag` runs the owner, `fixed` does not.
const ROWS: &[(Reading, &str)] = &[
    (Together, r##"assert_eq!(c.items, make_bag(20).items);"##),
    (
        Together,
        r##"assert_eq!(c.items.to_vec(), make_bag(20).items.to_vec());"##,
    ),
    (
        Together,
        r##"assert_eq!(c.items.to_vec(), make_bag(20).items);"##,
    ),
    (
        Together,
        r##"let exp = make_bag(20).items.to_vec(); assert_eq!(c.items.to_vec(), exp);"##,
    ),
    (
        Together,
        r##"assert_eq!(&c.items[..], &make_bag(20).items[..]);"##,
    ),
    (
        Together,
        r##"assert_eq!(&c.items[..], make_bag(20).items);"##,
    ),
    (
        Together,
        r##"assert_eq!(c.items.as_slice(), &make_bag(20).items[..]);"##,
    ),
    (
        Together,
        r##"assert_eq!(c.items.contains(&21), make_bag(20).items.contains(&21));"##,
    ),
    (
        Together,
        r##"let got = &c.items; let exp = make_bag(20).items; assert_eq!(format!("{got:?}"), format!("{exp:?}"));"##,
    ),
    (
        Together,
        r##"let got = &c.items; let exp = make_bag(20).items; assert_eq!(format!("{:?}", got), format!("{:?}", exp));"##,
    ),
    (
        Together,
        r##"let got = &c.items; let exp = make_bag(20).items; assert_eq!(*got, exp);"##,
    ),
    (
        Together,
        r##"let exp = make_bag(20).items; assert_eq!(format!("{:?}", c.items), format!("{exp:?}"));"##,
    ),
    (Apart, r##"assert_eq!(c.items, vec![21]);"##),
    (Apart, r##"assert_eq!(c.items.to_vec(), vec![21]);"##),
    (Apart, r##"assert_eq!(&c.items[..], &[21]);"##),
    (Apart, r##"assert_eq!(&c.items[..], &fixed().items[..]);"##),
    (
        Apart,
        r##"assert_eq!(c.items.to_vec(), fixed().items.to_vec());"##,
    ),
    (
        Apart,
        r##"let exp = vec![21]; assert_eq!(c.items.to_vec(), exp);"##,
    ),
    (
        Apart,
        r##"let got = &c.items; let exp = vec![21]; assert_eq!(format!("{got:?}"), format!("{exp:?}"));"##,
    ),
    (
        Apart,
        r##"let got = &c.items; assert_eq!(format!("{got:?}"), "[21]");"##,
    ),
    (Apart, r##"assert_eq!(c.items.contains(&21), true);"##),
    (
        Apart,
        r##"assert_eq!(c.items.contains(&21), fixed().items.contains(&21));"##,
    ),
    (Apart, r##"assert_eq!(c.items, fixed().items);"##),
    // The first line passes on both versions; the pin after it does not. The
    // view only reads the collection, so the pin keeps its own credit.
    (
        Apart,
        r##"assert_eq!(c.items.to_vec(), make_bag(20).items.to_vec()); assert_eq!(c.items, [21]);"##,
    ),
    (
        Apart,
        r##"assert_eq!(&c.items[..], &make_bag(20).items[..]); assert_eq!(c.items, [21]);"##,
    ),
    // A local bound to a module-qualified call is refused as the local, not
    // credited because the call it holds is not read inline.
    (
        Together,
        r##"let exp = app::make_bag(20).items; assert_eq!(c.items, exp);"##,
    ),
    (
        Together,
        r##"let exp = app::make_bag(20).items; assert_eq!(format!("{:?}", c.items), format!("{:?}", exp));"##,
    ),
    (
        Together,
        r##"let exp = make_bag(20).items; assert_eq!(format!("{:?}", c.items), format!("{:?}", exp));"##,
    ),
    (
        Apart,
        r##"let exp = vec![21]; assert_eq!(format!("{:?}", c.items), format!("{:?}", exp));"##,
    ),
    (
        Together,
        r##"let got = &c.items; let exp = app::make_bag(20).items; assert_eq!(format!("{got:?}"), format!("{exp:?}"));"##,
    ),
    // The formatted string may be saved in a local first.
    (
        Together,
        r##"let got = &c.items; let exp = make_bag(20).items; let rendered = format!("{got:?}"); assert_eq!(rendered, format!("{exp:?}"));"##,
    ),
    (
        Together,
        r##"let got = &c.items; let exp = app::make_bag(20).items; let rendered = format!("{got:?}"); assert_eq!(rendered, format!("{exp:?}"));"##,
    ),
    (
        Apart,
        r##"let got = &c.items; let exp = vec![21]; let rendered = format!("{got:?}"); assert_eq!(rendered, format!("{exp:?}"));"##,
    ),
    (
        Together,
        r##"let got = &c.items; let exp = make_bag(20).items; let left = format!("{got:?}"); let right = format!("{exp:?}"); assert_eq!(left, right);"##,
    ),
    (
        Together,
        r##"let got = &c.items; let exp = app::make_bag(20).items; let left = format!("{got:?}"); let right = format!("{exp:?}"); assert_eq!(left, right);"##,
    ),
    (
        Apart,
        r##"let got = &c.items; let exp = vec![21]; let left = format!("{got:?}"); let right = format!("{exp:?}"); assert_eq!(left, right);"##,
    ),
    // A write between the two is still a write.
    (
        Together,
        r##"assert_eq!(c.items.to_vec(), make_bag(20).items.to_vec()); c.items[..].fill(21); assert_eq!(c.items, [21]);"##,
    ),
];

/// The names of row `index`, so that every row changes its own owner.
fn named(text: &str, index: usize) -> String {
    text.replace("Bag", &format!("Bag{index}"))
        .replace("make_bag(", &format!("make_bag_{index}("))
        .replace("fixed(", &format!("fixed_{index}("))
        .replace("add(", &format!("add_{index}("))
}

/// The library with every owner pushing `pushed`.
fn library(pushed: &str) -> String {
    let mut source = String::new();
    for (index, _) in ROWS.iter().enumerate() {
        source.push_str(&named(
            &format!(
                "pub struct Bag {{\n    pub items: Vec<u32>,\n}}\n\n\
                 impl Bag {{\n    pub fn new() -> Self {{\n        Bag {{ items: Vec::new() }}\n    }}\n\n    \
                 pub fn add(&mut self, x: u32) {{\n        self.items.push({pushed});\n    }}\n}}\n\n\
                 pub fn make_bag(x: u32) -> Bag {{\n    let mut bag = Bag::new();\n    bag.add(x);\n    bag\n}}\n\n\
                 pub fn fixed() -> Bag {{\n    Bag {{ items: vec![21] }}\n}}\n\n"
            ),
            index,
        ));
    }
    source
}

fn tests() -> String {
    let mut source = String::from("use app::*;\n\n");
    for (index, (_, statements)) in ROWS.iter().enumerate() {
        let statements = named(statements, index).replace("; ", ";\n    ");
        source.push_str(&format!(
            "#[test]\nfn row_{index}() {{\n    let mut c = Bag{index}::new();\n    c.add_{index}(20);\n    {statements}\n}}\n\n"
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
fn an_expected_value_the_owner_builds_is_not_credited_through_a_view() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-helper-view-20422-{}", std::process::id()));
    let (before, after) = (library("x + 1"), library("x"));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &after)?;
    write(&root.join("tests/api.rs"), &tests())?;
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
    let mut wrong = Vec::new();
    for (index, (reading, test)) in ROWS.iter().enumerate() {
        let owner = format!("add_{index}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
                text("/probe/family") == Some("side_effect")
                    && text("/canonical_gap/owner")
                        .is_some_and(|name| name.rsplit("::").next() == Some(owner.as_str()))
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let expected = match reading {
            Together => "weakly_exposed",
            Apart => "exposed",
        };
        if classes != [expected] {
            wrong.push(format!("{owner} {test}: {classes:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
