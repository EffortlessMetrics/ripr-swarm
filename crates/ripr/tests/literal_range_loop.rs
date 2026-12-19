//! A `for` over a non-empty range of integer literals runs its body at least
//! once, so an assertion in it is read like one in a `for` over a non-empty
//! array (#17829, RIPR-SPEC-0197). An empty, reversed or unread range keeps
//! the assertion uncredited, and the loop's own names are never read as an
//! expected value.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"chan\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

const LIB: &str = "pub fn is_full(cap: usize, len: usize) -> bool {\n    len >= cap\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn is_full(cap: usize, len: usize) -> bool {\n-    len > cap\n+    len >= cap\n }\n";

const PIN: &str = "assert_eq!(chan::is_full(4, 4), true); assert_eq!(chan::is_full(4, 3), false);";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed predicate when the pinning test's body is `body`.
fn class_with(body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-literal-range-loop-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("#[test]\nfn full_channel_reports_full() {{\n    {body}\n}}\n");
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", LIB),
        ("tests/bounded.rs", test.as_str()),
        ("diff.patch", DIFF),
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
    let finding = output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or("missing changed predicate probe")?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "full_channel_reports_full"),
        "the looping test must be the related test: {finding:?}"
    );
    Ok(finding.class)
}

#[test]
fn an_assertion_in_a_non_empty_literal_range_loop_pins_like_a_straight_line_one()
-> Result<(), String> {
    assert_eq!(
        class_with(PIN)?,
        ExposureClass::Exposed,
        "the straight-line test is the control"
    );
    assert_eq!(
        class_with(&format!("for _ in [0, 1] {{ {PIN} }}"))?,
        ExposureClass::Exposed,
        "the non-empty array loop is the second control"
    );
    for header in [
        "for _ in 0..3",
        "for _round in 1..=36",
        "for _ in 0..=0",
        "for _ in (0..10)",
        "for _ in 0u8..10",
        "for _ in -3..3",
    ] {
        assert_eq!(
            class_with(&format!("{header} {{ {PIN} }}"))?,
            ExposureClass::Exposed,
            "this loop runs its body at least once: {header:?}"
        );
    }
    assert_eq!(
        class_with(&format!("for _ in 0..2 {{ for _ in 1..3 {{ {PIN} }} }}"))?,
        ExposureClass::Exposed,
        "nested non-empty ranges both run"
    );
    Ok(())
}

#[test]
fn a_range_that_may_be_empty_keeps_the_assertion_uncredited() -> Result<(), String> {
    for header in [
        "for _ in 0..0",
        "for _ in 5..3",
        "for _ in 5..=3",
        "let n = 3;\n    for _ in 0..n",
        "const N: usize = 3;\n    for _ in 0..N",
        "for _ in (0..3).rev()",
        "for _ in (0..3).step_by(2)",
        "for _ in 0..3 + 1",
        "'rounds: for _ in 0..3",
    ] {
        assert_ne!(
            class_with(&format!("{header} {{ {PIN} }}"))?,
            ExposureClass::Exposed,
            "this loop is not known to run its body: {header:?}"
        );
    }
    for body in [
        // An exit before the assertion may skip it on every iteration.
        format!("for round in 0..3 {{ if round == 0 {{ break; }} {PIN} }}"),
        format!("for round in 0..3 {{ if round < 9 {{ continue; }} {PIN} }}"),
        // A non-empty outer range does not make an empty inner one run.
        format!("for _ in 0..2 {{ for _ in 3..3 {{ {PIN} }} }}"),
    ] {
        assert_ne!(
            class_with(&body)?,
            ExposureClass::Exposed,
            "the assertion may never run: {body:?}"
        );
    }
    Ok(())
}

#[test]
fn a_range_loop_name_is_never_an_expected_value() -> Result<(), String> {
    for body in [
        // The expected operand is the loop's own `let`, which may hold the
        // owner's output.
        "for _ in 0..3 { let want = chan::is_full(4, 4); assert_eq!(chan::is_full(4, 4), want); }",
        // The expected operand is computed from the loop variable.
        "for len in 4..5 { assert_eq!(chan::is_full(4, 4), len == 4); }",
    ] {
        assert_ne!(
            class_with(body)?,
            ExposureClass::Exposed,
            "a loop-bound expected value is not a discriminator: {body:?}"
        );
    }
    Ok(())
}
