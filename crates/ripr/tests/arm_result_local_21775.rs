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
            format!("use app::*;\n\n#[test]\nfn arm() {{\n{body}\n}}\n"),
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
    Ok(output
        .findings
        .iter()
        .all(|finding| finding.class == ExposureClass::Exposed))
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
