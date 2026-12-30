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
    findings_of(&lib(variant, tail, after), &diff(variant), test, 6)
}

/// The findings on `line` of `src/lib.rs`, which `diff` changed.
fn findings_of(
    lib: &str,
    diff: &str,
    test: &str,
    line: u64,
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
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
    let diff_file = root.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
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
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(line))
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

/// #21848, #21850: an exit through `?`, or an early `return` on one line,
/// that visibly builds another variant is no second source of the pinned one.
#[test]
fn an_exit_that_visibly_builds_another_variant_keeps_the_pin() -> Result<(), String> {
    for tail in [
        "let n = s.parse().map_err(|_| E::Other)?;\n    Ok(n)",
        "let n = s.parse::<u32>().map_err(|_| E::Other)?;\n    Ok(n)",
        "let n = s\n        .parse::<u32>()\n        .map_err(|_| E::Other)?;\n    Ok(n)",
        "let n = s.parse::<u32>().map_err(|_| E::Invalid(s.len()))?;\n    Ok(n)",
        "let n = s.trim().parse::<u32>().ok().ok_or(E::Other)?;\n    Ok(n)",
        "let n = s.strip_prefix('+').ok_or_else(|| E::Other)?;\n    Ok(n.len() as u32)",
        "Ok(s.parse::<u32>().map_err(|_| E::Other)?)",
        "let n = s.parse::<u32>().map_err(|_| E::Other)?;\n    let m = s.find('+').ok_or(E::Invalid(1))?;\n    Ok(n + m as u32)",
        "let Ok(n) = s.parse::<u32>() else { return Err(E::Other) };\n    Ok(n)",
        "let Ok(n) = s.parse::<u32>() else { return Err(E::Other); };\n    Ok(n)",
        "let Ok(n) = s.parse::<u32>() else {\n        return Err(E::Other);\n    };\n    Ok(n)",
        "let n = match s.parse::<u32>() { Ok(v) => v, Err(_) => return Err(E::Other) };\n    Ok(n)",
        "let n = match s.parse::<u32>() {\n        Err(_) => return Err(E::Other),\n        Ok(v) => v,\n    };\n    Ok(n)",
    ] {
        let got = classes(tail, "")?;
        if got.len() != 2 || !got.iter().all(|class| class.ends_with(" exposed")) {
            return Err(format!("{tail}: expected both exposed, got {got:?}"));
        }
    }
    Ok(())
}

/// An exit that builds the pinned variant, or one that is not read, keeps
/// the pin from showing that the added guard ran.
#[test]
fn an_exit_that_may_build_the_pinned_variant_keeps_the_doubt() -> Result<(), String> {
    let helper = "\nfn read(s: &str) -> Result<u32, E> {\n    if s.is_empty() { Err(E::Other) } else { Err(E::Minus) }\n}\n";
    let low = "\npub enum Low { Bad }\nimpl From<Low> for E {\n    fn from(_: Low) -> E {\n        E::Minus\n    }\n}\n";
    for (tail, after) in [
        (
            "let n = s.parse::<u32>().map_err(|_| E::Minus)?;\n    Ok(n)",
            "",
        ),
        (
            "let n = s.parse::<u32>().map_err(|_| E::Other).or(Err(E::Minus))?;\n    Ok(n)",
            "",
        ),
        (
            "let n = s.parse::<u32>().map_err(|_| if s.len() > 1 { E::Minus } else { E::Other })?;\n    Ok(n)",
            "",
        ),
        (
            "let n = s.parse::<u32>().map_err(|_| E::Other)?;\n    let _m = s.find('+').ok_or(E::Minus)?;\n    Ok(n)",
            "",
        ),
        ("let n = read(s)?;\n    Ok(n)", helper),
        ("let n = read(s).map_err(|e| e)?;\n    Ok(n)", helper),
        (
            "let n = s.parse::<u32>().map_err(|_| Low::Bad)?;\n    Ok(n)",
            low,
        ),
        (
            "let n = [s.parse::<u32>().map_err(|_| E::Other)?, read(s)?];\n    Ok(n[0])",
            helper,
        ),
        ("let n = vec![read(s)?];\n    Ok(n[0])", helper),
        (
            "let Ok(n) = s.parse::<u32>() else { return Err(E::Minus) };\n    Ok(n)",
            "",
        ),
        (
            "let Ok(n) = s.parse::<u32>() else { return read(s) };\n    Ok(n)",
            helper,
        ),
        (
            "let n = match s.parse::<u32>() { Ok(v) => v, Err(_) => return Err(E::Minus) };\n    Ok(n)",
            "",
        ),
        (
            "let n = match s.parse::<u32>() { Ok(v) => v, Err(_) if s.len() > 9 => return Err(E::Other), Err(_) => return Err(E::Minus) };\n    Ok(n)",
            "",
        ),
    ] {
        let got = classes(tail, after)?;
        if got.is_empty() || got.iter().any(|class| class.ends_with(" exposed")) {
            return Err(format!("{tail}: expected no exposed, got {got:?}"));
        }
    }
    Ok(())
}

/// An associated constant (`Err(E::DEFAULT)`) is spelled like a variant and
/// holds any of them, so it keeps the doubt unless it is seen to name
/// another one.
#[test]
fn an_exit_through_a_constant_is_read_by_its_value() -> Result<(), String> {
    let tail = |exit: &str| format!("{exit}\n    Ok(1)");
    for exit in [
        "let _n: usize = s.parse().map_err(|_| E::Other)?;\n    if s.len() < 3 {\n        return Err(E::DEFAULT);\n    }",
        "match s.len() {\n        0..=2 => return Err(E::DEFAULT),\n        _ => {}\n    }",
        "let Some(_c) = s.chars().nth(4) else { return Err(E::DEFAULT) };",
    ] {
        for (value, exposed) in [("E::Minus", false), ("pick()", false), ("E::Other", true)] {
            let after = format!(
                "\nimpl E {{\n    pub const DEFAULT: E = {value};\n}}\nconst fn pick() -> E {{\n    E::Minus\n}}\n"
            );
            let got = classes(&tail(exit), &after)?;
            if got.is_empty()
                || got
                    .iter()
                    .any(|class| class.ends_with(" exposed") != exposed)
            {
                return Err(format!("{exit} = {value}: exposed {exposed}, got {got:?}"));
            }
        }
    }
    Ok(())
}

/// Names that hold something other than what they spell: a receiver rebound
/// to a type with its own `map_err`, the enum's name given to another type
/// that `?` converts, and a constant read from the wrong item. In each case
/// the exit returns `E::Minus` for the tested input without the guard.
#[test]
fn an_exit_whose_names_are_rebound_keeps_the_doubt() -> Result<(), String> {
    let own = "\npub struct W;\nimpl W {\n    pub fn parse<T>(&self) -> W { W }\n    pub fn map_err<F: Fn(u8) -> E>(&self, _f: F) -> Result<u32, E> { Err(E::Minus) }\n}\n";
    let low = "\npub mod low {\n    pub enum E { Other }\n}\nimpl From<low::E> for E {\n    fn from(_: low::E) -> E { E::Minus }\n}\n";
    let twin = "\nimpl E {\n    #[allow(non_upper_case_globals)]\n    pub const Dflt: E = E::Minus;\n}\npub mod z {\n    pub enum E { Dflt, Minus }\n}\n";
    let written = "\nmacro_rules! add { ($n:ident) => { impl E { pub const $n: E = E::Minus; } } }\nadd!(DEF);\npub mod z {\n    pub const DEF: super::E = super::E::Other;\n}\n";
    for (tail, after) in [
        (
            "let s = W;\n    let n = s.parse::<u32>().map_err(|_| E::Other)?;\n    Ok(n)",
            own,
        ),
        (
            "let n = match W { s => s.parse::<u32>().map_err(|_| E::Other)? };\n    Ok(n)",
            own,
        ),
        (
            "for s in [W] {\n        s.parse::<u32>().map_err(|_| E::Other)?;\n    }\n    Ok(1)",
            own,
        ),
        (
            "let n = { use low::E; s.parse::<u32>().map_err(|_| E::Other)? };\n    Ok(n)",
            low,
        ),
        (
            "let n = { type E = low::E; s.parse::<u32>().map_err(|_| E::Other)? };\n    Ok(n)",
            low,
        ),
        ("{ use low::E; Err(E::Other)? }\n    Ok(1)", low),
        (
            "let n = s.parse::<u32>().map_err(|_| E::Dflt)?;\n    Ok(n)",
            twin,
        ),
        (
            "let n = s.parse::<u32>().map_err(|_| E::DEF)?;\n    Ok(n)",
            written,
        ),
    ] {
        let got = classes(tail, after)?;
        if got.is_empty() || got.iter().any(|class| class.ends_with(" exposed")) {
            return Err(format!("{tail}: expected no exposed, got {got:?}"));
        }
    }
    // Another enum of the same name alone is no reason for doubt.
    let got = classes(
        "let n = s.parse::<u32>().map_err(|_| E::Other)?;\n    Ok(n)",
        "\npub mod z {\n    pub enum E { Dflt, Minus }\n}\n",
    )?;
    if got.len() != 2 || !got.iter().all(|class| class.ends_with(" exposed")) {
        return Err(format!("namesake enum: expected both exposed, got {got:?}"));
    }
    Ok(())
}

/// Two enums may share a last name, and `?` converts one into the other: here
/// `crate::E::Other` leaves `parse` as `E::Minus`, so the test passes without
/// the guard. The same two spellings of one enum are no reason for doubt.
#[test]
fn an_exit_that_names_another_enum_of_the_same_name_keeps_the_doubt() -> Result<(), String> {
    const ROOT: &str = "#[derive(Debug, PartialEq)]\npub enum E { Minus, Other }\n";
    let twin = "    #[derive(Debug, PartialEq)]\n    pub enum E { Minus, Other }\n    impl From<crate::E> for E { fn from(_: crate::E) -> E { E::Minus } }\n";
    let low = "pub mod low { pub enum E { Minus, Other } }\nimpl From<low::E> for E { fn from(_: low::E) -> E { E::Minus } }\n";
    let made = "macro_rules! errors { ($name:ident) => { pub enum $name { Minus, Other } } }\npub mod made { errors!(E); }\nimpl From<made::E> for E { fn from(_: made::E) -> E { E::Minus } }\n";
    // The file's other items, the module's own, the changed return's enum, the
    // other exit's, and whether they are one type.
    for (root, own, returned, other, exposed) in [
        ("", twin, "E", "crate::E", false),
        (low, "    use crate::low::E;\n", "crate::E", "E", false),
        (low, "    type E = crate::low::E;\n", "crate::E", "E", false),
        (made, "    use crate::made::E;\n", "crate::E", "E", false),
        ("", "    use crate::E;\n", "E", "crate::E", true),
        ("", "    use crate::E;\n", "crate::E", "E", true),
        ("", twin, "E", "E", true),
    ] {
        for exit in [
            "s.parse::<u32>().map_err(|_| @::Other)?",
            "s.parse::<u32>().ok().ok_or(@::Other)?",
            "if s.len() < 3 { Err(@::Other)? } else { 1 }",
        ] {
            let head = format!(
                "{ROOT}{root}pub mod a {{\n{own}    pub fn parse(s: &str) -> Result<u32, {returned}> {{\n"
            );
            let guard = format!(
                "        if s.starts_with('-') {{\n            return Err({returned}::Minus);\n        }}\n"
            );
            let exit = exit.replace('@', other);
            let lib = format!("{head}{guard}        let n = {exit};\n        Ok(n)\n    }}\n}}\n");
            let at = head.lines().count();
            let added: String = guard.lines().map(|line| format!("+{line}\n")).collect();
            let diff = format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},4 @@\n     pub fn parse(s: &str) -> Result<u32, {returned}> {{\n{added}"
            );
            let enum_path = if own == twin { "demo::a::E" } else { "demo::E" };
            let test = format!(
                "use demo::a::parse;\nuse {enum_path};\n\n#[test]\nfn minus() {{\n    assert_eq!(parse(\"-1\"), Err(E::Minus));\n}}\n"
            );
            let got = findings_of(&lib, &diff, &test, at as u64 + 2)?;
            if got.is_empty()
                || got
                    .iter()
                    .any(|(_, class, _)| (class == "exposed") != exposed)
            {
                return Err(format!("{lib}\nexpected exposed {exposed}, got {got:?}"));
            }
        }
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
