//! A changed line that no assertion runs (#20873, #21125), and a returned
//! array the test overwrites before it asserts on it (#21124).
//!
//! `assert.throws(() => guard("x"), { message: "no" })` says nothing about the
//! message of a `throw` that `"x"` does not come to. Every case runs
//! `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The class ripr gives `line` of `src/m.ts` (1-based, on the side that has it).
/// `<<old||new>>` in `source` marks each edit.
fn class_of(source: &str, test: &str, line: usize) -> Result<String, String> {
    class_in_project(source, test, line, &[])
}

/// [`class_of`] in a project that also holds `others`.
fn class_in_project(
    source: &str,
    test: &str,
    line: usize,
    others: &[(&str, &str)],
) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-unrun-change-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (old, new) = (side(source, 0)?, side(source, 1)?);
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &new)?;
    write_file(root, "src/m.test.ts", test)?;
    for (path, contents) in others {
        write_file(root, path, contents)?;
    }
    let marked = |sign: char, text: &str| -> String {
        text.lines().map(|line| format!("{sign}{line}\n")).collect()
    };
    // One hunk replaces the lines between the common head and tail.
    let (before, after): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let tail = before[head..]
        .iter()
        .rev()
        .zip(after[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &before[head..before.len() - tail];
    let added = &after[head..after.len() - tail];
    let from = |count: usize| if count == 0 { head } else { head + 1 };
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{},{} +{},{} @@\n{}{}",
            from(removed.len()),
            removed.len(),
            from(added.len()),
            added.len(),
            marked('-', &removed.join("\n")),
            marked('+', &added.join("\n")),
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    let text = before
        .get(line - 1)
        .filter(|_| added.is_empty())
        .or_else(|| after.get(line - 1))
        .ok_or("no such line")?
        .trim();
    let found: Vec<&Value> = report["findings"]
        .as_array()
        .ok_or("no findings")?
        .iter()
        .filter(|finding| {
            if added.is_empty() {
                finding["base_line"] == line
                    || finding["probe"]["before"].as_str().map(str::trim) == Some(text)
            } else {
                finding["probe"]["line"] == line
            }
        })
        .collect();
    let [finding] = found.as_slice() else {
        return Err(format!("expected one finding on `{text}`: {report}"));
    };
    if !finding.to_string().contains("src/m.test.ts") {
        return Err(format!("the test is not related: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// `source` with every `<<old||new>>` read as its `at`-th part.
fn side(source: &str, at: usize) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = source;
    while let Some((before, after)) = rest.split_once("<<") {
        let (edit, after) = after.split_once(">>").ok_or("an open mark")?;
        let (old, new) = edit.split_once("||").ok_or("a mark without `||`")?;
        out.push_str(before);
        out.push_str(if at == 0 { old } else { new });
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

/// Every named case reads `expected` on its line.
fn assert_class(cases: &[(&str, String, String, usize)], expected: &str) -> Result<(), String> {
    let misses: Vec<String> = cases
        .iter()
        .filter_map(
            |(name, source, test, line)| match class_of(source, test, *line) {
                Ok(class) if class == expected => None,
                Ok(class) => Some(format!("{name}: expected {expected}, got {class}")),
                Err(error) => Some(format!("{name}: {error}")),
            },
        )
        .collect();
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// A guard on `parameter` with `above` in front of it.
fn guard(parameter: &str, above: &str, condition: &str) -> String {
    let name = parameter.split(':').next().unwrap_or_default();
    format!(
        "export function guard({parameter}) {{\n{above}  if ({condition}) {{\n    throw new Error(\"<<no||nope>>\");\n  }}\n  return {name};\n}}\n"
    )
}

fn throws(imported: &str, call: &str) -> String {
    format!(
        "import {{ test }} from \"vitest\";\nimport * as assert from \"node:assert/strict\";\nimport {{ {imported} }} from \"./m\";\ntest(\"t\", () => {{ assert.throws(() => {call}, {{ message: \"no\" }}); }});\n"
    )
}

fn expects(imported: &str, body: &str) -> String {
    format!(
        "import {{ test, expect }} from \"vitest\";\nimport {{ {imported} }} from \"./m\";\ntest(\"t\", () => {{\n  {body}\n}});\n"
    )
}

const GATE: &str = "export class Gate {\n  run(id: string) {\n    if (id === \"constructor\") {\n      throw new Error(\"<<no||nope>>\");\n    }\n    return id;\n  }\n}\n";
const IN_SWITCH: &str = "export function guard(id: string) {\n  switch (id.length) {\n    case 11:\n      if (id === \"constructor\") {\n        throw new Error(\"<<no||nope>>\");\n      }\n  }\n  return id;\n}\n";
const TWO_GUARDS: &str = "export function guard(id: string) {\n  if (id === \"constructor\") {\n    throw new Error(\"<<no||nope>>\");\n  }\n  if (id === \"b\") {\n    throw new Error(\"<<no||nope>>\");\n  }\n  return id;\n}\n";
const TEXT: &str = "id: string";
const NUMBER: &str = "n: number";
const IS_NAME: &str = "id === \"constructor\"";

#[test]
fn a_message_no_assertion_comes_to_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "switch",
                IN_SWITCH.to_string(),
                throws("guard", "guard(\"x\")"),
                5,
            ),
            (
                "non-ASCII text above",
                guard(TEXT, "  const a = \"\u{e9}\";\n", IS_NAME),
                throws("guard", "guard(\"x\")"),
                4,
            ),
            (
                "a condition that calls a method",
                guard(TEXT, "", "id.startsWith(\"zz\")"),
                throws("guard", "guard(\"constructor\")"),
                3,
            ),
            (
                "a parameter written above",
                guard(NUMBER, "  n = Math.abs(n);\n", "n < 0"),
                throws("guard", "guard(-1)"),
                4,
            ),
            (
                "a loop that returns above",
                guard(NUMBER, "  for (const x of [1]) return x;\n", "n < 0"),
                throws("guard", "guard(-1)"),
                4,
            ),
            (
                "a call inside a call",
                guard(TEXT, "", IS_NAME),
                throws("guard", "guard(guard(\"x\"))"),
                3,
            ),
            (
                "the second of two guards",
                TWO_GUARDS.to_string(),
                expects(
                    "guard",
                    "expect(() => guard(\"constructor\")).toThrow(/^no$/);",
                ),
                6,
            ),
        ],
        "reachable_unrevealed",
    )
}

/// Rows another rule already withdraws, as a weaker class. This one leaves
/// them: it does not run a method of a class.
#[test]
fn rows_another_rule_withdraws_stay_weak() -> Result<(), String> {
    assert_class(
        &[
            (
                "method",
                GATE.to_string(),
                throws("Gate", "new Gate().run(\"x\")"),
                4,
            ),
            (
                "an error the test throws",
                guard(TEXT, "", IS_NAME),
                expects(
                    "guard",
                    "expect(() => { guard(\"a\"); throw new Error(\"no\"); }).toThrow(/^no$/);",
                ),
                3,
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_message_an_assertion_comes_to_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "method",
                GATE.to_string(),
                throws("Gate", "new Gate().run(\"constructor\")"),
                4,
            ),
            (
                "switch",
                IN_SWITCH.to_string(),
                throws("guard", "guard(\"constructor\")"),
                5,
            ),
            (
                "non-ASCII text above",
                guard(TEXT, "  const a = \"\u{e9}\";\n", IS_NAME),
                throws("guard", "guard(\"constructor\")"),
                4,
            ),
            (
                "a condition that calls a method",
                guard(TEXT, "", "id.startsWith(\"con\")"),
                throws("guard", "guard(\"constructor\")"),
                3,
            ),
            (
                "the first of two guards",
                TWO_GUARDS.to_string(),
                expects(
                    "guard",
                    "expect(() => guard(\"constructor\")).toThrow(/^no$/);",
                ),
                3,
            ),
        ],
        "exposed",
    )
}

/// `f` with `cut` deleted, and a test of one call.
fn deleted(before: &str, cut: &str, after: &str, call: &str, value: &str) -> (String, String) {
    (
        format!("export function f(a: number) {{\n{before}<<{cut}||>>{after}}}\n"),
        expects("f", &format!("expect({call}).toBe({value});")),
    )
}

#[test]
fn a_deleted_body_no_assertion_ran_earns_no_exact_credit() -> Result<(), String> {
    let guard = "  if (a < 0) {\n    return 0;\n  }\n";
    let clause = "    case 2:\n      return \"y\";\n";
    let switch = "  switch (a) {\n    case 1:\n      return \"x\";\n";
    let (unentered, four) = deleted("", guard, "  return a;\n", "f(4)", "4");
    let (entered, minus) = deleted("", guard, "  return a;\n", "f(-4)", "0");
    let (unselected, one) = deleted(switch, clause, "  }\n  return \"z\";\n", "f(1)", "\"x\"");
    let (selected, two) = deleted(switch, clause, "  }\n  return \"z\";\n", "f(2)", "\"y\"");
    assert_class(
        &[("guard", unentered, four, 3), ("case", unselected, one, 6)],
        "reachable_unrevealed",
    )?;
    assert_class(
        &[("guard", entered, minus, 3), ("case", selected, two, 6)],
        "exposed",
    )
}

const COUNTER: &str = "export function counter(initial: number, max: number | null = null, min: number | null = null) {\n  let init = initial;\n  if (typeof min === 'number') {\n    init = <<Math.max||Math.min>>(init, min);\n  }\n  return init;\n}\n";
const SKIP: &str = "export function skipValidation(\n  isBlurEvent: boolean,\n  isTouched: boolean,\n  isSubmitted: boolean,\n  reValidateMode: { isOnChange?: boolean; isOnBlur?: boolean },\n  mode: { isOnBlur?: boolean },\n) {\n  if (mode.isOnBlur) {\n    return <<!isBlurEvent||isBlurEvent>>;\n  }\n  return true;\n}\n";

/// Both versions agree on the tested call, and no nearby call separates them:
/// the branch with the edit is one the test never enters.
#[test]
fn a_branch_no_assertion_enters_earns_no_exact_credit() -> Result<(), String> {
    let counter =
        |call: &str, value: &str| expects("counter", &format!("expect({call}).toBe({value});"));
    let skip = |modes: &str| {
        expects(
            "skipValidation",
            &format!("expect(skipValidation(false, false, false, {modes})).toBe(true);"),
        )
    };
    assert_class(
        &[
            (
                "counter",
                COUNTER.to_string(),
                counter("counter(5)", "5"),
                4,
            ),
            (
                "skipValidation",
                SKIP.to_string(),
                skip("{ isOnChange: false, isOnBlur: false }, {}"),
                9,
            ),
        ],
        "reachable_unrevealed",
    )?;
    assert_class(
        &[
            (
                "counter",
                COUNTER.to_string(),
                counter("counter(5, null, 10)", "10"),
                4,
            ),
            (
                "skipValidation",
                SKIP.to_string(),
                expects(
                    "skipValidation",
                    "expect(skipValidation(false, false, false, {}, { isOnBlur: true })).toBe(true);",
                ),
                9,
            ),
        ],
        "exposed",
    )
}

/// `guard` with its fall-through edited into a `TypeError`: only `guard("c")`
/// stays out of it.
const THROWS_PAST_C: &str = "export function guard(id: string) {\n  if (id === \"c\") {\n    return id;\n  }\n  <<return id;||return (null as any).x;>>\n}\n";
const PLAIN_F: &str = "export function f(a: number) {\n  let n = 0;\n  if (a > 0) n = 1;\n  else\n<<    n = 2;\n||>>  return n;\n}\n";

fn guard_tests(body: &str) -> String {
    format!(
        "import {{ beforeEach, it, expect }} from \"vitest\";\nimport {{ guard }} from \"./m\";\n{body}\n"
    )
}

/// A call whose result nothing reads still runs, and fails its test when the
/// edit makes it throw.
#[test]
fn a_call_the_reading_does_not_run_keeps_the_credit() -> Result<(), String> {
    let beside = "it(\"b\", () => { expect(guard(\"c\")).toBe(\"c\"); });";
    let case = |name, source: String, extra: &str| {
        let test = guard_tests(&format!("{beside}\n{extra}"));
        (name, source, test, 5)
    };
    let plain = THROWS_PAST_C.to_string();
    assert_class(
        &[
            case("a hook", plain.clone(), "beforeEach(() => guard(\"b\"));"),
            case(
                "an unread const",
                plain.clone(),
                "it(\"n\", () => { const r = guard(\"b\"); expect(guard(\"c\")).toBe(\"c\"); });",
            ),
            case("a module const", plain.clone(), "const r = guard(\"b\");"),
            case(
                "a statement",
                plain.clone(),
                "it(\"n\", () => { guard(\"b\"); expect(guard(\"c\")).toBe(\"c\"); });",
            ),
            case(
                "a const of the owner's file",
                format!("{plain}export const c = guard(\"b\");\n"),
                "",
            ),
        ],
        "exposed",
    )
}

/// The body of a brace-less `else` leaves its place to the `return`.
#[test]
fn a_brace_less_body_that_goes_keeps_the_credit() -> Result<(), String> {
    assert_class(
        &[(
            "else",
            PLAIN_F.to_string(),
            expects("f", "expect(f(1)).toBe(1);"),
            5,
        )],
        "exposed",
    )
}

/// A header or parameter line runs without a statement of its own. Other rules
/// give these their class.
#[test]
fn a_header_line_is_not_a_line_that_never_runs() -> Result<(), String> {
    let call = expects("diff", "expect(diff(5, 2)).toBe(3);");
    assert_class(
        &[
            (
                "declaration",
                "export function diff(<<a: number, b: number||b: number, a: number>>) {\n  return a - b;\n}\n".to_string(),
                call.clone(),
                1,
            ),
            (
                "arrow",
                "export const diff = (<<a: number, b: number||b: number, a: number>>) => {\n  return a - b;\n};\n".to_string(),
                call,
                1,
            ),
            (
                "destructured key",
                "export function diff(\n  <<{ a }||{ b: a }>>: any,\n) {\n  return a;\n}\n".to_string(),
                expects("diff", "expect(diff({ a: 1, b: 2 })).toBe(1);"),
                2,
            ),
        ],
        "weakly_exposed",
    )
}

/// The change throws for every input but `"c"`, which is all the test passes.
const KEYED: &str = "export function guard(id: string) {\n  const key = id.toLowerCase();\n  if (key === \"c\") {\n    return id;\n  }\n  <<return id;||return (null as any).x;>>\n}\n";
const KEYED_IMPORTS: &str = "import { expect, it } from 'vitest';\nimport { guard } from './m';\n";
const KEYED_TEST: &str = "it('c', () => { expect(guard('c')).toBe('c'); });\n";

/// Each named project, as its test file and further files, reads `expected`.
fn assert_projects(
    projects: &[(&str, String, &[(&str, &str)])],
    expected: &str,
) -> Result<(), String> {
    let misses: Vec<String> = projects
        .iter()
        .filter_map(
            |(name, test, others)| match class_in_project(KEYED, test, 6, others) {
                Ok(class) if class == expected => None,
                Ok(class) => Some(format!("{name}: expected {expected}, got {class}")),
                Err(error) => Some(format!("{name}: {error}")),
            },
        )
        .collect();
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

#[test]
fn a_call_made_while_another_module_loads_keeps_the_credit() -> Result<(), String> {
    let loads = format!("{KEYED_IMPORTS}import {{ other }} from './n';\n{KEYED_TEST}");
    assert_projects(
        &[
            (
                "a const another module exports",
                loads.clone(),
                &[(
                    "src/n.ts",
                    "import { guard } from './m';\nexport const c = guard('b');\nexport const other = 1;\n",
                )],
            ),
            (
                "a member in brackets of the whole module",
                loads.clone(),
                &[(
                    "src/n.ts",
                    "import * as m from './m';\nexport const c = m['guard']('b');\nexport const other = 1;\n",
                )],
            ),
            (
                "a member worked out from text",
                loads.clone(),
                &[(
                    "src/n.ts",
                    "import * as m from './m';\nexport const c = (m as any)['gu' + 'ard']('b');\nexport const other = 1;\n",
                )],
            ),
            (
                "through a re-export",
                loads,
                &[
                    ("src/index.ts", "export { guard } from './m';\n"),
                    (
                        "src/n.ts",
                        "import { guard } from './index';\nexport const c = guard('b');\nexport const other = 1;\n",
                    ),
                ],
            ),
        ],
        "exposed",
    )
}

#[test]
fn a_call_in_a_runner_setup_file_keeps_the_credit() -> Result<(), String> {
    let test = format!("{KEYED_IMPORTS}{KEYED_TEST}");
    assert_projects(
        &[
            (
                "setupFiles",
                test.clone(),
                &[
                    (
                        "vitest.config.ts",
                        "export default { test: { setupFiles: ['./setup.ts'] } };\n",
                    ),
                    (
                        "setup.ts",
                        "import { beforeEach } from 'vitest';\nimport { guard } from './src/m';\nbeforeEach(() => guard('b'));\n",
                    ),
                ],
            ),
            (
                "globalSetup",
                test,
                &[
                    (
                        "vitest.config.ts",
                        "export default { test: { globalSetup: ['./global.ts'] } };\n",
                    ),
                    (
                        "global.ts",
                        "import { guard } from './src/m';\nexport default function setup() { guard('b'); }\n",
                    ),
                ],
            ),
        ],
        "exposed",
    )
}

#[test]
fn an_owner_loaded_as_the_test_runs_keeps_the_credit() -> Result<(), String> {
    let with =
        |body: &str| format!("{KEYED_IMPORTS}{KEYED_TEST}it('n', async () => {{ {body} }});\n");
    assert_projects(
        &[
            (
                "import() with a member in brackets",
                with("(await import('./m'))['guard']('b');"),
                &[],
            ),
            (
                "import() held first",
                with("const m = await import('./m'); m['guard']('b');"),
                &[],
            ),
            ("require", with("require('./m')['guard']('b');"), &[]),
        ],
        "exposed",
    )
}

#[test]
fn a_call_on_the_line_of_an_import_keeps_the_credit() -> Result<(), String> {
    let on_import =
        |import: &str| format!("import {{ expect, it }} from 'vitest';\n{import}\n{KEYED_TEST}");
    assert_projects(
        &[
            (
                "after a semicolon and a space",
                on_import("import { guard } from './m'; guard('b');"),
                &[],
            ),
            (
                "right after the semicolon",
                on_import("import {guard} from './m';guard('b');"),
                &[],
            ),
        ],
        "exposed",
    )
}

#[test]
fn a_module_that_only_passes_the_owner_on_does_not_keep_the_credit() -> Result<(), String> {
    let test = format!("{KEYED_IMPORTS}{KEYED_TEST}");
    assert_projects(
        &[
            (
                "export from",
                test.clone(),
                &[("src/index.ts", "export { guard } from './m';\n")],
            ),
            (
                "import then export",
                test.clone(),
                &[(
                    "src/index.ts",
                    "import { guard } from './m';\nexport { guard };\nexport * from './m';\n",
                )],
            ),
            (
                "a type import",
                test,
                &[(
                    "src/t.ts",
                    "import type { guard } from './m';\nexport type T = number;\n",
                )],
            ),
        ],
        "reachable_unrevealed",
    )
}

const BUILD: &str = "export function build(a: string) {\n  const result: string[] = [];\n  result.push(<<a||a + \"!\">>);\n  return result;\n}\n";

fn rewritten(rewrite: &str) -> (&str, String, String, usize) {
    let test =
        format!("const got = build(\"x\");\n  {rewrite}\n  expect(got).toStrictEqual([\"x\"]);");
    (rewrite, BUILD.to_string(), expects("build", &test), 3)
}

#[test]
fn a_result_the_test_overwrites_is_no_side_channel() -> Result<(), String> {
    assert_class(
        &[
            rewritten("got[0] = \"x\";"),
            rewritten("got.length = 0; got.push(\"x\");"),
            rewritten("got.splice(0, 1, \"x\");"),
            rewritten("Object.assign(got, [\"x\"]);"),
            rewritten("const fix = (x: string[]) => { x[0] = \"x\"; }; fix(got);"),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_result_that_takes_in_the_effect_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[(
            "the log is copied into the result",
            "export const log: string[] = [];\nexport function build(a: string): string[] {\n  log.push(<<a||a + \"!\">>);\n  return [];\n}\n".to_string(),
            expects(
                "build, log",
                "const got = build(\"x\");\n  got.push(...log);\n  expect(got).toStrictEqual([\"x\"]);",
            ),
            3,
        )],
        "exposed",
    )
}
