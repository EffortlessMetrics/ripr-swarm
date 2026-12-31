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
    finding_beside(label, source, test, &[])
}

/// [`finding`] in a workspace that also holds `others` (path, text).
fn finding_beside(
    label: &str,
    source: &str,
    test: &str,
    others: &[(&str, &str)],
) -> Result<Finding, String> {
    finding_configured(label, source, test, others, &[])
}

/// [`finding_beside`] with declared `handwritten_files`.
fn finding_configured(
    label: &str,
    source: &str,
    test: &str,
    others: &[(&str, &str)],
    handwritten: &[&str],
) -> Result<Finding, String> {
    let line = source
        .lines()
        .position(|text| text == CHANGED)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: changed line missing"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/m.ts"), source)?;
    ts_write_file(&root.join("tests/m.test.ts"), test)?;
    for (path, text) in others {
        ts_write_file(&root.join(path), text)?;
    }
    let config = crate::config::TypescriptLanguageConfig {
        handwritten_files: handwritten.iter().map(|path| path.to_string()).collect(),
        ..Default::default()
    };
    let result = TypeScriptAdapter::analyze_diff_with_handwritten_env(
        &ts_analysis_options(root.clone()),
        &[ChangedFile {
            path: PathBuf::from("src/m.ts"),
            added_lines: vec![changed_line(line, CHANGED)],
            removed_lines: vec![changed_line(line, "        return { matched: false };")],
        }],
        &config,
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: no finding on line {line}"))
}

const MISS: &str = "  expect(setOf().match(new Set([1]))).toEqual({ matched: false });\n";

fn assert_withdrawn(label: &str, finding: &Finding, guard: &str) {
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed, "{label}");
    assert!(
        finding
            .missing
            .iter()
            .any(|missing| missing.contains(&format!("sits inside `{guard}`"))),
        "{label}: {:?}",
        finding.missing
    );
}

fn assert_kept(label: &str, finding: &Finding) {
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{label}: {:?}",
        finding.missing
    );
}

/// This rule steps back. No test here enters the guard, so the finding may
/// still say that the tests pass on both versions, which is true.
fn assert_left_to_others(label: &str, finding: &Finding) {
    let says = |text: &str| finding.missing.iter().any(|missing| missing.contains(text));
    assert!(
        !says("sits inside")
            && (finding.class == ExposureClass::Exposed || says("passes on both versions")),
        "{label}: {:?} {:?}",
        finding.class,
        finding.missing
    );
}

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
        assert_withdrawn(label, &finding, "value.size === 0");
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
            if body.contains("matched: true") {
                assert_kept(label, &finding);
            } else {
                assert_left_to_others(label, &finding);
            }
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
        assert_left_to_others(label, &finding);
    }
    Ok(())
}

#[test]
fn an_else_arm_and_a_set_with_duplicates_are_judged_by_value() -> Result<(), String> {
    let else_arm = format!(
        "export function setOf() {{\n  return {{\n    match: (value: Set<number>) => {{\n      if (value.size === 0) {{\n        return {{ matched: false }};\n      }} else {{\n{CHANGED}\n      }}\n    }},\n  }};\n}}\n"
    );
    let call = |argument: &str| {
        one_test(&format!(
            "  expect(setOf().match({argument})).toEqual({{ matched: true }});\n"
        ))
    };
    let finding_for =
        |label: &str, source: &str, argument: &str| finding(label, source, &call(argument));
    assert_withdrawn(
        "else-not-taken",
        &finding_for("else-not-taken", &else_arm, "new Set()")?,
        "!(value.size === 0)",
    );
    assert_kept(
        "else-taken",
        &finding_for("else-taken", &else_arm, "new Set([1])")?,
    );
    let pair = owner("", "value.size === 2", "");
    for (label, argument) in [
        ("duplicates", "new Set([1, 1])"),
        ("type-argument", "new Set<number>()"),
        ("type-argument-elements", "new Set<number | string>([1])"),
    ] {
        assert_withdrawn(
            label,
            &finding_for(label, &pair, argument)?,
            "value.size === 2",
        );
    }
    assert_kept(
        "two-distinct",
        &finding_for("two-distinct", &pair, "new Set<number>([1, 2])")?,
    );
    Ok(())
}

/// `new Set(..).size` is read only for a condition this rule marked after its
/// shadow check, so no other rule's verdict moves.
#[test]
fn a_new_set_size_is_read_only_for_a_marked_condition() {
    use super::super::guard_entry_guard::{CallInputs, GuardCondition, call_excludes_arm};
    let source = "function f(value) {\n}";
    let params = ["value".to_string()];
    let arguments = ["new Set([1])".to_string()];
    let inputs = CallInputs {
        owner_source: source,
        params: &params,
        defaults: &[false],
        options: &[],
        arguments: &arguments,
        test_file: Path::new("tests/m.test.ts"),
    };
    let body = "function f(value) {".len();
    let plain = GuardCondition::entry("value.size === 0".to_string(), true, body);
    let marked = plain.clone().counting_new_sets();
    assert!(!call_excludes_arm(&inputs, &[plain]));
    assert!(call_excludes_arm(&inputs, &[marked]));
}

#[test]
fn a_parameter_the_reader_does_not_bind_keeps_exposed() -> Result<(), String> {
    for (label, parameter, guard) in [
        (
            "default",
            "value: Set<number> = new Set()",
            "value.size === 0",
        ),
        ("destructured", "{ size }: Set<number>", "size === 0"),
    ] {
        let source = owner("", guard, "").replace("value: Set<number>", parameter);
        assert_left_to_others(label, &finding(label, &source, &one_test(MISS))?);
    }
    Ok(())
}

#[test]
fn a_receiver_that_is_not_a_call_on_the_literal_keeps_exposed() -> Result<(), String> {
    for (label, extra) in [
        ("owner-call", "  setOf.call(null).match(new Set());\n"),
        ("owner-apply", "  setOf.apply(null, []).match(new Set());\n"),
        ("owner-bind", "  setOf.bind(null)().match(new Set());\n"),
        (
            "value-of-instance",
            "  const o = setOf();\n  o.valueOf().match(new Set());\n",
        ),
        (
            "value-of-factory",
            "  setOf().valueOf().match(new Set());\n",
        ),
        (
            "call-on-a-result",
            "  setOf().match(new Set([1])).valueOf();\n",
        ),
    ] {
        let test = one_test(&format!("{extra}{MISS}"));
        assert_kept(label, &finding(label, &plain_owner(), &test)?);
    }
    Ok(())
}

#[test]
fn a_call_on_another_object_or_a_read_of_a_result_is_not_a_caller() -> Result<(), String> {
    for (label, extra) in [
        (
            "same-method-elsewhere",
            "  const other = { match: (_: Set<number>) => 1 };\n  other.match(new Set());\n",
        ),
        (
            "result-property",
            "  expect(setOf().match(new Set([1])).matched).toBe(false);\n",
        ),
    ] {
        let test = one_test(&format!("{extra}{MISS}"));
        assert_withdrawn(
            label,
            &finding(label, &plain_owner(), &test)?,
            "value.size === 0",
        );
    }
    Ok(())
}

#[test]
fn a_caller_in_another_file_keeps_exposed() -> Result<(), String> {
    let test = one_test(MISS);
    assert_kept(
        "second-test-file",
        &finding_beside(
            "second-test-file",
            &plain_owner(),
            &test,
            &[(
                "tests/n.test.ts",
                &one_test("  expect(setOf().match(new Set())).toEqual({ matched: true });\n"),
            )],
        )?,
    );
    for (label, path, text) in [
        (
            "helper",
            "tests/helper.ts",
            "import { setOf } from '../src/m';\nexport const drain = () => setOf().match(new Set());\n",
        ),
        (
            "renaming-barrel",
            "src/index.ts",
            "export { setOf as make } from './m';\n",
        ),
        ("star-barrel", "src/index.ts", "export * from './m';\n"),
        (
            "namespace-user",
            "src/use.ts",
            "import * as m from './m';\nexport const all = Object.values(m);\n",
        ),
    ] {
        let finding = finding_beside(label, &plain_owner(), &test, &[(path, text)])?;
        assert_left_to_others(label, &finding);
    }
    assert_withdrawn(
        "unrelated-module",
        &finding_beside(
            "unrelated-module",
            &plain_owner(),
            &test,
            &[(
                "src/other.ts",
                "import { join } from 'node:path';\nexport const at = join('a', 'b');\n",
            )],
        )?,
        "value.size === 0",
    );
    Ok(())
}

const ENTER: &str = "import { setOf } from '../src/m';\nsetOf().match(new Set());\n";

#[test]
fn a_component_in_the_workspace_keeps_exposed() -> Result<(), String> {
    let component =
        "<script>\nimport { setOf } from './m';\nsetOf().match(new Set());\n</script>\n";
    for path in ["src/C.vue", "src/C.svelte", "src/C.astro"] {
        let others = [(path, component)];
        let finding = finding_beside("component", &plain_owner(), &one_test(MISS), &others)?;
        assert_left_to_others(path, &finding);
    }
    Ok(())
}

#[test]
fn a_pattern_load_alone_keeps_exposed() -> Result<(), String> {
    for (label, path, text) in [
        (
            "glob",
            "src/all.ts",
            "export const all = import.meta.glob('./*.ts', { eager: true });\n",
        ),
        (
            "context",
            "src/all.js",
            "export const all = require.context('.', false, /ts$/);\n",
        ),
    ] {
        let others = [(path, text)];
        let finding = finding_beside(label, &plain_owner(), &one_test(MISS), &others)?;
        assert_left_to_others(label, &finding);
    }
    let test = one_test(&format!(
        "  const all = import.meta.glob('../src/*.ts', {{ eager: true }});\n{MISS}"
    ));
    assert_left_to_others(
        "glob-in-test",
        &finding("glob-in-test", &plain_owner(), &test)?,
    );
    Ok(())
}

#[test]
fn a_declared_handwritten_caller_in_a_pruned_directory_keeps_exposed() -> Result<(), String> {
    let others = [("dist/use.ts", ENTER)];
    let test = one_test(MISS);
    assert_left_to_others(
        "declared",
        &finding_configured("declared", &plain_owner(), &test, &others, &["dist/use.ts"])?,
    );
    // Undeclared, `dist/` is build output and no caller.
    assert_withdrawn(
        "undeclared",
        &finding_beside("undeclared", &plain_owner(), &test, &others)?,
        "value.size === 0",
    );
    Ok(())
}

#[test]
fn a_test_file_that_exports_keeps_exposed() -> Result<(), String> {
    for (label, export) in [
        ("instance", "export const o = setOf();\n"),
        ("function", "export const make = () => setOf();\n"),
    ] {
        let test = format!("{}{export}", one_test(MISS));
        let others = [(
            "tests/n.test.ts",
            "import { o } from './m.test';\no.match(new Set());\n",
        )];
        let finding = finding_beside(label, &plain_owner(), &test, &others)?;
        assert_left_to_others(label, &finding);
    }
    Ok(())
}

#[test]
fn a_bare_default_import_beside_a_default_owner_keeps_exposed() -> Result<(), String> {
    let default_owner = plain_owner().replace("export function", "export default function");
    let test = format!(
        "import {{ it, expect }} from 'vitest';\nimport make from '../src/m';\n\nit('d', () => {{\n{}}});\n",
        MISS.replace("setOf()", "make()")
    );
    for (label, text) in [
        (
            "package",
            "import make from 'pkg';\nmake().match(new Set());\n",
        ),
        (
            "imports",
            "import make from '#lib';\nmake().match(new Set());\n",
        ),
        ("namespace", "import * as p from 'pkg';\np.default();\n"),
        (
            "named-default",
            "import {{ default as make }} from 'pkg';\nmake();\n",
        ),
        ("re-export", "export {{ default as make }} from 'pkg';\n"),
        ("require", "const make = require('pkg');\n"),
        ("dynamic", "export const load = () => import('pkg');\n"),
    ] {
        let text = text.replace("{{", "{").replace("}}", "}");
        let others = [("src/use.ts", text.as_str())];
        let finding = finding_beside(label, &default_owner, &test, &others)?;
        assert_left_to_others(label, &finding);
    }
    let harmless = "import { join } from 'pkg';\nimport fs from 'node:fs';\nimport type T from 'pkg';\nexport const at = join('a');\n";
    let others = [("src/use.ts", harmless)];
    assert_withdrawn(
        "no-bare-default",
        &finding_beside("no-bare-default", &default_owner, &test, &others)?,
        "value.size === 0",
    );
    // A named export is reached only by its name, so a third-party default
    // import says nothing about it.
    let others = [("src/use.ts", "import React from 'react';\n")];
    assert_withdrawn(
        "named-owner",
        &finding_beside("named-owner", &plain_owner(), &one_test(MISS), &others)?,
        "value.size === 0",
    );
    Ok(())
}

#[test]
fn a_default_imported_owner_is_read_under_its_local_name() -> Result<(), String> {
    let source = plain_owner().replace("export function", "export default function");
    for (label, argument, withdrawn) in [
        ("default-miss", "new Set([1])", true),
        ("default-enters", "new Set()", false),
    ] {
        let test = format!(
            "import {{ it, expect }} from 'vitest';\nimport make from '../src/m';\n\nit('d', () => {{\n  expect(make().match({argument})).toEqual({{ matched: false }});\n}});\n"
        );
        let finding = finding(label, &source, &test)?;
        if withdrawn {
            assert_withdrawn(label, &finding, "value.size === 0");
        } else {
            assert_kept(label, &finding);
        }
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
        assert_left_to_others(label, &finding);
    }
    Ok(())
}

#[test]
fn a_module_that_loads_itself_keeps_exposed() -> Result<(), String> {
    let inside = owner(
        "",
        "value.size === 0",
        "    run: async (name: string) => (await import('./m'))[name]().match(new Set()),\n",
    );
    let outside = format!(
        "{}export const run = async (name: string) => (await import('./m'))[name]();\n",
        plain_owner()
    );
    for (label, source) in [("self-load-inside", inside), ("self-load-outside", outside)] {
        assert_left_to_others(label, &finding(label, &source, &one_test(MISS))?);
    }
    Ok(())
}

#[test]
fn an_owner_module_that_binds_a_trusted_global_keeps_exposed() -> Result<(), String> {
    let test = one_test("  expect(setOf(1).match(1)).toEqual({ matched: false });\n");
    let control = one_test("  expect(setOf().match('a')).toEqual({ matched: false });\n");
    let guarded = |header: &str| owner(header, "value === undefined", "");
    assert_kept(
        "undefined-parameter",
        &finding("undefined-parameter", &guarded("undefined: any"), &test)?,
    );
    assert_withdrawn(
        "undefined-global",
        &finding("undefined-global", &guarded(""), &control)?,
        "value === undefined",
    );
    let module_binding = format!("const undefined = 'a';\n{}", guarded(""));
    assert_kept(
        "undefined-binding",
        &finding("undefined-binding", &module_binding, &control)?,
    );
    Ok(())
}

#[test]
fn a_changed_built_in_keeps_exposed_and_a_plain_use_does_not() -> Result<(), String> {
    for (label, line) in [
        (
            "assigned",
            "Set.prototype.add = function () { return this; };",
        ),
        ("deleted", "delete (Set.prototype as any).add;"),
        (
            "defined",
            "Object.defineProperty(Set.prototype, 'add', { value: () => undefined });",
        ),
        (
            "copied-over",
            "Object.assign(Set.prototype, { add: () => undefined });",
        ),
        ("is-array", "Array.isArray = (() => false) as any;"),
        (
            "aliased",
            "const S = Set;\nS.prototype.add = () => undefined as any;",
        ),
        (
            "through-an-instance",
            "Object.getPrototypeOf(new Set()).add = () => undefined;",
        ),
    ] {
        let test = one_test(MISS).replace("\nit('d'", &format!("\n{line}\nit('d'"));
        assert!(test.contains(line), "{label}");
        assert_kept(label, &finding(label, &plain_owner(), &test)?);
    }
    let plain = one_test(&format!(
        "  const other: Set<number> = new Set([2]);\n  const plain = other instanceof Set && Array.isArray([]);\n{MISS}"
    ));
    assert_withdrawn(
        "plain-use",
        &finding("plain-use", &plain_owner(), &plain)?,
        "value.size === 0",
    );
    Ok(())
}

#[test]
fn a_large_set_is_counted_by_value() {
    use super::super::guard_entry_guard::{CallInputs, GuardCondition, call_excludes_arm};
    let numbers: Vec<String> = (0..20_000).map(|n| n.to_string()).collect();
    let numbers = numbers.join(", ");
    let params = ["value".to_string()];
    for (elements, size) in [
        (format!("{numbers}, {numbers}"), "20000"),
        ("1, '1', 0, -0".to_string(), "3"),
    ] {
        let arguments = [format!("new Set([{elements}])")];
        let inputs = CallInputs {
            owner_source: "function f(value) {\n}",
            params: &params,
            defaults: &[false],
            options: &[],
            arguments: &arguments,
            test_file: Path::new("tests/m.test.ts"),
        };
        let guard = |want| {
            let text = format!("value.size === {size}");
            GuardCondition::entry(text, want, "function f(value) {".len()).counting_new_sets()
        };
        assert!(!call_excludes_arm(&inputs, &[guard(true)]), "{size}");
        assert!(call_excludes_arm(&inputs, &[guard(false)]), "{size}");
    }
}
