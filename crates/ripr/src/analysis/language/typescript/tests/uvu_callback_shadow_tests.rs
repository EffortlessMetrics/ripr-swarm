//! uvu files keep credit when a callback shadows the `test` import (#22013).

use super::*;

const PRICE: &str = "export function price(q: number): number {\n  if (q >= 10) {\n    return 1;\n  }\n  return 0;\n}\n";
const PRICE_LINE: (usize, &str) = (3, "    return 1;");

fn uvu_price_finding(label: &str, rest: &str) -> Result<Finding, String> {
    let after = PRICE.replace("    return 1;", "    return 2;");
    let source = format!(
        "import {{ test, exec }} from \"uvu\";\nimport * as assert from \"uvu/assert\";\nimport {{ price }} from \"../src/m\";\n{rest}\n"
    );
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), &after)?;
    ts_write_file(&root.join("test/m.test.js"), &source)?;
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
fn local_test_binding_and_exec_import_keep_uvu_credit() -> Result<(), String> {
    for (label, rest) in [
        (
            "local const",
            r#"test("a", () => { assert.is(price(10), 2); });
test("b", () => { const test = 3; assert.is(test, 3); });
test.run();"#,
        ),
        (
            "map parameter",
            r#"test("a", () => { assert.is(price(10), 2); });
test("b", () => { [3].map((test) => test); });
test.run();"#,
        ),
    ] {
        let finding = uvu_price_finding(label, rest)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
