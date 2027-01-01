//! A test that calls a macro ripr does not expand (#20465): the assertion is
//! refused, because a hidden `return` or `?` could skip it. When nothing
//! readable spells such an exit, the finding is an unknown and not a gap.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of `a + 2` to `a * 2` when the one integration test's file holds
/// `support` and the test's body is `body`.
fn class_with(support: &str, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-unread-macro-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!("use app::*;\n{support}\n#[test]\nfn pins() {{\n    {body}\n}}\n");
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", "pub fn f(a: u32) -> u32 {\n    a * 2\n}\n"),
        ("tests/pins.rs", test.as_str()),
        (
            "diff.patch",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn f(a: u32) -> u32 {\n-    a + 2\n+    a * 2\n }\n",
        ),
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
    let [finding] = output.findings.as_slice() else {
        return Err(format!("expected one finding: {:?}", output.findings));
    };
    assert!(
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "pins"),
        "the test must be related: {finding:?}"
    );
    Ok(finding.class.clone())
}

#[test]
fn a_macro_that_shows_no_exit_is_a_limit_and_not_a_gap() -> Result<(), String> {
    for (support, body) in [
        (
            "macro_rules! five { () => { 5 } }",
            "let x = five!();\n    assert_eq!(f(x), 7);",
        ),
        (
            "macro_rules! noop { () => {} }",
            "noop!();\n    assert_eq!(f(5), 7);",
        ),
        // The `?` is a repetition, not an operator.
        (
            "macro_rules! add { ($a:expr, $b:expr $(,)?) => { $a + $b } }",
            "let x = add!(2, 3);\n    assert_eq!(f(x), 7);",
        ),
        // Nothing in the workspace defines it.
        ("use other::setup;", "setup!();\n    assert_eq!(f(5), 7);"),
    ] {
        assert_eq!(
            class_with(support, body)?,
            ExposureClass::StaticUnknown,
            "{support} {body}"
        );
    }
    Ok(())
}

#[test]
fn a_later_exit_macro_read_over_an_earlier_unread_macro() -> Result<(), String> {
    // #21552: remember the first unread macro, but a later exit still refuses.
    for body in [
        "let _x = five!();\n    leave!();\n    assert_eq!(f(5), 7);",
        "leave!();\n    let _x = five!();\n    assert_eq!(f(5), 7);",
    ] {
        assert_eq!(
            class_with(
                "macro_rules! five { () => { 5 } }\nmacro_rules! leave { () => { return } }",
                body
            )?,
            ExposureClass::ReachableUnrevealed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_macro_that_shows_an_exit_keeps_the_gap() -> Result<(), String> {
    for (support, body) in [
        (
            "macro_rules! leave { () => { return } }",
            "leave!();\n    assert_eq!(f(5), 7);",
        ),
        (
            "macro_rules! leave { () => { std::process::exit(0) } }",
            "leave!();\n    assert_eq!(f(5), 7);",
        ),
        // The call hands the exit in.
        (
            "macro_rules! run { ($body:expr) => { $body } }",
            "run!(return);\n    assert_eq!(f(5), 7);",
        ),
        // The macro may drop the assertion it is given.
        (
            "macro_rules! drop_it { ($($t:tt)*) => {} }\nuse drop_it as gone;",
            "gone!(assert_eq!(f(5), 7));",
        ),
        // Another crate's assertion of a standard name may compare nothing.
        ("", "similar_asserts::assert_eq!(f(5), 10);"),
        ("", "similar_asserts::r#assert_eq!(f(5), 10);"),
    ] {
        assert_eq!(
            class_with(support, body)?,
            ExposureClass::ReachableUnrevealed,
            "{support} {body}"
        );
    }
    Ok(())
}
