#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #18978 / RIPR-SPEC-0027: an edit that changes only a comparison's
//! constant (`x > 5` to `x > 4`) is told apart only by inputs between the
//! two constants. A test at the new constant alone, where the old and new
//! code agree, must not read as exposed, and the named missing check must be
//! a discriminating input.

use super::*;
use crate::analysis::language::typescript::tests::{
    ts_analysis_options, ts_unique_tempdir, ts_write_file,
};

const HEAD: &str =
    "import { expect, it } from \"vitest\";\nimport { pick } from \"../src/pick\";\n";

fn source(guard: &str, param: &str) -> String {
    format!(
        "export function pick(x: {param}): string {{\n{guard}\n    return \"a\";\n  }}\n  return \"b\";\n}}\n"
    )
}

fn run(
    label: &str,
    removed: &str,
    added: &str,
    param: &str,
    asserts: &str,
) -> Result<Finding, String> {
    run_source(label, removed, added, &source(added, param), asserts)
}

fn run_source(
    label: &str,
    removed: &str,
    added: &str,
    source: &str,
    asserts: &str,
) -> Result<Finding, String> {
    run_edits(label, &[(2, removed, added)], source, asserts)
}

/// Each edit is `(line, removed, added)`; the finding read is the one on
/// line 2.
fn run_edits(
    label: &str,
    edits: &[(usize, &str, &str)],
    source: &str,
    asserts: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/pick.ts"), source)?;
    ts_write_file(
        &root.join("tests/pick.test.ts"),
        &format!("{HEAD}\nit(\"pick\", () => {{\n{asserts}\n}});\n"),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/pick.ts"),
        added_lines: edits
            .iter()
            .map(|(line, _, added)| crate::analysis::diff::ChangedLine {
                line: *line,
                text: (*added).to_string(),
                new_side_line: *line,
            })
            .collect(),
        removed_lines: edits
            .iter()
            .map(|(line, removed, _)| crate::analysis::diff::ChangedLine {
                line: *line,
                text: (*removed).to_string(),
                new_side_line: *line,
            })
            .collect(),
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

fn named(finding: &Finding) -> Vec<String> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.clone())
        .collect()
}

fn packet_ready(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|line| line.contains("repair_packet_ready: true"))
}

#[test]
fn a_test_only_at_the_new_constant_is_not_exposed() -> Result<(), String> {
    for (label, removed, added, asserts, discriminator) in [
        (
            "const-gt-down",
            "  if (x > 5) {",
            "  if (x > 4) {",
            "  expect(pick(4)).toBe(\"b\");\n  expect(pick(9)).toBe(\"a\");",
            "x == 5",
        ),
        (
            "const-lt-literal-left",
            "  if (5 < x) {",
            "  if (4 < x) {",
            "  expect(pick(4)).toBe(\"b\");",
            "x == 5",
        ),
        (
            "const-float",
            "  if (x > 0.5) {",
            "  if (x > 0.4) {",
            "  expect(pick(0.4)).toBe(\"b\");",
            "x == 0.5",
        ),
    ] {
        let finding = run(label, removed, added, "number", asserts)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert_eq!(named(&finding), [discriminator], "{label}");
    }
    Ok(())
}

#[test]
fn a_test_at_the_discriminating_input_is_exposed() -> Result<(), String> {
    for (label, removed, added, param, asserts) in [
        (
            "const-gt-down-at-old",
            "  if (x > 5) {",
            "  if (x > 4) {",
            "number",
            "  expect(pick(5)).toBe(\"b\");",
        ),
        (
            "const-gt-up-at-new",
            "  if (x > 4) {",
            "  if (x > 5) {",
            "number",
            "  expect(pick(5)).toBe(\"b\");",
        ),
        (
            "const-gt-wide-at-old",
            "  if (x > 10) {",
            "  if (x > 4) {",
            "number",
            "  expect(pick(10)).toBe(\"b\");",
        ),
        (
            "const-string-at-old",
            "  if (x === \"replace\") {",
            "  if (x === \"add\") {",
            "string",
            "  expect(pick(\"replace\")).toBe(\"a\");",
        ),
        (
            "const-bool-at-old",
            "  if (x === false) {",
            "  if (x === true) {",
            "boolean",
            "  expect(pick(false)).toBe(\"a\");",
        ),
    ] {
        let finding = run(label, removed, added, param, asserts)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_input_off_both_constants_is_not_exposed_and_names_a_discriminator() -> Result<(), String> {
    // `x > 10` to `x > 4` changes the answer on 5..=10; the reader names the
    // old end and does not pin a single module boundary input, so the
    // packet is not ready. A test that may end the run itself earns nothing
    // from the reading that runs both versions.
    let wide = run(
        "const-gt-wide-between",
        "  if (x > 10) {",
        "  if (x > 4) {",
        "number",
        "  process.exitCode ??= 0;\n  expect(pick(7)).toBe(\"b\");",
    )?;
    assert_eq!(wide.class, ExposureClass::WeaklyExposed);
    assert_eq!(named(&wide), ["x == 10"]);
    assert!(!packet_ready(&wide), "{:?}", wide.evidence);
    // On its own the test fails with the change, which gives "a" for 7.
    let breaks = run(
        "const-gt-wide-breaks",
        "  if (x > 10) {",
        "  if (x > 4) {",
        "number",
        "  expect(pick(7)).toBe(\"b\");",
    )?;
    assert_eq!(breaks.class, ExposureClass::Exposed);
    let other = run(
        "const-string-other",
        "  if (x === \"replace\") {",
        "  if (x === \"add\") {",
        "string",
        "  expect(pick(\"move\")).toBe(\"b\");",
    )?;
    assert_eq!(other.class, ExposureClass::WeaklyExposed);
    assert_eq!(named(&other), ["x == \"add\""]);
    Ok(())
}

#[test]
fn a_negative_ordering_constant_is_credited_where_only_the_new_code_passes() -> Result<(), String> {
    // Tightening `x > -2` to `x > -1` changes the answer at `-1` alone, from
    // "a" to "b" (#22299). No literal reader names that input.
    for (arguments, expected, class) in [
        ("-1", "b", ExposureClass::Exposed),
        // The change breaks this test (#23586).
        ("-1", "a", ExposureClass::Exposed),
        ("-2", "b", ExposureClass::WeaklyExposed),
        ("0", "a", ExposureClass::WeaklyExposed),
    ] {
        let finding = run(
            "const-negative",
            "  if (x > -2) {",
            "  if (x > -1) {",
            "number",
            &format!("  expect(pick({arguments})).toBe(\"{expected}\");"),
        )?;
        assert_eq!(finding.class, class, "pick({arguments}) is {expected}");
    }
    Ok(())
}

#[test]
fn a_length_boundary_reads_an_array_literal_argument() -> Result<(), String> {
    // `r.length > 1` to `r.length > 0` changes the answer at length 1.
    for (label, asserts, class) in [
        (
            "length-at-one",
            "  expect(pick([\"\"])).toBe(\"b\");",
            ExposureClass::Exposed,
        ),
        (
            "length-at-zero",
            "  expect(pick([])).toBe(\"b\");",
            ExposureClass::WeaklyExposed,
        ),
        (
            "length-spread",
            "  expect(pick([...base])).toBe(\"b\");",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = run(
            label,
            "  if (x.length > 1) {",
            "  if (x.length > 0) {",
            "string[]",
            asserts,
        )?;
        assert_eq!(finding.class, class, "{label}");
    }
    Ok(())
}

#[test]
fn an_operator_edit_keeps_the_new_comparison_boundary() -> Result<(), String> {
    // Not a constant change: `x > 5` to `x >= 5` still names `x == 5`.
    let finding = run(
        "operator-edit",
        "  if (x > 5) {",
        "  if (x >= 5) {",
        "number",
        "  expect(pick(5)).toBe(\"a\");",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_constant_edit_that_also_changes_the_arm_does_not_credit_the_old_constant() -> Result<(), String>
{
    // `if (x > 5) return "a";` to `if (x > 4) return "b";`: at `x == 5` both
    // versions return "b", so a test there must not read as exposed, and
    // no missing check may name `x == 5`.
    let added = "  if (x > 4) return \"b\";";
    let finding = run_source(
        "const-and-arm",
        "  if (x > 5) return \"a\";",
        added,
        &format!("export function pick(x: number): string {{\n{added}\n  return \"b\";\n}}\n"),
        "  expect(pick(5)).toBe(\"b\");",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert!(
        !named(&finding).iter().any(|value| value == "x == 5"),
        "{:?}",
        named(&finding)
    );
    Ok(())
}

#[test]
fn another_edit_in_the_file_withholds_the_old_constant() -> Result<(), String> {
    // The guard's constant and its branch result both change: at `x == 5`
    // both versions return "b".
    let source = "export function pick(x: number): string {\n  if (x > 4) {\n    return \"b\";\n  }\n  return \"b\";\n}\n";
    let finding = run_edits(
        "const-and-branch",
        &[
            (2, "  if (x > 5) {", "  if (x > 4) {"),
            (3, "    return \"a\";", "    return \"b\";"),
        ],
        source,
        "  expect(pick(5)).toBe(\"b\");",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert!(
        !named(&finding).iter().any(|value| value == "x == 5"),
        "{:?}",
        named(&finding)
    );
    Ok(())
}

#[test]
fn strict_equality_does_not_credit_bigint_against_number_boundary() -> Result<(), String> {
    for (label, removed, added, asserts) in [
        (
            "strict-eq-number-boundary-bigint-arg",
            "  if (x === 5) {",
            "  if (x === 4) {",
            "  expect(pick(4n)).toBe(\"b\");",
        ),
        (
            "strict-neq-number-boundary-bigint-arg",
            "  if (x !== 5) {",
            "  if (x !== 4) {",
            "  expect(pick(4n)).toBe(\"a\");",
        ),
        (
            "strict-eq-bigint-boundary-number-arg",
            "  if (x === 5n) {",
            "  if (x === 4n) {",
            "  expect(pick(4)).toBe(\"b\");",
        ),
    ] {
        let finding = run(label, removed, added, "number | bigint", asserts)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: mixed bigint/number must not witness strict equality"
        );
    }
    Ok(())
}

#[test]
fn strict_equality_does_not_credit_old_constant_with_mixed_numeric_kind() -> Result<(), String> {
    let finding = run(
        "strict-eq-old-constant-bigint-arg",
        "  if (x === 5) {",
        "  if (x === 4) {",
        "number | bigint",
        "  expect(pick(5n)).toBe(\"b\");",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    // `5n` matches neither strict witness literal (`4`, `5`); names a discriminating input.
    assert_eq!(named(&finding), ["x == 4"]);
    Ok(())
}

#[test]
fn strict_equality_bigint_boundary_credits_matching_bigint_argument() -> Result<(), String> {
    let finding = run(
        "strict-eq-bigint-boundary-bigint-arg",
        "  if (x === 5n) {",
        "  if (x === 4n) {",
        "number | bigint",
        "  expect(pick(4n)).toBe(\"a\");",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(named(&finding).is_empty(), "{:?}", named(&finding));
    Ok(())
}

#[test]
fn ordering_and_loose_equality_still_credit_mixed_number_bigint() -> Result<(), String> {
    for (label, removed, added, asserts, class) in [
        (
            "ordering-gte-mixed-kind",
            "  if (x >= 4) {",
            "  if (x >= 5) {",
            "  expect(pick(4n)).toBe(\"b\");",
            ExposureClass::Exposed,
        ),
        (
            "loose-eq-mixed-kind",
            "  if (x == 5) {",
            "  if (x == 4) {",
            "  expect(pick(4n)).toBe(\"a\");",
            ExposureClass::Exposed,
        ),
    ] {
        let finding = run(label, removed, added, "number | bigint", asserts)?;
        assert_eq!(finding.class, class, "{label}");
    }
    let loose = run(
        "loose-eq-mixed-kind-at-discriminator",
        "  if (x == 5) {",
        "  if (x == 4) {",
        "number | bigint",
        "  expect(pick(5n)).toBe(\"b\");",
    )?;
    assert_eq!(loose.class, ExposureClass::Exposed);
    assert!(named(&loose).is_empty(), "{:?}", named(&loose));
    Ok(())
}

#[test]
fn a_clause_of_a_larger_condition_credits_no_constant() -> Result<(), String> {
    // `x > 5 && enabled` to `x > 4 && enabled`: `pick(5, false)` returns
    // "b" in both versions; the call's `enabled` is not read, so neither
    // constant is credited, while `x == 5` is still the named check.
    let added = "  if (x > 4 && enabled) {";
    let finding = run_source(
        "const-compound",
        "  if (x > 5 && enabled) {",
        added,
        &format!(
            "export function pick(x: number, enabled: boolean): string {{\n{added}\n    return \"a\";\n  }}\n  return \"b\";\n}}\n"
        ),
        "  expect(pick(5, false)).toBe(\"b\");",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}
