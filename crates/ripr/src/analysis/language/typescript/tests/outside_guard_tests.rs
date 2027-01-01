//! An assertion after a `return` that something outside the test decides
//! (#23010). The guard can be taken on every run, and the test then passes
//! whatever the changed line does.

use super::*;

const OWNER: &str = "export function f(x: number): number {\n  return x + 101;\n}\n";
const CHANGED: &str = "  return x + 101;";

fn finding(label: &str, body: &str) -> Result<Finding, String> {
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/m';\n\nit('adds', () => {{\n{body}}});\n"
    );
    let root = ts_unique_tempdir(&label.replace(' ', "-"))?;
    ts_write_file(&root.join("src/m.ts"), OWNER)?;
    ts_write_file(&root.join("tests/m.test.ts"), &test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/m.ts", &[(2, CHANGED)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: no finding"))
}

#[test]
fn an_assertion_after_a_return_decided_outside_the_test_is_not_credited() -> Result<(), String> {
    for (label, guard) in [
        ("owner call", "  if (f(0) > 0) return;\n"),
        ("block", "  if (f(0) > 0) { return; }\n"),
        ("clock", "  if (Date.now() > 0) return;\n"),
        ("literal", "  if ([1].length) return;\n"),
        ("switch", "  switch (f(0) > 0) { case true: return; }\n"),
        ("nested", "  { if (f(0) > 0) return; }\n"),
    ] {
        let finding = finding(label, &format!("{guard}  expect(f(1)).toBe(102);\n"))?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_assertion_that_runs_keeps_its_credit() -> Result<(), String> {
    for (label, body) in [
        (
            "own data",
            "  const sum = f(1);\n  if (sum === undefined) return;\n  expect(sum).toBe(102);\n",
        ),
        (
            "throwing guard",
            "  if (f(0) < 0) throw new Error();\n  expect(f(1)).toBe(102);\n",
        ),
        (
            "callback return",
            "  [1].forEach(() => { if (f(0) > 0) return; });\n  expect(f(1)).toBe(102);\n",
        ),
        (
            "assertion first",
            "  expect(f(1)).toBe(102);\n  if (f(0) > 0) return;\n  expect(f(2)).toBe(103);\n",
        ),
    ] {
        let finding = finding(label, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
