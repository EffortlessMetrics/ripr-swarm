//! #21833: a test that puts its own error in the place of the one the changed
//! function returned kept `exposed`, whether it did so in the test or in a
//! helper beside it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(std::path::PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LIB: &str = "#[derive(Debug, PartialEq, Clone, Copy)]
pub enum E { A, B }
pub fn g(n: i32) -> Result<i32, E> {
    if n > 8 {
        return Err(E::B);
    }
    Ok(n)
}
";
const HUNK: &str = "@@ -4,3 +4,3 @@
     if n > 8 {
-        return Err(E::A);
+        return Err(E::B);
     }
";
/// Puts `E::B` in the place of whatever it is given.
const REPLACES: &str = "fn m(_: E) -> E { E::B }\n";

/// Whether the changed `return` reads `exposed` under the tests in `file`.
fn exposed(file: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = format!("ripr-replaced-error-{}-{sequence}", std::process::id());
    let repo = TempRepo(std::env::temp_dir().join(name));
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.0.join(directory)).map_err(|error| error.to_string())?;
    }
    let diff =
        format!("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{HUNK}");
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", LIB),
        ("tests/it.rs", &format!("use app::{{E, g}};\n{file}")),
        ("diff.patch", &diff),
    ] {
        std::fs::write(repo.0.join(path), text).map_err(|error| error.to_string())?;
    }
    let findings = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    if findings.is_empty() {
        return Err(format!("no finding for {file}"));
    }
    Ok(findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

fn test(name: &str, body: &str) -> String {
    format!("#[test]\nfn {name}() {{\n    {body}\n}}\n")
}

/// Each row passes on both versions as first written, and fails on the old one
/// as written second.
#[test]
fn a_replaced_error_is_not_credited_and_a_kept_one_is() -> Result<(), String> {
    let keeps = "fn m(e: E) -> E { e }\n";
    let checked = "assert_eq!(got, Err(E::B));";
    for (replaced, kept) in [
        ("g(9).map_err(m)", "g(9).map_err(m)"),
        (
            "Err::<i32, E>(m(g(9).unwrap_err()))",
            "Err::<i32, E>(m(g(9).unwrap_err()))",
        ),
        ("g(9).or(Err(E::B))", "g(9).or(g(9))"),
        (
            "g(9).or_else(|_| Err::<i32, E>(E::B))",
            "g(9).or_else(|e| Err::<i32, E>(e))",
        ),
    ] {
        let run = |call: &str| test("t", &format!("let got = {call};\n    {checked}"));
        assert!(
            !exposed(&format!("{REPLACES}{}", run(replaced)))?,
            "{replaced}"
        );
        assert!(exposed(&format!("{keeps}{}", run(kept)))?, "{kept}");
        // The function is declared in the test itself.
        let inner = |item: &str, call: &str| {
            test("t", &format!("{item}    let got = {call};\n    {checked}"))
        };
        assert!(!exposed(&inner(REPLACES, replaced))?, "inner {replaced}");
        assert!(exposed(&inner(keeps, kept))?, "inner {kept}");
    }
    Ok(())
}

/// A helper beside the tests that calls the function is run with them.
#[test]
fn a_helper_that_checks_the_replaced_error_lends_no_credit() -> Result<(), String> {
    let replaces =
        "fn check() {\n    let got = g(9).map_err(m);\n    assert_eq!(got, Err(E::B));\n}\n";
    let keeps = "fn keep() {\n    assert_eq!(g(9), Err(E::B));\n}\n";
    let first = test("first", "check();");
    assert!(!exposed(&format!("{REPLACES}{replaces}{first}"))?);
    // Another test tells the versions apart, through a helper of its own, one
    // that calls that helper, or a thread that runs it.
    for (other, body) in [
        ("", "keep();"),
        ("fn outer() {\n    keep();\n}\n", "outer();"),
        ("", "std::thread::spawn(keep).join().unwrap();"),
    ] {
        let second = test("second", body);
        assert!(
            exposed(&format!(
                "{REPLACES}{replaces}{keeps}{other}{first}{second}"
            ))?,
            "{other}{body}"
        );
    }
    Ok(())
}
