//! #20531: a changed literal module constant that tests reach through an
//! exported one-expression function is read by evaluating that function with
//! the old and the new value.

use super::*;

fn constant_finding(label: &str, source: &str, test: &str) -> Result<Finding, String> {
    use crate::analysis::diff::ChangedLine;
    let added = source.lines().next().unwrap_or_default();
    let removed = added.replacen("101", "100", 1);
    assert_ne!(added, removed, "{label}");
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), source)?;
    ts_write_file(&root.join("tests/m.test.ts"), test)?;
    let line = |text: &str| ChangedLine {
        line: 1,
        new_side_line: 1,
        text: text.to_owned(),
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![line(added)],
        removed_lines: vec![line(&removed)],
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
        .find(|finding| finding.probe.location.line == 1)
        .ok_or_else(|| format!("{label}: expected a finding on the constant"))
}

fn test_file(body: &str) -> String {
    format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/m';\nit('t', async () => {{ {body} }});\n"
    )
}

#[test]
fn an_exact_pin_that_separates_the_two_values_is_exposed() -> Result<(), String> {
    for (label, source) in [
        (
            "one-line",
            "export const LIMIT = 101;\nexport function f(x: number) { return x + LIMIT; }\n",
        ),
        (
            "wrapped",
            "const LIMIT: number = 101;\nexport function f(x: number) {\n  return x + LIMIT;\n}\n",
        ),
        (
            "arrow",
            "const LIMIT = 101;\nexport const f = (x: number) => x + LIMIT;\n",
        ),
    ] {
        for (case, body) in [
            ("direct", "expect(f(1)).toEqual(102);"),
            ("local", "const got = f(1); expect(got).toBe(102);"),
        ] {
            let label = format!("constant-{label}-{case}");
            let finding = constant_finding(&label, source, &test_file(body))?;
            assert_eq!(
                finding.class,
                ExposureClass::Exposed,
                "{label}: {:?}",
                finding.missing
            );
        }
    }
    Ok(())
}

#[test]
fn a_pin_both_values_satisfy_asks_for_a_separating_input() -> Result<(), String> {
    let source = "const LIMIT = 101;\nexport function f(x: number) {\n  return x > LIMIT;\n}\n";
    let far = constant_finding(
        "constant-far",
        source,
        &test_file("expect(f(1)).toBe(false);"),
    )?;
    assert_eq!(far.class, ExposureClass::WeaklyExposed, "{:?}", far.missing);
    assert!(
        far.missing
            .iter()
            .any(|text| text.contains("give the same outcome")),
        "{:?}",
        far.missing
    );
    let at = constant_finding(
        "constant-at",
        source,
        &test_file("expect(f(1)).toBe(false); expect(f(101)).toBe(false);"),
    )?;
    assert_eq!(at.class, ExposureClass::Exposed, "{:?}", at.missing);
    Ok(())
}

/// Outside the evaluated envelope an exact assertion keeps `static_unknown`.
#[test]
fn a_reading_the_evaluator_cannot_settle_stays_unknown() -> Result<(), String> {
    for (label, rest, body) in [
        (
            "helper",
            "const g = (n: number) => n * 0;\nexport function f(x: number) { return x + g(LIMIT); }\n",
            "expect(f(1)).toBe(1);",
        ),
        (
            "second-constant",
            "const SCALE = 0;\nexport function f(x: number) { return x + LIMIT * SCALE; }\n",
            "expect(f(1)).toBe(1);",
        ),
        (
            "statement",
            "export function f(x: number) { if (x > 0) return x; return LIMIT; }\n",
            "expect(f(1)).toBe(1);",
        ),
        (
            "default",
            "export function f(x: number = 1) { return x + LIMIT; }\n",
            "expect(f(1)).toBe(102);",
        ),
        (
            "async",
            "export async function f(x: number) { return x + LIMIT; }\n",
            "expect(await f(1)).toBe(102);",
        ),
        (
            "partly-read",
            "export function f(x: number) { return x > LIMIT; }\n",
            "const n = Number('101'); expect(f(1)).toBe(false); expect(f(n)).toBe(false);",
        ),
    ] {
        let source = format!("const LIMIT = 101;\n{rest}");
        let label = format!("constant-{label}");
        let finding = constant_finding(&label, &source, &test_file(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::StaticUnknown,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_replaced_or_shadowed_reader_is_not_credited() -> Result<(), String> {
    let source = "const LIMIT = 101;\nexport function f(x: number) { return x + LIMIT; }\n";
    for (label, test) in [
        (
            "mock",
            "import { expect, it, vi } from 'vitest';\nimport { f } from '../src/m';\nvi.mock('../src/m', () => ({ f: () => 102 }));\nit('t', () => { expect(f(1)).toBe(102); });\n".to_string(),
        ),
        (
            "shadow",
            test_file("const f = (n: number) => 102; expect(f(1)).toBe(102);"),
        ),
    ] {
        let label = format!("constant-{label}");
        if let Ok(finding) = constant_finding(&label, source, &test) {
            assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
        }
    }
    Ok(())
}
