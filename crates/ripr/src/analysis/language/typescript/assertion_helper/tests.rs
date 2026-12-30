#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

fn expand(source: &str) -> Option<String> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, source, SourceType::ts()).parse();
    assert!(ret.errors.is_empty(), "fixture must parse");
    expand_assertion_helpers(&ret.program.body, source)
}

fn without_helpers(source: &str) -> Option<String> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, source, SourceType::ts()).parse();
    assert!(ret.errors.is_empty(), "fixture must parse");
    expanded_source_without_helpers(&ret.program.body, source)
}

const HELPER: &str = "function check(stats, want) {\n  assert.equal(stats.writes, want);\n}\n";

#[test]
fn plain_call_is_replaced_on_its_own_line() {
    let source = format!("{HELPER}test('t', () => {{\n  check(s, 2);\n}});\n");
    let expanded = expand(&source);
    assert!(expanded.is_some(), "plain call must expand");
    let expanded = expanded.unwrap_or_default();
    assert!(expanded.contains("  assert.equal(s.writes, 2);\n"));
    assert_eq!(expanded.lines().count(), source.lines().count());
}

#[test]
fn self_referential_helper_expands_to_the_same_text() {
    let source = "function f(a) {\n  f(a);\n}\ntest('t', () => {\n  f(s);\n});\n";
    assert!(expand(source).is_none_or(|expanded| expanded == source));
}

#[test]
fn recursive_helpers_terminate_through_the_extractor() {
    let file = std::path::Path::new("tests/a.test.ts");
    for source in [
        "function f(a) {\n  f(a);\n}\ntest('t', () => {\n  f(s);\n});\n",
        "function a(x) {\n  b(x);\n}\nfunction b(x) {\n  a(x);\n}\ntest('t', () => {\n  a(s);\n});\n",
    ] {
        let (tests, _, _) =
            crate::analysis::language::typescript::tests_extract::extract_tests_with_expansion(
                file, source,
            );
        assert_eq!(tests.len(), 1);
    }
}

#[test]
fn every_mention_must_be_a_replaceable_call() {
    let aliased = format!("{HELPER}const c = check;\ntest('t', () => {{ check(s, 2); }});\n");
    assert_eq!(expand(&aliased), None);
    let in_expression = format!("{HELPER}test('t', () => {{\n  const r = check(s, 2);\n}});\n");
    assert_eq!(expand(&in_expression), None);
}

#[test]
fn arguments_must_be_names_or_integers() {
    for call in [
        "check(make(), 2)",
        "check(s, 2 + 1)",
        "check(s, 'x')",
        "check(s.inner, 2)",
        "check(s)",
        "check(s, 2, 3)",
    ] {
        let source = format!("{HELPER}test('t', () => {{\n  {call};\n}});\n");
        assert_eq!(expand(&source), None, "{call}");
    }
}

#[test]
fn helper_with_more_than_one_statement_or_a_default_is_left_alone() {
    let two = "function check(s, w) {\n  s.x = 1;\n  assert.equal(s.writes, w);\n}\ntest('t', () => {\n  check(s, 2);\n});\n";
    assert_eq!(expand(two), None);
    let default = "function check(s, w = 1) {\n  assert.equal(s.writes, w);\n}\ntest('t', () => {\n  check(s, 2);\n});\n";
    assert_eq!(expand(default), None);
}

#[test]
fn argument_naming_a_helper_free_name_is_refused() {
    let source = "function check(s, w) {\n  assert.equal(s.writes, w + LIMIT);\n}\n";
    assert_eq!(
        expand(&format!(
            "{source}test('t', () => {{\n  check(s, LIMIT);\n}});\n"
        )),
        None
    );
}

#[test]
fn free_name_declared_again_in_the_test_is_refused() {
    let source = "const LIMIT = 1;\nfunction check(s, w) {\n  assert.equal(s.writes, w, LIMIT);\n}\ntest('t', () => {\n  const LIMIT = 9;\n  check(s, 2);\n});\n";
    assert_eq!(expand(source), None);
    let single = "const LIMIT = 1;\nfunction check(s, w) {\n  assert.equal(s.writes, w, LIMIT);\n}\ntest('t', () => {\n  check(s, 2);\n});\n";
    assert!(expand(single).is_some());
}

#[test]
fn a_word_of_a_string_is_not_a_free_name() {
    let others =
        "[1].map((big) => big);\n[1].map((big) => big);\ntest('t', () => {\n  check(s);\n});\n";
    let helper = |want: &str| {
        expand(&format!(
            "function check(r) {{\n  assert.equal(r, {want});\n}}\n{others}"
        ))
    };
    assert!(helper("'big'").is_some());
    assert_eq!(helper("big"), None);
    assert_eq!(helper("[...big]"), None);
    assert_eq!(helper("`${big}`"), None);
}

#[test]
fn a_destructured_or_imported_free_name_bound_again_is_refused() {
    for binding in [
        "const [want] = ['x'];",
        "const { a: want } = config;",
        "const other = 1, want = 'x';",
        "import { want } from './want';",
    ] {
        let helper = format!("{binding}\nfunction check(s) {{\n  assert.equal(s, want);\n}}\n");
        let shadowed =
            format!("{helper}test('t', () => {{\n  const want = 'y';\n  check(s);\n}});\n");
        assert_eq!(expand(&shadowed), None, "{binding}");
        let single = format!("{helper}test('t', () => {{\n  check(s);\n}});\n");
        assert!(expand(&single).is_some(), "{binding}");
    }
}

/// #21528: `const check = (stats, want) => ..` is the same helper.
#[test]
fn a_helper_held_in_a_const_is_replaced() {
    for helper in [
        "const check = (stats, want) => {\n  assert.equal(stats.writes, want);\n};\n",
        "const check = (stats, want) => assert.equal(stats.writes, want);\n",
    ] {
        let expanded = expand(&format!(
            "{helper}test('t', () => {{\n  check(s, 2);\n}});\n"
        ));
        assert!(
            expanded
                .as_deref()
                .is_some_and(|expanded| expanded.contains("  assert.equal(s.writes, 2);\n")),
            "{helper} {expanded:?}"
        );
    }
}

/// The declaration of a replaced helper is dead text; every line stays.
#[test]
fn the_declaration_of_a_replaced_helper_can_be_blanked() -> Result<(), String> {
    let source = "const check = (stats, want) => {\n  assert.equal(stats.writes, want);\n};\ntest('t', () => {\n  check(s, 2);\n});\n";
    let blanked = without_helpers(source).ok_or("the helper was not replaced")?;
    assert!(!blanked.contains("stats"), "{blanked}");
    assert!(
        blanked.contains("  assert.equal(s.writes, 2);\n"),
        "{blanked}"
    );
    assert_eq!(blanked.lines().count(), source.lines().count());
    // A call this module does not replace needs the declaration.
    assert_eq!(without_helpers(&format!("{source}check(...rows);\n")), None);
    Ok(())
}
