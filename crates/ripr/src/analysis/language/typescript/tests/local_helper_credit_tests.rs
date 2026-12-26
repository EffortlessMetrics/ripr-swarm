//! RIPR-SPEC-0243 (#19086): a local suite helper called with a literal table
//! is read through its registration.
//!
//! unjs/pathe's `test/index.spec.ts` registers every test through
//! `runTest(name, function_, items)`: the helper normalizes an object table
//! to rows, loops over them inside `describe` and registers two `it`s whose
//! callbacks assert on `(function_ as ...)(...args)`. A call that hands the
//! helper an imported function and a literal table with an entry runs those
//! registrations for that function. The controls are the shapes where the
//! call no longer says that: a table that may be empty, a helper that can
//! leave before it registers, and a name the helper binds again.

use super::*;

const OWNER: &str = "export function withBase(input: string, base: string): string {\n  return base + input;\n}\nexport function other(input: string, base: string): string {\n  return input + base;\n}\n";
const CHANGED: (usize, &str) = (2, "  return base + input;");

/// pathe's helper, reduced: both registrations, the cast callee and the
/// `to.equal` chain are kept as written there.
const SUITE: &str = r#"import { describe, expect, it, vi } from 'vitest';
import { withBase, other } from '../src/url';
runTest('withBase', withBase, TABLE);
type AnyFunction<TArgs extends unknown[] = never> = (...args: TArgs) => unknown;
export function runTest<T extends AnyFunction>(name: string, function_: T, items: Record<string, unknown> | unknown[][]) {
  if (!Array.isArray(items)) {
    items = Object.entries(items).map((e) => e.flat()) as unknown[][];
  }
  describe(`${name}`, () => {
    let cwd;
    for (const item of items) {
      const expected = item.pop();
      const arguments_ = item;
      it(`${name}(${arguments_.join(',')}) should be ${expected}`, () => {
        expect((function_ as unknown as AnyFunction<unknown[]>)(...arguments_)).to.equal(expected);
      });
      it(`${name}(${arguments_.join(',')}) should be ${
        expected
      } on Windows`, () => {
        cwd = process.cwd;
        process.cwd = vi.fn(() => 'elsewhere');
        expect((function_ as unknown as AnyFunction<unknown[]>)(...arguments_)).to.equal(expected);
        process.cwd = cwd;
      });
    }
  });
}
"#;

fn suite(table: &str) -> String {
    SUITE.replace("TABLE", table)
}

/// The `withBase` finding, and whether the run disclosed an unindexed test.
fn analyzed(label: &str, test_source: &str) -> Result<(Finding, bool), String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/url.ts"), OWNER)?;
    ts_write_file(&root.join("test/url.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/url.ts", &[CHANGED])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    let unindexed = result.limitations.iter().any(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
    });
    let finding = result
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{label}: expected a finding for `withBase`"))?;
    Ok((finding, unindexed))
}

fn finding(label: &str, test_source: &str) -> Result<Finding, String> {
    analyzed(label, test_source).map(|(finding, _)| finding)
}

#[test]
fn a_literal_table_call_reads_the_helper_registrations_for_its_function() -> Result<(), String> {
    for (label, table) in [
        ("array", "[['a', '/', '/a']]"),
        ("object", "{ a: '/a' }"),
        ("string-key", "{ 'a/b': '/a/b' }"),
        // A computed key or a spread can add an entry, never remove `a`.
        (
            "computed-beside-plain",
            "{ a: '/a', [other('b', 'c')]: '/b' }",
        ),
        ("spread-beside-plain", "{ ...{}, a: '/a' }"),
        ("spread-beside-row", "[...[], ['a', '/', '/a']]"),
    ] {
        let (finding, unindexed) = analyzed(&format!("helper-credit-{label}"), &suite(table))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
        let related: Vec<_> = finding
            .related_tests
            .iter()
            .filter(|test| test.name.contains("runTest"))
            .collect();
        // Both registrations, each at its own line, each with its oracle.
        assert_eq!(
            related.iter().map(|test| test.line).collect::<Vec<_>>(),
            vec![14, 17],
            "{label}: {finding:?}"
        );
        assert!(
            related.iter().all(|test| test.oracle.is_some()),
            "{label}: {finding:?}"
        );
        assert!(!unindexed, "{label}: a credited registration is read");
    }
    Ok(())
}

#[test]
fn a_call_that_may_register_nothing_gets_no_credit() -> Result<(), String> {
    let literal = suite("[['a', '/', '/a']]");
    let cases: Vec<(&str, String)> = vec![
        ("empty-array", suite("[]")),
        ("empty-object", suite("{}")),
        ("spread-only-array", suite("[...other('a', 'b')]")),
        ("spread-only-object", suite("{ ...JSON.parse('{}') }")),
        ("hole-only", suite("[,]")),
        // A hole is an `undefined` row: the loop body throws on it.
        ("hole-before-row", suite("[, ['a', '/', '/a']]")),
        ("hole-after-row", suite("[['a', '/', '/a'], ,]")),
        ("computed-only", suite("{ [other('a', 'b')]: '/a' }")),
        ("proto-only", suite("{ __proto__: { a: '/a' } }")),
        ("built-table", suite("other('a', 'b').split('')")),
        // A named table is credited only as #19527 allows; a `let` is not.
        (
            "named-let-table",
            literal.replace(
                "runTest('withBase', withBase, [['a', '/', '/a']]);",
                "let rows = [['a', '/', '/a']];\nrunTest('withBase', withBase, rows);",
            ),
        ),
        (
            "early-return",
            literal.replace("  describe(`${name}`", "  if (name) return;\n  describe(`${name}`"),
        ),
        (
            "other-prelude",
            literal.replace("  describe(`${name}`", "  items.sort();\n  describe(`${name}`"),
        ),
        (
            "filtering-normalization",
            literal.replace(".map((e) => e.flat())", ".filter((e) => e.length > 9)"),
        ),
        (
            "normalization-drops-rows",
            literal.replace(".map((e) => e.flat())", ".map((e) => e.flat()).slice(9)"),
        ),
        (
            "suite-statement-before-loop",
            literal.replace("    let cwd;", "    let cwd;\n    if (name) return;"),
        ),
        (
            "continue-before-registration",
            literal.replace(
                "      const arguments_ = item;",
                "      const arguments_ = item;\n      if (arguments_.length > 9) { continue; }",
            ),
        ),
        (
            "skipped",
            literal.replace("      it(`", "      it.skip(`"),
        ),
        (
            "replaced-object",
            literal.replace(
                "type AnyFunction",
                "Object.entries = () => [];\ntype AnyFunction",
            ),
        ),
        (
            "expect-bound-again-in-the-loop",
            literal.replace(
                "      const arguments_ = item;",
                "      const arguments_ = item;\n      const expect = (x: unknown) => ({ to: { equal() {} } });",
            ),
        ),
        (
            "expected-computed-by-the-function",
            literal.replace(
                "const expected = item.pop();",
                "const expected = function_(...item);",
            ),
        ),
        (
            "expected-computed-in-the-normalization",
            suite("{ a: '/a' }").replace(
                ".map((e) => e.flat())",
                ".map((e) => [e[0], '/', function_(e[0], '/')])",
            ),
        ),
        (
            "normalization-names-a-matcher",
            suite("{ a: '/a' }").replace(
                ".map((e) => e.flat())",
                ".map((e) => [e[0], '/', expect.anything()])",
            ),
        ),
        (
            "normalization-with-a-block-body",
            suite("{ a: '/a' }").replace(
                ".map((e) => e.flat())",
                ".map((e) => { return e.flat(); })",
            ),
        ),
        ("matcher-in-a-row", suite("[['a', '/', expect.anything()]]")),
        (
            "row-names-a-local",
            literal.replace(
                "runTest('withBase', withBase, [['a', '/', '/a']]);",
                "const E = other('a', '/');\nrunTest('withBase', withBase, [['a', '/', E]]);",
            ),
        ),
        (
            "another-argument-is-not-a-constant",
            literal.replace("runTest('withBase', withBase,", "runTest(other('a', 'b'), withBase,"),
        ),
        ("row-computed-by-the-function", suite("[['a', '/', withBase('a', '/')]]")),
        (
            "statement-after-the-registrations",
            literal.replace("    }\n  });\n}", "      arguments_.length = 0;\n    }\n  });\n}"),
        ),
        (
            "title-assigns",
            literal.replace(
                "it(`${name}(${arguments_.join(',')}) should be ${expected}`",
                "it((arguments_.length = 0, name)",
            ),
        ),
        (
            "object-table-without-normalization",
            suite("{ a: '/a' }").replace(
                "  if (!Array.isArray(items)) {\n    items = Object.entries(items).map((e) => e.flat()) as unknown[][];\n  }\n",
                "",
            ),
        ),
        (
            "one-row-binding-for-every-pass",
            literal.replace("for (const item of items)", "for (var item of items)"),
        ),
        (
            "one-local-binding-for-every-pass",
            literal.replace("const expected = item.pop();", "var expected = item.pop();"),
        ),
        (
            "import-name-bound-again",
            literal.replace(
                "      const arguments_ = item;",
                "      const arguments_ = item;\n      const withBase = (...xs: unknown[]) => expected;",
            ),
        ),
    ];
    for (label, source) in cases {
        assert_ne!(source, literal, "{label}: the control changes nothing");
        assert_ne!(
            source,
            suite("{ a: '/a' }"),
            "{label}: the control changes nothing"
        );
        let finding = finding(&format!("helper-withheld-{label}"), &source)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
        assert!(
            !finding
                .related_tests
                .iter()
                .any(|test| test.name.contains("runTest") && test.oracle.is_some()),
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// One call the reading cannot credit keeps the unindexed-test disclosure:
/// the file still holds a registration whose tests are not all read. The
/// credited call keeps its own reading.
#[test]
fn an_uncredited_call_keeps_the_file_limitation() -> Result<(), String> {
    let credited = suite("[['a', '/', '/a']]");
    let (_, unindexed) = analyzed("helper-all-calls-credited", &credited)?;
    assert!(!unindexed);
    let mixed = credited.replace(
        "type AnyFunction",
        "runTest('other', other, other('a', 'b').split(''));\ntype AnyFunction",
    );
    let (finding, unindexed) = analyzed("helper-mixed-calls", &mixed)?;
    assert!(unindexed, "{finding:?}");
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // With no credited call at all the disclosure stays as well.
    let (finding, unindexed) = analyzed("helper-no-credited-call", &suite("[]"))?;
    assert!(unindexed, "{finding:?}");
    Ok(())
}

/// A call site too short to hold the import's name is not rewritten; the
/// call keeps #18542's relation with unknown oracle strength.
#[test]
fn a_call_site_shorter_than_the_import_name_keeps_the_relation_only() -> Result<(), String> {
    let source = r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
run('withBase', withBase, [['a', '/', '/a']]);
function run(name, f, items) {
  describe(name, () => {
    for (const item of items) {
      it(`${name} ${item}`, () => { expect(f(...item)).toBe(item[2]); });
    }
  });
}
"#;
    let finding = finding("helper-short-call-site", source)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let related: Vec<_> = finding
        .related_tests
        .iter()
        .filter(|test| test.name.contains("run "))
        .collect();
    assert_eq!(related.len(), 1, "{finding:?}");
    assert_eq!(related[0].line, 3);
    assert!(related[0].oracle.is_none());
    Ok(())
}

/// #19527: a table named by a once-used top-level `const`, a numeric key and
/// a result bound before the assertion read like the literal-table call.
#[test]
fn a_named_table_a_numeric_key_and_a_bound_result_are_credited() -> Result<(), String> {
    for (label, source) in [
        (
            "bound-result",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        const joined = function_(item[0], item[1]);
        expect(joined).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, [['a', '/', '/a']]);
"#,
        ),
        (
            "bound-result-let",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        let joined = function_(item[0], item[1]);
        expect(joined).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, [['a', '/', '/a']]);
"#,
        ),
        (
            "numeric-key",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {
  if (!Array.isArray(items)) {
    items = Object.entries(items).map((e) => e.flat());
  }
  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], '/')).toBe(item[1]);
      });
    }
  });
}
runTest('withBase', withBase, { 1: '/1' });
"#,
        ),
        (
            "named-table",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [['a', '/', '/a']];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-table-typed",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases: string[][] = [['a', '/', '/a']];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-object-table",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = { a: '/a' };
function runTest(name, function_, items) {
  if (!Array.isArray(items)) {
    items = Object.entries(items).map((e) => e.flat());
  }
  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], '/')).toBe(item[1]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
    ] {
        let (finding, unindexed) = analyzed(&format!("helper-more-{label}"), source)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
        assert!(!unindexed, "{label}: {finding:?}");
    }
    Ok(())
}

/// #19527 controls: a bound result the assertion does not pin, and a named
/// table the file can change, use twice or read before it exists.
#[test]
fn a_named_table_or_bound_result_that_proves_less_gets_no_credit() -> Result<(), String> {
    for (label, source) in [
        (
            "bound-result-reassigned",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        let joined = function_(item[0], item[1]);
        joined = item[2];
        expect(joined).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, [['a', '/', '/a']]);
"#,
        ),
        (
            "bound-result-unread",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        const joined = function_(item[0], item[1]);
        expect(item[2]).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, [['a', '/', '/a']]);
"#,
        ),
        (
            "bound-result-loose",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        const joined = function_(item[0], item[1]);
        expect(joined).toBeTruthy();
      });
    }
  });
}
runTest('withBase', withBase, [['a', '/', '/a']]);
"#,
        ),
        (
            "bound-result-asserted-under-if",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        const joined = function_(item[0], item[1]);
        if (item.length > 99) {
          expect(joined).toBe(item[2]);
        }
      });
    }
  });
}
runTest('withBase', withBase, [['a', '/', '/a']]);
"#,
        ),
        (
            "bound-closure",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        const joined = () => function_(item[0], item[1]);
        expect(joined).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, [['a', '/', '/a']]);
"#,
        ),
        (
            "named-let",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
let cases = [['a', '/', '/a']];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-var",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
var cases = [['a', '/', '/a']];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-emptied",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [['a', '/', '/a']];
cases.length = 0;
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-popped",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [['a', '/', '/a']];
cases.pop();
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-empty",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-two-calls",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [['a', '/', '/a']];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
runTest('again', withBase, cases);
"#,
        ),
        (
            "named-after-call",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';

function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
const cases = [['a', '/', '/a']];
"#,
        ),
        (
            "named-from-function",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [['a', '/', withBase('a', '/')]];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-from-local",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const rows = [['a', '/', '/a']];
const cases = [...rows];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-destructured",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const [cases] = [[['a', '/', '/a']]];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-two-declarators",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const spare = 1, cases = [['a', '/', '/a']];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-read-by-helper",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [['a', '/', '/a']];
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        cases.length;
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-shadowed",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = [['a', '/', '/a']];
function spare() { const cases = 1; return cases; }
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], item[1])).toBe(item[2]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
        (
            "named-object-without-normalization",
            r#"import { describe, expect, it } from 'vitest';
import { withBase } from '../src/url';
const cases = { a: '/a' };
function runTest(name, function_, items) {

  describe(name, () => {
    for (const item of items) {
      it(String(item[0]), () => {
        expect(function_(item[0], '/')).toBe(item[1]);
      });
    }
  });
}
runTest('withBase', withBase, cases);
"#,
        ),
    ] {
        let finding = finding(&format!("helper-less-{label}"), source)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// `SUITE` with a loop header that takes each row apart.
fn destructuring_suite(pattern: &str, table: &str) -> String {
    suite(table)
        .replace(
            "for (const item of items)",
            &format!("for (const {pattern} of items)"),
        )
        .replace(
            "      const expected = item.pop();\n      const arguments_ = item;\n",
            "",
        )
        .replace("...arguments_", "input, base")
        .replace("arguments_.join(',')", "input")
}

#[test]
fn a_destructuring_loop_header_is_credited_only_for_rows_it_can_take_apart() -> Result<(), String> {
    for (label, pattern, table) in [
        (
            "array-rows",
            "[input, base, expected]",
            "[['a', '/', '/a']]",
        ),
        (
            "object-rows",
            "{ input, base, expected }",
            "[{ input: 'a', base: '/', expected: '/a' }]",
        ),
    ] {
        let source = destructuring_suite(pattern, table);
        assert!(
            source.contains(&format!("for (const {pattern} of items)")),
            "{label}"
        );
        assert!(!source.contains("arguments_"), "{label}: {source}");
        let finding = finding(&format!("helper-header-{label}"), &source)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    // A row the header cannot take apart throws while the file is collected,
    // so the suite registers nothing (the Rule 21b repair of #19085, here).
    for (label, pattern, table) in [
        ("number-row", "[input, base, expected]", "[5]"),
        ("null-row", "{ input, base, expected }", "[null]"),
        ("undefined-row", "[input, base, expected]", "[undefined]"),
        (
            "one-row-of-two",
            "[input, base, expected]",
            "[['a', '/', '/a'], 5]",
        ),
        (
            "nested-pattern",
            "[[input], base, expected]",
            "[[1, '/', '/a']]",
        ),
        // Rows that are not written out are not known to fit.
        (
            "spread-rows",
            "[input, base, expected]",
            "[...[], ['a', '/', '/a']]",
        ),
        (
            "call-row",
            "[input, base, expected]",
            "[['a', '/', '/a'], JSON.parse('5')]",
        ),
        // The normalization builds an object table's rows.
        ("object-table", "[input, base, expected]", "{ a: '/a' }"),
    ] {
        let source = destructuring_suite(pattern, table);
        let finding = finding(&format!("helper-header-withheld-{label}"), &source)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}
