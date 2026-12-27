//! #17992 / #19408: a committed `.js` sibling shadows the `.ts` owner for
//! imports that resolve the real `.js` file.

use super::*;

const TS_OWNER: &str = "export function fmt(n: number): string {\n  return \"#\" + n;\n}\n";
const JS_SHADOW: &str = "export function fmt(n) {\n  return \"#\" + n;\n}\n";
const OLD: &str = "  return \"#\" + n;";
const VITEST_PKG: &str = r#"{"name":"probe","type":"module","scripts":{"test":"vitest run"}}"#;

fn fmt_finding(label: &str, files: &[(&str, &str)], import: &str) -> Result<Finding, String> {
    let test = format!(
        "import {{ it, expect }} from \"vitest\";\nimport {{ fmt }} from \"{import}\";\n\nit(\"t\", () => {{\n  expect(fmt(1)).toBe(\"#1\");\n}});\n"
    );
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("package.json"), VITEST_PKG)?;
    for (path, contents) in files {
        ts_write_file(&root.join(path), contents)?;
    }
    ts_write_file(&root.join("test/m.test.ts"), &test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/m.ts", &[(2, OLD)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.file.ends_with("m.ts"))
        .ok_or_else(|| format!("{label}: expected a finding for src/m.ts"))?;
    Ok(finding)
}

#[test]
fn a_committed_js_sibling_blocks_credit_for_an_explicit_js_import() -> Result<(), String> {
    let finding = fmt_finding(
        "js-sibling-explicit",
        &[("src/m.js", JS_SHADOW), ("src/m.ts", TS_OWNER)],
        "../src/m.js",
    )?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn a_committed_js_sibling_blocks_credit_for_an_extensionless_import() -> Result<(), String> {
    let finding = fmt_finding(
        "js-sibling-bare",
        &[("src/m.js", JS_SHADOW), ("src/m.ts", TS_OWNER)],
        "../src/m",
    )?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn without_the_js_sibling_the_ts_owner_stays_exposed() -> Result<(), String> {
    let finding = fmt_finding(
        "js-sibling-control",
        &[("src/m.ts", TS_OWNER)],
        "../src/m.js",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
