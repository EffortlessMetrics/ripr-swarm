//! `std::panic!` and its siblings are the macros the bare names stand for, so a
//! test that spells the path keeps its assertions (#23513).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn high(n: u32) -> bool {\n    n >= 7\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the edit from `>` to `>=` in `high` reads `exposed` with
/// `statement` before the assertions of its test and `items` beside the test.
fn exposed(items: &str, statement: &str) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-standard-macro-path-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!(
        "use gauge::high;\n{items}\n#[test]\nfn at_the_limit() {{\n    let name = \"seven\";\n    {statement}\n    assert_eq!(high(6), false);\n    assert_eq!(high(7), true);\n}}\n"
    );
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"gauge\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("src/lib.rs", OWNER),
        ("tests/high.rs", test.as_str()),
        (
            "change.diff",
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    n > 7\n+    n >= 7\n",
        ),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    })?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings in {text}"))?
        .iter()
        .any(|finding| finding["classification"] == "exposed"))
}

#[test]
fn a_standard_macro_called_by_its_path_leaves_the_credit() -> Result<(), String> {
    let mut lost = Vec::new();
    for statement in [
        "println!(\"{name}\");",
        "std::println!(\"{name}\");",
        "::std::eprintln!(\"{name}\");",
        "if name.is_empty() { std::panic!(\"{name}\"); }",
        "if name.is_empty() { core::unreachable!(\"no name\"); }",
        "let _ = std::vec![1, 2];",
        "let _ = std::format!(\"{name}\");",
    ] {
        if !exposed("", statement)? {
            lost.push(statement);
        }
    }
    assert_eq!(lost, Vec::<&str>::new());
    Ok(())
}

#[test]
fn a_path_that_is_not_the_standard_macro_gives_no_credit() -> Result<(), String> {
    let mut credited = Vec::new();
    for (items, statement) in [
        ("use outer as std;", "std::println!(\"{name}\");"),
        (
            "mod std { macro_rules! println { ($($t:tt)*) => { return } } pub(crate) use println; }",
            "std::println!(\"{name}\");",
        ),
        ("", "outer::println!(\"{name}\");"),
        ("", "std::io::println!(\"{name}\");"),
        // `core` has no `println`.
        ("", "core::println!(\"{name}\");"),
        // This one always fails the test.
        ("", "std::panic!(\"{name}\");"),
        ("use outer::prelude::*;", "std::panic!(\"{name}\");"),
        ("use outer::prelude::*;", "core::todo!();"),
        // The arguments still count.
        (
            "",
            "std::println!(\"{}\", if name.is_empty() { 1 } else { return });",
        ),
    ] {
        if exposed(items, statement)? {
            credited.push((items, statement));
        }
    }
    assert_eq!(credited, Vec::<(&str, &str)>::new());
    Ok(())
}
