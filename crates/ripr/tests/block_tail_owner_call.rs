//! An exact assertion whose operand is a plain block ending in the owner
//! call pins the call as the straight-line spelling does (#20287,
//! RIPR-SPEC-0197). A block that reads a name bound outside it, declares
//! anything, or ends in more than the one call keeps its uncredited reading,
//! and a call at which both versions agree stays uncredited inside a block.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"k\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

/// `cut(6)` is 3 before the edit and 2 after it; `cut(0)` and `cut(1)` are
/// 0 on both versions.
const LIB: &str = "pub fn cut(x: u32) -> u32 {\n    x / 3\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn cut(x: u32) -> u32 {\n-    x / 2\n+    x / 3\n }\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed return value when the test's body is `body`.
fn class_with(body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-block-tail-owner-call-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("#[test]\nfn cut_halves() {{\n    {body}\n}}\n");
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", LIB),
        ("tests/t.rs", test.as_str()),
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
        .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .ok_or("missing changed probe")?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "cut_halves"),
        "the block test must be the related test: {finding:?}"
    );
    Ok(finding.class)
}

#[test]
fn a_plain_block_ending_in_the_owner_call_pins_like_the_straight_line_call() -> Result<(), String> {
    assert_eq!(
        class_with("assert_eq!(k::cut(6), 3);")?,
        ExposureClass::Exposed,
        "the straight-line test is the control"
    );
    for body in [
        "assert_eq!({ k::cut(6) }, 3);",
        "assert_eq!({ let y = 6; k::cut(y) }, 3);",
        "assert_eq!(3, { let y = 6; k::cut(y) });",
        "assert_eq!(({ let y = 5; let one = 1; k::cut(y + one) }), 3);",
    ] {
        assert_eq!(class_with(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_block_call_at_which_both_versions_agree_stays_uncredited() -> Result<(), String> {
    assert_eq!(
        class_with("assert_eq!(k::cut(0), 0);")?,
        ExposureClass::WeaklyExposed,
        "the straight-line test is the control"
    );
    for body in [
        "assert_eq!({ k::cut(0) }, 0);",
        "assert_eq!({ let y = 1; k::cut(y) }, 0);",
        "assert_eq!({ let y = 6; k::cut(y - y) }, 0);",
    ] {
        assert_eq!(class_with(body)?, ExposureClass::WeaklyExposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_block_that_reads_an_outer_name_or_declares_one_lends_no_call() -> Result<(), String> {
    for body in [
        // The outer binding decides the argument; each of these passes on
        // both versions.
        "let z = 1;\n    assert_eq!({ k::cut(z) }, 0);",
        "let z = 0;\n    assert_eq!({ let y = 6; k::cut(z * y) }, 0);",
        "const Y: u32 = 0;\n    assert_eq!({ k::cut(Y) }, 0);",
        // The tail is more than the one call.
        "assert_eq!({ let y = 6; k::cut(y) * 0 }, 0);",
        "assert_eq!({ let y = 6; k::cut(y) - k::cut(y) }, 0);",
        // A mutable binding may change before the call.
        "assert_eq!({ let mut y = 6; y -= 6; k::cut(y) }, 0);",
    ] {
        assert_eq!(class_with(body)?, ExposureClass::WeaklyExposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_block_assertion_that_does_not_run_or_names_another_function_stays_uncredited()
-> Result<(), String> {
    for body in [
        "if false {\n        assert_eq!({ k::cut(6) }, 3);\n    }",
        "let _later = || assert_eq!({ k::cut(6) }, 99);",
        "fn cut(_: u32) -> u32 { 3 }\n    assert_eq!({ cut(6) }, 3);",
    ] {
        assert_ne!(class_with(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}
