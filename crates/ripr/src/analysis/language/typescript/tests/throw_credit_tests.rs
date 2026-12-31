//! A throw check earns credit when it passes on the changed version and fails
//! on the old one (#21437). A callback that throws for another reason on both
//! versions, or that ripr cannot run to its end, earns none.

use super::*;

const PACKAGE: &str =
    r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"3.2.4"}}"#;

/// The class of an edit of line 2 of `src/m.ts`, where `clamp` stands above
/// `rest`, for a test of `total` that runs `body`.
fn of_an_edit(
    label: &str,
    (old, new): (&str, &str),
    rest: &str,
    body: &str,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("package.json"), PACKAGE)?;
    ts_write_file(
        &root.join("src/m.ts"),
        &format!("const clamp = (n: number): number => {{\n{new}\n  return n;\n}};\n{rest}\n"),
    )?;
    ts_write_file(
        &root.join("src/m.test.ts"),
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ total }} from './m';\nit('checks', () => {{\n  {body}\n}});\n"
        ),
    )?;
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![line(new)],
        removed_lines: vec![line(old)],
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
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

const FROM_THREE: &str = "  if (n >= 3) throw new RangeError('too big');";
const FROM_TWO: &str = "  if (n >= 2) throw new RangeError('too big');";
const TOTAL: &str = "export const total = (n: number): number => clamp(n);";

#[test]
fn a_throw_check_notices_the_edit() -> Result<(), String> {
    for (label, body) in [
        ("throw-bare", "expect(() => total(2)).toThrow();"),
        ("throw-class", "expect(() => total(2)).toThrow(RangeError);"),
        ("throw-base-class", "expect(() => total(2)).toThrow(Error);"),
        ("throw-text", "expect(() => total(2)).toThrow('big');"),
        (
            "throw-block",
            "expect(() => {\n    total(2);\n  }).toThrowError('too big');",
        ),
        (
            "throw-named",
            "const go = () => total(2);\n  expect(go).toThrow();",
        ),
    ] {
        assert_eq!(
            of_an_edit(label, (FROM_THREE, FROM_TWO), TOTAL, body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    let no_throw = of_an_edit(
        "throw-not",
        (FROM_TWO, FROM_THREE),
        TOTAL,
        "expect(() => total(2)).not.toThrow();",
    )?;
    assert_eq!(no_throw, ExposureClass::Exposed);
    let message = of_an_edit(
        "throw-message",
        (
            "  if (n > 1) throw new Error('no');",
            "  if (n > 1) throw new Error('big');",
        ),
        TOTAL,
        "expect(() => total(2)).toThrow('big');",
    )?;
    assert_eq!(message, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_throw_check_that_passes_on_both_versions_earns_nothing() -> Result<(), String> {
    for (label, body) in [
        ("same-other-input", "expect(() => total(5)).toThrow();"),
        ("same-no-throw", "expect(() => total(1)).not.toThrow();"),
        (
            "same-never-called",
            "expect(() => { throw new Error('x'); }).toThrow(); total(2);",
        ),
    ] {
        assert_ne!(
            of_an_edit(label, (FROM_THREE, FROM_TWO), TOTAL, body)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    for (label, message, check) in [
        ("message-bare", "big", "toThrow()"),
        ("message-class", "big", "toThrow(Error)"),
        ("message-shared", "no, big", "toThrow('no')"),
    ] {
        let new = format!("  if (n > 1) throw new Error('{message}');");
        assert_ne!(
            of_an_edit(
                label,
                ("  if (n > 1) throw new Error('no');", &new),
                TOTAL,
                &format!("expect(() => total(2)).{check};"),
            )?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

/// Each `total` throws on both versions, whatever `clamp` does. The later
/// ones throw where the language does, so a reader that reads on would see a
/// call that returns on the old code.
#[test]
fn a_caller_that_throws_anyway_earns_nothing() -> Result<(), String> {
    for (label, rest) in [
        ("own-throw", "throw new RangeError('too big');"),
        ("null-read", "return (null as any).size;"),
        (
            "frozen-write",
            "const o: any = Object.freeze({ a: 1 });\n  o.a = 2;\n  return 1;",
        ),
        ("bigint-mix", "return (1n as any) + 1;"),
        ("bigint-plus", "return +(1n as any);"),
        ("map-of-nothing", "return [].map(undefined as any).length;"),
        ("from-number", "return Array.from([], 3 as any).length;"),
        (
            "foreign-private",
            "class Box {\n    #v = 1;\n    static read(o: any) {\n      return o.#v;\n    }\n  }\n  return Box.read({});",
        ),
    ] {
        let rest =
            format!("export const total = (n: number): any => {{\n  clamp(n);\n  {rest}\n}};");
        assert_ne!(
            of_an_edit(
                label,
                (FROM_THREE, FROM_TWO),
                &rest,
                "expect(() => total(2)).toThrow();",
            )?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn an_error_class_of_the_project_is_not_read_by_its_message() -> Result<(), String> {
    let rest = "class RangeError extends Error {\n  constructor(text: string) {\n    super('no');\n  }\n}\nexport const total = (n: number): number => clamp(n);";
    assert_ne!(
        of_an_edit(
            "own-range-error",
            (
                "  if (n > 1) throw new RangeError('no');",
                "  if (n > 1) throw new RangeError('big');"
            ),
            rest,
            "expect(() => total(2)).toThrow('no');",
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
