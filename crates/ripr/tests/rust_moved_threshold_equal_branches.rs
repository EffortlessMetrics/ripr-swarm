//! #20308: a guard `if n >= 10 { return 10; } n` moved to `n >= 12` read
//! `exposed` on `assert_eq!(cap(10), 10)`. The input 10 separates the two
//! comparisons, but both branches return 10 there, so the test passes on both
//! versions. Only an input where the branches return different values (11)
//! tells them apart.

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
            "ripr-moved-threshold-equal-branches-{}-{}",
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

/// The guard form: `if n >= <threshold> { return <guard>; } n`.
fn guard_body(threshold: u32, guard: u32) -> Vec<String> {
    vec![
        "pub fn cap(n: u32) -> u32 {".to_string(),
        format!("    if n >= {threshold} {{"),
        format!("        return {guard};"),
        "    }".to_string(),
        "    n".to_string(),
        "}".to_string(),
    ]
}

/// The tail form: `if n >= <threshold> { <guard> } else { n }`.
fn tail_body(threshold: u32, guard: u32) -> Vec<String> {
    vec![
        "pub fn cap(n: u32) -> u32 {".to_string(),
        format!("    if n >= {threshold} {{ {guard} }} else {{ n }}"),
        "}".to_string(),
    ]
}

/// The class of the changed comparison on line 2 when `body` moves its
/// threshold from 10 to `moved` and one unit test asserts `assertion`.
fn class_of(
    body: fn(u32, u32) -> Vec<String>,
    guard: u32,
    moved: u32,
    assertion: &str,
) -> Result<ExposureClass, String> {
    let (old, new) = (body(10, guard), body(moved, guard));
    let lib = format!(
        "{}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn boundary() {{\n        {assertion}\n    }}\n}}\n",
        new.join("\n")
    );
    let mut patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{len} +1,{len} @@\n",
        len = new.len()
    );
    for (before, after) in old.iter().zip(&new) {
        if before == after {
            patch.push_str(&format!(" {after}\n"));
        } else {
            patch.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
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
            finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == 2
        })
        .collect();
    match changed.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("{assertion}: {} changed comparisons", other.len())),
    }
}

#[test]
fn an_input_where_both_branches_return_the_same_value_is_not_a_boundary_test() -> Result<(), String>
{
    // Each test passes before and after the edit.
    for (body, name) in [
        (guard_body as fn(u32, u32) -> Vec<String>, "guard"),
        (tail_body, "tail"),
    ] {
        let class = class_of(body, 10, 12, "assert_eq!(cap(10), 10);")?;
        assert_ne!(class, ExposureClass::Exposed, "{name}");
    }
    Ok(())
}

#[test]
fn an_input_where_the_branches_differ_keeps_its_credit() -> Result<(), String> {
    for (body, guard, assertion) in [
        // 11 takes the guard (10) before the edit and the tail (11) after it.
        (
            guard_body as fn(u32, u32) -> Vec<String>,
            10,
            "assert_eq!(cap(11), 10);",
        ),
        (tail_body, 10, "assert_eq!(cap(11), 10);"),
        // The guard returns 0, so at 10 the branches differ.
        (guard_body, 0, "assert_eq!(cap(10), 0);"),
    ] {
        assert_eq!(
            class_of(body, guard, 12, assertion)?,
            ExposureClass::Exposed,
            "{assertion}"
        );
    }
    Ok(())
}
