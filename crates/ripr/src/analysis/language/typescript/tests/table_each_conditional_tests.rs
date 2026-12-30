//! `test.each` rows under a guard on a row parameter keep unresolved assertions
//! (#22013, aligned with loop-table rule 11 / #9533).

use super::*;

const PRICE: &str = "export function price(q: number): number {\n  if (q >= 10) {\n    return 1;\n  }\n  return 0;\n}\n";
const PRICE_LINE: (usize, &str) = (3, "    return 1;");

fn price_finding(label: &str, test_source: &str) -> Result<Finding, String> {
    let after = PRICE.replace("    return 1;", "    return 2;");
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), &after)?;
    ts_write_file(
        &root.join("test/m.test.ts"),
        &format!(
            "import {{ test, expect, vi }} from \"vitest\";\nimport {{ price }} from \"../src/m\";\n\n{test_source}\n"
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
            r#"test.each([10, 20])("p %s", (q) => { if (q > 10) { expect(price(q)).toBe(2); } });"#,
        ),
        (
            "tuple rows",
            r#"test.each([[10, 2], [20, 2]])("p %s", (q, want) => { if (q > 10) { expect(price(q)).toBe(want); } });"#,
        ),
    ] {
        let finding = price_finding(label, test_source)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

#[test]
fn unconditional_scalar_each_rows_stay_exposed() -> Result<(), String> {
    let finding = price_finding(
        "scalar unconditional",
        r#"test.each([10, 20])("p %s", (q) => { expect(price(q)).toBe(2); });"#,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// A guard that only picks how a row is set up leaves the assertion running for
/// every row (review of #22610).
#[test]
fn assertion_no_guard_governs_stays_exposed() -> Result<(), String> {
    for (label, test_source) in [
        (
            "guarded setup call",
            r#"test.each([[true, 2], [false, 2]])("p %s", (m, want) => { const log = vi.fn(); if (m) log(1); expect(price(10)).toBe(want); });"#,
        ),
        (
            "guarded setup value",
            r#"test.each([[10, true, 2], [20, false, 2]])("p %s", (q, m, want) => { const box = m ? new Map() : new Map(); box.clear(); expect(price(q)).toBe(want); });"#,
        ),
        (
            "row default",
            r#"test.each([[10, 1, 2], [20, 3, 2]])("p %s", (q, m, want) => { const id = m ?? 0; void id; expect(price(q)).toBe(want); });"#,
        ),
        (
            "one guarded, one not",
            r#"test.each([[10, 2], [20, 2]])("p %s", (q, want) => { if (q > 10) { expect(q).toBe(20); } expect(price(q)).toBe(want); });"#,
        ),
    ] {
        let finding = price_finding(label, test_source)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn assertion_a_guard_can_skip_stays_weakly_exposed() -> Result<(), String> {
    for (label, test_source) in [
        (
            "early return",
            r#"test.each([[10, 2], [20, 2]])("p %s", (q, want) => { if (q > 1) return; expect(price(q)).toBe(want); });"#,
        ),
        (
            "guarded call in the assertion",
            r#"test.each([[10, 2], [20, 2]])("p %s", (q, want) => { expect(q > 30 ? price(q) : 2).toBe(want); });"#,
        ),
        (
            "guarded call read later",
            r#"test.each([[10, 2], [20, 2]])("p %s", (q, want) => { const got = q > 30 ? price(q) : 2; expect(got).toBe(want); });"#,
        ),
    ] {
        let finding = price_finding(label, test_source)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}
