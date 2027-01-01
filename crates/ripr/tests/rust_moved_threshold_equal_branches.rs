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
    class_of_edit(&body(10, guard), &body(moved, guard), assertion)
}

/// The class of the changed comparison on line 2 when `old` becomes `new`.
fn class_of_edit(old: &[String], new: &[String], assertion: &str) -> Result<ExposureClass, String> {
    Ok(finding_of_edit(old, new, assertion)?.0)
}

/// The changed comparison's class and the missing discriminator values.
fn finding_of_edit(
    old: &[String],
    new: &[String],
    assertion: &str,
) -> Result<(ExposureClass, Vec<String>), String> {
    let lib = format!(
        "{}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn boundary() {{\n        {assertion}\n    }}\n}}\n",
        new.join("\n")
    );
    let mut patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{len} +1,{len} @@\n",
        len = new.len()
    );
    for (before, after) in old.iter().zip(new) {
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
        [finding] => Ok((
            finding.class.clone(),
            finding
                .activation
                .missing_discriminators
                .iter()
                .map(|fact| fact.value.clone())
                .collect(),
        )),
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

/// `if n <comparison> { <taken> } else { <other> }`, as a guard or as a tail.
fn cap(comparison: &str, taken: &str, other: &str, guard: bool) -> Vec<String> {
    let mut lines = vec!["pub fn cap(n: u32) -> u32 {".to_string()];
    if guard {
        lines.push(format!("    if n {comparison} {{"));
        lines.push(format!("        return {taken};"));
        lines.push("    }".to_string());
        lines.push(format!("    {other}"));
    } else {
        lines.push(format!(
            "    if n {comparison} {{ {taken} }} else {{ {other} }}"
        ));
    }
    lines.push("}".to_string());
    lines
}

/// The threshold moved, but both versions return the same value for every
/// input. The test at the new threshold used to keep the equality reading.
#[test]
fn a_move_no_input_tells_apart_credits_no_test() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (old, new, taken, other, assertion) in [
        (">= 10", ">= 11", "10", "n", "assert_eq!(cap(11), 10);"),
        ("> 9", "> 10", "10", "n", "assert_eq!(cap(10), 10);"),
        (">= 11", ">= 10", "10", "n", "assert_eq!(cap(10), 10);"),
        ("< 10", "< 11", "n", "10", "assert_eq!(cap(11), 10);"),
        (">= 10", ">= 12", "7", "7", "assert_eq!(cap(12), 7);"),
        (">= 12", ">= 10", "7", "7", "assert_eq!(cap(10), 7);"),
    ] {
        for guard in [true, false] {
            let class = class_of_edit(
                &cap(old, taken, other, guard),
                &cap(new, taken, other, guard),
                assertion,
            )?;
            // A tail whose arms are the same text stops one stage earlier.
            // A clamp gives its limit on both sides there, so ripr asks for no
            // input at all (#21839).
            let expected = if taken == other && !guard {
                ExposureClass::PropagationUnknown
            } else if new.ends_with(taken) {
                ExposureClass::InfectionUnknown
            } else {
                ExposureClass::WeaklyExposed
            };
            if class != expected {
                wrong.push(format!(
                    "`{old}` to `{new}`, guard {guard}: {assertion} is {class:?}"
                ));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    // The branches differ at 10, the one input this move decides differently.
    for guard in [true, false] {
        assert_eq!(
            class_of_edit(
                &cap(">= 10", "9", "n", guard),
                &cap(">= 11", "9", "n", guard),
                "assert_eq!(cap(10), 10);",
            )?,
            ExposureClass::Exposed,
            "guard {guard}"
        );
    }
    Ok(())
}

#[test]
fn a_move_no_input_tells_apart_suggests_no_input() -> Result<(), String> {
    // #20308 review: `n >= 10` to `n >= 11` returns 10 at every input, so a
    // missing `n == 11` would be advice no test can follow.
    for guard in [true, false] {
        let (class, missing) = finding_of_edit(
            &cap(">= 10", "10", "n", guard),
            &cap(">= 11", "10", "n", guard),
            "assert_eq!(cap(100), 10);",
        )?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "guard {guard}");
        assert!(missing.is_empty(), "guard {guard}: {missing:?}");
    }
    // Control: a move the branches tell apart keeps its missing input.
    for guard in [true, false] {
        let (_, missing) = finding_of_edit(
            &cap(">= 10", "9", "n", guard),
            &cap(">= 11", "9", "n", guard),
            "assert_eq!(cap(100), 9);",
        )?;
        assert!(!missing.is_empty(), "guard {guard}");
    }
    Ok(())
}
