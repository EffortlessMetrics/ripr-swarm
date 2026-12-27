//! #20485: exact-value oracles through local generator helpers.

use super::*;

const PICK: &str = "export function pick(from: number, to: number): number {\n  if (to < from) {\n    throw new RangeError(\"empty\");\n  }\n  return from;\n}\n";

fn finding(test_source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir("issue-20485")?;
    ts_write_file(&root.join("src/m.ts"), PICK)?;
    ts_write_file(&root.join("test/m.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/m.ts",
            &[(2, "  if (to <= from) {")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| "expected a finding on the boundary line".to_string())
}

#[test]
fn repro_same_value_reads_exposed() -> Result<(), String> {
    let test = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\ntest(\"from greater than to\", () => { expect(() => pick(10, 0)).toThrow(new RangeError(\"empty\")); });\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    let finding = finding(test)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let same_value = finding
        .related_tests
        .iter()
        .find(|row| row.name.contains("same value"))
        .ok_or_else(|| format!("missing same value row: {finding:?}"))?;
    assert_eq!(same_value.oracle_kind, OracleKind::ExactValue);
    Ok(())
}

#[test]
fn wrong_boundary_inputs_stay_weak() -> Result<(), String> {
    let test = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"same value\", () => { for (const v of many(0, 10)) { expect(v).toBe(10); } });\n";
    let finding = finding(test)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn discarded_pick_stays_weak() -> Result<(), String> {
    let test = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { pick(a, b); yield 10; }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    let finding = finding(test)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn unrelated_assertion_variable_stays_weak() -> Result<(), String> {
    let test = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"same value\", () => { let x = 10; for (const v of many(10, 10)) { expect(x).toBe(10); } });\n";
    let finding = finding(test)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}
