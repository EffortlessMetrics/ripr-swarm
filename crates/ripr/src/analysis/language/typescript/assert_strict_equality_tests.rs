#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #17786: `assert(actual === literal)` reads as an exact-value check.

use super::*;

fn assertions(body: &str) -> Vec<TypeScriptAssertion> {
    let source = format!(
        "import test from 'node:test';\nimport assert from 'node:assert';\nimport {{ get }} from '../get.js';\n\ntest('get', () => {{\n{body}\n}});\n"
    );
    let tests = extract_tests(Path::new("test/get.test.js"), &source);
    assert_eq!(tests.len(), 1, "fixture must register one test: {tests:?}");
    tests.into_iter().flat_map(|test| test.assertions).collect()
}

#[test]
fn strict_equality_against_a_scalar_literal_is_an_exact_value_oracle() {
    for (body, observed, expected, rendered) in [
        (
            "  assert(get({ a: 1 }, 'a') === 1);",
            "get({ a: 1 }, 'a')",
            "1",
            "assert(... === ...)",
        ),
        (
            "  assert.ok(get(o, 'a') === 'universe', 'message');",
            "get(o, 'a')",
            "'universe'",
            "assert.ok(... === ...)",
        ),
        // The literal may be written first.
        (
            "  assert(null === get(o, 'a'));",
            "get(o, 'a')",
            "null",
            "assert(... === ...)",
        ),
        (
            "  assert(get(o, 'a') === -1);",
            "get(o, 'a')",
            "-1",
            "assert(... === ...)",
        ),
        (
            "  assert(get(o, 'a') === true);",
            "get(o, 'a')",
            "true",
            "assert(... === ...)",
        ),
        // Rule 9b keeps an equality inside the compared side exact.
        (
            "  assert((get(o, 'a') === 2) === true);",
            "(get(o, 'a') === 2)",
            "true",
            "assert(... === ...)",
        ),
        // A projection compared with a non-boolean literal is not rule 9b.
        (
            "  assert(Boolean(get(o, 'a')) === 1);",
            "Boolean(get(o, 'a'))",
            "1",
            "assert(... === ...)",
        ),
    ] {
        let assertions = assertions(body);
        assert_eq!(assertions.len(), 1, "{body}: {assertions:?}");
        let assertion = &assertions[0];
        assert_eq!(assertion.oracle_kind, OracleKind::ExactValue, "{body}");
        assert_eq!(assertion.oracle_strength, OracleStrength::Strong, "{body}");
        assert_eq!(assertion.observed_expression.as_deref(), Some(observed));
        assert_eq!(
            assertion.expected_value_or_variant.as_deref(),
            Some(expected)
        );
        assert!(!assertion.has_dynamic_matcher_arg, "{body}");
        assert_eq!(assertion_oracle_text(assertion), rendered, "{body}");
    }
}

#[test]
fn other_truthiness_arguments_keep_the_smoke_reading() {
    for body in [
        // Loose equality coerces.
        "  assert(get(o, 'a') == 1);",
        // An inequality rules out one value only.
        "  assert(get(o, 'a') !== 1);",
        // No fixed expected value.
        "  assert(get(o, 'a') === other);",
        "  assert(get(o, 'a') === [1]);",
        "  assert(get(o, 'a') === `x`);",
        "  assert(get(o, 'a') === -n);",
        // Nothing the code under test produced.
        "  assert(1 === 1);",
        // The comparison is only part of the argument.
        "  assert(get(o, 'a') === 1 || ready);",
        "  assert(!(get(o, 'a') === 1));",
        "  assert((get(o, 'a') === 1, true));",
        "  assert(get(o, 'a'));",
        "  assert.ok(get(o, 'a'), get(o, 'b') === 1);",
        // RIPR-SPEC-0243 rule 9b (#18871): a boolean projection compared
        // with `true` / `false` pins the projection, not the value.
        "  assert(Boolean(get(o, 'a')) === true);",
        "  assert((get(o, 'a') > 0) === true);",
        "  assert(!get(o, 'a') === false);",
        "  assert(true === Number.isInteger(get(o, 'a')));",
        "  assert.ok(('a' in get(o, 'a')) === true);",
    ] {
        let assertions = assertions(body);
        assert_eq!(assertions.len(), 1, "{body}: {assertions:?}");
        assert_eq!(assertions[0].oracle_kind, OracleKind::SmokeOnly, "{body}");
        assert_eq!(
            assertions[0].oracle_strength,
            OracleStrength::Smoke,
            "{body}"
        );
        assert!(assertions[0].expected_value_or_variant.is_none(), "{body}");
    }
    // A method that compares on its own keeps its own reading.
    let equal = assertions("  assert.notStrictEqual(get(o, 'a') === 1, true);");
    assert_eq!(equal[0].oracle_kind, OracleKind::RelationalCheck);
}

#[test]
fn chai_truthiness_methods_read_the_same_comparison() {
    let source = "const { assert } = require('chai');\nconst { get } = require('../get');\n\nit('get', () => {\n  assert.isTrue(get(o, 'a') === 1);\n  assert.isOk(get(o, 'b') === 'x');\n  assert.isFalse(get(o, 'c') === 1);\n});\n";
    let tests = extract_tests(Path::new("test/get.test.js"), source);
    let kinds: Vec<OracleKind> = tests
        .iter()
        .flat_map(|test| test.assertions.iter())
        .map(|assertion| assertion.oracle_kind.clone())
        .collect();
    assert_eq!(
        kinds,
        vec![
            OracleKind::ExactValue,
            OracleKind::ExactValue,
            OracleKind::SmokeOnly
        ]
    );
}

/// End to end (#17786): a `node:test` file whose only assertion is
/// `assert(get(...) === 1)` notices `return info.value;` becoming
/// `return info.parent;`.
#[test]
fn strict_equality_assert_exposes_a_changed_return_value() -> Result<(), String> {
    let owner_source = "export function get(obj, key) {\n  const info = { parent: obj, value: obj[key] };\n  return info.parent;\n}\n";
    let finding_for = |body: &str| {
        let owners = extract_owners(Path::new("get.js"), owner_source);
        let source = format!(
            "import test from 'node:test';\nimport assert from 'node:assert';\nimport {{ get }} from '../get.js';\n\ntest('get returns the value', () => {{\n{body}\n}});\n"
        );
        let tests = extract_tests(Path::new("test/get.test.js"), &source);
        classify_change(
            Path::new("get.js"),
            3,
            "  return info.parent;",
            &owners,
            &tests,
            None,
            &ReExportIndex::empty(),
            None,
        )
        .ok_or_else(|| "expected a preview finding".to_string())
    };
    let finding = finding_for("  assert(get({ a: 1 }, 'a') === 1);")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("smoke-only oracle")),
        "{:?}",
        finding.missing
    );
    // The plain truthiness check stays too weak to tell the two apart.
    let finding = finding_for("  assert(get({ a: 1 }, 'a'));")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("smoke-only oracle")),
        "{:?}",
        finding.missing
    );
    Ok(())
}
