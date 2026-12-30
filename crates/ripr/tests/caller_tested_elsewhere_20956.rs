//! #20956: the tests that name an owner may all agree with both versions while
//! a test of another function that calls it fails on one. The finding keeps its
//! credit then, wherever the caller and its test stand. A file that only spells
//! the owner's name for a parameter, a local or a field runs nothing.
//!
//! `cargo test` ran every row on both versions when the table was written: the
//! `Apart` rows hold a test that fails on the old version, the `Alike` ones
//! pass on both.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// Every test passes on both versions.
    Alike,
    /// Some test tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// What `src/lib.rs` holds after the owner, and the other files of the crate.
type Row = (
    Reading,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const OWNER: &str = "pub fn padded(n: u32) -> u32 {\n    return n @ 2;\n}\n";
/// 2 gives 4 on both versions.
const AGREEING: &str = "use app::padded;\n#[test]\nfn t() { assert_eq!(padded(2), 4); }\n";

const ROWS: &[Row] = &[
    // The caller stands beside the owner, its test in a file of its own.
    (
        Apart,
        "pub fn total(n: u32) -> u32 { padded(n) + 1 }\n",
        &[(
            "tests/u.rs",
            "use app::total;\n#[test]\nfn u() { assert_eq!(total(3), 6); }\n",
        )],
    ),
    // Both stand elsewhere.
    (
        Apart,
        "pub mod sums;\n",
        &[(
            "src/sums.rs",
            "pub fn total(n: u32) -> u32 { crate::padded(n) + 1 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn u() { assert_eq!(super::total(3), 6); }\n}\n",
        )],
    ),
    // Two callers in two files.
    (
        Apart,
        "pub mod sums;\npub mod bill;\n",
        &[
            (
                "src/sums.rs",
                "pub fn total(n: u32) -> u32 { crate::padded(n) + 1 }\n",
            ),
            (
                "src/bill.rs",
                "pub fn due(n: u32) -> u32 { crate::sums::total(n) * 2 }\n",
            ),
            (
                "tests/u.rs",
                "use app::bill::due;\n#[test]\nfn u() { assert_eq!(due(3), 12); }\n",
            ),
        ],
    ),
    // The import renames the caller.
    (
        Apart,
        "pub mod sums;\n",
        &[
            (
                "src/sums.rs",
                "pub fn total(n: u32) -> u32 { crate::padded(n) + 1 }\n",
            ),
            (
                "tests/u.rs",
                "use app::sums::total as sum;\n#[test]\nfn u() { assert_eq!(sum(3), 6); }\n",
            ),
        ],
    ),
    // A method runs the owner.
    (
        Apart,
        "pub mod cart;\n",
        &[
            (
                "src/cart.rs",
                "pub struct Cart(pub u32);\nimpl Cart {\n    pub fn total(&self) -> u32 { crate::padded(self.0) }\n}\n",
            ),
            (
                "tests/u.rs",
                "use app::cart::Cart;\n#[test]\nfn u() { assert_eq!(Cart(3).total(), 5); }\n",
            ),
        ],
    ),
    // An operator runs the owner.
    (
        Apart,
        "pub mod cart;\n",
        &[
            (
                "src/cart.rs",
                "pub struct Cart(pub u32);\nimpl std::ops::Neg for Cart {\n    type Output = u32;\n    fn neg(self) -> u32 { crate::padded(self.0) }\n}\n",
            ),
            (
                "tests/u.rs",
                "use app::cart::Cart;\n#[test]\nfn u() { assert_eq!(-Cart(3), 5); }\n",
            ),
        ],
    ),
    // A constant holds the owner.
    (
        Apart,
        "pub mod table;\n",
        &[
            (
                "src/table.rs",
                "pub const PAD: fn(u32) -> u32 = crate::padded;\n",
            ),
            (
                "tests/u.rs",
                "use app::table::PAD;\n#[test]\nfn u() { assert_eq!(PAD(3), 5); }\n",
            ),
        ],
    ),
    // Nothing else runs the owner.
    (Alike, "", &[]),
    // Another function has a test of its own.
    (
        Alike,
        "pub mod sums;\n",
        &[
            ("src/sums.rs", "pub fn total(n: u32) -> u32 { n + 1 }\n"),
            (
                "tests/u.rs",
                "use app::sums::total;\n#[test]\nfn u() { assert_eq!(total(3), 4); }\n",
            ),
        ],
    ),
    // A caller no test runs.
    (
        Alike,
        "pub mod sums;\n",
        &[(
            "src/sums.rs",
            "pub fn total(n: u32) -> u32 { crate::padded(n) + 1 }\n",
        )],
    ),
    // The name is a parameter, a local and a field there.
    (
        Alike,
        "pub mod view;\n",
        &[
            (
                "src/view.rs",
                "pub struct View { pub padded: u32 }\npub fn width(padded: u32) -> u32 { padded + 1 }\npub fn area(view: &View) -> u32 {\n    let padded = view.padded;\n    padded * 3\n}\n",
            ),
            (
                "tests/u.rs",
                "use app::view::{width, area, View};\n#[test]\nfn u() {\n    assert_eq!(width(3), 4);\n    assert_eq!(area(&View { padded: 2 }), 6);\n}\n",
            ),
        ],
    ),
    // A check of this name runs the owner in a file that no test of it is in.
    (
        Alike,
        "pub mod sums;\n",
        &[
            ("src/sums.rs", "pub fn total(n: u32) -> u32 { n + 1 }\n"),
            (
                "tests/checked.rs",
                "use app::padded;\nfn check(n: u32, want: u32) { assert_eq!(padded(n), want); }\n",
            ),
            (
                "tests/u.rs",
                "use app::sums::total;\nfn check(n: u32, want: u32) { assert_eq!(total(n), want); }\n#[test]\nfn u() { check(3, 4); }\n",
            ),
        ],
    ),
    // A module below the file of a private caller tests it.
    (
        Apart,
        "pub mod sums;\n",
        &[
            (
                "src/sums.rs",
                "fn total(n: u32) -> u32 { crate::padded(n) + 1 }\npub fn twice(n: u32) -> u32 { n + n }\n#[cfg(test)]\nmod tests;\n",
            ),
            (
                "src/sums/tests.rs",
                "#[test]\nfn u() { assert_eq!(super::total(3), 6); }\n",
            ),
        ],
    ),
];

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// How the changed return value of a row reads.
fn classes_of(root: &Path, (_, beside, files): &Row) -> Result<Vec<String>, String> {
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let library = OWNER.replace('@', "+") + beside;
    write(&root.join("src/lib.rs"), &library)?;
    write(&root.join("tests/t.rs"), AGREEING)?;
    for (path, text) in *files {
        write(&root.join(path), text)?;
    }
    write(
        &root.join("change.patch"),
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    return n * 2;\n+    return n + 2;\n",
    )?;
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
    Ok(findings
        .iter()
        .filter(|finding| {
            finding.pointer("/probe/family").and_then(Value::as_str) == Some("return_value")
        })
        .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

#[test]
fn a_test_of_a_caller_in_another_file_keeps_the_credit() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-caller-20956-{}", std::process::id()));
    let mut wrong = Vec::new();
    for (index, row) in ROWS.iter().enumerate() {
        let classes = classes_of(&base.join(format!("row_{index}")), row);
        let expected = match row.0 {
            Alike => "weakly_exposed",
            Apart => "exposed",
        };
        match classes {
            Ok(classes) if classes == [expected] => {}
            other => wrong.push(format!("row {index}: {other:?}, expected {expected}")),
        }
    }
    let _ = std::fs::remove_dir_all(&base);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
