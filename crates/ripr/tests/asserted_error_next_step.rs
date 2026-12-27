//! #15274: a weak finding on a changed `return Err(E::Invalid(0));` does not
//! ask for the assertion a test already makes, and it does not mistake a local
//! or imported function of the owner's name for the owner.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class and next step of the added guard's return for the test `test`,
/// in a test module that also holds `import`.
fn next_step(name: &str, import: &str, test: &str) -> Result<(ExposureClass, String), String> {
    let repo = TempRepo(
        std::env::temp_dir().join(format!("ripr-asserted-error-{name}-{}", std::process::id())),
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
    Invalid(usize),
    Other,
}}
pub fn parse(s: &str) -> Result<u32, E> {{
    if s.starts_with('-') {{
        return Err(E::Invalid(0));
    }}
    digits(s)
}}
fn digits(s: &str) -> Result<u32, E> {{
    s.parse().map_err(|_| E::Other)
}}
#[cfg(test)]
mod tests {{
    use super::*;
    {import}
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
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -6,2 +6,5 @@
 pub fn parse(s: &str) -> Result<u32, E> {
+    if s.starts_with('-') {
+        return Err(E::Invalid(0));
+    }
     digits(s)
",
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
        .find(|finding| finding.probe.family == ProbeFamily::ErrorPath)
        .map(|finding| {
            (
                finding.class.clone(),
                finding.recommended_next_step.clone().unwrap_or_default(),
            )
        })
        .ok_or_else(|| format!("{name}: no finding on the return"))
}

#[test]
fn the_step_names_an_assertion_on_the_owner_only() -> Result<(), String> {
    let asserted = "assert_eq!(parse(\"-1\"), Err(E::Invalid(0)));";
    let closure = format!(
        "assert_eq!(parse(\"1\"), Ok(1));
        let parse = |_: &str| -> Result<u32, E> {{ Err(E::Invalid(0)) }};
        {asserted}"
    );
    for (name, import, test, names_the_test) in [
        ("direct", "", asserted, true),
        ("local-closure", "", closure.as_str(), false),
        ("imported", "use other::parse;", asserted, false),
        ("renamed", "use other::scan as parse;", asserted, false),
    ] {
        let (class, step) = next_step(name, import, test)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{name}");
        assert_eq!(
            step.contains("`a_leading_minus_is_refused` already asserts an exact value"),
            names_the_test,
            "{name}: {step}"
        );
    }
    Ok(())
}
