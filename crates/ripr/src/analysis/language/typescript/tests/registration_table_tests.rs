//! RIPR-SPEC-0243 rule 21b (#18939): a registration loop reads a literal
//! table through its rows.
//!
//! unjs/pathe's `test/node-glob.spec.ts` iterates `Object.entries(globs)`
//! over a literal object of row arrays, loops again over each `cases` array
//! and registers `it(...)` in the `else` arm of `if (todo)`. Each step is
//! decided from the literal. The controls are the shapes where the literal
//! no longer says what runs: a table the file changes, a loop that can skip
//! its registration, a row flag no row sets the needed way.

use super::*;
use crate::analysis::language::typescript::registration_tables::{
    Enumeration, TableUses, TableValue, iterated, may_exit_early, table_value, truthiness,
};

const OWNER: &str =
    "export function withBase(input: string, base: string): string {\n  return base + input;\n}\n";
const CHANGED: (usize, &str) = (2, "  return base + input;");
const HEAD: &str =
    "import { describe, it, expect } from 'vitest';\nimport { withBase } from '../src/url';\n";
/// One registration whose `toBe` pins the owner's result for the row.
const REGISTRATION: &str = "it(`joins ${a}`, () => {\n    expect(withBase(a, '/')).toBe(b);\n  });";

fn source(body: &str) -> String {
    format!("{HEAD}{}", body.replace("REGISTRATION", REGISTRATION))
}

fn finding(label: &str, body: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/url.ts"), OWNER)?;
    ts_write_file(&root.join("test/url.test.ts"), &source(body))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/url.ts", &[CHANGED])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{label}: expected a finding for `withBase`"))
}

/// `(registered without a guard, keeps its assertion)` for the one looped
/// registration of `body`.
fn looped_registration(label: &str, body: &str) -> Result<(bool, bool), String> {
    let text = source(body);
    let tests = extract_tests(Path::new("test/url.test.ts"), &text);
    let looped: Vec<_> = tests
        .iter()
        .filter(|test| test.body_text.contains("withBase(a, '/')"))
        .collect();
    let [test] = looped.as_slice() else {
        return Err(format!(
            "{label}: expected one looped registration, got {tests:?}"
        ));
    };
    Ok((
        test.conditional_registration.is_none(),
        !test.assertions.is_empty(),
    ))
}

/// Shapes whose registration is known to run: credited end to end.
const CREDITED: [(&str, &str); 15] = [
    (
        "let-rows",
        "let rows = [['a', '/a'], ['b', '/b']];\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "var-rows",
        "var rows = [['a', '/a'], ['b', '/b']];\nrows.forEach(function ([a, b]) {\n  REGISTRATION\n});\n",
    ),
    (
        "var-rows-flag",
        "var rows = [['a', '/a', true], ['b', '/b']];\nfor (const [a, b, skip] of rows) {\n  if (!skip) {\n    REGISTRATION\n  }\n}\n",
    ),
    // jonschlinkert/is-number test.js: each suite names its own table alike,
    // and some rows are not constants.
    (
        "var-rows-of-the-same-name-in-two-suites",
        "describe('empty', function () {\n  var rows = ['x', +new Date()];\n  rows.forEach(function (row) {\n    it(String(row), function () {});\n  });\n});\ndescribe('joins', function () {\n  var rows = [['a', '/a'], ['b', '/b']];\n  rows.forEach(function ([a, b]) {\n    REGISTRATION\n  });\n});\n",
    ),
    (
        "var-rows-read-in-a-nested-suite",
        "var rows = [['a', '/a']];\ndescribe('joins', function () {\n  rows.forEach(function ([a, b]) {\n    REGISTRATION\n  });\n});\n",
    ),
    (
        "array-rows",
        "const rows = [['a', '/a'], ['b', '/b']];\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "nested-object-of-row-arrays",
        "const table = { x: [['a', '/a']], y: [['b', '/b']] };\nfor (const [name, cases] of Object.entries(table)) {\n  describe(name, () => {\n    for (const [a, b] of cases) {\n      REGISTRATION\n    }\n  });\n}\n",
    ),
    (
        "nested-one-group-empty",
        "const table = { x: [], y: [['b', '/b']] };\nfor (const cases of Object.values(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "else-arm-some-row-unset",
        "const rows = [['a', '/a'], ['b', '/b', true]];\nfor (const [a, b, todo] of rows) {\n  if (todo) {\n    it.todo(`joins ${a}`);\n  } else {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "then-arm-some-row-set",
        "const rows = [['a', '/a', false], ['b', '/b', true]];\nfor (const [a, b, run] of rows) {\n  if (run) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "negated-flag",
        "const rows = [['a', '/a', true], ['b', '/b']];\nfor (const [a, b, skip] of rows) {\n  if (!skip) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "object-rows-flag",
        "const rows = [{ a: 'a', b: '/a' }, { a: 'b', b: '/b', skip: true }];\nfor (const { a, b, skip } of rows) {\n  if (!skip) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "inline-literal-rows",
        "for (const [a, b, todo] of [['a', '/a'], ['b', '/b', true]]) {\n  if (!todo) {\n    REGISTRATION\n  }\n}\n",
    ),
    // The one row that sets `run` also has inner rows (review of #19085).
    (
        "nested-flag-on-the-row-with-cases",
        "for (const [run, cases] of [[true, [['a', '/a']]], [false, []]]) {\n  for (const [a, b] of cases) {\n    if (run) {\n      REGISTRATION\n    }\n  }\n}\n",
    ),
    // unjs/pathe test/node-glob.spec.ts, reduced.
    (
        "pathe-node-glob",
        "type Case = [path: string, expected: string, todo?: boolean];\nconst globs: Record<'win32' | 'posix', Case[]> = {\n  win32: [['a', '/a', true], ['b', '/b']],\n  posix: [['a', '/a'], ['b', '/b']],\n};\nfor (const [platform, cases] of Object.entries(globs)) {\n  describe(`matchesGlob (${platform})`, () => {\n    for (const [a, b, todo] of cases) {\n      const title = `${JSON.stringify(a)} joins ${JSON.stringify(b)}`;\n      if (todo) {\n        // Diverges from Node.\n        it.todo(title);\n      } else {\n        it(title, () => {\n          expect(withBase(a, '/')).toBe(b);\n        });\n      }\n    }\n  });\n}\n",
    ),
];

/// Shapes where the registration may never run: reached, never credited.
/// Each was `exposed` before #18939 or would be without its guard.
const WITHHELD: [(&str, &str); 52] = [
    // `let` and `var` can be bound again.
    (
        "let-reassigned",
        "let rows = [['a', '/a']];\nrows = [];\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "var-reassigned-in-a-function",
        "var rows = [['a', '/a']];\nfunction clear() { rows = []; }\nclear();\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "var-declared-again-in-a-block",
        "var rows = [['a', '/a']];\nif (process.env.CI) { var rows = []; }\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "var-bound-again-by-a-loop-header",
        "var rows = [['a', '/a']];\nfor (var rows of [[]]) {}\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "var-declared-again-by-a-block-function",
        "var rows = [['a', '/a']];\n{ function rows() {} }\nfor (const [a, b] of rows as any) {\n  REGISTRATION\n}\n",
    ),
    // `for (... in undefined)` runs no pass.
    (
        "var-read-before-its-initializer",
        "for (const a in rows) {\n  const b = `/${a}`;\n  REGISTRATION\n}\nvar rows = { a: '/a' };\n",
    ),
    // A loop that can end before its last row says nothing about later
    // rows (review of #18939).
    (
        "break-after-a-row-decided-arm",
        "const rows = [['a', '/a', false], ['b', '/b', true]];\nfor (const [a, b, run] of rows) {\n  if (run) {\n    REGISTRATION\n  }\n  break;\n}\n",
    ),
    (
        "conditional-break-after-a-row-decided-arm",
        "const rows = [['a', '/a', false], ['b', '/b', true]];\nfor (const [a, b, run] of rows) {\n  if (run) {\n    REGISTRATION\n  }\n  if (a) break;\n}\n",
    ),
    (
        "break-after-a-nested-loop",
        "const table = { x: [], y: [['b', '/b']] };\nfor (const cases of Object.values(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n  break;\n}\n",
    ),
    (
        "break-in-the-other-arm",
        "const rows = [['a', '/a', true], ['b', '/b', false]];\nfor (const [a, b, stop] of rows) {\n  if (stop) {\n    break;\n  } else {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "return-in-the-other-arm",
        "const rows = [['a', '/a', true], ['b', '/b', false]];\ndescribe('suite', () => {\n  for (const [a, b, stop] of rows) {\n    if (stop) {\n      return;\n    } else {\n      REGISTRATION\n    }\n  }\n});\n",
    ),
    // `Object` is not the built-in.
    (
        "object-shadowed",
        "const Object = { entries: (_: unknown) => [] as [string, string][] };\nconst table = { a: '/a' };\nfor (const [a, b] of Object.entries(table)) {\n  REGISTRATION\n}\n",
    ),
    (
        "json-shadowed",
        "const JSON = { stringify: (list: unknown[]) => list.pop() };\nconst rows = [['a', '/a']];\nJSON.stringify(rows);\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    // A callback is handed the array itself as its last argument.
    (
        "callback-array-argument",
        "const rows = [['a', '/a']];\nrows.map((row, index, all) => all.pop());\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "callback-named-function",
        "function clear(row: string[], index: number, all: string[][]) { all.length = 0; }\nconst rows = [['a', '/a']];\nrows.forEach(clear);\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "callback-arguments-object",
        "const rows = [['a', '/a']];\nrows.forEach(function (row) { (arguments[2] as string[][]).length = 0; });\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "runner-each-shadowed",
        "const test = { each: (list: unknown[]) => () => list.pop() };\nconst rows = [['a', '/a']];\ntest.each(rows)();\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "object-entries-patched",
        "const table = { x: [['a', '/a']] };\nObject.entries = (() => []) as typeof Object.entries;\nfor (const [name, cases] of Object.entries(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "stringify-replacer",
        "const rows = [['a', '/a']];\nJSON.stringify(rows, function (this: string[][], key: string, value: unknown) {\n  if (key) this.length = 0;\n  return value;\n});\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "object-entries-spied",
        "const table = { x: [['a', '/a']] };\nvi.spyOn(Object, 'entries').mockReturnValue([]);\nfor (const [name, cases] of Object.entries(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "array-iterator-patched",
        "const rows = [['a', '/a']];\nObject.defineProperty(Array.prototype, Symbol.iterator, { value: function* () {} });\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    // `{ __proto__: x }` sets the prototype; the object has no own key.
    (
        "proto-only-object",
        "const table = { __proto__: { a: '/a' } } as Record<string, string>;\nfor (const [a, b] of Object.entries(table)) {\n  REGISTRATION\n}\n",
    ),
    // Calls no rule names.
    (
        "computed-method-call",
        "const rows = [['a', '/a']];\nrows['pop']();\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "tagged-template-method",
        "const rows = [['a', '/a']];\nrows.pop`x`;\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "each-on-another-object",
        "const util = { each(list: unknown[]) { list.length = 0; } };\nconst rows = [['a', '/a']];\nutil.each(rows);\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    // The file can leave the table empty before the loop.
    (
        "length-zeroed",
        "const rows = [['a', '/a']];\nrows.length = 0;\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "spliced",
        "const rows = [['a', '/a']];\nrows.splice(0);\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "popped-in-a-function",
        "const rows = [['a', '/a']];\nfunction clear() { rows.pop(); }\nclear();\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "passed-to-other-code",
        "const rows = [['a', '/a']];\nclear(rows);\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "aliased",
        "const rows = [['a', '/a']];\nconst other = rows;\nother.pop();\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    (
        "key-deleted",
        "const table = { a: '/a' };\ndelete (table as any).a;\nfor (const [a, b] of Object.entries(table)) {\n  REGISTRATION\n}\n",
    ),
    (
        "eval",
        "const rows = [['a', '/a']];\neval('rows.length = 0');\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
    ),
    // The loop can skip the registration on every pass.
    (
        "continue-before",
        "const rows = [['a', '/a', true]];\nfor (const [a, b, skip] of rows) {\n  if (skip) continue;\n  REGISTRATION\n}\n",
    ),
    (
        "break-before",
        "const rows = [['a', '/a']];\nfor (const [a, b] of rows) {\n  break;\n  REGISTRATION\n}\n",
    ),
    (
        "for-each-return-before",
        "const rows = [['a', '/a', true]];\nrows.forEach(([a, b, skip]) => {\n  if (skip) return;\n  REGISTRATION\n});\n",
    ),
    (
        "describe-return-before",
        "const on = process.env.ON;\nconst a = 'a';\nconst b = '/a';\ndescribe('suite', () => {\n  if (!on) return;\n  REGISTRATION\n});\n",
    ),
    (
        "switch-continue-before",
        "const rows = [['a', '/a', 1]];\nfor (const [a, b, kind] of rows) {\n  switch (kind) {\n    case 1:\n      continue;\n  }\n  REGISTRATION\n}\n",
    ),
    // Nested tables whose inner rows are not known to exist.
    (
        "nested-all-groups-empty",
        "const table = { x: [], y: [] };\nfor (const cases of Object.values(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "nested-inner-emptied",
        "const table = { x: [['a', '/a']] };\nfor (const [name, cases] of Object.entries(table)) {\n  cases.length = 0;\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "nested-root-member-replaced",
        "const table = { x: [['a', '/a']] };\ntable.x = [];\nfor (const cases of Object.values(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "nested-root-member-mutated",
        "const table = { x: [['a', '/a']] };\ntable.x.pop();\nfor (const cases of Object.values(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "nested-group-is-a-spread",
        "const more: string[][] = [];\nconst table = { x: [...more] };\nfor (const cases of Object.values(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "nested-other-loop-mutates",
        "const table = { x: [['a', '/a']] };\nfor (const group of Object.values(table)) group.pop();\nfor (const cases of Object.values(table)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // Row flags no row sets the needed way, or that are not constants.
    (
        "else-arm-every-row-set",
        "const rows = [['a', '/a', true], ['b', '/b', true]];\nfor (const [a, b, todo] of rows) {\n  if (todo) {\n    it.todo(`joins ${a}`);\n  } else {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "then-arm-no-row-set",
        "const rows = [['a', '/a', false], ['b', '/b', 0]];\nfor (const [a, b, run] of rows) {\n  if (run) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "flag-not-a-constant",
        "const flag = process.env.ON;\nconst rows = [['a', '/a', flag]];\nfor (const [a, b, run] of rows) {\n  if (run) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "flag-rewritten-by-another-loop",
        "const rows = [['a', '/a', true]];\nfor (const row of rows) row[2] = false;\nfor (const [a, b, run] of rows) {\n  if (run) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "flag-reassigned",
        "const rows = [['a', '/a', true]];\nfor (let [a, b, run] of rows) {\n  run = false;\n  if (run) {\n    REGISTRATION\n  }\n}\n",
    ),
    // Review of #19085, each reproduced under Vitest 3.2.4: no row both
    // sets `run` and has inner rows.
    (
        "nested-flag-and-cases-on-different-rows",
        "for (const [run, cases] of [[false, [['a', '/a']]], [true, []]]) {\n  for (const [a, b] of cases) {\n    if (run) {\n      REGISTRATION\n    }\n  }\n}\n",
    ),
    // A `var` binding is shared by every pass: the deferred `describe`
    // callbacks all read the last row's `run`.
    (
        "var-binding-read-in-a-deferred-callback",
        "for (var [a, b, run] of [['a', '/a', true], ['b', '/b', false]]) {\n  describe(`suite ${a}`, () => {\n    if (run) {\n      REGISTRATION\n    }\n  });\n}\n",
    ),
    // `forEach` is not the built-in, so the row values say nothing.
    (
        "inline-table-for-each-patched",
        "Array.prototype.forEach = function () {};\n[['a', '/a', true]].forEach(([a, b, run]) => {\n  if (run) {\n    REGISTRATION\n  }\n});\n",
    ),
    // Two flags: no single row is known to set both.
    (
        "two-flags-on-different-rows",
        "const rows = [['a', '/a', true, false], ['b', '/b', false, true]];\nfor (const [a, b, p, q] of rows) {\n  if (p) {\n    if (q) {\n      REGISTRATION\n    }\n  }\n}\n",
    ),
];

#[test]
fn literal_table_rows_decide_the_registration() -> Result<(), String> {
    for (label, body) in CREDITED {
        assert_eq!(
            looped_registration(label, body)?,
            (true, true),
            "{label}: the registration runs, so it keeps its assertion"
        );
    }
    Ok(())
}

#[test]
fn a_registration_that_may_not_run_is_reached_without_credit() -> Result<(), String> {
    for (label, body) in WITHHELD {
        assert_eq!(
            looped_registration(label, body)?,
            (false, false),
            "{label}: indexed under a guard with its assertion withheld"
        );
    }
    Ok(())
}

#[test]
fn literal_table_registrations_expose_the_owner_they_pin() -> Result<(), String> {
    for (label, body) in CREDITED {
        let finding = finding(&format!("table-{label}"), body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn a_registration_that_may_not_run_never_exposes_the_owner() -> Result<(), String> {
    for (label, body) in WITHHELD {
        let finding = finding(&format!("table-{label}"), body)?;
        assert_eq!(
            finding.class,
            ExposureClass::StaticUnknown,
            "{label}: reached, with nothing known about the assertion: {:?}",
            finding.evidence
        );
        assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
    }
    Ok(())
}

#[test]
fn a_registration_before_the_exit_keeps_its_credit() -> Result<(), String> {
    // A plain `continue` in the other arm skips only its own row.
    assert_eq!(
        looped_registration(
            "continue-in-the-other-arm",
            "const rows = [['a', '/a', true], ['b', '/b', false]];\nfor (const [a, b, skip] of rows) {\n  if (skip) {\n    continue;\n  } else {\n    REGISTRATION\n  }\n}\n",
        )?,
        (true, true)
    );
    // The first pass registers before `break` runs.
    assert_eq!(
        looped_registration(
            "registered-then-break",
            "const rows = [['a', '/a']];\nfor (const [a, b] of rows) {\n  REGISTRATION\n  break;\n}\n",
        )?,
        (true, true)
    );
    // `break done` ends only the labeled block: the registration after it
    // runs (review of #19085).
    assert_eq!(
        looped_registration(
            "labeled-block-break",
            "const rows = [['a', '/a']];\nfor (const [a, b] of rows) {\n  done: {\n    break done;\n  }\n  REGISTRATION\n}\n",
        )?,
        (true, true)
    );
    // A `return` inside the test callback leaves only the callback, and a
    // `break` inside an inner loop leaves only that loop.
    assert_eq!(
        looped_registration(
            "inner-exits",
            "const rows = [['a', '/a']];\nfor (const [a, b] of rows) {\n  it('other', () => {\n    return;\n  });\n  for (const x of [1]) {\n    break;\n  }\n  REGISTRATION\n}\n",
        )?,
        (true, true)
    );
    Ok(())
}

/// Shapes whose loop never runs its callback or whose table is emptied
/// before it: no registration is credited and the owner is not `exposed`
/// (review of #19085).
const NEVER_CREDITED: [(&str, &str); 17] = [
    // A pattern key reaches `Array.prototype` like the member would.
    (
        "prototype-reached-through-a-pattern-key",
        "const { __proto__: P } = [];\nP[Symbol.iterator] = function* () {};\nconst rows = [{ cases: [['a', '/a']] }];\nfor (const { cases } of rows) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // The innermost header throws on its inline row.
    (
        "inline-inner-header-throws",
        "const rows = [{ cases: [['a', '/a']] }];\nfor (const { cases } of rows) {\n  for (const [a, b] of cases) {\n    for (const [z] of [1]) {\n      REGISTRATION\n    }\n  }\n}\n",
    ),
    // The outer header throws on the row (`meta` is missing), so neither
    // the inner loop nor a row flag it binds is read.
    (
        "outer-header-throws-before-the-inner-loop",
        "const rows = [{ cases: [['a', '/a']] }];\nfor (const { cases, meta: { y } } of rows) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    (
        "outer-header-throws-before-the-row-flag",
        "const rows = [{ todo: 0, a: 'a', b: '/a', cases: 5 }];\nfor (const { todo, a, b, cases: [x] } of rows) {\n  if (!todo) {\n    REGISTRATION\n  }\n}\n",
    ),
    // The loop reads the table before its `const` has run.
    (
        "table-declared-after-its-nested-loop",
        "for (const { cases } of rows) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\nconst rows = [{ cases: [['a', '/a']] }];\n",
    ),
    // A numeric key and its string spelling are one property.
    (
        "pattern-numeric-key-reads-the-same-property",
        "const rows = [{ '1': [['a', '/a']] }];\nfor (const { '1': cases, 1: other } of rows) {\n  other.pop();\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // `import r = t.x` is a second name for the case list.
    (
        "import-equals-alias-of-a-table-member",
        "const t = { x: [['a', '/a']] };\nimport r = t.x;\nr.pop();\nfor (const cases of Object.values(t)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // A row the inner pattern cannot take apart throws during collection.
    (
        "inner-row-is-not-iterable",
        "const rows = [{ cases: [5, ['a', '/a']] }];\nfor (const { cases } of rows) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // A computed key can read the same property as a plain one.
    (
        "pattern-computed-key-reads-the-same-property",
        "const rows = [{ cases: [['a', '/a']] }];\nfor (const { cases, ['cases']: other } of rows) {\n  other.pop();\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // A callback's third parameter, or a rest, is the array itself: an
    // inline literal emptied through it has no name to follow.
    (
        "inline-for-each-array-parameter",
        "[{ cases: [['a', '/a']] }].forEach(({ cases }, index, all) => {\n  all[0].cases.pop();\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n});\n",
    ),
    (
        "inline-for-each-rest-parameter",
        "Object.values({ x: [['a', '/a']] }).forEach((cases, ...rest) => {\n  rest[1][0].pop();\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n});\n",
    ),
    // One row property under two names: emptying it through the second
    // name leaves the first with no row.
    (
        "pattern-binds-one-key-twice",
        "const rows = [{ cases: [['a', '/a']] }];\nfor (const { cases, cases: alias } of rows) {\n  alias.pop();\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // An object's own `length` is a value: the read hands out the case
    // list, and emptying it through the new name leaves no row.
    (
        "object-own-length-read-then-emptied",
        "const groups = { length: [['a', '/a']] };\nconst first = groups.length;\nfirst.pop();\nfor (const cases of Object.values(groups)) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // `join` converts each element with its own `toString`, which can
    // empty the entry through `this`.
    (
        "joined-row-conversion-empties-its-cases",
        "const rows = [{ cases: [['a', '/a']], toString() { this.cases.pop(); return ''; } }];\nrows.join();\nfor (const { cases } of rows) {\n  for (const [a, b] of cases) {\n    REGISTRATION\n  }\n}\n",
    ),
    // A generator callback's body runs only when the generator is stepped;
    // `forEach` discards the generator object.
    (
        "generator-for-each-callback",
        "const rows = [['a', '/a']];\nrows.forEach(function* ([a, b]) {\n  REGISTRATION\n});\n",
    ),
    // `forE\u0061ch` is `forEach`: the table-use pass must still run.
    (
        "escaped-for-each-after-emptying",
        "const rows = [['a', '/a']];\nrows.length = 0;\nrows.forE\\u0061ch(([a, b]) => {\n  REGISTRATION\n});\n",
    ),
    // An object's own `includes` is not the array method: it can empty
    // the object before the loop enumerates it.
    (
        "object-own-includes-empties-it",
        "const group = {\n  x: [['a', '/a']],\n  includes(): boolean {\n    delete (this as any).x;\n    delete (this as any).includes;\n    return false;\n  },\n};\ngroup.includes();\nfor (const cases of Object.values(group)) {\n  const [[a, b]] = cases as string[][];\n  REGISTRATION\n}\n",
    ),
];

/// Looped registrations of `body` indexed without a guard and with their
/// assertion.
fn credited_registrations(body: &str) -> usize {
    extract_tests(Path::new("test/url.test.ts"), &source(body))
        .iter()
        .filter(|test| {
            test.body_text.contains("withBase(a, '/')")
                && test.conditional_registration.is_none()
                && !test.assertions.is_empty()
        })
        .count()
}

#[test]
fn a_loop_that_never_registers_is_never_credited() -> Result<(), String> {
    for (label, body) in NEVER_CREDITED {
        assert_eq!(credited_registrations(body), 0, "{label}");
        let finding = finding(&format!("table-{label}"), body)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
    }
    // Controls: the same shapes credit the registration once the loop is
    // known to run it.
    for (label, body) in [
        (
            "arrow-for-each-callback",
            "const rows = [['a', '/a']];\nrows.forEach(([a, b]) => {\n  REGISTRATION\n});\n",
        ),
        (
            "escaped-for-each-unemptied",
            "const rows = [['a', '/a']];\nrows.forE\\u0061ch(([a, b]) => {\n  REGISTRATION\n});\n",
        ),
        (
            "array-includes-is-read-only",
            "const rows = [['a', '/a']];\nrows.includes(rows[0]);\nfor (const [a, b] of rows) {\n  REGISTRATION\n}\n",
        ),
    ] {
        assert_eq!(credited_registrations(body), 1, "{label}");
    }
    Ok(())
}

#[test]
fn reading_a_table_does_not_withhold_its_loop() -> Result<(), String> {
    // `rows.length`, `rows.includes(...)`, an index read, a `typeof` type
    // query, a spread copy and `console.log` change nothing.
    assert_eq!(
        looped_registration(
            "read-only-uses",
            "const rows = [['a', '/a']];\ntype Row = (typeof rows)[number];\nconst more = [...rows, ['c', '/c']];\nconsole.log(rows);\nfor (const [a, b] of rows) {\n  it(`joins ${a} of ${rows.length}`, () => {\n    expect(withBase(a, '/')).toBe(b);\n    expect(rows.includes(rows[0])).toBe(true);\n  });\n}\n",
        )?,
        (true, true)
    );
    Ok(())
}

#[test]
fn the_early_exit_guard_names_the_statement() {
    let text = source(
        "const rows = [['a', '/a', true]];\nfor (const [a, b, skip] of rows) {\n  if (skip) continue;\n  REGISTRATION\n}\n",
    );
    let tests = extract_tests(Path::new("test/url.test.ts"), &text);
    assert_eq!(
        tests
            .iter()
            .map(|test| test.conditional_registration.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("no earlier exit at if (skip) continue;")]
    );
}

fn parsed_value(literal: &str) -> TableValue {
    let allocator = oxc_allocator::Allocator::default();
    let text = format!("const table = {literal};");
    let parsed = oxc_parser::Parser::new(&allocator, &text, oxc_span::SourceType::ts()).parse();
    let Some(oxc_ast::ast::Statement::VariableDeclaration(declaration)) =
        parsed.program.body.first()
    else {
        return TableValue::Unknown;
    };
    declaration
        .declarations
        .first()
        .and_then(|declarator| declarator.init.as_ref())
        .map_or(TableValue::Unknown, table_value)
}

#[test]
fn table_value_reads_only_what_the_literal_fixes() {
    use TableValue::{Array, Falsy, Object, Truthy, Unknown};
    assert_eq!(
        parsed_value("[[1, 0, 'x', '', null, true, false, f()], {}] as const"),
        Array(vec![
            Array(vec![
                Truthy, Falsy, Truthy, Falsy, Falsy, Truthy, Falsy, Unknown
            ]),
            Object(Vec::new()),
        ])
    );
    assert_eq!(
        parsed_value("{ a: [1], 'b c': 0 }"),
        Object(vec![
            ("a".to_string(), Array(vec![Truthy])),
            ("b c".to_string(), Falsy),
        ])
    );
    // A spread, a hole, a computed or repeated key, a getter, `__proto__`,
    // an own `length` and an own conversion method
    // each leave the length or an entry unknown.
    for literal in [
        "[...more, 1]",
        "[1, , 2]",
        "{ [key]: 1 }",
        "{ a: 1, a: 2 }",
        "{ get a() { return 1; } }",
        "{ __proto__: base }",
        "{ length: [1] }",
        "{ a: 1, toString() { return ''; } }",
        "{ a: 1, valueOf: () => 1 }",
        "{ ...base }",
        "rows",
        "build()",
    ] {
        assert_eq!(parsed_value(literal), Unknown, "{literal}");
    }
}

#[test]
fn iteration_and_truthiness_follow_the_rows() {
    use TableValue::{Array, Falsy, Object, Truthy, Unknown};
    let table = Object(vec![
        ("x".to_string(), Array(vec![Truthy])),
        ("y".to_string(), Array(Vec::new())),
    ]);
    assert_eq!(iterated(&table, None), None, "an object is not iterable");
    assert_eq!(
        iterated(&table, Some(Enumeration::Values)),
        Some(vec![Array(vec![Truthy]), Array(Vec::new())])
    );
    assert_eq!(
        iterated(&table, Some(Enumeration::Entries)),
        Some(vec![
            Array(vec![Unknown, Array(vec![Truthy])]),
            Array(vec![Unknown, Array(Vec::new())]),
        ])
    );
    assert_eq!(
        iterated(&table, Some(Enumeration::Keys)),
        Some(vec![Unknown, Unknown])
    );
    assert_eq!(iterated(&Unknown, None), None);
    assert_eq!(iterated(&Truthy, None), None);

    let both = truthiness(&[Truthy, Falsy, Array(Vec::new())]);
    assert_eq!(
        both.map(|rows| (rows.some_truthy, rows.some_falsy)),
        Some((true, true))
    );
    assert_eq!(
        truthiness(&[Falsy]).map(|rows| (rows.some_truthy, rows.some_falsy)),
        Some((false, true))
    );
    assert_eq!(truthiness(&[Truthy, Unknown]), None);
    assert_eq!(truthiness(&[]), None);
}

#[test]
fn a_labeled_jump_exits_only_past_its_own_label() -> Result<(), String> {
    // Each statement of the loop body, in order: does it leave the list
    // before the next statement runs? (review of #19085)
    let text = "outer: for (const x of rows) {\n  inner: { break outer; }\n  done: { break done; }\n  again: for (const y of x) { continue again; }\n  skip: { if (x) continue outer; }\n  REGISTER;\n}\n";
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, text, oxc_span::SourceType::ts()).parse();
    let Some(oxc_ast::ast::Statement::LabeledStatement(labeled)) = parsed.program.body.first()
    else {
        return Err("expected the labeled loop".to_string());
    };
    let oxc_ast::ast::Statement::ForOfStatement(for_of) = &labeled.body else {
        return Err("expected a for...of under the label".to_string());
    };
    let oxc_ast::ast::Statement::BlockStatement(body) = &for_of.body else {
        return Err("expected a block body".to_string());
    };
    assert_eq!(
        body.body.iter().map(may_exit_early).collect::<Vec<_>>(),
        vec![true, false, false, true, false]
    );
    Ok(())
}

fn uses(source: &str) -> (bool, bool) {
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, source, oxc_span::SourceType::ts()).parse();
    let uses = TableUses::of_program(&parsed.program);
    (
        uses.container_is_stable("rows"),
        uses.contents_are_stable("rows"),
    )
}

#[test]
fn table_uses_allow_only_listed_reads() {
    let declared = "const rows = [[1]];\n";
    // (use, container stable, contents stable)
    let cases: [(&str, bool, bool); 51] = [
        ("for (const row of rows) {}", true, true),
        ("for (const [k, v] of Object.entries(rows)) {}", true, true),
        ("for (const k in rows) {}", true, true),
        ("rows.forEach((row) => {});", true, true),
        ("if (rows) {}", true, true),
        ("type Row = typeof rows;", true, true),
        ("const n = rows.length;", true, true),
        ("rows.includes(x);", true, true),
        // Reads that hand out elements keep the container, not the contents.
        ("const first = rows[0];", true, false),
        ("rows.map((row) => row.pop());", true, false),
        ("rows.map((row, index) => index);", true, false),
        (
            "rows.reduce((sum, row, index) => sum + index, 0);",
            true,
            false,
        ),
        ("rows.forEach(function (row) {});", true, true),
        ("console.log(rows);", true, false),
        ("Object.values(rows).length;", true, false),
        ("rows[0].push(2);", true, false),
        ("rows[0]['pop']();", true, false),
        (
            "for (const a of rows) {}\nfor (const b of rows) {}",
            true,
            false,
        ),
        ("function f(rows) {}", true, false),
        ("rows.forEach((row, index) => {});", true, false),
        ("rows.push([2]);", true, false),
        ("const more = [...rows, [2]];", true, false),
        ("const text = JSON.stringify(rows);", true, false),
        // Writes, mutating or unknown methods, aliases and escapes.
        ("rows.length = 0;", false, false),
        ("rows[0] = [];", false, false),
        // #22733: a write below the first index changes the table too.
        ("rows[0][0] = 2;", false, false),
        ("rows[0][1]++;", false, false),
        ("delete rows[0][0];", false, false),
        ("rows[0].q = 2;", false, false),
        ("rows.sort();", false, false),
        ("delete rows[0];", false, false),
        ("const alias = rows;", false, false),
        ("consume(rows);", false, false),
        ("export { rows };", false, false),
        ("export default rows;", false, false),
        ("const wrapped = { rows };", false, false),
        ("rows.custom();", false, false),
        ("rows['pop']();", false, false),
        ("rows?.['pop']?.();", false, false),
        ("rows.pop`x`;", false, false),
        ("util.each(rows);", false, false),
        ("JSON.stringify(rows, replacer);", false, false),
        ("Array.from(rows, mapper, rows);", false, false),
        ("it.each(rows)('row', () => {});", false, false),
        ("expect(rows).toHaveLength(1);", false, false),
        ("rows.forEach((row, index, all) => {});", false, false),
        ("rows.forEach(register);", false, false),
        ("rows.map((row, index, all) => all.pop());", false, false),
        ("rows.map((...all) => all);", false, false),
        (
            "rows.reduce((sum, row, index, all) => sum, 0);",
            false,
            false,
        ),
        ("rows.some(check);", false, false),
    ];
    for (use_text, container, contents) in cases {
        assert_eq!(
            uses(&format!("{declared}{use_text}\n")),
            (container, contents),
            "{use_text}"
        );
    }
    // Dynamic code anywhere withholds every table.
    for dynamic in [
        "eval('rows.pop()');",
        "new Function('rows.pop()')();",
        "function f() { return arguments; }",
        "const Object = {};",
        "import { JSON } from './json';",
        "function Array() {}",
        "Object.entries = () => [];",
        "Object.defineProperty(Object, 'entries', { value: () => [] });",
        "Reflect.set(JSON, 'stringify', () => '');",
        // A built-in used as a value may be replaced out of sight.
        "Object = { entries: () => [] } as never;",
        "const O: any = Object;\nO.entries = () => [];",
        "vi.spyOn(Object, 'entries').mockReturnValue([]);",
        "vi.stubGlobal('Object', { entries: () => [] });",
        "(globalThis as any).Object = { entries: () => [] };",
        "global.Array = undefined as never;",
        "Object.defineProperty(Array.prototype, Symbol.iterator, { value: function* () {} });",
        "Array.prototype.forEach = () => {};",
        "Array['prototype'].pop.call(rows);",
        // The exemptions belong to `expect` only.
        "const w = { any(o: any) { o.entries = () => []; } };\nw.any(Object);",
        "const w = { toBeInstanceOf(o: any) { o.entries = () => []; } };\nw.toBeInstanceOf(Object);",
        "const { stubGlobal } = vi;\nstubGlobal('Object', {});",
        "const stub = vi.stubGlobal;",
        "vi.stubGlobal(name, {});",
        "vi.stubGlobal('globalThis', {});",
        "({} as any).constructor.entries = () => [];",
        "([] as any).__proto__[Symbol.iterator] = function* () {};",
        "Object.getPrototypeOf([])[Symbol.iterator] = function* () {};",
        "vi.spyOn(globalThis, 'Object');",
        "window.Object.entries = () => [];",
        "self['Obj' + 'ect'] = {};",
        "Array.prototype.valueOf().pop = () => {};",
        "const proto = Object.prototype;",
        "expect(vi.stubGlobal('Object', { entries: () => [] })).toBeUndefined();",
        "expect(vi.stubGlobal).toBeDefined();",
        "expect(rows.constructor('return 1').call(null)).toBe(1);",
        "expect(rows.constructor('return 1').name).toBe('');",
        "expect(Object.getPrototypeOf(rows).constructor('return 1')()).toBe(1);",
        "globalThis.eval('rows.length = 0');",
        "window.Function('rows.length = 0')();",
        "window.frames.Object = {} as never;",
        "window.top!.Object = {} as never;",
        "const view = window.document.defaultView;",
        "globalThis.process.mainModule.constructor._load('vm');",
        "expect((Object.getPrototypeOf([]).pop = () => 1)).toBeDefined();",
        "expect(Object.getPrototypeOf(rows)).toBe(patch(Object.getPrototypeOf(rows)));",
    ] {
        assert_eq!(
            uses(&format!("{declared}{dynamic}\n")),
            (false, false),
            "{dynamic}"
        );
    }
    // Naming a built-in without writing it withholds nothing.
    assert!(
        uses(&format!(
            "{declared}expect(rows[0]).toEqual(expect.any(Array));\nconst n = new Array(2);\nexpect(n).toBeInstanceOf(Array);\nconst is = n instanceof Object;\nconst typed: Array<Object> = [];\nexpect(n).not.toBeInstanceOf(Object);\nconst filled = Array(3).fill(0);\n(globalThis as any).fetch = vi.fn();\nvi.stubGlobal('fetch', vi.fn());\nif (typeof window !== 'undefined') window.scrollTo(0, 0);\nconst own = Object.prototype.hasOwnProperty.call(n, 'length');\nconst self = [n];\nexpect(window.location.href).toBeDefined();\nglobalThis.clearTimeout(0);\nexpect(Object.getPrototypeOf(n)).not.toBeNull();\nexpect(n.constructor).toBeDefined();\nconst list = Array.from(rows);\nObject.freeze(rows);\n"
        ))
        .0
    );
    // A replaced `console` withholds only the tables handed to it.
    for replaced in [
        "vi.spyOn(console, 'log').mockImplementation((list) => list.pop());",
        "const console = { log: (list: unknown[]) => list.pop() };",
        "console.log = (list: unknown[]) => list.pop();",
        "const c = console;",
    ] {
        assert_eq!(
            uses(&format!("{declared}{replaced}\nconsole.log(rows);\n")),
            (false, false),
            "{replaced}"
        );
        assert_eq!(
            uses(&format!("{declared}{replaced}\n")),
            (true, true),
            "{replaced}"
        );
    }
    // A name the file never declares has no known contents.
    assert_eq!(uses("for (const row of other) {}\n"), (true, false));
}
