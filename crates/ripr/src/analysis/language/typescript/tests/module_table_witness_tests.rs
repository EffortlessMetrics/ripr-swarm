//! #23504: a changed row of a module lookup table that tests reach through an
//! exported one-expression function is read by the row each call picks.

use super::*;

/// The finding on the 1-based `line`, whose text was `old`.
fn row_finding(
    label: &str,
    (source, line, old): (&str, usize, &str),
    body: &str,
) -> Result<Finding, String> {
    use crate::analysis::diff::ChangedLine;
    let added = source.lines().nth(line - 1).unwrap_or_default();
    let root = ts_unique_tempdir(&format!("table-{label}"))?;
    ts_write_file(&root.join("src/m.ts"), source)?;
    ts_write_file(
        &root.join("tests/m.test.ts"),
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/m';\nit('t', () => {{ {body} }});\n"
        ),
    )?;
    let at = |text: &str| ChangedLine {
        line,
        new_side_line: line,
        text: text.to_owned(),
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![at(added)],
        removed_lines: vec![at(old)],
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
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the row"))
}

const ONE_LINE: (&str, usize, &str) = (
    "const NAMES = { a: 'x', b: 'z' };\nexport function f(n: string) { return NAMES[n]; }\n",
    1,
    "const NAMES = { a: 'x', b: 'y' };",
);

#[test]
fn a_pin_of_the_changed_row_is_exposed() -> Result<(), String> {
    for (label, table, body) in [
        ("one-line", ONE_LINE, "expect(f('b')).toBe('z');"),
        (
            "row-per-line",
            (
                "const NAMES: Record<string, number> = {\n  a: 1,\n  'b': 3,\n};\nexport const f = (n: string) => NAMES[n] * 2;\n",
                3,
                "  'b': 2,",
            ),
            "expect(f('b')).toEqual(6);",
        ),
        (
            "typed-key",
            (
                "const NAMES = {\n  a: 'x',\n  b: 'z',\n} as const;\nexport function f(n: string) { return NAMES[n as keyof typeof NAMES] ?? 'none'; }\n",
                3,
                "  b: 'y',",
            ),
            "expect(f('b')).toBe('z');",
        ),
        (
            "or-fallback",
            (
                "const NAMES = { a: 'x', b: 'z' };\nexport function f(n: string) { return (NAMES[n] || 'none') + '!'; }\n",
                1,
                "const NAMES = { a: 'x', b: 'y' };",
            ),
            "expect(f('b')).toBe('z!');",
        ),
        (
            "number-key",
            (
                "const NAMES = { 1: 'x', 20: 'z' };\nexport function f(n: number) { return NAMES[n]; }\n",
                1,
                "const NAMES = { 1: 'x', 20: 'y' };",
            ),
            "expect(f(20)).toBe('z');",
        ),
        (
            "array",
            (
                "const NAMES = ['x', 'z'];\nexport function f(n: number) { return NAMES[n]; }\n",
                1,
                "const NAMES = ['x', 'y'];",
            ),
            "expect(f(1)).toBe('z');",
        ),
        (
            "named-row",
            (
                "const NAMES = { a: 'x', b: 'z' };\nexport function f(n: string) { return n + NAMES.b; }\n",
                1,
                "const NAMES = { a: 'x', b: 'y' };",
            ),
            "expect(f('q')).toBe('qz');",
        ),
    ] {
        let finding = row_finding(label, table, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_pin_of_another_row_asks_for_the_changed_one() -> Result<(), String> {
    let finding = row_finding("other-row", ONE_LINE, "expect(f('a')).toBe('x');")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("add an input that reads a changed row")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_table_the_reading_cannot_follow_stays_unknown() -> Result<(), String> {
    let old = "const NAMES = { a: 'x', b: 'y' };";
    let table = "const NAMES = { a: 'x', b: 'z' };";
    let plain = "export function f(n: string) { return NAMES[n]; }";
    for (label, new, old, reader, body) in [
        (
            "argument",
            table,
            old,
            plain,
            "const k = pick(); expect(f(k)).toBe('z');",
        ),
        (
            "missing-key",
            table,
            old,
            plain,
            "expect(f('toString')).toBe('z');",
        ),
        (
            "two-reads",
            table,
            old,
            "export function f(n: string) { return NAMES[n] + NAMES.b; }",
            "expect(f('b')).toBe('zz');",
        ),
        (
            "computed-key",
            table,
            old,
            "export function f(n: string) { return NAMES[n.trim()]; }",
            "expect(f('b')).toBe('z');",
        ),
        (
            "spread",
            "const NAMES = { ...BASE, b: 'z' };",
            "const NAMES = { ...BASE, b: 'y' };",
            plain,
            "expect(f('b')).toBe('z');",
        ),
        (
            "computed-row",
            "const NAMES = { a: one(), b: 'z' };",
            "const NAMES = { a: one(), b: 'y' };",
            plain,
            "expect(f('b')).toBe('z');",
        ),
        (
            "falsy-row",
            "const NAMES = { a: 'x', b: '' };",
            old,
            "export function f(n: string) { return NAMES[n] || 'y'; }",
            "expect(f('b')).toBe('y');",
        ),
        (
            "null-row",
            "const NAMES = { a: 'x', b: null };",
            old,
            "export function f(n: string) { return NAMES[n] ?? 'y'; }",
            "expect(f('b')).toBe('y');",
        ),
        (
            "stale",
            table,
            old,
            plain,
            "expect(f('b')).toBe(name('z'));",
        ),
    ] {
        let source = format!("{new}\n{reader}\n");
        let finding = row_finding(label, (&source, 1, old), body)?;
        assert_eq!(
            finding.class,
            ExposureClass::StaticUnknown,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
