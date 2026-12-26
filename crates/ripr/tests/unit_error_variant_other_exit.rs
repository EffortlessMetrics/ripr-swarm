//! #20273: a new early `return Err(E::Minus);` is not the owner's only
//! source of `Err(E::Minus)` when the tail can return the same unit variant
//! (`s.parse().map_err(|_| E::Minus)`), so an exact pin on it is not shown
//! to notice the guard. A variant with a payload already reads that way.
//!
//! #20552: an exit written `Err(E::DEF)` is read through the associated
//! constant or function it names, and a tail that panics returns no error.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// `src/lib.rs` with `E` and `parse`, whose lines 5 to 7 are the added
/// guard `if <cond> { return Err(<variant>); }`, then `tail`.
fn lib(variant: &str, tail: &str, after: &str) -> String {
    format!(
        "#[derive(Debug, PartialEq)]\npub enum E {{ Minus, Invalid(usize), Other, MinusTwo }}\n\npub fn parse(s: &str) -> Result<u32, E> {{\n    if s.starts_with('-') {{\n        return Err({variant});\n    }}\n    {tail}\n}}\n{after}"
    )
}

fn diff(variant: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,2 +4,5 @@\n pub fn parse(s: &str) -> Result<u32, E> {{\n+    if s.starts_with('-') {{\n+        return Err({variant});\n+    }}\n"
    )
}

/// The `(family, class, evidence)` of each finding on line 6.
fn findings(
    variant: &str,
    tail: &str,
    after: &str,
    test: &str,
) -> Result<Vec<(String, String, String)>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "ripr-unit-error-variant-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&path).map_err(|error| error.to_string())?;
    let scratch = Scratch(path);
    let root = &scratch.0;
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), lib(variant, tail, after))
        .map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
    let diff_file = root.join("change.diff");
    std::fs::write(&diff_file, diff(variant)).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    Ok(json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(6))
        .map(|finding| {
            (
                finding["probe"]["family"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                finding["classification"].as_str().unwrap_or("").to_string(),
                format!(
                    "{} | {}",
                    finding["probe"]["expression"], finding["probe"]["before"]
                ),
            )
        })
        .collect())
}

fn test_of(call: &str, expected: &str) -> String {
    format!(
        "use demo::{{parse, E}};\n\n#[test]\nfn minus() {{\n    assert_eq!({call}, {expected});\n}}\n"
    )
}

const PIN: (&str, &str) = ("parse(\"-1\")", "Err(E::Minus)");

/// The classes of the line-6 findings, given the owner's tail and the
/// library text after `parse`.
fn classes(tail: &str, after: &str) -> Result<Vec<String>, String> {
    Ok(findings("E::Minus", tail, after, &test_of(PIN.0, PIN.1))?
        .into_iter()
        .map(|(family, class, _)| format!("{family} {class}"))
        .collect())
}

#[test]
fn an_early_unit_error_another_exit_can_return_is_not_exposed() -> Result<(), String> {
    for (tail, after) in [
        ("s.parse().map_err(|_| E::Minus)", ""),
        ("s.parse().or_else(|_| Err(E::Minus))", ""),
        (
            "minus(s)",
            "\nfn minus(_s: &str) -> Result<u32, E> {\n    Err(E::Minus)\n}\n",
        ),
    ] {
        let got = classes(tail, after)?;
        if got.is_empty() || got.iter().any(|class| class.ends_with(" exposed")) {
            return Err(format!("{tail}: expected no exposed, got {got:?}"));
        }
    }
    Ok(())
}

#[test]
fn an_early_unit_error_that_is_the_only_source_stays_exposed() -> Result<(), String> {
    let got = classes("Ok(1)", "")?;
    if got.len() != 2 || !got.iter().all(|class| class.ends_with(" exposed")) {
        return Err(format!("Ok(1) tail: expected both exposed, got {got:?}"));
    }
    Ok(())
}

/// The associated items of `E` that the exits below return.
const ITEMS: &str = "
impl E {
    pub const DEF: E = E::Minus;
    pub const VIA: E = Self::DEF;
    pub const REST: E = E::Other;
    pub fn empty() -> E {
        Self::Minus
    }
    pub fn at(offset: usize) -> E {
        E::Invalid(offset)
    }
    pub fn built() -> E {
        build()
    }
}

fn build() -> E {
    E::Other
}
";

#[test]
fn an_exit_through_an_associated_item_of_the_same_value_is_not_exposed() -> Result<(), String> {
    for tail in [
        "if s.len() < 9 {\n        return Err(E::DEF);\n    }\n    Ok(1)",
        "if s.len() < 9 {\n        return Err(E::VIA);\n    }\n    Ok(1)",
        "if s.len() < 9 {\n        return Err(E::empty());\n    }\n    Ok(1)",
        "if s.len() < 9 {\n        return Err(E::DEF);\n    }\n    panic!(\"long\")",
        "s.parse().map_err(|_| E::DEF)",
    ] {
        let got = classes(tail, ITEMS)?;
        if got.is_empty() || got.iter().any(|class| class.ends_with(" exposed")) {
            return Err(format!("{tail}: expected no exposed, got {got:?}"));
        }
    }
    Ok(())
}

#[test]
fn an_exit_that_cannot_return_the_value_keeps_the_credit() -> Result<(), String> {
    for tail in [
        "if s.len() < 9 {\n        return Err(E::Other);\n    }\n    Ok(1)",
        "if s.len() < 9 {\n        return Err(E::REST);\n    }\n    Ok(1)",
        "if s.len() < 9 {\n        return Err(E::at(0));\n    }\n    Ok(1)",
        "if s.len() < 9 {\n        return Err(E::built());\n    }\n    Ok(1)",
        // `-1` never reaches these exits, so the test does notice the guard.
        "if s.is_empty() {\n        return Err(E::DEF);\n    }\n    Ok(1)",
        "if s.len() > 8 && s.contains('x') {\n        return Err(E::empty());\n    }\n    Ok(1)",
        "panic!(\"no number\")",
        "unreachable!()",
        "panic!(\n        \"no number in {s}\"\n    );",
        "if s.len() < 9 {\n        return Err(E::REST);\n    }\n    todo!()",
    ] {
        let got = classes(tail, ITEMS)?;
        if got.is_empty() || !got.iter().all(|class| class.ends_with(" exposed")) {
            return Err(format!("{tail}: expected every line exposed, got {got:?}"));
        }
    }
    Ok(())
}

/// `parse` and `E` above, with the added guard before `EXIT`, and a test with
/// these statements after a `const` of its file.
fn classes_of(exit: &str, statements: &str) -> Result<Vec<String>, String> {
    let test = format!(
        "use demo::{{parse, E}};\n\nconst S: &str = \"-123\";\n\n#[test]\nfn minus() {{\n    {statements}\n}}\n"
    );
    let after = format!("{ITEMS}\nconst LATE: E = E::Other;\nconst SAME: E = E::Minus;\n");
    Ok(findings("E::Minus", exit, &after, &test)?
        .into_iter()
        .map(|(family, class, _)| format!("{family} {class}"))
        .collect())
}

/// `-123` stays clear of it, `-1` does not.
const SHORT: &str = "if s.len() < 3 {\n        return Err(E::DEF);\n    }\n    Ok(1)";

// `cargo test` with and without the guard decided each row of the two tests
// below: the first ones fail without it, the others pass without it or fail
// with it.
#[test]
fn an_input_that_skips_the_exit_is_read_through_the_tests_locals() -> Result<(), String> {
    for (exit, statements) in [
        (
            SHORT,
            "let got = parse(\"-123\");\n    assert_eq!(got, Err(E::Minus));",
        ),
        (
            SHORT,
            "let input = \"-123\";\n    assert_eq!(parse(input), Err(E::Minus));",
        ),
        (SHORT, "assert_eq!(parse(S), Err(E::Minus));"),
        (
            SHORT,
            "for s in [\"-123\", \"-456\"] {\n        assert_eq!(parse(s), Err(E::Minus));\n    }",
        ),
        (
            SHORT,
            "for s in [\"-1\", \"-456\"] {\n        assert_eq!(parse(s), Err(E::Minus));\n    }",
        ),
        (
            SHORT,
            "let Err(error) = parse(\"-123\") else {\n        panic!(\"no\")\n    };\n    assert_eq!(error, E::Minus);",
        ),
        (SHORT, "assert!(matches!(parse(\"-123\"), Err(E::Minus)));"),
        (
            "if s.len() > 2 {\n        return Ok(1);\n    }\n    Err(E::DEF)",
            "assert_eq!(parse(\"-123\"), Err(E::Minus));",
        ),
        (
            "let n = s.trim().len();\n    if n < 3 {\n        return Err(E::DEF);\n    }\n    Ok(1)",
            "assert_eq!(parse(\"-123\"), Err(E::Minus));",
        ),
        (
            "if s.len() < 9 {\n        return Err(LATE);\n    }\n    Ok(1)",
            "assert_eq!(parse(\"-1\"), Err(E::Minus));",
        ),
    ] {
        let got = classes_of(exit, statements)?;
        if got.is_empty() || !got.iter().all(|class| class.ends_with(" exposed")) {
            return Err(format!(
                "{exit}\n{statements}: expected every line exposed, got {got:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn an_input_that_reaches_the_exit_or_another_error_restores_no_credit() -> Result<(), String> {
    for (exit, statements) in [
        (
            SHORT,
            "let got = parse(\"-1\");\n    assert_eq!(got, Err(E::Minus));",
        ),
        (
            SHORT,
            "let input = \"-1\";\n    assert_eq!(parse(input), Err(E::Minus));",
        ),
        (
            SHORT,
            "for s in [\"-1\", \"-4\"] {\n        assert_eq!(parse(s), Err(E::Minus));\n    }",
        ),
        // The input that would notice the guard is left out.
        (
            SHORT,
            "for s in [\"-1\", \"-456\"] {\n        if s.len() < 3 {\n            assert_eq!(parse(s), Err(E::Minus));\n        }\n    }",
        ),
        (
            SHORT,
            "let Err(error) = parse(\"-1\") else {\n        panic!(\"no\")\n    };\n    assert_eq!(error, E::Minus);",
        ),
        // Another call skips the exit, and nothing compares it.
        (
            SHORT,
            "let _ = parse(\"-123\");\n    assert_eq!(parse(\"-1\"), Err(E::Minus));",
        ),
        // A message or another variant spells the name.
        (
            SHORT,
            "assert_eq!(parse(\"123\"), Ok(1), \"Minus is not wanted\");\n    assert_eq!(parse(\"-1\"), Err(E::Minus));",
        ),
        (
            SHORT,
            "assert_eq!(parse(\"123\"), Ok(1), \"{:?}\", E::Minus);\n    assert_eq!(parse(\"-1\"), Err(E::Minus));",
        ),
        (
            "if s == \"+22\" {\n        return Err(E::MinusTwo);\n    }\n    if s.len() < 3 {\n        return Err(E::DEF);\n    }\n    Ok(1)",
            "assert_eq!(parse(\"+22\"), Err(E::MinusTwo));\n    assert_eq!(parse(\"-1\"), Err(E::Minus));",
        ),
        (
            "if s.len() > 2 {\n        return Err(E::DEF);\n    }\n    Err(E::DEF)",
            "assert_eq!(parse(\"-123\"), Err(E::Minus));",
        ),
        (
            "if s.len() > 2 {\n        return Ok(1);\n    }\n    Err(E::DEF)",
            "assert_eq!(parse(\"-1\"), Err(E::Minus));",
        ),
        (
            "if s.len() < 9 {\n        return Err(SAME);\n    }\n    Ok(1)",
            "assert_eq!(parse(\"-1\"), Err(E::Minus));",
        ),
    ] {
        let got = classes_of(exit, statements)?;
        if got.is_empty() || got.iter().any(|class| class.ends_with(" exposed")) {
            return Err(format!(
                "{exit}\n{statements}: expected no exposed, got {got:?}"
            ));
        }
    }
    Ok(())
}
