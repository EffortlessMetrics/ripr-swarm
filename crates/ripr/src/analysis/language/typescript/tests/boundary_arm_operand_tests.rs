//! #17779 / RIPR-SPEC-0027: a strictness flip whose guarded branch returns a
//! compared operand names no boundary input a test is known to tell apart, so
//! it never completes a repair packet.

use super::*;

const HEAD: &str =
    "import { expect, it } from \"vitest\";\nimport { clamp } from \"../src/clamp\";\n";
const TEST: &str = "it(\"clamps low\", () => {\n  expect(clamp(-5, 0, 10)).toBe(0);\n});\n";

fn clamp_source(guard: &str) -> String {
    format!(
        "export function clamp(value: number, lo: number, hi: number): number {{\n{guard}\n  if (value > hi) return hi;\n  return value;\n}}\n"
    )
}

fn run(label: &str, removed: &str, added: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/clamp.ts"), &clamp_source(added))?;
    ts_write_file(
        &root.join("tests/clamp.test.ts"),
        &format!("{HEAD}\n{TEST}"),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/clamp.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: added.to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: removed.to_string(),
            new_side_line: 2,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn names_operand_limit(finding: &Finding) -> bool {
    finding
        .missing
        .iter()
        .any(|line| line.contains("that branch returns `lo`, which equals both sides there"))
}

#[test]
fn a_flip_whose_branch_returns_the_compared_operand_names_no_discriminator() -> Result<(), String> {
    for (label, removed, added) in [
        (
            "arm-operand-if",
            "  if (value < lo) return lo;",
            "  if (value <= lo) return lo;",
        ),
        (
            "arm-operand-if-reverse",
            "  if (value <= lo) return lo;",
            "  if (value < lo) return lo;",
        ),
        (
            "arm-operand-block",
            "  if (value < lo) { return lo; }",
            "  if (value <= lo) { return lo; }",
        ),
    ] {
        let finding = run(label, removed, added)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}: {:?}",
            finding.activation.missing_discriminators
        );
        assert!(
            names_operand_limit(&finding),
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("complete_repair_packet")),
            "{label}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn a_flip_whose_branch_returns_another_value_keeps_the_boundary_discriminator() -> Result<(), String>
{
    for (label, removed, added) in [
        (
            "arm-other-value",
            "  if (value < lo) return lo - 1;",
            "  if (value <= lo) return lo - 1;",
        ),
        (
            "arm-other-name",
            "  if (value < lo) return hi;",
            "  if (value <= lo) return hi;",
        ),
    ] {
        let finding = run(label, removed, added)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            !names_operand_limit(&finding),
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value == "value == lo"),
            "{label}: {:?}",
            finding.activation.missing_discriminators
        );
    }
    Ok(())
}

#[test]
fn the_guard_reader_takes_only_a_strictness_flip_of_one_guard() {
    let read = ts_boundary_arm_returns_compared_operand;
    assert_eq!(
        read("if (value < lo) return lo;", "if (value <= lo) return lo;"),
        Some("lo".to_string())
    );
    assert_eq!(
        read("if (x >= max) return x;", "if (x > max) return x;"),
        Some("x".to_string())
    );
    assert_eq!(
        read(
            "return value < lo ? lo : value;",
            "return value <= lo ? lo : value;"
        ),
        Some("lo".to_string())
    );
    // A direction change is not a strictness flip.
    assert_eq!(
        read("if (v < lo) return lo;", "if (v > lo) return lo;"),
        None
    );
    // The operands or the returned value changed too.
    assert_eq!(
        read("if (v < lo) return lo;", "if (v <= hi) return lo;"),
        None
    );
    assert_eq!(
        read("if (v < lo) return lo;", "if (v <= lo) return v;"),
        None
    );
    // A compound condition or a computed result names more than one boundary.
    assert_eq!(
        read(
            "if (v < lo && ok) return lo;",
            "if (v <= lo && ok) return lo;"
        ),
        None
    );
    assert_eq!(
        read("if (v < lo) return f(lo);", "if (v <= lo) return f(lo);"),
        None
    );
    assert_eq!(
        read("if (v == lo) return lo;", "if (v === lo) return lo;"),
        None
    );
}
