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
