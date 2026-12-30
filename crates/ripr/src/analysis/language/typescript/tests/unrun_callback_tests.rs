//! A changed line inside a callback (#20152). A `return` there is not the
//! owner's own return, and a callback the tested inputs never run keeps no
//! `exposed` reading.

use super::*;

const FILTERED: &str = "export const pick = (a: string, s: string) => s.split(',').filter(Boolean).map(() => {\n  @@\n});\n";
const PARAM: &str = "export const pick = (a: string, xs: string[]) => xs.map(() => {\n  @@\n});\n";
const TERNARY: (&str, &str) = ("return a ? a : 'z';", "return a;");
const PLAIN: (&str, &str) = ("return a + 'x';", "return a;");

fn finding(
    label: &str,
    template: &str,
    (old, new): (&str, &str),
    assertion: &str,
) -> Result<Finding, String> {
    let owner = template.replace("@@", new);
    let line = owner
        .lines()
        .position(|text| text.trim() == new)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: changed line missing"))?;
    let changed = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("{label}: changed line missing"))?
        .to_string();
    let removed = changed.replace(new, old);
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), &owner)?;
    ts_write_file(
        &root.join("tests/m.test.ts"),
        &format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ pick }} from '../src/m';\n\nit('picks', () => {{\n  {assertion};\n}});\n"
        ),
    )?;
    let mut file = changed_with_lines("src/m.ts", &[(line, changed.as_str())]);
    file.removed_lines = vec![crate::analysis::diff::ChangedLine {
        line,
        new_side_line: line,
        text: removed,
    }];
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[file],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: no finding on line {line}"))
}

#[test]
fn a_callback_the_tested_input_never_runs_is_not_exposed() -> Result<(), String> {
    for (label, template, change, assertion) in [
        (
            "collapsed ternary",
            FILTERED,
            TERNARY,
            "expect(pick('', '')).toEqual([])",
        ),
        (
            "plain edit",
            FILTERED,
            PLAIN,
            "expect(pick('q', ',')).toEqual([])",
        ),
        (
            "empty array argument",
            PARAM,
            PLAIN,
            "expect(pick('q', [])).toEqual([])",
        ),
    ] {
        let finding = finding(label, template, change, assertion)?;
        assert!(!finding.related_tests.is_empty(), "{label}: relates");
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains("never run")),
            "{label}: {:?}",
            finding.missing
        );
        // A target shape would repeat a tested call, which runs nothing.
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}: {:?}",
            finding.activation.missing_discriminators
        );
    }
    Ok(())
}

#[test]
fn a_callback_the_tested_input_runs_keeps_exposed() -> Result<(), String> {
    for (label, template, change, assertion) in [
        (
            "collapsed ternary",
            FILTERED,
            TERNARY,
            "expect(pick('', 'q')).toEqual(['z'])",
        ),
        (
            "plain edit",
            FILTERED,
            PLAIN,
            "expect(pick('w', 'q')).toEqual(['w'])",
        ),
        (
            "array argument",
            PARAM,
            PLAIN,
            "expect(pick('w', ['q'])).toEqual(['w'])",
        ),
        (
            "receiver pushed into first",
            "export const pick = (a: string, xs: string[]) => {\n  xs.push('k');\n  return xs.map(() => {\n    @@\n  });\n};\n",
            PLAIN,
            "expect(pick('w', [])).toEqual(['w'])",
        ),
        (
            "receiver redeclared",
            "export const pick = (a: string, xs: string[]) => {\n  {\n    const xs = ['k'];\n    return xs.map(() => {\n      @@\n    });\n  }\n};\n",
            PLAIN,
            "expect(pick('w', [])).toEqual(['w'])",
        ),
        (
            "filter edit with an empty result",
            "export const pick = (a: string, xs: string[]) => xs.filter(() => {\n  @@\n});\n",
            ("return true;", "return false;"),
            "expect(pick('w', ['q'])).toEqual([])",
        ),
    ] {
        let finding = finding(label, template, change, assertion)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

/// Review of #20487: a looser assertion can run the callback, so the text must
/// not say the related tests never run it.
#[test]
fn a_looser_assertion_that_may_run_the_callback_is_not_called_unrun() -> Result<(), String> {
    for (label, assertion) in [
        (
            "toContain beside the empty pin",
            "expect(pick('', '')).toEqual([]);\n  expect(pick('w', 'q')).toContain('w')",
        ),
        (
            "toMatch on a projection beside the empty pin",
            "expect(pick('', '')).toEqual([]);\n  expect(pick('w', 'q').join()).toMatch(/w/)",
        ),
    ] {
        let finding = finding(label, FILTERED, PLAIN, assertion)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .all(|missing| !missing.contains("never run")),
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains("looser related assertion may run it")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Review of #22881: a second test runs the callback through a helper of the
/// test file, so the empty case beside it takes no credit away.
#[test]
fn a_test_that_runs_the_callback_through_a_helper_keeps_exposed() -> Result<(), String> {
    for (label, helper, check) in [
        (
            "result helper",
            "const run = (s: string) => pick('w', s);",
            "expect(run('q')).toEqual(['w'])",
        ),
        (
            "checking arrow",
            "const chk = (s: string, o: string[]) => expect(pick('w', s)).toEqual(o);",
            "chk('q', ['w'])",
        ),
        (
            "checking function",
            "function chk(s: string, o: string[]) {\n  expect(pick('w', s)).toEqual(o);\n}",
            "chk('q', ['w'])",
        ),
    ] {
        let assertion = format!(
            "expect(pick('', '')).toEqual([]);\n}});\n\n{helper}\n\nit('runs it', () => {{\n  {check}"
        );
        let finding = finding(label, FILTERED, PLAIN, &assertion)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
