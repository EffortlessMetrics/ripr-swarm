//! A guard inside an arrow method of the object the owner returns (#21649).
//! When every call of that method leaves the guard untaken, the guarded line
//! never runs and keeps no `exposed` reading. Each control below is a way the
//! line can still run, or a piece the reader cannot account for.

use super::*;

const CHANGED: &str = "        return { matched: true };";
const IMPORTS: &str = "import { it, expect } from 'vitest';\nimport { setOf } from '../src/m';\n";

fn owner(header: &str, guard: &str, siblings: &str) -> String {
    format!(
        "export function setOf({header}) {{\n  return {{\n    match: (value: Set<number>) => {{\n      if ({guard}) {{\n{CHANGED}\n      }}\n      return {{ matched: false }};\n    }},\n{siblings}  }};\n}}\n"
    )
}

fn plain_owner() -> String {
    owner("", "value.size === 0", "")
}

fn one_test(body: &str) -> String {
    format!("{IMPORTS}\nit('d', () => {{\n{body}}});\n")
}

fn changed_line(line: usize, text: &str) -> crate::analysis::diff::ChangedLine {
    crate::analysis::diff::ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: line,
    }
}

fn finding(label: &str, source: &str, test: &str) -> Result<Finding, String> {
    let line = source
        .lines()
        .position(|text| text == CHANGED)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: changed line missing"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), source)?;
    ts_write_file(&root.join("tests/m.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/m.ts"),
            added_lines: vec![changed_line(line, CHANGED)],
            removed_lines: vec![changed_line(line, "        return { matched: false };")],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: no finding on line {line}"))
}

const MISS: &str = "  expect(setOf().match(new Set([1]))).toEqual({ matched: false });\n";

#[test]
fn a_method_guard_no_call_enters_is_not_exposed() -> Result<(), String> {
    for (label, body) in [
        ("chain", MISS.to_string()),
        (
            "const-instance",
            "  const o = setOf();\n  expect(o.match(new Set([1, 2]))).toEqual({ matched: false });\n"
                .to_string(),
        ),
        (
            "instance-per-test",
            "  const o = setOf();\n  expect(o.match(new Set([1]))).toEqual({ matched: false });\n});\nit('e', () => {\n  const o = setOf();\n  expect(o.match(new Set(['a', 'b']))).toEqual({ matched: false });\n"
                .to_string(),
        ),
    ] {
        let finding = finding(label, &plain_owner(), &one_test(&body))?;
        assert!(!finding.related_tests.is_empty(), "{label}: relates");
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| missing.contains("sits inside `value.size === 0`")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_call_that_can_run_the_guarded_line_keeps_exposed() -> Result<(), String> {
    for (label, body) in [
        (
            "enters",
            "  expect(setOf().match(new Set())).toEqual({ matched: true });\n",
        ),
        (
            "one-of-two-enters",
            "  expect(setOf().match(new Set([1]))).toEqual({ matched: false });\n  expect(setOf().match(new Set([]))).toEqual({ matched: true });\n",
        ),
        (
            "computed",
            "  const input = new Set<number>();\n  expect(setOf().match(input)).toEqual({ matched: true });\n",
        ),
        (
            "computed-element",
            "  const n = 1;\n  expect(setOf().match(new Set([n]))).toEqual({ matched: false });\n",
        ),
        (
            "instance-passed-on",
            "  const o = setOf();\n  expect(o.match(new Set([1]))).toEqual({ matched: false });\n  JSON.stringify(o);\n",
        ),
        (
            "method-passed-on",
            "  const o = setOf();\n  expect(o.match(new Set([1]))).toEqual({ matched: false });\n  [new Set<number>()].map(o.match);\n",
        ),
        (
            "method-call-through-call",
            "  const o = setOf();\n  o.match.call(null, new Set());\n  expect(o.match(new Set([1]))).toEqual({ matched: false });\n",
        ),
        (
            "factory-aliased",
            "  const make = setOf;\n  make().match(new Set());\n  expect(setOf().match(new Set([1]))).toEqual({ matched: false });\n",
        ),
        (
            "set-shadowed",
            "  class Set { size = 0; constructor(_: number[]) {} }\n  expect(setOf().match(new Set([1]))).toEqual({ matched: true });\n",
        ),
    ] {
        let finding = finding(label, &plain_owner(), &one_test(body))?;
        assert!(
            !finding
                .missing
                .iter()
                .any(|missing| missing.contains("sits inside")),
            "{label}: {:?}",
            finding.missing
        );
        // A call on a `const` instance reads `weakly_exposed` on the ladder
        // alone (the assertion's receiver is not the owner call), so only the
        // chained forms pin the class.
        if !body.contains("const o =") {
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
fn an_owner_that_can_reach_the_method_itself_keeps_exposed() -> Result<(), String> {
    for (label, source) in [
        (
            "sibling-uses-this",
            owner(
                "",
                "value.size === 0",
                "    run() {\n      return this.match(new Set());\n    },\n",
            ),
        ),
        (
            "module-calls-owner",
            format!("{}setOf().match(new Set());\n", plain_owner()),
        ),
        (
            "closure-guard",
            owner("strict?: boolean", "strict || value.size === 0", ""),
        ),
        ("condition-calls", owner("", "value.add(1).size === 1", "")),
    ] {
        let finding = finding(label, &source, &one_test(MISS))?;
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
fn a_test_file_the_reader_cannot_account_for_keeps_exposed() -> Result<(), String> {
    for (label, test) in [
        (
            "helper-import",
            format!(
                "{IMPORTS}import {{ drain }} from './helper';\n\nit('d', () => {{\n  drain();\n{MISS}}});\n"
            ),
        ),
        (
            "mocked",
            format!(
                "{IMPORTS}import {{ vi }} from 'vitest';\nvi.useFakeTimers();\n\nit('d', () => {{\n{MISS}}});\n"
            ),
        ),
        (
            "hook-enters",
            format!(
                "{IMPORTS}import {{ afterEach }} from 'vitest';\nafterEach(() => {{\n  setOf().match(new Set());\n}});\n\nit('d', () => {{\n{MISS}}});\n"
            ),
        ),
    ] {
        let finding = finding(label, &plain_owner(), &test)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}
