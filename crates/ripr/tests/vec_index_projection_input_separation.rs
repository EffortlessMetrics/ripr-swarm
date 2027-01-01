//! #18860 case 1: the one-element `vec![call][0]` projection (RIPR-SPEC-0197)
//! must read an owner pin exactly as the bare `call` does. A literal input at
//! which the old and new owner agree (`weight(0)` is 0 under `input * 2` and
//! `input * 3`) cannot notice the change, so the projection must not read
//! `exposed` there. The rendered-template and integer-projection siblings are
//! audited alongside.

use ripr::{CheckInput, CheckOutput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD_LINE: &str = "    input * 2";
const CHANGED_LINE: usize = 2;

fn library(test_body: &str) -> String {
    format!(
        "pub fn weight(input: i32) -> i32 {{\n    input * 3\n}}\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn holds_weight() {{\n{test_body}\n    }}\n}}\n"
    )
}

fn diff(source: &str) -> String {
    let mut body = String::new();
    for (index, line) in source.lines().enumerate() {
        if index + 1 == CHANGED_LINE {
            body.push_str(&format!("-{OLD_LINE}\n+{line}\n"));
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{body}",
        count = source.lines().count()
    )
}

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the one finding on the changed line, after asserting the
/// fixture produced it from the intended `input * 3` expression.
fn class_of(test_body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-vec-index-separation-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = TempRepo(root.clone());
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"vec-index-separation\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|error| error.to_string())?;
    let source = library(test_body);
    std::fs::write(root.join("src/lib.rs"), &source).map_err(|error| error.to_string())?;
    std::fs::write(root.join("diff.patch"), diff(&source)).map_err(|error| error.to_string())?;
    let output: CheckOutput = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    drop(repo);
    let on_line: Vec<_> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == CHANGED_LINE)
        .collect();
    let observed = || {
        output
            .findings
            .iter()
            .map(|finding| {
                format!(
                    "{}:{}:{}",
                    finding.probe.location.line,
                    finding.class.as_str(),
                    finding.probe.expression
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let [finding] = on_line.as_slice() else {
        return Err(format!(
            "expected one finding on line {CHANGED_LINE}; observed {}",
            observed()
        ));
    };
    if !finding.probe.expression.contains("input * 3") {
        return Err(format!(
            "finding is not the changed expression: {}",
            observed()
        ));
    }
    Ok(finding.class.clone())
}

fn assert_class(test_body: &str, expected: ExposureClass) -> Result<(), String> {
    let class = class_of(test_body)?;
    if class == expected {
        Ok(())
    } else {
        Err(format!(
            "`{}` read {}, expected {}",
            test_body.trim(),
            class.as_str(),
            expected.as_str()
        ))
    }
}

/// The reading the bare call gets for `assertion`'s call and expected value.
fn assert_parity(projected: &str, bare: &str) -> Result<(), String> {
    let projected_class = class_of(projected)?;
    let bare_class = class_of(bare)?;
    if projected_class == bare_class {
        Ok(())
    } else {
        Err(format!(
            "`{}` read {} but `{}` read {}",
            projected.trim(),
            projected_class.as_str(),
            bare.trim(),
            bare_class.as_str()
        ))
    }
}

#[test]
fn issue_case_vec_index_at_non_separating_input_is_not_exposed() -> Result<(), String> {
    let class = class_of("        assert_eq!(vec![crate::weight(0)][0], 0);")?;
    if class == ExposureClass::Exposed {
        return Err("weight(0) is 0 under both versions; the test cannot notice".to_string());
    }
    Ok(())
}

#[test]
fn bare_call_at_non_separating_input_is_weakly_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(crate::weight(0), 0);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn vec_index_matches_bare_call_at_non_separating_input() -> Result<(), String> {
    assert_parity(
        "        assert_eq!(vec![crate::weight(0)][0], 0);",
        "        assert_eq!(crate::weight(0), 0);",
    )
}

#[test]
fn vec_index_at_separating_input_stays_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(vec![crate::weight(4)][0], 12);",
        ExposureClass::Exposed,
    )
}

#[test]
fn swapped_operands_match_bare_call_at_non_separating_input() -> Result<(), String> {
    assert_parity(
        "        assert_eq!(0, vec![crate::weight(0)][0]);",
        "        assert_eq!(0, crate::weight(0));",
    )?;
    let class = class_of("        assert_eq!(0, vec![crate::weight(0)][0]);")?;
    if class == ExposureClass::Exposed {
        return Err("swapped operands read exposed at a non-separating input".to_string());
    }
    Ok(())
}

#[test]
fn swapped_operands_at_separating_input_stay_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(12, vec![crate::weight(4)][0]);",
        ExposureClass::Exposed,
    )
}

// #17956: a `let`-bound integer literal is read as the literal, so both
// forms fold `weight(0)` on both versions and neither reads `exposed`.
#[test]
fn let_bound_zero_input_matches_bare_call() -> Result<(), String> {
    assert_parity(
        "        let z = 0;\n        assert_eq!(vec![crate::weight(z)][0], 0);",
        "        let z = 0;\n        assert_eq!(crate::weight(z), 0);",
    )?;
    assert_class(
        "        let z = 0;\n        assert_eq!(vec![crate::weight(z)][0], 0);",
        ExposureClass::WeaklyExposed,
    )
}

#[test]
fn let_bound_separating_input_stays_exposed() -> Result<(), String> {
    assert_class(
        "        let z = 4;\n        assert_eq!(vec![crate::weight(z)][0], 12);",
        ExposureClass::Exposed,
    )
}

#[test]
fn sibling_rendered_template_matches_bare_call_at_non_separating_input() -> Result<(), String> {
    assert_parity(
        "        assert_eq!(format!(\"{}\", crate::weight(0)), \"0\");",
        "        assert_eq!(crate::weight(0), 0);",
    )
}

#[test]
fn sibling_rendered_template_at_separating_input_stays_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(format!(\"{}\", crate::weight(4)), \"12\");",
        ExposureClass::Exposed,
    )
}

#[test]
fn sibling_integer_projection_matches_bare_call_at_non_separating_input() -> Result<(), String> {
    assert_parity(
        "        assert_eq!(crate::weight(0).min(100), 0);",
        "        assert_eq!(crate::weight(0), 0);",
    )?;
    assert_parity(
        "        assert_eq!(crate::weight(0) * 1, 0);",
        "        assert_eq!(crate::weight(0), 0);",
    )?;
    assert_parity(
        "        assert_eq!(crate::weight(0) + 0, 0);",
        "        assert_eq!(crate::weight(0), 0);",
    )
}

#[test]
fn sibling_integer_projection_at_separating_input_stays_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(crate::weight(4).min(100), 12);",
        ExposureClass::Exposed,
    )
}
