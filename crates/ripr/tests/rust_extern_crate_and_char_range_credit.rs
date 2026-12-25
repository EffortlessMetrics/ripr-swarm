//! Two correct Rust tests that lost `exposed` (#20440, #20460).
//!
//! #20440: `extern crate demo;` at the top of an integration test binds
//! `demo` to the crate `demo`, as `use demo;` does, so the crate-qualified
//! call `demo::length_bucket(8)` still pairs with its boundary. A rename
//! (`extern crate std as demo;`) binds `demo` to another crate and must not
//! gain credit.
//!
//! #20460: a char range arm (`'a'..='f' => 10`) is selected by an exact
//! test of a char inside it, as an integer or byte range is. A char outside
//! the range never runs the changed arm and must not gain credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The classes of every finding for a one-file library edit plus files.
fn classes(
    package: &str,
    files: &[(&str, &str)],
    diff: &str,
) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-extern-char-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = TempRepo { root };
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = repo.root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("mkdir: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write: {error}"))
    };
    write(
        "Cargo.toml",
        &format!(
            "[package]\nname = \"{package}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n"
        ),
    )?;
    for (path, text) in files {
        write(path, text)?;
    }
    write("diff.patch", diff)?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if output.findings.is_empty() {
        return Err("no finding on the changed line".to_string());
    }
    Ok(output
        .findings
        .iter()
        .map(|finding| finding.class.clone())
        .collect())
}

const BUCKET: &str = "pub fn length_bucket(n: usize) -> u32 {\n    if n >= 8 {\n        3\n    } else {\n        2\n    }\n}\n";
const BUCKET_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn length_bucket(n: usize) -> u32 {\n-    if n > 8 {\n+    if n >= 8 {\n         3\n";
const BUCKET_TEST: &str =
    "#[test]\nfn boundary() {\n    assert_eq!(demo::length_bucket(8), 3);\n}\n";

fn bucket(header: &str) -> Result<Vec<ExposureClass>, String> {
    let test = format!("{header}{BUCKET_TEST}");
    classes(
        "demo",
        &[("src/lib.rs", BUCKET), ("tests/lib.rs", test.as_str())],
        BUCKET_DIFF,
    )
}

#[test]
fn extern_crate_of_the_own_library_keeps_the_boundary_pairing() -> Result<(), String> {
    for header in [
        "",
        "extern crate demo;\n\n",
        "extern crate demo as demo;\n\n",
    ] {
        let found = bucket(header)?;
        if found.iter().any(|class| *class != ExposureClass::Exposed) {
            return Err(format!("{header:?} must keep `exposed`: {found:?}"));
        }
    }
    Ok(())
}

#[test]
fn extern_crate_renaming_another_crate_gains_no_credit() -> Result<(), String> {
    let found = bucket("extern crate std as demo;\n\n")?;
    if found.contains(&ExposureClass::Exposed) {
        return Err(format!("`demo` names std here: {found:?}"));
    }
    Ok(())
}

/// `val` with `pattern => 10` changed to `=> 11`, and one exact test.
fn char_arm(pattern: &str, input: &str, expected: u32) -> Result<Vec<ExposureClass>, String> {
    let source = format!(
        "pub fn val(c: char) -> u32 {{\n    match c {{\n        {pattern} => 11,\n        _ => 0,\n    }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        assert_eq!(val({input}), {expected});\n    }}\n}}\n"
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,3 +2,3 @@\n     match c {{\n-        {pattern} => 10,\n+        {pattern} => 11,\n         _ => 0,\n"
    );
    classes("chars", &[("src/lib.rs", source.as_str())], &diff)
}

#[test]
fn a_char_inside_a_char_range_arm_selects_it() -> Result<(), String> {
    for (pattern, input) in [
        ("'a'..='f'", "'a'"),
        ("'a'..='f'", "'f'"),
        ("'a'..'g'", "'f'"),
        ("..='f'", "'b'"),
        ("'a'", "'a'"),
    ] {
        let found = char_arm(pattern, input, 11)?;
        if found.iter().any(|class| *class != ExposureClass::Exposed) {
            return Err(format!("{input} selects {pattern}: {found:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_char_outside_a_char_range_arm_gains_no_credit() -> Result<(), String> {
    for (pattern, input) in [("'a'..='f'", "'g'"), ("'a'..'g'", "'g'"), ("'b'..", "'a'")] {
        let found = char_arm(pattern, input, 0)?;
        if found.contains(&ExposureClass::Exposed) {
            return Err(format!("{input} never runs {pattern}: {found:?}"));
        }
    }
    Ok(())
}
