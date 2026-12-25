//! An assertion that holds on both versions adds no credit, but the same test
//! may check the changed function in another way (#20444, #20854). Those rules refuse the assertion only when it is all the test does
//! with the function.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classes of the change of `old` to `new`, one line of `source` written
/// `@`, under one test with the body `body` in a file that also holds `top`.
fn classes(
    (source, old, new): (&str, &str, &str),
    top: &str,
    body: &str,
) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-judged-uses-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let line = source
        .lines()
        .position(|line| line == "@")
        .ok_or("no changed line")?
        + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
    );
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source.replace('@', new)),
        (
            "tests/t.rs",
            format!("use app::*;\n{top}\n#[test]\nfn t() {{\n    {body}\n}}\n"),
        ),
        ("diff.patch", diff),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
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
        return Err(format!("no finding for {body}"));
    }
    Ok(output
        .findings
        .into_iter()
        .map(|finding| finding.class)
        .collect())
}

const SLUG: (&str, &str, &str) = (
    "fn inner(s: &str) -> usize {\n    s.len()\n}\npub fn slug(s: &str) -> usize {\n@\n}\n",
    "    inner(s)",
    "    inner(s.trim())",
);

#[test]
fn a_check_beside_the_blind_assertion_keeps_the_credit() -> Result<(), String> {
    let check = "fn check(v: usize) {\n    assert_eq!(v, 1);\n}";
    for (top, beside) in [
        (check, "check(slug(\" a\"));"),
        ("", "if slug(\" a\") != 1 {\n        panic!();\n    }"),
        (
            "",
            "let mut s = String::from(\" \");\n    while slug(&s) < 2 {\n        s.push('a');\n    }\n    assert_eq!(s.len(), 3);",
        ),
    ] {
        let found = classes(
            SLUG,
            top,
            &format!("{beside}\n    assert_eq!(slug(\"a b\"), 3);"),
        )?;
        assert!(
            found.contains(&ExposureClass::Exposed),
            "{beside}: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn the_blind_assertion_alone_adds_none() -> Result<(), String> {
    for body in [
        "assert_eq!(slug(\"a b\"), 3);",
        "let got = slug(\"a b\");\n    assert_eq!(got, 3);",
    ] {
        let found = classes(SLUG, "", body)?;
        assert!(
            !found.contains(&ExposureClass::Exposed),
            "{body}: {found:?}"
        );
    }
    Ok(())
}
