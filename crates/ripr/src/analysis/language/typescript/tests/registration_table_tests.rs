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
    Enumeration, TableUses, TableValue, iterated, table_value, truthiness,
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
const CREDITED: [(&str, &str); 9] = [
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
    // unjs/pathe test/node-glob.spec.ts, reduced.
    (
        "pathe-node-glob",
        "type Case = [path: string, expected: string, todo?: boolean];\nconst globs: Record<'win32' | 'posix', Case[]> = {\n  win32: [['a', '/a', true], ['b', '/b']],\n  posix: [['a', '/a'], ['b', '/b']],\n};\nfor (const [platform, cases] of Object.entries(globs)) {\n  describe(`matchesGlob (${platform})`, () => {\n    for (const [a, b, todo] of cases) {\n      const title = `${JSON.stringify(a)} joins ${JSON.stringify(b)}`;\n      if (todo) {\n        // Diverges from Node.\n        it.todo(title);\n      } else {\n        it(title, () => {\n          expect(withBase(a, '/')).toBe(b);\n        });\n      }\n    }\n  });\n}\n",
    ),
];

/// Shapes where the registration may never run: reached, never credited.
/// Each was `exposed` before #18939 or would be without its guard.
const WITHHELD: [(&str, &str); 43] = [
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
    // A spread, a hole, a computed or repeated key, a getter and `__proto__`
    // each leave the length or an entry unknown.
    for literal in [
        "[...more, 1]",
        "[1, , 2]",
        "{ [key]: 1 }",
        "{ a: 1, a: 2 }",
        "{ get a() { return 1; } }",
        "{ __proto__: base }",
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
    let cases: [(&str, bool, bool); 48] = [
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
        ("rows[0][0] = 2;", true, false),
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
