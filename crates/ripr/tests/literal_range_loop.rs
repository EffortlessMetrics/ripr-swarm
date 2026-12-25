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
    class_of(LIB, DIFF, ProbeFamily::Predicate, body)
}

/// The class of the changed line of `family` in `lib` under a test `body`.
fn class_of(
    lib: &str,
    diff: &str,
    family: ProbeFamily,
    body: &str,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-literal-range-loop-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("#[test]\nfn full_channel_reports_full() {{\n    {body}\n}}\n");
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", lib),
        ("tests/bounded.rs", test.as_str()),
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
    let finding = output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family == family)
        .ok_or("missing changed probe")?;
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

/// `half` divides by 3 where it divided by 2.
const HALF: &str = "pub fn half(x: i64) -> i64 {\n    x / 3\n}\n";
const HALF_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn half(x: i64) -> i64 {\n-    x / 2\n+    x / 3\n }\n";

fn half_with(body: &str) -> Result<ExposureClass, String> {
    class_of(HALF, HALF_DIFF, ProbeFamily::ReturnValue, body)
}

#[test]
fn a_call_on_the_loop_variable_needs_a_value_where_the_versions_differ() -> Result<(), String> {
    // Each of these fails once the divisor is 2 again.
    for body in [
        "for x in 2..4 { assert_eq!(chan::half(x + 1), 1); }",
        "for x in 6..7 { assert_eq!(2, chan::half(x)); }",
        "for a in 4..5 { for b in 0..=1 { assert_eq!(chan::half(a + b), 1); } }",
        "for _ in 0..3 { assert_eq!(chan::half(6), 2); }",
        "for x in 0..3 { assert_eq!(chan::half(6), 2, \"round {x}\"); }",
        "for _ in 0..3 { let v = 6; assert_eq!(chan::half(v), 2); }",
    ] {
        assert_eq!(half_with(body)?, ExposureClass::Exposed, "{body}");
    }
    // Each of these passes with either divisor, or its inputs are not read.
    for body in [
        "for x in 0..2 { assert_eq!(chan::half(x), 0); }",
        "for x in 0..=1 { assert_eq!(chan::half(x), 0); }",
        "for x in -1..1 { assert_eq!(chan::half(x), 0); }",
        "for x in 0..2 { let y = x; assert_eq!(chan::half(y), 0); }",
        "for x in 0..2 { let r = chan::half(x); assert_eq!(r, 0); }",
        "for x in 0..2 { let mut y = 0; y += x; assert_eq!(chan::half(y), 0); }",
        "for x in 4..6 { let x = x - 4; assert_eq!(chan::half(x), 0); }",
        "for a in 0..1 { for b in 0..2 { assert_eq!(chan::half(a + b), 0); } }",
        "let mut n = 0; for _ in 0..2 { assert_eq!(chan::half(n), 0); n += 1; }",
        "for x in 0..9 { assert_eq!(chan::half(x), 0); break; }",
    ] {
        assert_eq!(half_with(body)?, ExposureClass::WeaklyExposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_helper_called_with_the_loop_variable_lends_no_input() -> Result<(), String> {
    let helper = "fn check(x: i64, want: i64) { assert_eq!(chan::half(x), want); }";
    assert_eq!(
        half_with(&format!("{helper} for _ in 0..2 {{ check(6, 2); }}"))?,
        half_with(&format!("{helper} check(6, 2);"))?,
        "a fixed call in the loop reads like one outside it"
    );
    let lib = format!(
        "{HALF}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    {}\n    #[test]\n    fn full_channel_reports_full() {{\n        for x in 0..2 {{\n            check(x, 0);\n        }}\n    }}\n}}\n",
        helper.replace("chan::", "")
    );
    assert_ne!(
        class_of(&lib, HALF_DIFF, ProbeFamily::ReturnValue, "")?,
        ExposureClass::Exposed,
        "check(0, 0) and check(1, 0) pass with either divisor"
    );
    Ok(())
}

#[test]
fn a_shared_name_does_not_observe_through_the_loop_variable() -> Result<(), String> {
    // The changed line calls the owner itself, so the assertion shares its
    // name; the base cases never reach that line.
    let lib = "pub fn fact(n: i64) -> i64 {\n    if n < 2 {\n        return 1;\n    }\n    n * fact(n - 1)\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,5 +2,5 @@\n     if n < 2 {\n         return 1;\n     }\n-    n + fact(n - 1)\n+    n * fact(n - 1)\n }\n";
    assert_eq!(
        class_of(
            lib,
            diff,
            ProbeFamily::ReturnValue,
            "for n in 0..=1 { assert_eq!(chan::fact(n), 1); }"
        )?,
        ExposureClass::WeaklyExposed
    );
    // The pushed value is 0 for both divisors.
    let lib = "pub fn note(x: i64, out: &mut Vec<i64>) {\n    out.push(x / 3);\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn note(x: i64, out: &mut Vec<i64>) {\n-    out.push(x / 2);\n+    out.push(x / 3);\n }\n";
    let note = |header: &str, input: &str, want: &str| {
        class_of(
            lib,
            diff,
            ProbeFamily::SideEffect,
            &format!(
                "{header} {{ let mut out = Vec::new(); chan::note({input}, &mut out); assert_eq!(out, vec![{want}]); }}"
            ),
        )
    };
    assert_eq!(
        note("for x in 0..2", "x", "0")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(note("for _ in 0..2", "6", "2")?, ExposureClass::Exposed);
    Ok(())
}
