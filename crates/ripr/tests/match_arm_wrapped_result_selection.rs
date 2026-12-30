//! #17328: a changed match arm whose result wraps the scrutinee in an
//! operator expression (`7 => Some(d + 1)`) keeps its RIPR-SPEC-0229 arm
//! selector. The rebinding scan read `Some(d` as the start of a pattern that
//! rebinds `d`, so it refused the selector, and an exact `assert_eq!(val(7),
//! Some(8))` read `weakly_exposed` while the bare `7 => d + 1` arm read
//! `exposed`. A name followed by an arithmetic or comparison operator is an
//! expression operand; a real rebinding (`let (d, _) = ..`) still refuses.
//!
//! The fixtures are parsed, never compiled or run.

use ripr::{CheckInput, ExposureClass, Mode, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The owner with arm `7 => {result}` (changed from `{before}`) and a
/// related test asserting `{assertion}`; `prelude` goes before the match.
fn arm_classes(
    return_type: &str,
    prelude: &str,
    before: &str,
    result: &str,
    fallback: &str,
    assertion: &str,
) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-match-arm-wrapped-result-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let scratch = Scratch(root.clone());
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("create source directory failed: {error}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"wrapped-arm\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
    let source = format!(
        "pub fn val(d: u32) -> {return_type} {{
{prelude}    match d {{
        7 => {result},
        _ => {fallback},
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn t() {{
        {assertion};
    }}
}}
"
    );
    std::fs::write(root.join("src/lib.rs"), &source)
        .map_err(|error| format!("write source failed: {error}"))?;
    let prelude_lines = prelude.lines().count();
    let arm_line = 3 + prelude_lines;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{arm_line},1 +{arm_line},1 @@
-        7 => {before},
+        7 => {result},
"
    );
    std::fs::write(root.join("diff.patch"), diff)
        .map_err(|error| format!("write diff failed: {error}"))?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    drop(scratch);
    let classes: Vec<ExposureClass> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::MatchArm)
        .map(|finding| finding.class.clone())
        .collect();
    if classes.is_empty() {
        return Err(format!(
            "premise: a match_arm finding on line {arm_line} of {source}"
        ));
    }
    Ok(classes)
}

fn all_exposed(classes: &[ExposureClass]) -> bool {
    classes.iter().all(|class| *class == ExposureClass::Exposed)
}

#[test]
fn a_selecting_exact_assertion_exposes_a_wrapped_arm_result() -> Result<(), String> {
    for (return_type, before, result, fallback, assertion) in [
        (
            "Option<u32>",
            "Some(d + 1)",
            "Some(d + 2)",
            "None",
            "assert_eq!(val(7), Some(9))",
        ),
        (
            "Option<u32>",
            "Some(d * 1)",
            "Some(d * 2)",
            "Some(0)",
            "assert_eq!(val(7), Some(14))",
        ),
        (
            "(u32, u32)",
            "(d - 1, 0)",
            "(d - 2, 0)",
            "(0, 0)",
            "assert_eq!(val(7), (5, 0))",
        ),
    ] {
        let classes = arm_classes(return_type, "", before, result, fallback, assertion)?;
        assert!(all_exposed(&classes), "{result}: {classes:?}");
    }
    Ok(())
}

#[test]
fn a_bare_arm_result_reads_as_before() -> Result<(), String> {
    // Control: the shape that already read `exposed`.
    let classes = arm_classes("u32", "", "d + 1", "d + 2", "0", "assert_eq!(val(7), 9)")?;
    assert!(all_exposed(&classes), "{classes:?}");
    Ok(())
}

#[test]
fn an_assertion_that_selects_another_arm_does_not_expose_it() -> Result<(), String> {
    // Discriminating control: the test's input takes the fallback arm.
    let classes = arm_classes(
        "Option<u32>",
        "",
        "Some(d + 1)",
        "Some(d + 2)",
        "None",
        "assert_eq!(val(3), None)",
    )?;
    assert!(
        classes.iter().all(|class| *class != ExposureClass::Exposed),
        "{classes:?}"
    );
    Ok(())
}

#[test]
fn a_real_rebinding_of_the_scrutinee_still_refuses_the_selector() -> Result<(), String> {
    // `let (d, _) = (d + 1, 0);` rebinds `d` before the match, so the test's
    // input no longer names the value the arm sees.
    let classes = arm_classes(
        "Option<u32>",
        "    let (d, _) = (d + 1, 0);\n",
        "Some(d + 1)",
        "Some(d + 2)",
        "None",
        "assert_eq!(val(7), Some(10))",
    )?;
    assert!(
        classes.iter().all(|class| *class != ExposureClass::Exposed),
        "{classes:?}"
    );
    Ok(())
}
