//! #20827: a deleted function that a test still calls. The suite no longer
//! builds, so the report names that test instead of "no test path was found".

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const REMAINS: &str = "pub fn keep(x: i32) -> i32 {\n    x + 1\n}\n";
const REMOVED: &str = "\npub fn tax(x: i32) -> i32 {\n    x / 7\n}\n";
const NAMED: &str = "`tax` was removed, but the test `taxed` (tests/t.rs:4) still calls it; update or delete that call";

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The human report on deleting `tax` from `shop`, with `added` in its place
/// and `test` as `tests/t.rs`.
fn report(added: &str, test: &str, format: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let workspace = Workspace(std::env::temp_dir().join(format!(
        "ripr-removed-call-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &workspace.0;
    write_file(
        root,
        "Cargo.toml",
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write_file(root, "src/lib.rs", &format!("{REMAINS}{added}"))?;
    write_file(root, "tests/t.rs", test)?;
    let marked = |sign: char, text: &str| -> String {
        text.lines().map(|line| format!("{sign}{line}\n")).collect()
    };
    let (from, count) = match added.lines().count() {
        0 => (3, 0),
        count => (4, count),
    };
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,4 +{from},{count} @@\n{}{}",
            marked('-', REMOVED),
            marked('+', added),
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .args(["--format", format])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() && (report.contains("tax") || report.contains("x / 7")) {
        Ok(report)
    } else {
        Err(format!(
            "no report on the removed function: {report}\n{}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

#[test]
fn the_test_that_still_calls_a_removed_function_is_named() -> Result<(), String> {
    for test in [
        "use shop::*;\n\n#[test]\nfn taxed() {\n    assert_eq!(tax(70), 10);\n}\n",
        "use shop::{keep, tax};\n\n#[test]\nfn taxed() {\n    assert_eq!(tax(keep(69)), 10);\n}\n",
        "use shop::keep;\n\n#[test]\nfn taxed() {\n    assert_eq!(shop::tax(keep(69)), 10);\n}\n",
    ] {
        let human = report("", test, "human")?;
        assert!(
            human.contains(&format!("Safe next action: {NAMED}\n")),
            "{human}"
        );
        assert!(!human.contains("no test path was found"), "{human}");
        let full = report("", test, "human-full")?;
        assert!(full.contains(NAMED), "{full}");
        assert!(!full.contains("no_changed_rust_line"), "{full}");
    }
    Ok(())
}

#[test]
fn another_function_of_the_name_is_not_a_leftover_call() -> Result<(), String> {
    let calls = "use shop::*;\n\n#[test]\nfn taxed() {\n    assert_eq!(tax(70), 10);\n}\n";
    for (added, test) in [
        // The name still resolves.
        ("\npub fn tax(x: i32) -> i32 { x / 8 }\n", calls),
        ("\npub use other::tax;\n", calls),
        // The test calls its own function, another crate's, or a method.
        (
            "",
            "use shop::*;\nfn tax(x: i32) -> i32 { x }\n#[test]\nfn taxed() {\n    assert_eq!(tax(70), 70);\n}\n",
        ),
        (
            "",
            "use shop::keep;\nuse other::tax;\n#[test]\nfn taxed() {\n    assert_eq!(tax(70), keep(9));\n}\n",
        ),
        (
            "",
            "use shop::*;\n\n#[test]\nfn taxed() {\n    let tax = |x: i32| x;\n    assert_eq!(tax(70), 70);\n}\n",
        ),
        (
            "",
            "use shop::*;\n\n#[test]\nfn taxed() {\n    assert_eq!(cart().tax(70), 70);\n}\n",
        ),
        // The test binds the name, or only spells the call.
        (
            "",
            "use shop::*;\n\n#[test]\nfn taxed() {\n    let r = [keep].map(|tax| tax(70));\n    assert_eq!(r, [70]);\n}\n",
        ),
        (
            "",
            "use shop::*;\n\n#[test]\nfn taxed() {\n    struct tax(i32);\n    assert_eq!(tax(70).0, 70);\n}\n",
        ),
        (
            "",
            "use shop::*;\n\n#[test]\nfn taxed() {\n    assert_eq!(stringify!(tax(70)), \"tax(70)\");\n}\n",
        ),
        // The function of a type, or one a macro or an included file defines.
        (
            "",
            "use shop::Rate;\n\n#[test]\nfn taxed() {\n    assert_eq!(Rate::tax(70), 70);\n}\n",
        ),
        (
            "",
            "use shop::*;\nmk!(tax);\n\n#[test]\nfn taxed() {\n    assert_eq!(tax(70), 70);\n}\n",
        ),
        (
            "",
            "use shop::*;\ninclude!(\"gen.rs\");\n\n#[test]\nfn taxed() {\n    assert_eq!(tax(70), 70);\n}\n",
        ),
        // Only a comment or a string has the name.
        (
            "",
            "use shop::*;\n\n#[test]\nfn taxed() {\n    // tax(70)\n    assert_eq!(keep(1), 2, \"tax(70)\");\n}\n",
        ),
    ] {
        let human = report(added, test, "human-full")?;
        assert!(!human.contains("still calls it"), "{added}{test}{human}");
    }
    Ok(())
}
