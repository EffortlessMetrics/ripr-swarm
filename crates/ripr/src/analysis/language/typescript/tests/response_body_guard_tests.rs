//! RIPR-SPEC-0243 rule 24a (#22369): status-only checks in table rows and
//! multi-line tagged-template tables.

use super::*;

const OWNER_OLD_LINE: &str = "  return new Response(\"total \" + n * 2, { status: 200 });";
const OWNER_NEW_LINE: &str = "  return new Response(\"total \" + n * 3, { status: 200 });";
const OWNER_ON_DISK: &str = "export async function load(n: number): Promise<Response> {\n  return new Response(\"total \" + n * 3, { status: 200 });\n}\n";
const CHANGED_LINE: usize = 2;
const RULE_24A: &str = "only changes the body of the `Response`";

const HEAD: &str =
    "import { describe, expect, it } from 'vitest';\nimport { load } from '../src/m';\n\n";

fn vitest_workspace(label: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("package.json"),
        r#"{"name":"demo","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"*"}}"#,
    )?;
    ts_write_file(&root.join("src/m.ts"), OWNER_ON_DISK)?;
    ts_write_file(&root.join("test/m.test.ts"), &format!("{HEAD}{test}"))?;
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: CHANGED_LINE,
        text: text.to_string(),
        new_side_line: CHANGED_LINE,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![line(OWNER_NEW_LINE)],
        removed_lines: vec![line(OWNER_OLD_LINE)],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    )?;
    let finding = result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == CHANGED_LINE)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))?;
    let _ = std::fs::remove_dir_all(&root);
    Ok(finding)
}

#[test]
fn multiline_table_row_status_only_reads_weakly_exposed() -> Result<(), String> {
    for (label, test) in [
        (
            "describe-each-multiline",
            "describe.each([2, 3])(\"d %s\", (n) => {\n  it(\"a\", async () => {\n    expect(\n      (await load(n)).status,\n    ).toBe(200);\n  });\n});\n",
        ),
        (
            "it-each-then-status",
            "it.each([2, 3])(\"row %i\", async (n) => {\n  await expect(load(n).then((r) => r.status)).resolves.toBe(200);\n});\n",
        ),
        (
            "tagged-template-multiline",
            "it.each`\n  n | s\n  ${2} | ${200}\n`(\"row $n\", async ({ n, s }) => {\n  expect((await load(n)).status).toBe(s);\n});\n",
        ),
    ] {
        let finding = vitest_workspace(label, test)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding.missing.iter().any(|line| line.contains(RULE_24A)),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn table_rows_that_read_the_body_stay_exposed() -> Result<(), String> {
    for (label, test) in [
        (
            "it-each-row-reads-text",
            "it.each([2, 3])(\"row %i\", async (n) => {\n  expect((await load(n)).status).toBe(200);\n  expect(await (await load(n)).text()).toContain(\"total\");\n});\n",
        ),
        (
            "tagged-template-cell-reads-text",
            "it.each`\n  n | preview\n  ${2} | ${(await load(2)).text()}\n`(\"row $n\", async ({ n, preview }) => {\n  expect((await load(n)).status).toBe(200);\n  expect(preview).toContain(\"6\");\n});\n",
        ),
        (
            "tagged-template-title-reads-text",
            "it.each`\n  n | s\n  ${2} | ${200}\n`(`row ${(await load(2)).text()} $n`, async ({ n, s }) => {\n  expect((await load(n)).status).toBe(s);\n});\n",
        ),
        (
            "hook-reads-text",
            "describe(\"suite\", () => {\n  beforeEach(async () => {\n    await (await load(2)).text();\n  });\n  it(\"status\", async () => {\n    expect((await load(2)).status).toBe(200);\n  });\n});\n",
        ),
        (
            "sibling-test-reads-text",
            "it.each`\n  n | s\n  ${2} | ${200}\n`(\"row $n\", async ({ n, s }) => {\n  expect((await load(n)).status).toBe(s);\n});\nit(\"body sibling\", async () => {\n  expect(await (await load(2)).text()).toContain(\"6\");\n});\n",
        ),
    ] {
        let finding = vitest_workspace(label, test)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            !finding.missing.iter().any(|line| line.contains(RULE_24A)),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
