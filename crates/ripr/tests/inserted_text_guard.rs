//! #5305: an added `if s.starts_with('-') { return Err(E::Minus); }` is read
//! with the return it holds. The guard is credited only when a test asserts
//! that error on the owner's own call and no other exit returns it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the added guard's condition for the test body `test`, in an
/// owner whose unchanged tail is `tail`.
fn guard_class(name: &str, tail: &str, test: &str) -> Result<ExposureClass, String> {
    let repo = TempRepo(
        std::env::temp_dir().join(format!("ripr-text-guard-{name}-{}", std::process::id())),
    );
    let write = |path: &str, text: &str| {
        std::fs::write(repo.0.join(path), text).map_err(|error| error.to_string())
    };
    std::fs::create_dir_all(repo.0.join("src")).map_err(|error| error.to_string())?;
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(
        "src/lib.rs",
        &format!(
            "#[derive(Debug, PartialEq)]
pub enum E {{
    Minus,
    Other,
}}
pub fn parse(s: &str) -> Result<u32, E> {{
    if s.starts_with('-') {{
        return Err(E::Minus);
    }}
    {tail}
}}
pub fn other() -> Result<u32, E> {{
    Err(E::Minus)
}}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn a_leading_minus_is_refused() {{
        {test}
    }}
}}
"
        ),
    )?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -6,2 +6,5 @@
 pub fn parse(s: &str) -> Result<u32, E> {{
+    if s.starts_with('-') {{
+        return Err(E::Minus);
+    }}
     {tail}
"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .map(|finding| finding.class.clone())
        .ok_or_else(|| format!("{name}: no finding on the guard"))
}

#[test]
fn an_added_text_guard_is_credited_only_by_an_assertion_on_its_own_return() -> Result<(), String> {
    let converts = "s.parse().map_err(|_| E::Other)";
    let exact = "assert_eq!(parse(\"-1\"), Err(E::Minus));";
    for (name, tail, test, expected) in [
        ("exact", converts, exact, ExposureClass::Exposed),
        // The tail returns the same error, so the test passes without the guard.
        (
            "same-error",
            "s.parse().map_err(|_| E::Minus)",
            exact,
            ExposureClass::InfectionUnknown,
        ),
        // The error is asserted on another function; no input makes the guard true.
        (
            "other-function",
            converts,
            "assert_eq!(parse(\"1\"), Ok(1));\n        assert_eq!(other(), Err(E::Minus));",
            ExposureClass::InfectionUnknown,
        ),
        (
            "other-function-matches",
            converts,
            "assert_eq!(parse(\"1\"), Ok(1));\n        assert!(matches!(other(), Err(E::Minus)));",
            ExposureClass::InfectionUnknown,
        ),
    ] {
        assert_eq!(guard_class(name, tail, test)?, expected, "{name}");
    }
    Ok(())
}
