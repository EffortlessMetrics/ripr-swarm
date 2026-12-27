//! `test.each` rows under a guard on a row parameter keep unresolved assertions
//! (#22013, aligned with loop-table rule 11 / #9533).

use super::*;

const PRICE: &str = "export function price(q: number): number {\n  if (q >= 10) {\n    return 1;\n  }\n  return 0;\n}\n";
const PRICE_LINE: (usize, &str) = (2, "  if (q >= 10) {");

fn price_finding(label: &str, test_source: &str) -> Result<Finding, String> {
    let after = PRICE.replace("q >= 10", "q > 10");
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), &after)?;
    ts_write_file(
        &root.join("test/m.test.ts"),
        &format!(
            "import {{ test, expect }} from \"vitest\";\nimport {{ price }} from \"../src/m\";\n\n{test_source}\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/m.ts", &[PRICE_LINE])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == PRICE_LINE.0)
        .ok_or_else(|| format!("{label}: missing finding"))
}

#[test]
fn guarded_each_rows_stay_weakly_exposed() -> Result<(), String> {
    for (label, test_source) in [
        (
            "scalar rows",
            r#"test.each([10, 20])("p %s", (q) => { if (q > 10) { expect(price(q)).toBe(1); } });"#,
        ),
        (
            "tuple rows",
            r#"test.each([[10, 1], [20, 1]])("p %s", (q) => { if (q > 10) { expect(price(q)).toBe(1); } });"#,
        ),
    ] {
        let finding = price_finding(label, test_source)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: guarded row must not read exposed"
        );
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

#[test]
fn unconditional_scalar_each_rows_stay_exposed() -> Result<(), String> {
    let finding = price_finding(
        "scalar unconditional",
        r#"test.each([10, 20])("p %s", (q) => { expect(price(q)).toBe(1); });"#,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
