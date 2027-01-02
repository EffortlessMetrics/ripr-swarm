//! Checks through the context Vitest hands to a test (#23429).

use super::*;

const IT: &str = "import { it } from \"vitest\";\n";

/// The verdict on a change in `fee`, tested by `tests`.
fn class_of(label: &str, tests: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("src/fee.ts"),
        "export function fee(sum: number): number {\n  return sum - 10;\n}\n",
    )?;
    let test = format!("import {{ fee }} from \"../src/fee\";\n{tests}");
    ts_write_file(&root.join("tests/fee.test.ts"), &test)?;
    let changed = |text: &str| crate::analysis::diff::ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/fee.ts"),
            added_lines: vec![changed("  return sum - 10;")],
            removed_lines: vec![changed("  return sum - 20;")],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    let found = result?.findings.into_iter().next();
    found
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

#[test]
fn a_check_through_the_context_counts_like_a_plain_one() -> Result<(), String> {
    let cases = [
        (
            "context-plain",
            format!("{IT}it(\"fee\", (t) => {{\n  t.expect(fee(110)).toBe(100);\n}});\n"),
        ),
        (
            "context-held",
            format!(
                "{IT}it(\"fee\", async (t) => {{\n  const paid = fee(110);\n  t.expect(paid).toBe(100);\n}});\n"
            ),
        ),
        (
            "context-options",
            format!(
                "{IT}it.concurrent(\"fee\", {{ timeout: 5 }}, (ctx) => {{\n  ctx.expect(fee(110)).toBe(100);\n}});\n"
            ),
        ),
        (
            "context-beside-the-import",
            "import { expect, test } from \"vitest\";\ntest(\"fee\", (t) => {\n  t.expect(fee(110)).toBe(100);\n});\ntest(\"other\", () => {\n  expect(1).toBe(1);\n});\n".to_string(),
        ),
    ];
    for (label, tests) in cases {
        assert_eq!(class_of(label, &tests)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_object_that_is_not_the_context_earns_nothing() -> Result<(), String> {
    let fake = "{ expect: () => ({ toBe() {} }) }";
    let check = "  t.expect(fee(110)).toBe(100);\n});\n";
    let cases = [
        (
            "context-own-runner",
            format!(
                "function it(name: string, run: (t: any) => void) {{\n  run({fake});\n}}\nit(\"fee\", (t) => {{\n{check}"
            ),
        ),
        (
            "context-other-package",
            format!("import {{ it }} from \"./runner\";\nit(\"fee\", (t) => {{\n{check}"),
        ),
        (
            "context-row",
            format!("{IT}it.each([{fake}])(\"fee\", (t) => {{\n{check}"),
        ),
        (
            "context-assigned",
            format!("{IT}it(\"fee\", (t: any) => {{\n  t = {fake};\n{check}"),
        ),
        (
            "context-written",
            format!(
                "{IT}it(\"fee\", (t: any) => {{\n  t.expect = () => ({{ toBe() {{}} }});\n{check}"
            ),
        ),
        (
            "context-cast",
            format!(
                "{IT}it(\"fee\", (t) => {{\n  (t as any).expect = () => ({{ toBe() {{}} }});\n{check}"
            ),
        ),
        (
            "context-merged",
            format!("{IT}it(\"fee\", (t: any) => {{\n  Object.assign(t, {fake});\n{check}"),
        ),
        (
            "context-skipped",
            format!("{IT}it(\"fee\", (t) => {{\n  t.skip();\n{check}"),
        ),
        (
            "context-own-expect",
            format!(
                "{IT}const expect = () => ({{ toBe() {{}} }});\nit(\"fee\", (t) => {{\n{check}"
            ),
        ),
    ];
    for (label, tests) in cases {
        assert_ne!(class_of(label, &tests)?, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
