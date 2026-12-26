use super::suite_value::{copy_suite_values_into_tests, may_bind_suite_value};
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

const HEAD: &str = "import { expect, test } from 'vitest'\nimport { add } from './add'\n";

fn copied(body: &str) -> Option<String> {
    let source = format!("{HEAD}{body}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &source, SourceType::tsx()).parse();
    assert!(parsed.errors.is_empty(), "fixture must parse: {source}");
    let rewritten = copy_suite_values_into_tests(&parsed.program, &source)?;
    assert!(may_bind_suite_value(&source), "gate must admit: {source}");
    assert!(
        Parser::new(&allocator, &rewritten, SourceType::tsx())
            .parse()
            .errors
            .is_empty(),
        "rewrite must parse: {rewritten}"
    );
    assert_eq!(rewritten.lines().count(), source.lines().count());
    rewritten.strip_prefix(HEAD).map(str::to_string)
}

#[test]
fn a_describe_value_is_copied_into_the_test_that_reads_it() {
    assert_eq!(
        copied("describe('x', () => {\n  const r = add(1, 2)\n  test('t', () => {\n    expect(r).toBe(3)\n  })\n})\n")
            .as_deref(),
        Some(
            "describe('x', () => {\n  const r = add(1, 2)\n  test('t', () => { const r = add(1, 2);\n    expect(r).toBe(3)\n  })\n})\n"
        )
    );
}

#[test]
fn a_first_declaration_with_the_only_read_takes_the_call_itself() {
    assert_eq!(
        copied("const w = add(1, 2)\ntest('t', () => {\n  const tree = w.toJSON()\n  expect(tree).toBe(3)\n})\n")
            .as_deref(),
        Some("const w = add(1, 2)\ntest('t', () => {\n  const tree = add(1, 2).toJSON()\n  expect(tree).toBe(3)\n})\n")
    );
}

#[test]
fn only_tests_that_read_the_value_change() {
    let rewritten = copied(
        "const r = add(1, 2)\ntest('a', () => {\n  expect(r).toBe(3)\n})\ntest('b', () => {\n  expect(1).toBe(1)\n})\n",
    );
    assert_eq!(
        rewritten
            .as_deref()
            .map(|text| text.matches("add(1, 2)").count()),
        Some(2)
    );
}

#[test]
fn a_value_something_else_can_change_is_left_alone() {
    let read = "test('t', () => {\n  expect(r.n).toBe(3)\n})\n";
    for (case, prefix) in [
        (
            "hook",
            "const r = add(1, 2)\nbeforeEach(() => {\n  r.n = 3\n})\n",
        ),
        ("file statement", "const r = add(1, 2)\nr.n = 3\n"),
        (
            "helper",
            "const r = add(1, 2)\nfunction set() {\n  r.n = 3\n}\n",
        ),
        ("let", "let r = add(1, 2)\n"),
        (
            "second binding",
            "const r = add(1, 2)\ntest('s', () => {\n  const r = 1\n  expect(r).toBe(1)\n})\n",
        ),
        ("reassigned input", "let a = 1\nconst r = add(a, 2)\n"),
        ("no import in the call", "const r = make(1, 2)\n"),
        ("spy", "const r = vi.spyOn(add, 'n')\n"),
        ("several lines", "const r = add(\n  1, 2)\n"),
    ] {
        assert_eq!(copied(&format!("{prefix}{read}")), None, "{case}");
    }
}

/// The test that writes computes the value too; the one that reads it later
/// may see what the first wrote, so it is left as it is.
#[test]
fn a_test_after_one_that_may_change_the_value_is_left_alone() {
    let read = "test('t', () => {\n  expect(r.n).toBe(3)\n})\n";
    for (case, prefix) in [
        (
            "sibling write",
            "const r = add(1, 2)\ntest('s', () => {\n  r.n = 3\n})\n",
        ),
        (
            "sibling method",
            "const r = add(1, 2)\ntest('s', () => {\n  r.set(3)\n})\n",
        ),
        (
            "sibling hands it on",
            "const r = add(1, 2)\ntest('s', () => {\n  set(r)\n})\n",
        ),
        (
            "sibling alias",
            "const r = add(1, 2)\ntest('s', () => {\n  const q = r.list\n  q.push(1)\n})\n",
        ),
    ] {
        let rewritten = copied(&format!("{prefix}{read}"));
        assert!(
            rewritten.as_ref().is_none_or(|text| text.ends_with(read)),
            "{case}: {rewritten:?}"
        );
    }
}

#[test]
fn a_call_whose_input_the_test_binds_is_left_alone() {
    assert_eq!(
        copied(
            "const a = 1\nconst r = add(a, 2)\ntest('t', () => {\n  const a = 5\n  expect(r).toBe(a)\n})\n"
        ),
        None
    );
}

#[test]
fn a_value_of_another_describe_is_not_copied() {
    assert_eq!(
        copied(
            "describe('x', () => {\n  const r = add(1, 2)\n})\ndescribe('y', () => {\n  test('t', () => {\n    expect(r).toBe(3)\n  })\n})\n"
        ),
        None
    );
}

#[test]
fn the_gate_skips_files_whose_calls_are_all_inside_tests() {
    assert!(!may_bind_suite_value(
        "test('a', () => {\n  const r = add(1, 2)\n  expect(r).toBe(3)\n})\ntest('b', () => {\n})\n"
    ));
}

/// Vitest clears mocks, and a hook may empty a store, between the call and the
/// test. A copy would run after that and show a fill the test never sees.
#[test]
fn a_test_that_reads_what_the_call_filled_is_left_alone() {
    let hook = "beforeEach(() => {\n  seen.length = 0\n})\n";
    let test = |read: &str| format!("test('t', () => {{\n  expect(r).toBe(3)\n  {read}\n}})\n");
    for (case, prefix, read) in [
        (
            "mock",
            "const cb = vi.fn()\nconst r = add(cb)\n".to_string(),
            "expect(cb.mock.calls).toEqual([])",
        ),
        (
            "mock inside the value",
            "const cb = vi.fn()\nconst r = add({ cb })\n".to_string(),
            "expect(r.cb).not.toHaveBeenCalled()",
        ),
        (
            "array a hook empties",
            format!("const seen = []\nconst r = add((n) => seen.push(n))\n{hook}"),
            "expect(seen).toEqual([])",
        ),
        (
            "array a hook empties, read through the value only",
            format!("const seen = []\nconst r = add(seen)\n{hook}"),
            "expect(r).toEqual([])",
        ),
        (
            "array behind a named callback",
            "const seen = []\nconst cb = (n) => seen.push(n)\nconst r = add(cb)\n".to_string(),
            "expect(seen).toEqual([])",
        ),
        (
            "spy on another module",
            "import * as log from './log'\nconst spy = vi.spyOn(log, 'info')\nconst r = add(1)\n"
                .to_string(),
            "expect(spy).toHaveBeenCalledTimes(0)",
        ),
        (
            "store of another module",
            "import { store } from './store'\nconst r = add(1)\nafterEach(() => {\n  store.clear()\n})\n"
                .to_string(),
            "expect(store.items).toEqual([])",
        ),
        (
            "Testing Library unmounts it",
            "import { render } from '@testing-library/react'\nconst r = render(add)\n".to_string(),
            "expect(r.container.firstChild).toBeNull()",
        ),
    ] {
        assert_eq!(copied(&format!("{prefix}{}", test(read))), None, "{case}");
    }
}

/// The same inputs, with a test that reads only the result or a value the
/// call cannot fill.
#[test]
fn a_test_that_reads_only_the_result_still_gets_the_call() {
    for (case, prefix, read) in [
        (
            "mock it never reads",
            "const cb = vi.fn()\nconst r = add(cb)\n",
            "",
        ),
        (
            "array it never reads",
            "const seen = []\nconst r = add((n) => seen.push(n))\n",
            "",
        ),
        (
            "number the call takes",
            "const n = 2\nconst r = add(n)\nbeforeEach(() => {})\n",
            "expect(n).toBe(2)",
        ),
        (
            "expected value",
            "const expected = [3]\nconst r = add(1)\nbeforeEach(() => {})\n",
            "expect([r]).toEqual(expected)",
        ),
        (
            "the function again",
            "const r = add(1)\nbeforeEach(() => {})\n",
            "expect(add(2)).toBe(4)",
        ),
    ] {
        let rewritten = copied(&format!(
            "{prefix}test('t', () => {{\n  expect(r).toBe(3)\n  {read}\n}})\n"
        ));
        assert!(rewritten.is_some(), "{case}");
    }
}
