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
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ KEYS, LIMIT }} from '../src/keys';\nimport * as all from '../src/keys';\nimport {{ KEYS as K2 }} from '../src/index';\nit('a', () => {{\n  {body};\n}});\n"
    );
    let files = [
        ("src/keys.ts", source),
        ("src/index.ts", "export { KEYS, LIMIT } from './keys';\n"),
        ("test/keys.test.ts", &test),
    ];
    class_in(label, &files, (old, new))
}

/// The class of the change of `old` to `new` in the first of `files`.
fn class_in(
    label: &str,
    files: &[(&str, &str)],
    (old, new): (&str, &str),
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    let source = files.first().map_or("", |(_, text)| text);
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
        ("const-pin-barrel", "x", "expect(K2.A).toBe('y')"),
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
    ] {
        assert_eq!(&class(label, source, change, body)?, expected, "{label}");
    }
    Ok(())
}

/// #23220: Vitest fails each of these tests on the old value, unless the row
/// says otherwise.
#[test]
fn a_constant_read_through_an_index_file_is_reached() -> Result<(), String> {
    let named = "export { LIMIT } from './keys';\n";
    let (seen, none) = (ExposureClass::Exposed, ExposureClass::NoStaticPath);
    for (label, index, head, subject, expected) in [
        (
            "index-named",
            named,
            "import { LIMIT } from '../src/index';",
            "LIMIT",
            &seen,
        ),
        (
            "index-folder",
            named,
            "import { LIMIT } from '../src';",
            "LIMIT",
            &seen,
        ),
        (
            "index-star",
            "export * from './keys';\n",
            "import { LIMIT } from '../src';",
            "LIMIT",
            &seen,
        ),
        (
            "index-renamed",
            "export { LIMIT as MAX } from './keys';\n",
            "import { MAX } from '../src';",
            "MAX",
            &seen,
        ),
        (
            "index-local",
            named,
            "import { LIMIT as L } from '../src';",
            "L",
            &seen,
        ),
        (
            "index-namespace",
            named,
            "import * as all from '../src';",
            "all.LIMIT",
            &seen,
        ),
        (
            "index-deep",
            "export * from './mid';\n",
            "import { LIMIT } from '../src';",
            "LIMIT",
            &seen,
        ),
        // The name is another file's constant: the test passes on both values.
        (
            "index-other",
            "export { LIMIT } from './other';\n",
            "import { LIMIT } from '../src';",
            "LIMIT",
            &none,
        ),
        (
            "index-own",
            "export { MIN } from './keys';\nexport const LIMIT = 5;\n",
            "import { LIMIT } from '../src';",
            "LIMIT",
            &none,
        ),
        (
            "index-mocked",
            named,
            "import { LIMIT } from '../src';\nvi.mock('../src/keys', () => ({ LIMIT: 5 }));",
            "LIMIT",
            &none,
        ),
        // Used, and nothing tells the values apart: as with a direct import.
        (
            "index-used",
            named,
            "import { LIMIT } from '../src';",
            "[LIMIT].length === 1 && 5",
            &ExposureClass::WeaklyExposed,
        ),
    ] {
        let test = format!(
            "import {{ expect, it, vi }} from 'vitest';\n{head}\nit('a', () => {{\n  expect({subject}).toBe(5);\n}});\n"
        );
        let files = [
            ("src/keys.ts", "export const LIMIT = 5;\n"),
            ("src/other.ts", "export const LIMIT = 5;\n"),
            ("src/mid.ts", "export * from './keys';\n"),
            ("src/index.ts", index),
            ("test/keys.test.ts", &test),
        ];
        let change = ("export const LIMIT = 6;", "export const LIMIT = 5;");
        assert_eq!(&class_in(label, &files, change)?, expected, "{label}");
    }
    Ok(())
}
