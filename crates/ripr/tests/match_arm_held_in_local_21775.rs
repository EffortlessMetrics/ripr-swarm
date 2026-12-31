//! #21775: an exact test of a changed match arm counts the same when a plain
//! local holds the input or the result.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const RATE: &str = "#[derive(Clone, Copy, Debug, PartialEq)]\npub enum Kind { A, B }\npub fn rate(kind: Kind) -> u32 {\n    match kind {\n        Kind::A => @,\n        Kind::B => 7,\n    }\n}\n";
const LEVEL: &str = "pub fn level(name: &str) -> &'static str {\n    match name {\n        \"low\" => \"@\",\n        _ => \"none\",\n    }\n}\n";
const SIZE: &str = "#[derive(Clone, Copy, Debug, PartialEq)]\npub enum Kind { Small, Large }\nimpl Kind {\n    pub fn size(self) -> u32 {\n        match self {\n            Kind::Small => @,\n            Kind::Large => 7,\n        }\n    }\n}\n";

/// Whether the changed arm of `source` (`@` is 1 before and 2 after) reads
/// exposed under the test body `body`.
fn exposed(source: &str, body: &str) -> Result<bool, String> {
    exposed_beside(source, "", body)
}

/// As [`exposed`], with `items` beside the test.
fn exposed_beside(source: &str, items: &str, body: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-arm-local-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let (line, changed) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains('@'))
        .ok_or("the source marks no arm")?;
    let line = line + 1;
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source.replace('@', "2")),
        (
            "tests/t.rs",
            format!("use app::*;\n\n{items}\n#[test]\nfn arm() {{\n{body}\n}}\n"),
        ),
        (
            "diff.patch",
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{}\n+{}\n",
                changed.replace('@', "1"),
                changed.replace('@', "2")
            ),
        ),
    ] {
        let path = fixture.0.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {relative}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if output.findings.is_empty() {
        return Err(format!("no finding for {source} {body}"));
    }
    let exposed = output
        .findings
        .iter()
        .filter(|finding| finding.class == ExposureClass::Exposed)
        .count();
    // One finding that differs from the others would hide a wrong credit.
    if exposed != 0 && exposed != output.findings.len() {
        let classes: Vec<_> = output.findings.iter().map(|f| f.class.as_str()).collect();
        return Err(format!("the findings disagree, {classes:?}: {body}"));
    }
    Ok(exposed != 0)
}

#[test]
fn a_plain_local_reads_as_the_value_it_holds() -> Result<(), String> {
    for (source, body) in [
        (RATE, "assert_eq!(rate(Kind::A), 2);"),
        (RATE, "let got = rate(Kind::A);\nassert_eq!(got, 2);"),
        (
            RATE,
            "let got = rate(Kind::A);\nassert_eq!(2, got, \"got {got}\");",
        ),
        (RATE, "let kind = Kind::A;\nassert_eq!(rate(kind), 2);"),
        (
            RATE,
            "let kind = Kind::A;\nlet want = 2;\nlet got: u32 = rate(kind);\nassert_eq!(got, want);",
        ),
        (RATE, "assert!(rate(Kind::A) == 2);"),
        (RATE, "let got = rate(Kind::A);\nassert!(got == 2);"),
        // Another call of the function does not take the credit away.
        (
            RATE,
            "let a = rate(Kind::A);\nlet b = rate(Kind::B);\nassert_eq!(a, 2);\nassert_eq!(b, 7);",
        ),
        (
            LEVEL,
            "let name = \"low\";\nassert_eq!(level(name), \"2\");",
        ),
        (LEVEL, "let got = level(\"low\");\nassert_eq!(got, \"2\");"),
        (SIZE, "let got = Kind::Small.size();\nassert_eq!(got, 2);"),
        (SIZE, "let kind = Kind::Small;\nassert_eq!(kind.size(), 2);"),
        (
            RATE,
            "let first = Kind::A;\nlet kind = first;\nlet got = rate(kind);\nassert_eq!(got, 2);",
        ),
        (
            RATE,
            "let got = rate(Kind::A);\ndbg!(got);\nprintln!(\"{}\", got);\nassert_eq!(got, 2);",
        ),
    ] {
        assert!(exposed(source, body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_local_that_does_not_show_the_changed_arm_leaves_it_weak() -> Result<(), String> {
    for body in [
        // Another arm.
        "let got = rate(Kind::B);\nassert_eq!(got, 7);",
        "let kind = Kind::B;\nassert_eq!(rate(kind), 7);",
        // The expected side comes from the function too.
        "let got = rate(Kind::A);\nlet want = rate(Kind::A);\nassert_eq!(got, want);",
        "let want = rate(Kind::A);\nassert_eq!(rate(Kind::A), want);",
        "let a = rate(Kind::A);\nlet want = a + 0;\nassert_eq!(a, want);",
        "let got = rate(Kind::A);\nlet want = got;\nassert_eq!(rate(Kind::A), want);",
        "let a = rate(Kind::A);\nlet want = format!(\"{a}\").len() as u32 * a;\nassert_eq!(a, want);",
        // The name holds something else by then.
        "let got = rate(Kind::A);\nlet got = got.min(0);\nassert_eq!(got, 0);",
        "let kind = Kind::A;\nlet kind = if kind == Kind::A { Kind::B } else { kind };\nassert_eq!(rate(kind), 7);",
        "let mut got = rate(Kind::A);\ngot = 2;\nassert_eq!(got, 2);",
        "let mut kind = Kind::A;\nkind = Kind::B;\nassert_eq!(rate(kind), 7);",
        // The assertion need not run, or need not fail.
        "let got = rate(Kind::A);\nif got == 0 {\n    assert_eq!(got, 2);\n}",
        "let got = rate(Kind::A);\nassert!(got > 0);\n#[cfg(any())]\nassert_eq!(got, 2);",
        "let got = rate(Kind::A);\nif got != 2 {\n    return;\n}\nassert_eq!(got, 2);",
        "let got = rate(Kind::A);\nassert_ne!(got, 9);",
        "let got = rate(Kind::A);\nassert!(got == 2 || got == 1);",
        // The value is not the function's own.
        "let got = rate(Kind::A).min(1);\nassert_eq!(got, 1);",
        "let rate = |_: Kind| 2;\nlet got = rate(Kind::A);\nassert_eq!(got, 2);",
    ] {
        assert!(!exposed(RATE, body)?, "{body}");
    }
    Ok(())
}

/// An expected value that runs the function through something else moves with
/// it, so each of these tests passes on both versions.
#[test]
fn an_expected_value_that_runs_the_function_elsewhere_leaves_it_weak() -> Result<(), String> {
    const WANT: &str = "fn want() -> u32 { rate(Kind::A) }";
    const VIA: &str = "\npub fn via() -> u32 { rate(Kind::A) }\npub struct Card;\nimpl Card { pub fn price(&self) -> u32 { via() } }\n";
    let with_via = format!("{RATE}{VIA}");
    for (source, items, body) in [
        (RATE, WANT, "assert_eq!(rate(Kind::A), want());"),
        (
            RATE,
            WANT,
            "let got = rate(Kind::A);\nassert_eq!(got, want());",
        ),
        (RATE, WANT, "let w = want();\nassert_eq!(rate(Kind::A), w);"),
        (
            RATE,
            WANT,
            "let w = want();\nlet got = rate(Kind::A);\nassert_eq!(got, w);",
        ),
        (
            RATE,
            WANT,
            "let want = want();\nlet got = rate(Kind::A);\nassert_eq!(got, want);",
        ),
        (
            RATE,
            WANT,
            "let (w, _) = (want(), 0);\nlet v = w;\nlet got = rate(Kind::A);\nassert_eq!(got, v);",
        ),
        (
            RATE,
            WANT,
            "let ask = || want();\nlet got = rate(Kind::A);\nassert_eq!(got, ask());",
        ),
        (
            RATE,
            WANT,
            "fn ask() -> u32 { want() }\nlet got = rate(Kind::A);\nassert_eq!(got, ask());",
        ),
        (
            RATE,
            WANT,
            "let ask: fn() -> u32 = want;\nlet got = rate(Kind::A);\nassert_eq!(got, ask());",
        ),
        (
            RATE,
            WANT,
            "let kind = Kind::A;\nassert_eq!(rate(kind), want());",
        ),
        (RATE, WANT, "assert!(rate(Kind::A) == want());"),
        (
            RATE,
            "macro_rules! wanted { () => { rate(Kind::A) } }",
            "let got = rate(Kind::A);\nassert_eq!(got, wanted!());",
        ),
        (
            RATE,
            "static W: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| rate(Kind::A));",
            "let got = rate(Kind::A);\nassert_eq!(got, *W);",
        ),
        (
            RATE,
            "fn want() -> u32 { rate(Kind::A) }\nstatic W: std::sync::LazyLock<u32> = std::sync::LazyLock::new(want);\nstatic V: &std::sync::LazyLock<u32> = &W;",
            "let w = **V;\nlet got = rate(Kind::A);\nassert_eq!(got, w);",
        ),
        (
            &with_via,
            "",
            "let got = rate(Kind::A);\nassert_eq!(got, app::via());",
        ),
        (
            &with_via,
            "",
            "let card = Card;\nlet got = rate(Kind::A);\nassert_eq!(got, card.price());",
        ),
    ] {
        assert!(!exposed_beside(source, items, body)?, "{items} {body}");
    }
    Ok(())
}

/// An expected value of the test's own keeps the credit, wherever it stands.
#[test]
fn an_expected_value_without_the_function_keeps_the_credit() -> Result<(), String> {
    for (items, body) in [
        (
            "fn want() -> u32 { 2 }",
            "let got = rate(Kind::A);\nassert_eq!(got, want());",
        ),
        (
            "fn want() -> u32 { 2 }",
            "let w = want();\nassert_eq!(rate(Kind::A), w);",
        ),
        (
            "const WANT: u32 = 1 + 1;",
            "let got = rate(Kind::A);\nassert_eq!(got, WANT);",
        ),
        // A local that shares its name with a function that runs the owner.
        (
            "fn total() -> u32 { rate(Kind::A) }",
            "let total = 2;\nlet got = rate(Kind::A);\nassert_eq!(got, total);",
        ),
        (
            "struct Row { total: u32 }\nfn total() -> u32 { rate(Kind::A) }",
            "let row = Row { total: 2 };\nlet got = rate(Kind::A);\nassert_eq!(got, row.total);",
        ),
    ] {
        assert!(exposed_beside(RATE, items, body)?, "{items} {body}");
    }
    Ok(())
}

/// A local that is not read as its value may be spelled like the variant.
#[test]
fn a_local_spelled_like_the_variant_does_not_select_its_arm() -> Result<(), String> {
    const TONE: &str = "#[derive(Clone, Copy)]\npub enum Tone {\n    Alpha,\n    Beta,\n}\n\npub fn rate(tone: Tone) -> u32 {\n    match tone {\n        Tone::Alpha => @,\n        Tone::Beta => 7,\n    }\n}\n";
    for body in [
        "let mut Alpha = Tone::Beta;\nassert_eq!(rate(Alpha), 7);",
        "let mut Alpha = Tone::Beta;\nassert!(rate(Alpha) == 7);",
        "let mut Alpha = Tone::Beta;\nlet got = rate(Alpha);\nassert_eq!(got, 7);",
        "let mut Alpha = Tone::Beta;\nlet tone = Alpha;\nassert_eq!(rate(tone), 7);",
    ] {
        assert!(!exposed(TONE, body)?, "{body}");
    }
    assert!(exposed(
        TONE,
        "let got = rate(Tone::Alpha);\nassert_eq!(got, 2);"
    )?);
    Ok(())
}

/// A macro's operand may change a result that has inner mutability.
#[test]
fn a_result_that_a_macro_operand_may_change_earns_nothing() -> Result<(), String> {
    const CELL: &str = "use std::cell::Cell;\n\npub fn rate(kind: Option<u8>) -> Cell<u32> {\n    match kind {\n        None => Cell::new(@),\n        Some(_) => Cell::new(7),\n    }\n}\n";
    const SET: &str = "fn set(cell: &std::cell::Cell<u32>) { cell.set(2); }";
    for change in [
        "dbg!(got.set(2));",
        "let _ = vec![got.set(2)];",
        "dbg!(set(&got));",
        "assert_ne!(got.replace(2), 9);",
        // The macro hands the result on.
        "dbg!(&got).set(2);",
        "vec![&got][0].set(2);",
        "let held = dbg!(&got);\nheld.set(2);",
        "let _ = dbg!(&got).replace(2);",
    ] {
        let body =
            format!("let got = rate(None);\n{change}\nassert_eq!(got, std::cell::Cell::new(2));");
        assert!(!exposed_beside(CELL, SET, &body)?, "{body}");
    }
    for body in [
        "let got = rate(None);\nassert_eq!(got, std::cell::Cell::new(2));",
        "let got = rate(None);\ndbg!(&got);\nassert_eq!(got, std::cell::Cell::new(2));",
    ] {
        assert!(exposed_beside(CELL, SET, body)?, "{body}");
    }
    Ok(())
}
