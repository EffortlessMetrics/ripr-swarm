//! #15274: an early `return Err(E::Variant(..))` beside a tail that converts
//! its error is credited only when the tail's `map_err` is the standard one.
//! `--mode instant` indexes the changed files alone, so an unchanged module
//! could define its own `map_err` unseen, and the credit is withheld there.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;

const GUARD: &str = "    if s.starts_with('-') {
        return Err(E::Invalid(0));
    }
";

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classes of the guard's `return` for a tail `conv::digits(s).map_err(..)`,
/// where `conv` is an unchanged module holding `module`.
fn return_classes(name: &str, module: &str, mode: Mode) -> Result<Vec<ExposureClass>, String> {
    let repo = TempRepo(
        std::env::temp_dir().join(format!("ripr-converted-exit-{name}-{}", std::process::id())),
    );
    let write = |path: &str, text: &str| {
        std::fs::write(repo.0.join(path), text).map_err(|error| error.to_string())
    };
    std::fs::create_dir_all(repo.0.join("src")).map_err(|error| error.to_string())?;
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/conv.rs", module)?;
    write(
        "src/lib.rs",
        &format!(
            "pub mod conv;
#[derive(Debug, PartialEq)]
pub enum E {{
    Invalid(usize),
    Other,
}}
pub fn parse(s: &str) -> Result<u32, E> {{
{GUARD}    conv::digits(s).map_err(|_| E::Other)
}}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn a_leading_minus_is_refused() {{
        assert_eq!(parse(\"-1\"), Err(E::Invalid(0)));
    }}
}}
"
        ),
    )?;
    let added: String = GUARD.lines().map(|line| format!("+{line}\n")).collect();
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -7,2 +7,5 @@
 pub fn parse(s: &str) -> Result<u32, E> {{
{added}     conv::digits(s).map_err(|_| E::Other)
"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output
        .findings
        .iter()
        .filter(|finding| {
            matches!(
                finding.probe.family,
                ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
            )
        })
        .map(|finding| finding.class.clone())
        .collect())
}

#[test]
fn a_converted_exit_is_credited_only_from_a_complete_index() -> Result<(), String> {
    let standard = "pub fn digits(s: &str) -> Result<u32, std::num::ParseIntError> {
    s.parse()
}
";
    let own = "use crate::E;
pub struct Digits;
impl Digits {
    pub fn map_err(self, _convert: fn(()) -> E) -> Result<u32, E> {
        Err(E::Invalid(0))
    }
}
pub fn digits(_s: &str) -> Digits {
    Digits
}
";
    let exposed = vec![ExposureClass::Exposed; 2];
    let weak = vec![ExposureClass::WeaklyExposed; 2];
    assert_eq!(
        return_classes("standard-draft", standard, Mode::Draft)?,
        exposed
    );
    assert_eq!(
        return_classes("standard-instant", standard, Mode::Instant)?,
        weak
    );
    assert_eq!(return_classes("own-draft", own, Mode::Draft)?, weak);
    assert_eq!(return_classes("own-instant", own, Mode::Instant)?, weak);
    Ok(())
}
