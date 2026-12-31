#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Finder contract for withheld shadowed-`undefined` registrations (#6631).
//!
//! The extractor already withholds a `skip`/`todo`/`fails`/`expectFailure`
//! option whose value is a bound `undefined`. The partial-extraction finder
//! must use the same fence: a withheld registration is not a dropped active
//! test. A genuinely unwalked loop registration stays disclosed.

use super::*;
use std::path::Path;

#[test]
fn shadowed_undefined_skip_option_is_not_a_partial_extraction_gap() {
    let file = Path::new("test/q.test.ts");
    let source = "const undefined = true;\ntest('q', { skip: undefined }, () => {\n  expect(1).toBe(1);\n});\n";
    let tests = extract_tests(file, source);
    assert!(
        tests.is_empty(),
        "shadowed undefined does not register: {tests:?}"
    );
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "withheld shadowed registration is not a dropped active test"
    );
}

#[test]
fn unshadowed_undefined_skip_option_stays_extracted() {
    let file = Path::new("test/q.test.ts");
    let source = "test('q', { skip: undefined }, () => {\n  expect(1).toBe(1);\n});\n";
    let tests = extract_tests(file, source);
    assert_eq!(
        tests.len(),
        1,
        "global undefined does not skip the registration: {tests:?}"
    );
    assert_eq!(tests[0].name, "q");
    assert!(detect_partial_test_extraction(file, source, &tests).is_none());
}

#[test]
fn nested_describe_callback_shadow_is_not_a_partial_extraction_gap() {
    let file = Path::new("test/q.test.ts");
    let source = "describe('s', () => {\n  const undefined = true;\n  test('q', { skip: undefined }, () => {\n    expect(1).toBe(1);\n  });\n});\n";
    let tests = extract_tests(file, source);
    assert!(
        tests.is_empty(),
        "nested-scope shadow does not register: {tests:?}"
    );
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "withheld nested shadow registration is not a dropped active test"
    );
}

#[test]
fn unshadowed_undefined_skip_in_an_unwalked_loop_stays_a_partial_extraction_gap() {
    let file = Path::new("test/q.test.ts");
    let source = "for (let i = 0; i < n; i++) {\n  test('q', { skip: undefined }, () => {\n    expect(1).toBe(1);\n  });\n}\n";
    let tests = extract_tests(file, source);
    assert!(
        tests.is_empty(),
        "an unknown counted for is not walked: {tests:?}"
    );
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_some(),
        "global undefined is not a skip; the dropped registration stays disclosed"
    );
}

#[test]
fn unknown_for_loop_registration_still_yields_the_partial_extraction_gap() {
    let file = Path::new("test/q.test.ts");
    let source =
        "for (let i = 0; i < n; i++) {\n  test('q', () => {\n    expect(1).toBe(1);\n  });\n}\n";
    let tests = extract_tests(file, source);
    assert!(
        tests.is_empty(),
        "an unknown iterable is not walked: {tests:?}"
    );
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.is_some(),
        "a genuinely dropped loop registration stays disclosed"
    );
    assert_eq!(
        gap.map(|gap| gap.shape),
        Some("test/it call in loop/callback/nested body")
    );
}

#[test]
fn shadowed_undefined_does_not_hide_a_genuinely_dropped_loop_registration() {
    let file = Path::new("test/q.test.ts");
    let source = "const undefined = true;\nfor (let i = 0; i < n; i++) {\n  test('q', () => {\n    expect(1).toBe(1);\n  });\n}\n";
    let tests = extract_tests(file, source);
    assert!(
        tests.is_empty(),
        "an unknown iterable is not walked: {tests:?}"
    );
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_some(),
        "binding undefined must not suppress a dropped loop registration"
    );
}

#[test]
fn vitest_test_for_literal_table_is_indexed_not_a_partial_gap() {
    // #10760: a resolved Vitest `test.for` over an inline literal table with
    // destructured rows is read, so it is no longer disclosed.
    let file = Path::new("tests/tier.test.ts");
    let source = "import { test, expect } from 'vitest';\nimport { tier } from '../src/tier';\ntest.for([\n  [49, 'basic'],\n  [50, 'basic'],\n])(\"tier row\", ([score, expected]) => {\n  expect(tier(score)).toBe(expected);\n});\n";
    let tests = extract_tests(file, source);
    assert_eq!(tests.len(), 1, "test.for is indexed: {tests:?}");
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "an indexed test.for is not a gap"
    );
}

#[test]
fn vitest_test_for_unread_row_binding_is_a_partial_extraction_gap() {
    // The `.each`-style `(score, expected)` reads `expected` as the
    // TestContext, so the registration is not read and stays disclosed.
    let file = Path::new("tests/tier.test.ts");
    let source = "import { test, expect } from 'vitest';\nimport { tier } from '../src/tier';\ntest.for([\n  [49, 'basic'],\n  [50, 'basic'],\n])(\"tier row\", (score, expected) => {\n  expect(tier(score)).toBe(expected);\n});\n";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty(), "unread .for binding: {tests:?}");
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.as_ref()
            .is_some_and(|gap| { gap.shape == "test.for registration" && gap.sample_line == 3 }),
        "top-level Vitest test.for must be disclosed, got {gap:?}"
    );
}

#[test]
fn vitest_it_for_registration_is_indexed() {
    let file = Path::new("tests/tier.test.ts");
    let source = "import { it, expect } from 'vitest';\nit.for([[1, 2]])(\"row\", ([a, b]) => {\n  expect(a + b).toBe(3);\n});\n";
    let tests = extract_tests(file, source);
    assert_eq!(tests.len(), 1, "it.for is indexed: {tests:?}");
    assert!(detect_partial_test_extraction(file, source, &tests).is_none());
}

#[test]
fn vitest_describe_import_alias_empty_each_is_not_a_dropped_registration() {
    let file = Path::new("tests/alias-suite.test.ts");
    let source = "import { describe as cases, it as vIt } from 'vitest';\ncases.each([])('unused', () => { vIt('never', () => {}); });\n";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "an empty aliased describe.each must not read as dropped registration"
    );
}

#[test]
fn vitest_describe_import_alias_shadowed_by_local_does_not_use_empty_each_fence() {
    let file = Path::new("tests/shadow-alias-suite.test.ts");
    let source = "import { describe as cases, it as vIt } from 'vitest';\n{ const cases = { each: (_rows: unknown[]) => (_title: string, fn: () => void) => fn() }; cases.each([])('unused', () => { vIt('inner', () => {}); }); }\n";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_some(),
        "a shadowed alias must fall through to ordinary disclosure, not the empty-table fence"
    );
}

#[test]
fn vitest_test_for_empty_table_is_not_a_dropped_active_registration() {
    let file = Path::new("tests/tier.test.ts");
    let source = "import { test, expect } from 'vitest';\ntest.for([])(\"dead\", () => {\n  expect(1).toBe(1);\n});\n";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "a known-empty .for table registers no callbacks"
    );
}

#[test]
fn vitest_test_for_skip_option_is_not_a_dropped_active_registration() {
    let file = Path::new("tests/tier.test.ts");
    let source = "import { test, expect } from 'vitest';\ntest.for([[1]])(\"row\", { skip: true }, () => {\n  expect(1).toBe(1);\n});\n";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "skipped .for registration is inactive"
    );
}

#[test]
fn unrelated_for_method_is_not_a_partial_extraction_gap() {
    let file = Path::new("tests/tier.test.ts");
    let source = "import { expect } from 'vitest';\nconst chain = {\n  for: (rows: number[][]) => (title: string, fn: () => void) => fn(),\n};\nchain.for([[1]])(\"row\", () => {\n  expect(1).toBe(1);\n});\n";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "a local .for helper is not a runner registration"
    );
}

#[test]
fn vitest_test_only_for_registration_is_a_partial_extraction_gap() {
    let file = Path::new("tests/tier.test.ts");
    // A whole array row passed on is not a read row binding (#10760).
    let source = "import { test, expect } from 'vitest';\ntest.only.for([[1]])(\"row\", (row) => {\n  expect(row).toEqual([1]);\n});\n";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.as_ref()
            .is_some_and(|gap| gap.shape == "test.for registration"),
        "active .for chain, got {gap:?}"
    );
}

#[test]
fn ordinary_test_each_and_direct_test_stay_fully_extracted() {
    let file = Path::new("tests/tier.test.ts");
    let direct = "import { test, expect } from 'vitest';\ntest('plain', () => {\n  expect(1).toBe(1);\n});\n";
    let direct_tests = extract_tests(file, direct);
    assert_eq!(direct_tests.len(), 1);
    assert!(detect_partial_test_extraction(file, direct, &direct_tests).is_none());

    let each = "import { test, expect } from 'vitest';\ntest.each([[1]])(\"row\", (n) => {\n  expect(n).toBe(1);\n});\n";
    let each_tests = extract_tests(file, each);
    assert_eq!(
        each_tests.len(),
        1,
        "call-form .each stays indexed: {each_tests:?}"
    );
    assert!(detect_partial_test_extraction(file, each, &each_tests).is_none());
}

/// #14089: the word before a `(` that holds the context name was measured
/// one byte past a multibyte char. `helper\u{301}` ends in a combining acute
/// accent, an identifier char that is not alphanumeric.
#[test]
fn a_call_on_a_callee_with_a_combining_mark_is_not_a_rebinding() {
    for callee in ["helper\u{301}", "helpe\u{301}r", "größe", "helper"] {
        let masked = format!("(t) => {{ {callee}(t); }}");
        assert!(nested_rebinding_bodies(&masked, "t").is_empty(), "{masked}");
    }
    // A nested function that rebinds the name is still found.
    let masked = "(t) => { run(function (t) { t.skip(); }); }";
    let bodies: Vec<&str> = nested_rebinding_bodies(masked, "t")
        .into_iter()
        .map(|range| &masked[range])
        .collect();
    assert_eq!(bodies, vec!["{ t.skip(); "]);
}

/// superstruct `test/typings/*.ts` (#18335): a title-less call of a `test`
/// helper a relative import binds is a type check no runner collects, not a
/// dropped registration, so it does not mark the run partial.
#[test]
fn title_less_call_of_a_relatively_imported_helper_is_not_a_partial_extraction_gap() {
    let file = Path::new("test/typings/any.ts");
    for source in [
        "import { assert, any } from '../../src'\nimport { test } from '..'\n\ntest<any>((x) => {\n  assert(x, any())\n  return x\n})\n",
        "import { test } from '../helpers'\ntest<number>(function (x: number) { return x })\n",
        "import test from './check'\ntest<number>((x: number) => x)\n",
        "const { it } = require('./local')\nit<number>(() => 1)\n",
    ] {
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "no runner test is registered: {tests:?}");
        assert!(
            detect_partial_test_extraction(file, source, &tests).is_none(),
            "a local helper call is not a dropped registration: {source}"
        );
    }
}

/// The exemption is narrow: a title-less call of a runner's or the global
/// `test`, a titled call of the relative helper, a namespace import, a
/// non-relative path alias, a re-export-only spelling and a call without
/// type arguments keep the disclosure.
#[test]
fn title_less_runner_or_titled_helper_calls_stay_partial_extraction_gaps() {
    let file = Path::new("test/typings/any.ts");
    for source in [
        // Global runner, no import.
        "test<number>((x) => {\n  return x\n})\n",
        // Runner import.
        "import { test } from 'node:test'\ntest<number>(() => {\n  return 1\n})\n",
        // Titled call of the relative helper inside an unwalked loop.
        "import { test } from '..'\nfor (const r of rows) {\n  test('row', () => {})\n}\n",
        // A namespace import binds a module object, not the helper.
        "import * as test from './h'\ntest<number>(() => {\n  return 1\n})\n",
        // A relative module may re-export a title-optional runner
        // (`export { test } from 'node:test'`); without type arguments the
        // call is not a type-level check.
        "import { test } from './runner'\ntest(() => {\n  return 1\n})\n",
        // A graph-only re-export binds nothing; the call is the global runner.
        "export { helper as test } from './helper'\ntest<number>(() => {\n  return 1\n})\n",
        // An unresolved path alias is not provably relative.
        "import { test } from '~/helpers'\ntest<number>(() => {\n  return 1\n})\n",
    ] {
        let tests = extract_tests(file, source);
        assert!(
            detect_partial_test_extraction(file, source, &tests).is_some(),
            "the registration stays disclosed: {source}"
        );
    }
}
