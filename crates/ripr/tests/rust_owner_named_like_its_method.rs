//! #20336: a function named like a method its changed return calls (`max`
//! calling `.max()`, `sum` calling `.sum()`, `count` calling `.count()`) read
//! `exposed` from any exact assertion, because the owner's own name at the head
//! of the asserted call was read as the changed expression's `.max()` token.
//! The same function under another name read `weakly_exposed`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-owner-named-like-its-method-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // Owned before anything is written, so a failed step still cleans up.
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(repo)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class of the changed return line 2 of `signature` (old body `before`,
/// new body `after`) under a unit test with the one statement `assertion`.
fn class_of(
    signature: &str,
    before: &str,
    after: &str,
    assertion: &str,
) -> Result<ExposureClass, String> {
    let lib = format!(
        "pub fn {signature} {{\n    {after}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn checks() {{\n        {assertion}\n    }}\n}}\n"
    );
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn {signature} {{\n-    {before}\n+    {after}\n }}\n"
    );
    let repo = TempRepo::create(&lib, &patch)?;
    let report = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let changed: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 2
        })
        .collect();
    match changed.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!(
            "{assertion}: {} changed return values",
            other.len()
        )),
    }
}

const MAX_BEFORE: &str = "a.iter().copied().max().unwrap_or(0)";
const MAX_AFTER: &str = "a.iter().copied().max().unwrap_or(1)";
const SUM_BEFORE: &str = "a.iter().sum()";
const SUM_AFTER: &str = "a.iter().skip(1).sum()";
const COUNT_BEFORE: &str = "xs.iter().count()";
const COUNT_AFTER: &str = "xs.iter().skip(1).count()";

#[test]
fn an_owner_named_like_its_method_reads_as_another_name_does() -> Result<(), String> {
    // Each test passes on the old and the new body: its input never tells
    // them apart.
    for (signature, before, after, assertion, renamed) in [
        (
            "max(a: &[u32]) -> u32",
            MAX_BEFORE,
            MAX_AFTER,
            "assert_eq!(max(&[3, 9]), 9);",
            (
                "largest(a: &[u32]) -> u32",
                "assert_eq!(largest(&[3, 9]), 9);",
            ),
        ),
        (
            "sum(a: &[u32]) -> u32",
            SUM_BEFORE,
            SUM_AFTER,
            "assert_eq!(sum(&[]), 0);",
            ("total(a: &[u32]) -> u32", "assert_eq!(total(&[]), 0);"),
        ),
        (
            "count(xs: &[u8]) -> usize",
            COUNT_BEFORE,
            COUNT_AFTER,
            "assert_eq!(count(&[]), 0);",
            (
                "count_positive(xs: &[u8]) -> usize",
                "assert_eq!(count_positive(&[]), 0);",
            ),
        ),
        (
            "count<T>(xs: &[T]) -> usize",
            COUNT_BEFORE,
            COUNT_AFTER,
            "assert_eq!(count::<u8>(&[]), 0);",
            (
                "count_positive(xs: &[u8]) -> usize",
                "assert_eq!(count_positive(&[]), 0);",
            ),
        ),
    ] {
        let class = class_of(signature, before, after, assertion)?;
        assert_ne!(class, ExposureClass::Exposed, "{signature} / {assertion}");
        let (other, other_assertion) = renamed;
        assert_eq!(
            class,
            class_of(other, before, after, other_assertion)?,
            "{signature} reads unlike {other}"
        );
    }
    Ok(())
}

#[test]
fn an_input_that_separates_the_bodies_keeps_its_credit() -> Result<(), String> {
    // `sum(&[4, 5])` is 9 before the edit and 5 after it.
    assert_eq!(
        class_of(
            "sum(a: &[u32]) -> u32",
            SUM_BEFORE,
            SUM_AFTER,
            "assert_eq!(sum(&[4, 5]), 9);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn the_changed_method_named_in_the_assertion_still_counts() -> Result<(), String> {
    // The expected side spells the changed expression's `.max()` call itself,
    // which is a mention of it and not the owner call's head.
    let named = class_of(
        "max(a: &[u32]) -> u32",
        MAX_BEFORE,
        MAX_AFTER,
        "let v = [3u32, 9]; assert_eq!(max(&v), v.iter().copied().max().unwrap_or(1));",
    )?;
    let renamed = class_of(
        "largest(a: &[u32]) -> u32",
        MAX_BEFORE,
        MAX_AFTER,
        "let v = [3u32, 9]; assert_eq!(largest(&v), v.iter().copied().max().unwrap_or(1));",
    )?;
    assert_eq!(named, renamed);
    Ok(())
}
