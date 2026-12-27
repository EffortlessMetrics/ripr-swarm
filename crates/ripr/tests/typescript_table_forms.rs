//! RIPR-SPEC-0027 / #21890: the rows of a tagged-template table and of a
//! `describe.each` table are tests like the rows of `it.each([..])`.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The finding for `n > 50` becoming `n >= 50` in `free`, tested by `tests`.
/// Only a test at 50 tells the versions apart.
fn finding_of(tests: &str) -> Result<Value, String> {
    finding_of_edit(
        [
            "export const free = (n: number): boolean => n > 50;",
            "export const free = (n: number): boolean => n >= 50;",
        ],
        tests,
    )
}

fn finding_of_edit([old, new]: [&str; 2], tests: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-table-forms-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(
        root,
        "src/m.ts",
        &format!("{new}\nexport const same = (x: any): any => x;\n"),
    )?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ beforeEach, describe, expect, it }} from 'vitest';\nimport {{ free, same }} from '../src/m';\n{tests}\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,2 +1,2 @@\n-{old}\n+{new}\n export const same = (x: any): any => x;\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check exited {}: {error}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let [finding] = report["findings"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(format!("expected one finding: {report}"));
    };
    Ok(finding.clone())
}

fn class_of(tests: &str) -> Result<String, String> {
    class_in(&finding_of(tests)?)
}

fn class_in(finding: &Value) -> Result<String, String> {
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// Each table reads `exposed` with a row at 50 (`{at}`) and weak without one.
fn assert_row_decides(tables: &[&str]) -> Result<(), String> {
    for table in tables {
        assert!(table.contains("{at}"), "{table}");
        for (at, expected) in [("50", "exposed"), ("60", "weakly_exposed")] {
            let tests = table.replace("{at}", at);
            assert_eq!(class_of(&tests)?, expected, "{tests}");
        }
    }
    Ok(())
}

#[test]
fn a_tagged_table_is_read_row_by_row() -> Result<(), String> {
    let table = "it.each`\n  n     | want\n  ${49} | ${false}\n  ${{at}} | ${true}\n`('$n', ({ n, want }) => { expect(free(n)).toBe(want); });";
    let typed = table.replace("each`", "each<{ n: number; want: boolean }>`");
    let reordered = table.replace("{ n, want }", "{ want, n }");
    let whole_row = table.replace(
        "({ n, want }) => { expect(free(n)).toBe(want)",
        "(row) => { expect(free(row.n)).toBe(row.want)",
    );
    assert_row_decides(&[
        table,
        &typed,
        &reordered,
        &whole_row,
        "it.each`\n\tn | want\n\t${{at}}\t| ${true}\n`('$n', ({ n, want }) => { expect(free(n)).toBe(want); });",
        "it.each `\n  n\n  ${{at}}\n`('$n', ({ n }) => { expect(free(n)).toBe(true); });",
        "it.each`\n  n\n  ${{at}}\n`('$n', ({ n }) => { expect(free(n)).toBe(true); });",
        "describe.each`\n  n     | want\n  ${{at}} | ${true}\n`('$n', ({ n, want }) => {\n  it('reads', () => { expect(free(n)).toBe(want); });\n});",
    ])
}

#[test]
fn a_describe_each_table_is_read_row_by_row() -> Result<(), String> {
    assert_row_decides(&[
        "describe.each([[49, false], [{at}, true]])('%d', (n, want) => {\n  it('reads', () => { expect(free(n)).toBe(want); });\n});",
        "describe.each([\n  { n: 49, want: false },\n  { n: {at}, want: true },\n])('$n', ({ n, want }) => {\n  it('reads', () => {\n    expect(free(n)).toBe(want);\n  });\n});",
        "describe.each([{ n: {at}, want: true }])('$n', (row) => {\n  it('reads', () => { expect(free(row.n)).toBe(row.want); });\n});",
        "describe.each([{at}])('%d', (n) => {\n  describe('inner', () => {\n    it('reads', () => { expect(free(n)).toBe(true); });\n  });\n});",
        "describe\n  .each([{at}])('%d', (n) => {\n    it('reads', () => { expect(free(n)).toBe(true); });\n  });",
        // A URL is no comment.
        "describe.each([['https://a.test/*', {at}]])('%s', (url, n) => {\n  it('reads', () => { expect(free(n)).toBe(true); });\n});",
        // Other statements stay while they name no row value.
        "describe.each([[{at}, true]])('%d', (n, want) => {\n  const log: string[] = [];\n  beforeEach(() => { log.length = 0; });\n  it.skip('later', () => { expect(same(n)).toBe(2); });\n  it('other', () => { expect(same(n)).toBe(n); });\n  it('reads', () => { expect(free(n)).toBe(want); });\n});",
    ])?;
    // A test that does not use its row is still a test.
    let plain = "describe.each([[1]])('%d', (n) => {\n  it('reads', () => { expect(free(50)).toBe(true); });\n});";
    assert_eq!(class_of(plain)?, "exposed");
    Ok(())
}

#[test]
fn a_table_inside_a_rewritten_suite_is_read_too() -> Result<(), String> {
    let row = "({ n }) => { expect(free(n)).toBe(true); }";
    assert_row_decides(&[
        &format!(
            "describe.each`\n  k\n  ${{1}}\n`('$k', ({{ k }}) => {{\n  it.each`\n    n\n    ${{{{at}}}}\n  `('$n', {row});\n}});"
        ),
        &format!(
            "describe.each([[1]])('%d', (k) => {{\n  it('other', () => {{ expect(same(k)).toBe(1); }});\n  it.each`\n    n\n    ${{{{at}}}}\n  `('$n', {row});\n}});"
        ),
        "describe.each([[1]])('%d', (k) => {\n  it('other', () => { expect(same(k)).toBe(1); });\n  describe.each([{at}])('%d', (n) => {\n    it('reads', () => { expect(free(n)).toBe(true); });\n  });\n});",
    ])
}

#[test]
fn a_local_with_the_name_of_a_row_value_is_read_as_the_local() -> Result<(), String> {
    // Both fail on the old version whatever the row holds.
    for tests in [
        "describe.each([['a', 1]])('%s', (s, n) => {\n  it('reads', () => { const s = 50; expect(free(s)).toBe(true); });\n});",
        "describe.each([[1, 2]])('%d', (n, m) => {\n  it('reads', () => { const n = 50; expect(free(n)).toBe(true); });\n});",
    ] {
        assert_eq!(class_of(tests)?, "exposed", "{tests}");
    }
    Ok(())
}

#[test]
fn a_rewritten_table_moves_no_line() -> Result<(), String> {
    // Two import lines come first.
    for (tests, expected) in [
        (
            "it.each`\n n | want\n ${\n 50\n } | ${true}\n`('row', ({ n, want }) => { expect(free(n)).toBe(want); });\nit('after', () => { expect(free(50)).toBe(true); });",
            [("row", 3), ("after", 9)],
        ),
        (
            "describe.each([\n  [50, true],\n])('%d', (\n  n,\n  want,\n) => {\n  it('row', () => { expect(free(n)).toBe(want); });\n});\nit('after', () => { expect(free(50)).toBe(true); });",
            [("%d row", 9), ("after", 11)],
        ),
    ] {
        let finding = finding_of(tests)?;
        let related = finding["related_tests"].as_array().ok_or("no tests")?;
        for (name, line) in expected {
            assert!(
                related
                    .iter()
                    .any(|test| test["name"] == name && test["line"] == line),
                "{name} at {line}: {related:?}"
            );
        }
    }
    Ok(())
}

/// The check that a test's inputs give the same value on both versions finds
/// the assertion by its place in the file, also behind a rewritten table.
#[test]
fn an_assertion_behind_a_table_keeps_its_place() -> Result<(), String> {
    let edit = [
        "export const free = (n: number, k: number): number => n + k;",
        "export const free = (n: number, k: number): number => n - k;",
    ];
    let test = "it('reads', () => { const k = {k}; expect(free(5, k)).toBe({want}); });";
    let tagged = "it.each`\n  a\n  ${1}\n`('$a', ({ a }) => { expect(same(a)).toBe(1); });";
    let suite = "describe.each([1])('%d', (a) => {\n  it('other', () => { expect(same(a)).toBe(1); });\n});";
    for tests in [
        test.to_string(),
        format!("{tagged}\n{test}"),
        format!("{suite}\n{test}"),
        format!("{tagged}\n{suite}\n{test}"),
        format!("describe.each([1])('%d', (a) => {{\n  {test}\n}});"),
    ] {
        // 5 + 0 and 5 - 0 are the same; 5 + 1 and 5 - 1 are not.
        for (k, want, expected) in [("0", "5", "weakly_exposed"), ("1", "4", "exposed")] {
            let tests = tests.replace("{k}", k).replace("{want}", want);
            let finding = finding_of_edit(edit, &tests)?;
            assert_eq!(class_in(&finding)?, expected, "{tests}");
        }
    }
    Ok(())
}

#[test]
fn a_suite_that_may_change_a_row_keeps_no_credit() -> Result<(), String> {
    // Every one of these passes on both versions: the test never reads 50.
    for tests in [
        "describe.each([[50, false]])('%d', (n, want) => {\n  beforeEach(() => { n = 3; });\n  it('reads', () => { expect(free(n)).toBe(want); });\n});",
        "describe.each([[50, false]])('%d', (n, want) => {\n  it('writes', () => { n = 3; });\n  it('reads', () => { expect(free(n)).toBe(want); });\n});",
        "describe.each([{ n: 50, want: false }])('$n', (row) => {\n  it('writes', () => { row.n = 3; });\n  it('reads', () => { expect(free(row.n)).toBe(row.want); });\n});",
        "describe.each([{ n: 50, want: false }])('$n', (row) => {\n  it('writes', () => { row.valueOf().n = 3; });\n  it('reads', () => { expect(free(row.n)).toBe(row.want); });\n});",
        "describe.each([{ n: 50, want: false }])('$n', (row) => {\n  it('writes', () => { (row.valueOf)().n = 3; });\n  it('reads', () => { expect(free(row.n)).toBe(row.want); });\n});",
        "describe.each([{ n: 50, want: false }])('$n', function (row) {\n  beforeEach(() => { arguments[0].n = 3; });\n  it('reads', () => { expect(free(row.n)).toBe(row.want); });\n});",
        "describe.each([{ n: 50, want: false }])('$n', (row) => {\n  it('hands on', () => { same(row).n = 3; });\n  it('reads', () => { expect(free(row.n)).toBe(row.want); });\n});",
    ] {
        assert_eq!(class_of(tests)?, "weakly_exposed", "{tests}");
    }
    Ok(())
}

#[test]
fn a_table_that_runs_no_test_earns_nothing() -> Result<(), String> {
    let call = "('$n', ({ n, want }) => { expect(free(n)).toBe(want); });";
    for tests in [
        format!("it.skip.each`\n  n | want\n  ${{50}} | ${{true}}\n`{call}"),
        format!("it.each`\n  n | want\n`{call}"),
        // Vitest leaves the tab in the key, so `n` is undefined.
        format!("it.each`\n  n\t| want\n  ${{50}} | ${{true}}\n`{call}"),
        format!("it.each`\n  n | want\t\n  ${{50}} | ${{true}}\n`{call}"),
        format!("it.each`\n  n\u{a0}| want\n  ${{50}} | ${{true}}\n`{call}"),
        // One cell is missing.
        format!("it.each`\n  n | want\n  ${{50}}\n`{call}"),
        "describe.skip.each([[50, true]])('%d', (n, want) => {\n  it('reads', () => { expect(free(n)).toBe(want); });\n});".to_string(),
        "describe.each([[50, true]])('%d', (n, want) => {\n  it.skip('reads', () => { expect(free(n)).toBe(want); });\n});".to_string(),
    ] {
        assert_eq!(class_of(&tests)?, "no_static_path", "{tests}");
    }
    Ok(())
}
