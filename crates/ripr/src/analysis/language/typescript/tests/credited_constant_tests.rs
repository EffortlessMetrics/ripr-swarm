//! #23101: a changed module constant earns no credit from an assertion that
//! passes on both versions. Every test body here was run with Vitest on both.

use super::*;

const KEYS: &str =
    "export const KEYS = {\n  A: 'y',\n  B: 'b',\n  at: {\n    top: 1,\n  },\n} as const;\n";

/// The class of the change of `old` to `new` in `source`, which holds `new`.
fn class(
    label: &str,
    source: &str,
    (old, new): (&str, &str),
    body: &str,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/keys.ts"), source)?;
    ts_write_file(
        &root.join("src/index.ts"),
        "export { KEYS, LIMIT } from './keys';\n",
    )?;
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ KEYS, LIMIT }} from '../src/keys';\nimport * as all from '../src/keys';\nimport {{ KEYS as K2 }} from '../src/index';\nit('a', () => {{\n  {body};\n}});\n"
    );
    ts_write_file(&root.join("test/keys.test.ts"), &test)?;
    let line = source
        .lines()
        .position(|text| text == new)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: changed line absent"))?;
    let changed_line = |text: &str| crate::analysis::diff::ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: line,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/keys.ts"),
        added_lines: vec![changed_line(new)],
        removed_lines: vec![changed_line(old)],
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
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn an_assertion_that_passes_on_both_values_earns_no_credit() -> Result<(), String> {
    for (label, old, body) in [
        ("const-itself", "x", "expect(KEYS.A).toBe(KEYS.A)"),
        ("const-barrel", "x", "expect(KEYS.A).toBe(K2.A)"),
        ("const-namespace", "x", "expect(KEYS.A).toBe(all.KEYS.A)"),
        (
            "const-local",
            "x",
            "const want = KEYS.A;\n  expect(KEYS.A).toBe(want)",
        ),
        ("const-template", "x", "expect(KEYS.A).toBe(`${KEYS.A}`)"),
        (
            "const-copy",
            "x",
            "const copy = { ...KEYS };\n  expect(KEYS.A).toBe(copy.A)",
        ),
        (
            "const-parsed",
            "x",
            "expect(KEYS.A).toBe(JSON.parse(JSON.stringify(KEYS)).A)",
        ),
        (
            "const-condition",
            "x",
            "expect(KEYS.B).toBe(KEYS.A === 'zz' ? 'c' : 'b')",
        ),
        ("const-neither", "x", "expect(KEYS.A).toBe('zzz')"),
        ("const-length", "x", "expect(KEYS.A.length).toBe(1)"),
        ("const-case", "Y", "expect(KEYS.A.toUpperCase()).toBe('Y')"),
        ("const-trim", " y", "expect(KEYS['A'].trim()).toBe('y')"),
    ] {
        let read = class(label, KEYS, (&format!("  A: '{old}',"), "  A: 'y',"), body)?;
        assert_eq!(read, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_assertion_that_tells_the_values_apart_keeps_its_credit() -> Result<(), String> {
    for (label, old, body) in [
        ("const-pin", "x", "expect(KEYS.A).toBe('y')"),
        (
            "const-pin-local",
            "x",
            "const want = 'y';\n  expect(KEYS.A).toBe(want)",
        ),
        ("const-pin-namespace", "x", "expect(all.KEYS.A).toBe('y')"),
        ("const-longer", "xx", "expect(KEYS.A.length).toBe(1)"),
        (
            "const-other-letter",
            "x",
            "expect(KEYS.A.toUpperCase()).toBe('Y')",
        ),
        ("const-joined", "x", "expect(KEYS.A + KEYS.B).toBe('yb')"),
        (
            "const-whole",
            "x",
            "expect(KEYS).toEqual({ A: 'y', B: 'b', at: { top: 1 } })",
        ),
        // `split` is not worked out, and the expected side is independent.
        (
            "const-split",
            "x",
            "expect(KEYS.A.split('')).toEqual(['y'])",
        ),
        (
            "const-beside",
            "x",
            "expect(KEYS.A).toBe(K2.A);\n  expect(KEYS.A).toBe('y')",
        ),
    ] {
        let read = class(label, KEYS, (&format!("  A: '{old}',"), "  A: 'y',"), body)?;
        assert_eq!(read, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_nested_value_and_a_plain_constant_are_put_into_the_assertion() -> Result<(), String> {
    let limit = "export const LIMIT = 6;\n";
    let (weak, seen) = (ExposureClass::WeaklyExposed, ExposureClass::Exposed);
    for (label, source, change, body, expected) in [
        (
            "const-nested-local",
            KEYS,
            ("    top: 2,", "    top: 1,"),
            "const top = KEYS.at.top;\n  expect(KEYS.at.top).toBe(top)",
            &weak,
        ),
        (
            "const-nested",
            KEYS,
            ("    top: 2,", "    top: 1,"),
            "expect(KEYS.at.top + 1).toBe(2)",
            &seen,
        ),
        (
            "const-plain-local",
            limit,
            ("export const LIMIT = 5;", "export const LIMIT = 6;"),
            "const want = LIMIT;\n  expect(LIMIT).toBe(want)",
            &weak,
        ),
        (
            "const-plain",
            limit,
            ("export const LIMIT = 5;", "export const LIMIT = 6;"),
            "expect(LIMIT * 2).toBe(12)",
            &seen,
        ),
        // #23161: the test moved with the constant, and fails on the old value.
        (
            "const-plain-pin",
            limit,
            ("export const LIMIT = 5;", "export const LIMIT = 6;"),
            "expect(LIMIT).toBe(6)",
            &seen,
        ),
        (
            "const-plain-kept",
            limit,
            ("const LIMIT = 6;", "export const LIMIT = 6;"),
            "expect(LIMIT).toBe(6)",
            &weak,
        ),
        // A formatter swaps the quotes and drops the escape: one value.
        (
            "const-plain-escape",
            "export const LIMIT = \"it's\";\n",
            (
                "export const LIMIT = 'it\\'s';",
                "export const LIMIT = \"it's\";",
            ),
            "expect(LIMIT).toBe(\"it's\")",
            &weak,
        ),
        (
            "const-plain-escape-moved",
            "export const LIMIT = \"it's\";\n",
            (
                "export const LIMIT = 'it\\'d';",
                "export const LIMIT = \"it's\";",
            ),
            "expect(LIMIT).toBe(\"it's\")",
            &seen,
        ),
    ] {
        assert_eq!(&class(label, source, change, body)?, expected, "{label}");
    }
    Ok(())
}
