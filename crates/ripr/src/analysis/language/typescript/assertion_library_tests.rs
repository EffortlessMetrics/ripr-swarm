#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! `node:assert` and chai assertion-library oracle extraction (#4547).

use super::*;

fn only_assertions(file: &str, source: &str) -> Vec<TypeScriptAssertion> {
    let tests = extract_tests(Path::new(file), source);
    assert_eq!(tests.len(), 1, "fixture must register one test: {tests:?}");
    tests.into_iter().flat_map(|test| test.assertions).collect()
}

#[test]
fn generator_then_callbacks_supply_no_assertions_but_ordinary_ones_do() {
    // (label, callback head, expected assertion count)
    for (label, head, expected) in [
        ("generator, zero params", "function* ()", 0usize),
        ("generator, one param", "function* (result)", 0),
        ("async generator, zero params", "async function* ()", 0),
        ("async generator, one param", "async function* (result)", 0),
        ("ordinary function, zero params", "function ()", 1),
        ("ordinary function, one param", "function (result)", 1),
        ("async function, one param", "async function (result)", 1),
    ] {
        for lead in ["return", "await"] {
            let source = format!(
                "import assert from \"node:assert\";\nimport {{ tier }} from \"../src/tier\";\n\nit(\"tier\", async () => {{\n  {lead} load().then({head} {{\n    assert.strictEqual(tier(10), 30);\n  }});\n}});\n"
            );
            let assertions = only_assertions("test/tier.test.ts", &source);
            assert_eq!(assertions.len(), expected, "{label} {lead}: {assertions:?}");
            if expected == 1 {
                assert_eq!(
                    assertions[0].oracle_kind,
                    OracleKind::ExactValue,
                    "{label} {lead}"
                );
            }
        }
    }
}

fn assert_oracle(
    assertion: &TypeScriptAssertion,
    kind: OracleKind,
    strength: OracleStrength,
    rendered: &str,
) {
    assert_eq!(assertion.oracle_kind, kind, "{assertion:?}");
    assert_eq!(assertion.oracle_strength, strength, "{assertion:?}");
    assert_eq!(assertion_oracle_text(assertion), rendered, "{assertion:?}");
}

/// The jshttp/mime-types shape: CommonJS `require('assert')` in a mocha
/// suite. `assert.strictEqual(actual, expected)` is an exact-value oracle
/// whose observed expression is the owner call.
#[test]
fn commonjs_assert_strict_equal_is_exact_value_oracle() {
    let assertions = only_assertions(
        "test/test.js",
        r#"
var assert = require('assert')
var mimeTypes = require('..')

describe('mimeTypes', function () {
  describe('.charset(type)', function () {
    it('should return "UTF-8" for "text/html"', function () {
      assert.strictEqual(mimeTypes.charset('text/html'), 'UTF-8')
    })
  })
})
"#,
    );
    assert_eq!(assertions.len(), 1, "{assertions:?}");
    let assertion = &assertions[0];
    assert_oracle(
        assertion,
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "assert.strictEqual(...)",
    );
    assert_eq!(assertion.matcher, "strictEqual");
    assert_eq!(
        assertion.observed_expression.as_deref(),
        Some("mimeTypes.charset('text/html')")
    );
    assert_eq!(
        assertion.expected_value_or_variant.as_deref(),
        Some("'UTF-8'")
    );
    assert_eq!(assertion.oracle_confidence, OracleConfidence::High);
    assert_eq!(assertion.line, 8);
}

/// The yargs-parser shape: a named ESM import of one assert method, called
/// bare, including a renamed import.
#[test]
fn named_assert_method_imports_are_exact_value_oracles() {
    let assertions = only_assertions(
        "test/parser.test.ts",
        r#"
import { strictEqual } from 'assert'
import { deepStrictEqual as same } from 'node:assert'
import { parse } from '../src/parse'

it('parses flags', () => {
  strictEqual(parse('--x').x, true)
  same(parse('--y 1'), { y: 1 })
})
"#,
    );
    assert_eq!(assertions.len(), 2, "{assertions:?}");
    assert_oracle(
        &assertions[0],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "strictEqual(...)",
    );
    assert_eq!(
        assertions[0].observed_expression.as_deref(),
        Some("parse('--x').x")
    );
    assert_oracle(
        &assertions[1],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "same(...)",
    );
    assert_eq!(assertions[1].matcher, "deepStrictEqual");
    assert_eq!(
        assertions[1].expected_value_or_variant.as_deref(),
        Some("{ y: 1 }")
    );
}

/// Every recognised `node:assert/strict` method maps to its oracle family;
/// the bare callable `assert(value)` is smoke; a truthiness assertion's
/// message argument is never read as an expected value.
#[test]
fn node_assert_method_table_maps_oracle_families() {
    let assertions = only_assertions(
        "test/score.test.mjs",
        r#"
import assert from 'node:assert/strict'
import test from 'node:test'

test('score', async () => {
  assert.deepStrictEqual(score(1), [1])
  assert.notStrictEqual(score(2), 3)
  assert.ok(score(3), 'must be truthy')
  assert.throws(() => score(-1))
  await assert.rejects(scoreAsync(-1))
  assert.match(label(1), /one/)
  assert(score(4))
  assert.fooBar(score(5), 6)
})
"#,
    );
    let summary: Vec<(String, OracleKind, String)> = assertions
        .iter()
        .map(|assertion| {
            (
                assertion.matcher.clone(),
                assertion.oracle_kind.clone(),
                assertion_oracle_text(assertion),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                "deepStrictEqual".to_string(),
                OracleKind::ExactValue,
                "assert.deepStrictEqual(...)".to_string()
            ),
            (
                "notStrictEqual".to_string(),
                OracleKind::RelationalCheck,
                "assert.notStrictEqual(...)".to_string()
            ),
            (
                "ok".to_string(),
                OracleKind::SmokeOnly,
                "assert.ok(...)".to_string()
            ),
            (
                "throws".to_string(),
                OracleKind::BroadError,
                "assert.throws(...)".to_string()
            ),
            (
                "rejects".to_string(),
                OracleKind::BroadError,
                "assert.rejects(...)".to_string()
            ),
            (
                "match".to_string(),
                OracleKind::RelationalCheck,
                "assert.match(...)".to_string()
            ),
            (
                "ok".to_string(),
                OracleKind::SmokeOnly,
                "assert(...)".to_string()
            ),
        ],
        "unknown `assert.fooBar` must not be credited"
    );
    // `assert.ok(value, 'message')`: the message is not an expected value.
    assert!(assertions[2].expected_value_or_variant.is_none());
    assert!(!assertions[2].has_dynamic_matcher_arg);
    // `assert.match(value, /re/)`: a regex expected side is dynamic.
    assert!(assertions[5].has_dynamic_matcher_arg);
}

/// chai's TDD `assert`, destructured from `require('chai')` or read from a
/// chai namespace.
#[test]
fn chai_assert_interface_is_credited() {
    let assertions = only_assertions(
        "test/cart.spec.js",
        r#"
const { assert } = require('chai')
const chai = require('chai')

it('totals', function () {
  assert.equal(total([0, 1]), 1)
  assert.isTrue(isEmpty([]))
  chai.assert.deepEqual(items(), ['a'])
})
"#,
    );
    assert_eq!(assertions.len(), 3, "{assertions:?}");
    // chai's `assert.equal` is loose `==` (#4638 review): relational, not an
    // exact value, while `1 == true` (RIPR-SPEC-0247 rule 2). Its
    // `deepEqual` is strict deep equality.
    assert_oracle(
        &assertions[0],
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
        "assert.equal(...)",
    );
    assert_oracle(
        &assertions[1],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "assert.isTrue(...)",
    );
    assert_oracle(
        &assertions[2],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "chai.assert.deepEqual(...)",
    );
}

/// chai's BDD `expect` chains, bound by an ESM import.
#[test]
fn chai_expect_chains_map_oracle_families() {
    let assertions = only_assertions(
        "test/cart.spec.ts",
        r#"
import { expect } from 'chai'

it('totals', () => {
  expect(total([1, 2])).to.equal(3)
  expect(items()).to.deep.equal(['a'])
  expect(items()).to.eql(['a'])
  expect(isEmpty([])).to.be.true
  expect(() => total(null)).to.throw()
  expect(label(1)).to.include('one')
  expect(total([])).to.not.equal(1)
  expect(total([])).to.be.a('number')
})
"#,
    );
    let summary: Vec<(OracleKind, String)> = assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion_oracle_text(assertion),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                OracleKind::ExactValue,
                "expect(...).to.equal(...)".to_string()
            ),
            (
                OracleKind::ExactValue,
                "expect(...).to.deep.equal(...)".to_string()
            ),
            (
                OracleKind::ExactValue,
                "expect(...).to.eql(...)".to_string()
            ),
            (OracleKind::ExactValue, "expect(...).to.be.true".to_string()),
            (
                OracleKind::BroadError,
                "expect(...).to.throw(...)".to_string()
            ),
            (
                OracleKind::RelationalCheck,
                "expect(...).to.include(...)".to_string()
            ),
            (
                OracleKind::RelationalCheck,
                "expect(...).to.not.equal(...)".to_string()
            ),
        ],
        "unrecognised chai terminal `.a(...)` must not be credited"
    );
    assert_eq!(
        assertions[0].observed_expression.as_deref(),
        Some("total([1, 2])")
    );
    assert_eq!(
        assertions[0].expected_value_or_variant.as_deref(),
        Some("3")
    );
    assert_eq!(assertions[0].oracle_strength, OracleStrength::Strong);
}

/// Collection shape and equality observe different facts about the same receiver.
#[test]
fn chai_collection_observers_preserve_receiver_and_cardinality() {
    let assertions = only_assertions(
        "test/emitter.spec.ts",
        r#"
import { expect } from 'chai'
it('reads the receivers', () => {
  expect(inst.values()).to.be.empty
  expect(other.values()).to.have.lengthOf(2)
  expect(inst.values()).to.deep.equal(['a', 'b'])
  expect(inst.values()).to.be.empty()
})
"#,
    );
    assert_eq!(assertions.len(), 3, "{assertions:?}");
    assert_oracle(
        &assertions[0],
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
        "expect(...).to.be.empty",
    );
    assert_eq!(
        assertions[0].observed_expression.as_deref(),
        Some("inst.values()")
    );
    assert_eq!(assertions[0].expected_value_or_variant, None);
    assert_oracle(
        &assertions[1],
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
        "expect(...).to.have.lengthOf(...)",
    );
    assert_eq!(
        assertions[1].observed_expression.as_deref(),
        Some("other.values()")
    );
    assert_eq!(
        assertions[1].expected_value_or_variant.as_deref(),
        Some("2")
    );
    assert_oracle(
        &assertions[2],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "expect(...).to.deep.equal(...)",
    );
    let other_library = only_assertions(
        "test/helper.spec.ts",
        "import { expect } from './helper';\nit('checks', () => { expect(items()).to.be.empty; });",
    );
    assert!(other_library.is_empty(), "{other_library:?}");
}

/// `var expect = require('chai').expect` — the member-of-require form the
/// import extractor does not record.
#[test]
fn chai_expect_from_require_member_is_credited() {
    let assertions = only_assertions(
        "test/cart.spec.js",
        r#"
var expect = require('chai').expect

it('totals', function () {
  expect(total([1, 2])).to.equal(3)
})
"#,
    );
    assert_eq!(assertions.len(), 1, "{assertions:?}");
    assert_oracle(
        &assertions[0],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "expect(...).to.equal(...)",
    );
}

/// Negative: helpers the file declares itself (or imports from elsewhere) are
/// not assertion libraries, so nothing is credited.
#[test]
fn local_or_foreign_assert_helpers_are_not_credited() {
    let assertions = only_assertions(
        "test/cart.test.ts",
        r#"
import { equal } from './helpers'

function assert(value) { return value }
assert.strictEqual = (a, b) => a === b
function strictEqual(a, b) { return a === b }

it('totals', () => {
  assert(total([1]))
  assert.strictEqual(total([1, 2]), 3)
  strictEqual(total([1, 2]), 3)
  equal(total([1, 2]), 3)
})
"#,
    );
    assert!(
        assertions.is_empty(),
        "non-imported helpers must not be credited: {assertions:?}"
    );
}

/// Vitest exports chai's TDD `assert` (`declare const assert: Chai.Assert`),
/// so `import { assert } from "vitest"` reads like chai's own (#20504; the
/// jshttp/content-type suites, where 279 caught Stryker mutants read weak).
#[test]
fn vitest_assert_import_is_chai_assert() {
    let assertions = only_assertions(
        "src/parse.spec.ts",
        r#"
import { describe, it, assert } from "vitest";
import { assert as check } from "vitest";

it("parses", () => {
  assert.deepEqual(parse("text/html"), { type: "text/html" });
  assert.strictEqual(format(input), "text/html");
  assert.equal(count(input), 1);
  check.deepEqual(parse(""), { type: "" });
});
"#,
    );
    assert_eq!(assertions.len(), 4, "{assertions:?}");
    assert_oracle(
        &assertions[0],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "assert.deepEqual(...)",
    );
    assert_oracle(
        &assertions[1],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "assert.strictEqual(...)",
    );
    // chai's `assert.equal` is loose `==`, as on chai's own import.
    assert_oracle(
        &assertions[2],
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
        "assert.equal(...)",
    );
    assert_oracle(
        &assertions[3],
        OracleKind::ExactValue,
        OracleStrength::Strong,
        "check.deepEqual(...)",
    );
}

/// Negative: only a value import of Vitest's own `assert` export binds. A
/// type-only import, a re-export, another runner module, a namespace member
/// and a test-body redeclaration reach no chai assert.
#[test]
fn vitest_assert_needs_an_actual_value_import_of_that_export() {
    for (label, header, body) in [
        (
            "type-only declaration",
            "import type { assert } from \"vitest\";",
            "assert.deepEqual(parse(\"\"), {});",
        ),
        (
            "type-only specifier",
            "import { type assert, it } from \"vitest\";",
            "assert.deepEqual(parse(\"\"), {});",
        ),
        (
            "re-export only",
            "export { assert } from \"vitest\";",
            "assert.deepEqual(parse(\"\"), {});",
        ),
        (
            "jest globals",
            "import { assert } from \"@jest/globals\";",
            "assert.deepEqual(parse(\"\"), {});",
        ),
        (
            "another export under the name",
            "import { expectTypeOf as assert } from \"vitest\";",
            "assert.deepEqual(parse(\"\"), {});",
        ),
        (
            "redeclared in the test body",
            "import { assert } from \"vitest\";",
            "const assert = { deepEqual() {} }; assert.deepEqual(parse(\"\"), {});",
        ),
    ] {
        let source = format!("{header}\n\nit(\"parses\", () => {{\n  {body}\n}});\n");
        let assertions = only_assertions("src/parse.spec.ts", &source);
        assert!(assertions.is_empty(), "{label}: {assertions:?}");
    }
}

/// Negative: Jest's `expect` keeps its own mapping, and chai chain syntax on
/// it (a `TypeError` at run time) is not credited.
#[test]
fn jest_expect_is_unchanged_and_not_read_as_chai() {
    let assertions = only_assertions(
        "test/cart.test.ts",
        r#"
import { expect, it } from '@jest/globals'

it('totals', () => {
  expect(total([1, 2])).toBe(3)
  expect(total([1, 2])).to.equal(3)
})
"#,
    );
    assert_eq!(assertions.len(), 1, "{assertions:?}");
    assert_eq!(assertions[0].matcher, "toBe");
    assert_eq!(assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(assertions[0].rendered_call, None);
    assert_eq!(
        assertion_oracle_text(&assertions[0]),
        "expect(...).toBe(...)"
    );
}

/// Vitest's `expect` is built on chai and answers both APIs (#19166): the
/// chai chain reads as it does on chai's own `expect`, and the Jest matchers
/// beside it are unchanged.
#[test]
fn vitest_expect_reads_chai_chains_beside_jest_matchers() {
    let assertions = only_assertions(
        "test/cart.test.ts",
        r#"
import { expect, it } from 'vitest'

it('totals', () => {
  expect(total([1, 2])).toBe(3)
  expect(total([1, 2])).to.equal(3)
  expect(items()).to.deep.equal(['a'])
  expect(isEmpty([])).to.be.true
  expect(total([])).not.to.equal(1)
  expect(total([])).not.toBe(1)
  expect(total([])).to.be.a('number')
})
"#,
    );
    let summary: Vec<(OracleKind, OracleStrength, String)> = assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion.oracle_strength.clone(),
                assertion_oracle_text(assertion),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                OracleKind::ExactValue,
                OracleStrength::Strong,
                "expect(...).toBe(...)".to_string()
            ),
            (
                OracleKind::ExactValue,
                OracleStrength::Strong,
                "expect(...).to.equal(...)".to_string()
            ),
            (
                OracleKind::ExactValue,
                OracleStrength::Strong,
                "expect(...).to.deep.equal(...)".to_string()
            ),
            (
                OracleKind::ExactValue,
                OracleStrength::Strong,
                "expect(...).to.be.true".to_string()
            ),
            (
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
                "expect(...).not.to.equal(...)".to_string()
            ),
            (
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
                "expect(...).toBe(...)".to_string()
            ),
        ],
        "an unknown chai terminal earns nothing"
    );
}

/// `expect.extend` can replace a chai terminal with a matcher that always
/// passes, so a file that extends its Vitest `expect` gets no chai reading;
/// the Jest matchers beside it are unchanged. An aliased binding is read,
/// and a type-only import binds nothing.
#[test]
fn extended_or_type_only_vitest_expect_reads_no_chai_chain() {
    let extended = only_assertions(
        "test/cart.test.ts",
        r#"
import { expect, it } from 'vitest'

expect.extend({ equal: () => ({ pass: true, message: () => '' }) })

it('totals', () => {
  expect(total([1, 2])).to.equal(3)
  expect(total([1, 2])).toBe(3)
})
"#,
    );
    assert_eq!(
        extended
            .iter()
            .map(assertion_oracle_text)
            .collect::<Vec<_>>(),
        vec!["expect(...).toBe(...)".to_string()]
    );
    let aliased = only_assertions(
        "test/cart.test.ts",
        r#"
import { expect as check, it } from 'vitest'

it('totals', () => {
  check(total([1, 2])).to.equal(3)
})
"#,
    );
    assert_eq!(
        aliased
            .iter()
            .map(|assertion| (
                assertion.oracle_kind.clone(),
                assertion_oracle_text(assertion)
            ))
            .collect::<Vec<_>>(),
        vec![(
            OracleKind::ExactValue,
            "check(...).to.equal(...)".to_string()
        )]
    );
    let type_only = only_assertions(
        "test/cart.test.ts",
        r#"
import { it } from 'vitest'
import type { expect } from 'vitest'

it('totals', () => {
  expect(total([1, 2])).to.equal(3)
})
"#,
    );
    assert!(type_only.is_empty(), "{type_only:?}");
}

/// A chai equality gets the caps `toBe` gets: a self-comparing dynamic
/// expected, a top-level asymmetric matcher and an equality on a derived
/// property are partial checks on Vitest's `expect` and on chai's own. A
/// literal expected on the plain value stays exact.
#[test]
fn chai_equality_partial_checks_are_capped_like_to_be() {
    for module in ["vitest", "chai"] {
        let source = format!(
            r#"
import {{ expect }} from '{module}'

it('totals', () => {{
  const a = total([1, 2])
  expect(a).to.equal(a)
  expect([total([1, 2])].length).to.equal(1)
  expect(typeof total([1, 2])).to.deep.equal('number')
  expect(total([1, 2])).to.eql(expect.any(Number))
  expect(a).to.equal(3)
}})
"#
        );
        let assertions = only_assertions("test/cart.test.ts", &source);
        let summary: Vec<(OracleKind, OracleStrength)> = assertions
            .iter()
            .map(|assertion| {
                (
                    assertion.oracle_kind.clone(),
                    assertion.oracle_strength.clone(),
                )
            })
            .collect();
        let partial = (OracleKind::RelationalCheck, OracleStrength::Weak);
        assert_eq!(
            summary,
            vec![
                partial.clone(),
                partial.clone(),
                partial.clone(),
                partial,
                (OracleKind::ExactValue, OracleStrength::Strong),
            ],
            "{module}"
        );
    }
}

/// A test body that shadows the Vitest binding gets no chai reading.
#[test]
fn shadowed_vitest_expect_reads_no_chai_chain() {
    let assertions = only_assertions(
        "test/cart.test.ts",
        r#"
import { expect, it } from 'vitest'

it('totals', () => {
  const expect = (value: unknown) => ({ to: { equal: (_: unknown) => value } })
  expect(total([1, 2])).to.equal(3)
})
"#,
    );
    assert!(assertions.is_empty(), "{assertions:?}");
}

/// #17786: only a Jest-style matcher call lets advice name `toBe`. A
/// `node:assert`, chai or AVA assertion has no such method, so the
/// missing-check line names the test's own assertion library instead.
#[test]
fn advice_names_jest_matchers_only_for_jest_style_assertions() {
    for (label, source, jest_form) in [
        (
            "jest matcher",
            "import { expect, it } from 'vitest'\nit('s', () => { expect(score(1)).toBeGreaterThan(0) })\n",
            true,
        ),
        (
            "jest negated matcher",
            "import { expect, it } from 'vitest'\nit('s', () => { expect(score(1)).not.toBe(0) })\n",
            true,
        ),
        (
            "jest awaited rejection matcher",
            "import { expect, it } from 'vitest'\nit('s', async () => { await expect(score(1)).rejects.toThrow() })\n",
            true,
        ),
        (
            "node:assert",
            "import assert from 'node:assert/strict'\nit('s', () => { assert.notEqual(score(1), 0) })\n",
            false,
        ),
        (
            "chai expect chain",
            "import { expect } from 'chai'\nit('s', () => { expect(score(1)).to.be.ok })\n",
            false,
        ),
        (
            "ava",
            "import test from 'ava'\ntest('s', (t) => { t.truthy(score(1)) })\n",
            false,
        ),
    ] {
        let assertions = only_assertions("test/score.test.js", source);
        assert_eq!(assertions.len(), 1, "{label}: {assertions:?}");
        assert_eq!(
            assertion_is_jest_matcher_form(&assertions[0]),
            jest_form,
            "{label}: {assertions:?}"
        );
        let missing = weak_oracle_missing_summary(
            "score",
            &OracleKind::RelationalCheck,
            &ProbeFamily::ReturnValue,
            None,
            jest_form,
            false,
            None,
        );
        assert_eq!(missing.contains("`toBe`"), jest_form, "{label}: {missing}");
        assert_eq!(
            missing.contains("from the test's own assertion library"),
            !jest_form,
            "{label}: {missing}"
        );
    }
}

/// End to end: a mocha test asserting the owner's return value with
/// `assert.strictEqual` exposes a changed return, where it was previously
/// weakly exposed with an `unknown` oracle.
#[test]
fn assert_strict_equal_exposes_changed_return_value() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/mime.js"),
        "function charset(type) {\n  if (!type) return false\n  return 'UTF-8'\n}\nmodule.exports = { charset }\n",
    );
    let tests = extract_tests(
        Path::new("test/mime.test.js"),
        r#"
var assert = require('assert')
var mimeTypes = require('../src/mime')

describe('mimeTypes', function () {
  it('returns UTF-8 for text/html', function () {
    assert.strictEqual(mimeTypes.charset('text/html'), 'UTF-8')
  })
})
"#,
    );
    let finding = classify_change(
        Path::new("src/mime.js"),
        3,
        "  return 'UTF-8'",
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "expected a TypeScript preview finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_oracle_observed: mimeTypes.charset('text/html')")),
        "{:?}",
        finding.evidence
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("strongest extracted oracle is `unknown`")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

/// Negative (#4638 review): an imported assertion binding re-declared in the
/// test body no longer reaches the library, so the local helper is not
/// credited.
#[test]
fn assertion_binding_shadowed_in_test_body_is_not_credited() {
    let assertions = only_assertions(
        "test/cart.test.js",
        r#"
const assert = require('node:assert')
const { strictEqual } = require('node:assert')
const { expect } = require('chai')

it('totals', () => {
  const assert = { strictEqual: () => {} }
  function strictEqual() {}
  const expect = () => ({ to: { equal: () => {} } })
  assert.strictEqual(total([1, 2]), 3)
  strictEqual(total([1, 2]), 3)
  expect(total([1, 2])).to.equal(3)
})
"#,
    );
    assert!(assertions.is_empty(), "{assertions:?}");
}

/// Negative (#4638 re-review): a destructured or inline test-body declaration
/// shadows the imported binding too. The line-start text guard misses both;
/// the AST walk over the body's declarations catches them.
#[test]
fn assertion_binding_shadowed_by_destructured_or_inline_declaration_is_not_credited() {
    let assertions = only_assertions(
        "test/cart.test.js",
        r#"
const assert = require('node:assert')
const { strictEqual } = require('node:assert')

it('totals', () => {
  const { assert } = helpers
  if (ready) { const strictEqual = () => {}; strictEqual(total([1, 2]), 3) }
  assert.strictEqual(total([1, 2]), 3)
})
"#,
    );
    assert!(assertions.is_empty(), "{assertions:?}");
}

/// Negative (#4638 review): a declaration in an enclosing describe body
/// shadows the imported binding for every test inside it; a sibling describe
/// without the declaration still credits the import (positive control).
#[test]
fn assertion_binding_shadowed_in_enclosing_describe_is_not_credited() {
    let tests = extract_tests(
        Path::new("test/cart.test.js"),
        r#"
const assert = require('node:assert')
const { strictEqual } = require('node:assert')
const { expect } = require('chai')

describe('shadowed', () => {
  const assert = { strictEqual: () => {} }
  const strictEqual = () => {}
  let expect
  describe('inner', () => {
    it('totals', () => {
      assert.strictEqual(total([1, 2]), 3)
      strictEqual(total([1, 2]), 3)
      expect(total([1, 2])).to.equal(3)
    })
  })
})
describe('control', () => {
  it('totals', () => {
    assert.strictEqual(total([1, 2]), 3)
    strictEqual(total([1, 2]), 3)
    expect(total([1, 2])).to.equal(3)
  })
})
"#,
    );
    assert_eq!(tests.len(), 2, "{tests:?}");
    assert_eq!(tests[0].name, "shadowed inner totals");
    assert!(tests[0].assertions.is_empty(), "{:?}", tests[0].assertions);
    assert_eq!(tests[1].name, "control totals");
    assert_eq!(tests[1].assertions.len(), 3, "{:?}", tests[1].assertions);
}

/// Negative (#4638 review): a test or describe callback parameter named like
/// the imported binding shadows it. A bare first test parameter with that
/// name is also not read as an AVA / tape receiver: mocha passes `done`
/// there, so the call is credited through neither route.
#[test]
fn assertion_binding_shadowed_by_callback_parameter_is_not_credited() {
    let tests = extract_tests(
        Path::new("test/cart.test.js"),
        r#"
const assert = require('node:assert')
const { strictEqual } = require('node:assert')
const { expect } = require('chai')

it('test parameters', ({ assert, strictEqual, expect }) => {
  assert.strictEqual(total([1, 2]), 3)
  strictEqual(total([1, 2]), 3)
  expect(total([1, 2])).to.equal(3)
})
it('first parameter', function (assert) {
  assert.strictEqual(total([1, 2]), 3)
})
describe.each([[1]])('describe parameters', (assert, strictEqual, expect) => {
  it('totals', () => {
    assert.strictEqual(total([1, 2]), 3)
    strictEqual(total([1, 2]), 3)
    expect(total([1, 2])).to.equal(3)
  })
})
"#,
    );
    assert_eq!(tests.len(), 3, "{tests:?}");
    assert!(
        tests.iter().all(|test| test.assertions.is_empty()),
        "{tests:?}"
    );
}

/// Loose equality is not an exact-value oracle (#4638 review): legacy
/// `node:assert` `equal` / `deepEqual` compare with `==` and stay relational,
/// while the same methods bound from `node:assert/strict`, `assert/strict` or
/// the `strict` export are strict and pin the exact value. `strictEqual` /
/// `deepStrictEqual` stay exact everywhere.
#[test]
fn loose_equality_is_graded_by_assert_api() {
    let grades = |source: &str| -> Vec<(String, OracleKind, OracleStrength)> {
        only_assertions("test/calc.test.mjs", source)
            .into_iter()
            .map(|assertion| {
                (
                    assertion_oracle_text(&assertion),
                    assertion.oracle_kind,
                    assertion.oracle_strength,
                )
            })
            .collect()
    };
    let legacy = grades(
        r#"
import assert from 'node:assert'
import { equal, deepEqual as same, strictEqual } from 'assert'

it('adds', () => {
  assert.equal(add(0, 1), 1)
  assert.deepEqual(pair(), [1, 2])
  equal(add(0, 1), 1)
  same(pair(), [1, 2])
  strictEqual(add(1, 2), 3)
  assert.deepStrictEqual(pair(), [1, 2])
})
"#,
    );
    let relational = (OracleKind::RelationalCheck, OracleStrength::Weak);
    let exact = (OracleKind::ExactValue, OracleStrength::Strong);
    let expected: Vec<(String, OracleKind, OracleStrength)> = [
        ("assert.equal(...)", relational.clone()),
        ("assert.deepEqual(...)", relational.clone()),
        ("equal(...)", relational.clone()),
        ("same(...)", relational),
        ("strictEqual(...)", exact.clone()),
        ("assert.deepStrictEqual(...)", exact.clone()),
    ]
    .into_iter()
    .map(|(text, (kind, strength))| (text.to_string(), kind, strength))
    .collect();
    assert_eq!(legacy, expected);

    let strict = grades(
        r#"
import assert from 'node:assert/strict'
import { equal } from 'assert/strict'
import { strict as strictAssert } from 'node:assert'
const legacyStrict = require('assert').strict

it('adds', () => {
  assert.equal(add(1, 2), 3)
  assert.deepEqual(pair(), [1, 2])
  equal(add(1, 2), 3)
  strictAssert.equal(add(1, 2), 3)
  legacyStrict.deepEqual(pair(), [1, 2])
})
"#,
    );
    assert_eq!(strict.len(), 5, "{strict:?}");
    assert!(
        strict
            .iter()
            .all(|(_, kind, strength)| (kind.clone(), strength.clone()) == exact),
        "{strict:?}"
    );
}

/// `equal` of the strict module is its `strictEqual`, so it compares objects by
/// identity too. The loose `equal`, chai's `equal` and `deepEqual` do not.
#[test]
fn equal_of_the_strict_module_compares_as_strict_equal_does() {
    let flags = |import: &str, call: &str| -> Vec<bool> {
        only_assertions(
            "test/calc.test.mjs",
            &format!("{import}\nit('adds', () => {{\n  {call}(add(1, 2), 3)\n}})\n"),
        )
        .iter()
        .map(|assertion| assertion.compares_reference_identity)
        .collect()
    };
    for (import, call, strict) in [
        (
            "import assert from 'node:assert/strict'",
            "assert.equal",
            true,
        ),
        ("import { equal } from 'assert/strict'", "equal", true),
        (
            "const assert = require('node:assert').strict",
            "assert.equal",
            true,
        ),
        ("import assert from 'node:assert'", "assert.equal", false),
        ("import { assert } from 'chai'", "assert.equal", false),
        (
            "import assert from 'node:assert/strict'",
            "assert.deepEqual",
            false,
        ),
        (
            "import assert from 'node:assert/strict'",
            "assert.notEqual",
            false,
        ),
    ] {
        assert_eq!(flags(import, call), [strict], "{import}: {call}");
    }
}

/// Positive control (#4638 review): an AVA / tape receiver that does not
/// collide with an imported assertion binding keeps its own mapping.
#[test]
fn non_colliding_receiver_keeps_its_mapping() {
    let assertions = only_assertions(
        "test/cart.test.js",
        r#"
const assert = require('node:assert')

test('receiver', (t) => {
  t.is(total([1, 2]), 3)
})
"#,
    );
    assert_eq!(assertions.len(), 1, "{assertions:?}");
    assert_eq!(assertions[0].matcher, "is");
    assert_eq!(assertions[0].oracle_kind, OracleKind::ExactValue);
}

/// RIPR-SPEC-0243 rule 10 (example 14): a non-negated chai `throw` with one
/// string literal, a PascalCase class, or a class and a string literal pins
/// the error; no argument, `not`, a regex, a lowercase reference, a
/// dynamic message and a third argument stay broad.
#[test]
fn chai_throw_string_literal_is_exact_error_variant() {
    let assertions = only_assertions(
        "test/parse.test.ts",
        r#"
import { expect } from "chai";
import { parse } from "../src/parse";

it("parse", () => {
  expect(() => parse("")).to.throw("blank");
  expect(() => parse("")).to.throw(TypeError);
  expect(() => parse("")).to.throw(TypeError, "blank");
  expect(() => parse("")).to.throw();
  expect(() => parse("x")).to.not.throw("blank");
  expect(() => parse("x")).to.not.throw(TypeError, "blank");
  expect(() => parse("")).to.throw(/blank/);
  expect(() => parse("")).to.throw(errorClass);
  expect(() => parse("")).to.throw(TypeError, message);
  expect(() => parse("")).to.throw(TypeError, /blank/);
  expect(() => parse("")).to.throw(TypeError, "blank", "extra");
});
"#,
    );
    assert_eq!(assertions.len(), 11, "{assertions:?}");
    for (index, rendered) in [
        (0, "expect(...).to.throw(\"blank\")"),
        (1, "expect(...).to.throw(TypeError)"),
        (2, "expect(...).to.throw(TypeError, \"blank\")"),
    ] {
        assert_oracle(
            &assertions[index],
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
            rendered,
        );
    }
    for broad in &assertions[3..] {
        assert_eq!(broad.oracle_kind, OracleKind::BroadError, "{broad:?}");
        assert_eq!(broad.oracle_strength, OracleStrength::Weak, "{broad:?}");
        assert!(broad.error_payload.is_none(), "{broad:?}");
    }
}

/// RIPR-SPEC-0243 rule 10 (examples 34, 35): `node:assert` `throws` with an
/// anchored regex and `rejects` with a literal `message` object pin the
/// error; an unanchored or alternating regex, an object without `message`
/// and a string second argument (the assertion's own message) stay broad.
#[test]
fn node_assert_anchored_regex_and_message_object_are_exact_error_variants() {
    let assertions = only_assertions(
        "test/parse.test.ts",
        r#"
import test from "node:test";
import assert from "node:assert";
import { parse, charge } from "../src/parse";

test("parse", async () => {
  assert.throws(() => parse(""), /^Error: blank$/);
  await assert.rejects(charge(-1), { message: "charge must be positive" });
  assert.throws(() => parse(""), /blank/);
  assert.throws(() => parse(""), /^Error: (empty|blank)$/);
  await assert.rejects(charge(-1), { name: "Error" });
  assert.throws(() => parse(""), "blank");
  assert.throws(() => parse(""), /^Error: blank$/i);
  assert.throws(() => parse(""), /^.*$/);
  assert.throws(() => parse(""), /^Error: [\s\S]+$/);
  assert.throws(() => parse(""), /^.{0,}$/);
  assert.throws(() => parse(""), /^(?:.)*$/);
  assert.throws(() => parse(""), /^Error: \S+$/);
});
"#,
    );
    assert_eq!(assertions.len(), 12, "{assertions:?}");
    assert_oracle(
        &assertions[0],
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
        "assert.throws(..., /^Error: blank$/)",
    );
    assert_oracle(
        &assertions[1],
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
        "assert.rejects(..., { message: \"charge must be positive\" })",
    );
    // RIPR-SPEC-0243 rule 20: an unanchored regex of plain text is a
    // substring test of `String(err)`; the change guard decides credit.
    assert_oracle(
        &assertions[2],
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
        "assert.throws(..., /blank/)",
    );
    for broad in &assertions[3..] {
        assert_eq!(broad.oracle_kind, OracleKind::BroadError, "{broad:?}");
        assert!(broad.error_payload.is_none(), "{broad:?}");
    }
}

/// RIPR-SPEC-0243 rule 10: `assert.match` with a regex that matches one
/// string (anchored, plain text, no flags but `u`) is a string equality
/// check; any wider regex stays a weak relational check.
#[test]
fn node_assert_match_anchored_plain_regex_is_exact_value() {
    let assertions = only_assertions(
        "test/slug.test.ts",
        r#"
import test from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slugify";

test("slug", () => {
  assert.match(slugify("Hello World"), /^hello-world$/);
  assert.match(slugify("Hello World"), /hello-world/);
  assert.match(slugify("Hello World"), /^hello-world$/i);
  assert.match(slugify("Hello World"), /^hello.world$/);
  assert.match(slugify("Hello World"), /^hello-(world|there)$/);
  assert.match(slugify("Hello World"), pattern);
  assert.doesNotMatch(slugify("Hello World"), /^hello-world$/);
});
"#,
    );
    assert_eq!(assertions.len(), 7, "{assertions:?}");
    assert_eq!(assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(assertions[0].oracle_strength, OracleStrength::Strong);
    assert_eq!(
        assertions[0].expected_value_or_variant.as_deref(),
        Some("\"hello-world\"")
    );
    for weak in &assertions[1..] {
        assert_eq!(weak.oracle_kind, OracleKind::RelationalCheck, "{weak:?}");
        assert_eq!(weak.oracle_strength, OracleStrength::Weak, "{weak:?}");
    }
}

/// chai's `assert.throws(fn, "msg")` has a different signature: rule 10
/// does not apply to it.
#[test]
fn chai_assert_throws_stays_broad() {
    let assertions = only_assertions(
        "test/parse.test.ts",
        r#"
import { assert } from "chai";
import { parse } from "../src/parse";

it("parse", () => {
  assert.throws(() => parse(""), /^blank$/);
});
"#,
    );
    assert_eq!(assertions.len(), 1, "{assertions:?}");
    assert_eq!(assertions[0].oracle_kind, OracleKind::BroadError);
}

/// RIPR-SPEC-0243 rule 3 (examples 7, 8, 9): a bare `expect` is read as the
/// Jest/Vitest matcher API only when it is the runner's.
#[test]
fn only_a_test_runner_expect_reads_jest_matchers() {
    let count = |source: &str| only_assertions("test/lib.test.ts", source).len();
    // Unbound global and a runner import: read.
    assert_eq!(
        count(
            "import { price } from \"../src/lib\";\ntest(\"p\", () => { expect(price(150)).toBe(130); });\n"
        ),
        1
    );
    assert_eq!(
        count(
            "import { expect, test } from \"vitest\";\nimport { price } from \"../src/lib\";\ntest(\"p\", () => { expect(price(150)).toBe(130); });\n"
        ),
        1
    );
    // Vitest test-context destructuring: read.
    assert_eq!(
        count(
            "import { test } from \"vitest\";\nimport { price } from \"../src/lib\";\ntest(\"p\", ({ expect }) => { expect(price(150)).toBe(130); });\n"
        ),
        1
    );
    // File-level local `expect`: not read.
    assert_eq!(
        count(
            "import { price } from \"../src/lib\";\nconst expect = (x: unknown) => ({ toBe(_: unknown) {} });\ntest(\"p\", () => { expect(price(150)).toBe(999); });\n"
        ),
        0
    );
    // chai's `expect` has no `toBe`: not read through the Jest table.
    assert_eq!(
        count(
            "import { expect } from \"chai\";\nimport { price } from \"../src/lib\";\nit(\"p\", () => { expect(price(150)).toBe(130); });\n"
        ),
        0
    );
    // A test-body declaration and another parameter shadow it too.
    assert_eq!(
        count(
            "import { price } from \"../src/lib\";\ntest(\"p\", () => { const expect = (x: unknown) => x; expect(price(150)).toBe(130); });\n"
        ),
        0
    );
    assert_eq!(
        count(
            "import { price } from \"../src/lib\";\ntest(\"p\", (expect) => { expect(price(150)).toBe(130); });\n"
        ),
        0
    );
}

/// RIPR-SPEC-0252 rule 1: `t.assert.<method>` on a `node:test` context reads
/// as legacy `node:assert`. `equal` is loose, so it is strong only against a
/// literal coercion cannot reach (RIPR-SPEC-0247 rule 2).
#[test]
fn node_test_context_assert_reads_as_legacy_node_assert() {
    let cases: [(&str, &str, OracleKind, OracleStrength, &str); 13] = [
        (
            "loose equal against a number",
            "t.assert.equal(lateFee(10), 20);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t.assert.equal(...)",
        ),
        (
            "strictEqual",
            "t.assert.strictEqual(lateFee(10), 20);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t.assert.strictEqual(...)",
        ),
        (
            "deepStrictEqual",
            "t.assert.deepStrictEqual(lateFee(10), 20);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t.assert.deepStrictEqual(...)",
        ),
        (
            "loose equal against a test-local literal const",
            "const want = 20;\n  t.assert.equal(lateFee(10), want);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t.assert.equal(...)",
        ),
        (
            "loose equal against a let variable stays weak",
            "let want = 20;\n  t.assert.equal(lateFee(10), want);",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            "t.assert.equal(...)",
        ),
        (
            "string-literal computed member",
            "t[\"assert\"].equal(lateFee(10), 20);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t[\"assert\"].equal(...)",
        ),
        (
            "single-quoted computed member",
            "t['assert'].equal(lateFee(10), 20);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t[\"assert\"].equal(...)",
        ),
        (
            "awaited subtest reads its own literal const",
            "await t.test(\"sub\", (t2) => {\n    const want = 20;\n    t2.assert.equal(lateFee(10), want);\n  });",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t2.assert.equal(...)",
        ),
        (
            "awaited subtest does not read the parent's const",
            "const want = 20;\n  await t.test(\"sub\", (t2) => {\n    t2.assert.equal(lateFee(10), want);\n  });",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            "t2.assert.equal(...)",
        ),
        (
            "assertion inside try does not read the body's const",
            "const want = 20;\n  try {\n    t.assert.equal(lateFee(10), want);\n  } finally {}",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
            "t.assert.equal(...)",
        ),
        (
            "anchored throws pins the error",
            "t.assert.throws(() => lateFee(-1), /^Error: days must be positive$/);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
            "t.assert.throws(..., /^Error: days must be positive$/)",
        ),
        (
            "awaited rejects with a literal message object",
            "await t.assert.rejects(async () => lateFee(-1), { message: \"days must be positive\" });",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
            "t.assert.rejects(..., { message: \"days must be positive\" })",
        ),
        (
            "awaited subtest receiver",
            "await t.test(\"sub\", (t2) => {\n    t2.assert.strictEqual(lateFee(10), 20);\n  });",
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "t2.assert.strictEqual(...)",
        ),
    ];
    for (label, body, kind, strength, rendered) in cases {
        let source = format!(
            "import test from \"node:test\";\nimport {{ lateFee }} from \"../src/latefee\";\n\ntest(\"late fee\", async (t) => {{\n  {body}\n}});\n"
        );
        let assertions = only_assertions("test/latefee.test.ts", &source);
        let [assertion] = assertions.as_slice() else {
            assert_eq!(assertions.len(), 1, "{label}: {assertions:?}");
            continue;
        };
        assert_oracle(assertion, kind, strength, rendered);
        let observed = assertion.observed_expression.as_deref();
        assert!(
            observed.is_some_and(|observed| observed.contains("lateFee(")),
            "{label}: {observed:?}"
        );
    }
}

/// RIPR-SPEC-0252: each supported `node:test` registration form reads the
/// context assert; the same registration shadowed by a local `test` in the
/// enclosing `describe` reads nothing.
#[test]
fn node_test_context_assert_follows_the_registration_binding() {
    let call = "t.assert.equal(lateFee(10), 20);";
    for (label, imports, registration, credited) in [
        (
            "named it",
            "import { it } from \"node:test\";",
            "it(\"late fee\", (t) => {\n  CALL\n});",
            true,
        ),
        (
            "require member",
            "const test = require(\"node:test\").test;",
            "test(\"late fee\", (t) => {\n  CALL\n});",
            true,
        ),
        (
            "whole-module require",
            "const test = require(\"node:test\");",
            "test(\"late fee\", (t) => {\n  CALL\n});",
            true,
        ),
        (
            "destructured require",
            "const { test } = require(\"node:test\");",
            "test(\"late fee\", (t) => {\n  CALL\n});",
            true,
        ),
        (
            "only modifier",
            "import test from \"node:test\";",
            "test.only(\"late fee\", (t) => {\n  CALL\n});",
            true,
        ),
        (
            "it nested in describe",
            "import { describe, it } from \"node:test\";",
            "describe(\"fees\", () => {\n  it(\"late fee\", (t) => {\n    CALL\n  });\n});",
            true,
        ),
        (
            "callback body reuses the runner name",
            "import test from \"node:test\";",
            "test(\"late fee\", (t) => {\n  const test = 1;\n  CALL\n});",
            true,
        ),
        (
            "describe imported as test",
            "import { describe as test } from \"node:test\";",
            "test(\"late fee\", (t) => {\n  CALL\n});",
            false,
        ),
        (
            "test re-exported from node:test, imported from another runner",
            "export { test } from \"node:test\";\nimport { test } from \"./fixtures\";",
            "test(\"late fee\", (t) => {\n  CALL\n});",
            false,
        ),
        (
            "test shadowed in the enclosing describe",
            "import { describe, test } from \"node:test\";\nimport { makeRunner } from \"./fixtures\";",
            "describe(\"fees\", () => {\n  const test = makeRunner();\n  test(\"late fee\", (t) => {\n    CALL\n  });\n});",
            false,
        ),
    ] {
        let registration = registration.replace("CALL", call);
        let source =
            format!("{imports}\nimport {{ lateFee }} from \"../src/latefee\";\n\n{registration}\n");
        let tests = extract_tests(Path::new("test/latefee.test.ts"), &source);
        let read: Vec<_> = tests.iter().flat_map(|test| &test.assertions).collect();
        if credited {
            assert_eq!(tests.len(), 1, "{label}: {tests:?}");
            let [assertion] = read.as_slice() else {
                assert_eq!(read.len(), 1, "{label}: {read:?}");
                continue;
            };
            assert_oracle(
                assertion,
                OracleKind::ExactValue,
                OracleStrength::Strong,
                "t.assert.equal(...)",
            );
        } else {
            assert!(tests.is_empty(), "{label}: {tests:?}");
            assert!(read.is_empty(), "{label}: {read:?}");
        }
    }
}

/// RIPR-SPEC-0252 negatives: without a `node:test` import, on a receiver
/// that is not the callback's first parameter, or for a method outside the
/// `node:assert` table, `x.assert.<method>` yields no assertion.
#[test]
fn node_test_context_assert_needs_the_runner_receiver_and_a_known_method() {
    for (label, imports, body) in [
        (
            "AVA file",
            "import test from \"ava\";",
            "t.assert.equal(lateFee(10), 20);",
        ),
        ("no runner import", "", "t.assert.equal(lateFee(10), 20);"),
        (
            "registered through another runner",
            "import { mock } from \"node:test\";\nimport { test } from \"./fixtures\";",
            "t.assert.equal(lateFee(10), 20);",
        ),
        (
            "type-only runner import",
            "import type { TestContext } from \"node:test\";",
            "t.assert.equal(lateFee(10), 20);",
        ),
        (
            "another receiver",
            "import test from \"node:test\";\nconst helper = { assert: { equal: () => {} } };",
            "helper.assert.equal(lateFee(10), 20);",
        ),
        (
            "another member of the context",
            "import test from \"node:test\";",
            "t.check.equal(lateFee(10), 20);",
        ),
        (
            "no strict member on the context assert",
            "import test from \"node:test\";",
            "t.assert.strict.equal(lateFee(10), 20);",
        ),
        (
            "snapshot is outside the table",
            "import test from \"node:test\";",
            "t.assert.snapshot(lateFee(10));",
        ),
        (
            "unknown method",
            "import test from \"node:test\";",
            "t.assert.verifies(lateFee(10), 20);",
        ),
        (
            "computed member through a variable key",
            "import test from \"node:test\";\nconst key = \"assert\";",
            "t[key].equal(lateFee(10), 20);",
        ),
        (
            "string-literal key naming another member",
            "import test from \"node:test\";",
            "t[\"check\"].equal(lateFee(10), 20);",
        ),
        (
            "computed member through a template key",
            "import test from \"node:test\";",
            "t[`assert`].equal(lateFee(10), 20);",
        ),
    ] {
        let source = format!(
            "{imports}\nimport {{ lateFee }} from \"../src/latefee\";\n\ntest(\"late fee\", (t) => {{\n  {body}\n}});\n"
        );
        let tests = extract_tests(Path::new("test/latefee.test.ts"), &source);
        if label == "registered through another runner" {
            assert!(tests.is_empty(), "{label}: {tests:?}");
            continue;
        }
        assert_eq!(tests.len(), 1, "{label}: {tests:?}");
        assert!(
            tests[0].assertions.is_empty(),
            "{label}: {:?}",
            tests[0].assertions
        );
    }
}

/// RIPR-SPEC-0247 rule 2, amended: a loose equality whose expected value is
/// a `const` the test body declares once, at its top level and before the
/// assertion, bound to a literal coercion cannot reach, reads as that
/// literal. Any other binding keeps the variable reading.
#[test]
fn loose_equality_reads_a_test_local_literal_const() {
    for (label, body, credited, expected) in [
        (
            "string const",
            "const want = \"silver\";\n  assert.equal(tier(10), want);",
            true,
            Some("\"silver\""),
        ),
        (
            "number const",
            "const want = 30;\n  assert.equal(tier(10), want);",
            true,
            Some("30"),
        ),
        (
            "string const under deepEqual",
            "const want = \"silver\";\n  assert.deepEqual(tier(10), want);",
            true,
            Some("\"silver\""),
        ),
        (
            "parenthesized const with a type assertion",
            "const want = (30 as number);\n  assert.equal(tier(10), want);",
            true,
            Some("30"),
        ),
        (
            "object const under deepEqual can be mutated",
            "const want = { total: 30 };\n  want.total = tier(10);\n  assert.deepEqual(tier(10), want);",
            false,
            None,
        ),
        (
            "array const filled by the test",
            "const want = [];\n  want.push(tier(10));\n  assert.deepEqual(tiers([10]), want);",
            false,
            None,
        ),
        (
            "coercible number const",
            "const want = 1;\n  assert.equal(tier(10), want);",
            false,
            None,
        ),
        (
            "object const under equal compares references",
            "const want = { total: 30 };\n  assert.equal(tier(10), want);",
            false,
            None,
        ),
        (
            "let binding",
            "let want = 30;\n  assert.equal(tier(10), want);",
            false,
            None,
        ),
        (
            "const bound to a call",
            "const want = price(30);\n  assert.equal(tier(10), want);",
            false,
            None,
        ),
        (
            "const declared after the assertion",
            "assert.equal(tier(10), want);\n  const want = 30;",
            false,
            None,
        ),
        (
            "const declared in a nested block",
            "{\n    const want = 30;\n    assert.equal(tier(10), want);\n  }",
            false,
            None,
        ),
        (
            "assertion in a returned then callback",
            "const want = 30;\n  return load().then(() => {\n    assert.equal(tier(10), want);\n  });",
            false,
            None,
        ),
        (
            "const the then callback declares itself",
            "return load().then((result) => {\n    const want = 30;\n    assert.equal(result, want);\n  });",
            true,
            Some("30"),
        ),
        (
            "const a forEach callback declares itself",
            "[10].forEach((input) => {\n    const want = 30;\n    assert.equal(tier(input), want);\n  });",
            true,
            Some("30"),
        ),
        (
            "parent const in a forEach callback",
            "const want = 30;\n  [10].forEach((input) => {\n    assert.equal(tier(input), want);\n  });",
            false,
            None,
        ),
        (
            // Known under-credit: a zero-parameter callback is walked as a
            // nested block, which reads no constants, even its own.
            "own const in a zero-parameter then callback",
            "return load().then(() => {\n    const want = 30;\n    assert.equal(tier(10), want);\n  });",
            false,
            None,
        ),
        (
            "parent const in a then callback with a parameter",
            "const want = 30;\n  return load().then((result) => {\n    assert.equal(result, want);\n  });",
            false,
            None,
        ),
        (
            "assertion in a nested block a redeclaration could shadow",
            "const want = 30;\n  if (ready) {\n    assert.equal(tier(10), want);\n  }",
            false,
            None,
        ),
    ] {
        let source = format!(
            "import assert from \"node:assert\";\nimport {{ tier }} from \"../src/tier\";\n\nit(\"tier\", () => {{\n  {body}\n}});\n"
        );
        let assertions = only_assertions("test/tier.test.ts", &source);
        let [assertion] = assertions.as_slice() else {
            assert_eq!(assertions.len(), 1, "{label}: {assertions:?}");
            continue;
        };
        if credited {
            assert_eq!(assertion.oracle_kind, OracleKind::ExactValue, "{label}");
            assert_eq!(assertion.oracle_strength, OracleStrength::Strong, "{label}");
            assert!(!assertion.has_dynamic_matcher_arg, "{label}");
        } else {
            assert_eq!(
                assertion.oracle_kind,
                OracleKind::RelationalCheck,
                "{label}: {assertion:?}"
            );
            assert_eq!(assertion.oracle_strength, OracleStrength::Weak, "{label}");
        }
        if let Some(expected) = expected {
            assert_eq!(
                assertion.expected_value_or_variant.as_deref(),
                Some(expected),
                "{label}"
            );
        }
    }
}

/// Export names do not replace local lexical binding identity (SPEC-0243 rule 3).
#[test]
fn exported_local_expect_declarations_refuse_runner_authority() {
    for declaration in [
        "export const expect = (_: unknown) => ({ toBe(_: unknown) {} });",
        "export let expect = (_: unknown) => ({ toBe(_: unknown) {} });",
        "export var expect = (_: unknown) => ({ toBe(_: unknown) {} });",
        "export function expect(_: unknown) { return { toBe(_: unknown) {} }; }",
        "export default function expect(_: unknown) { return { toBe(_: unknown) {} }; }",
        "export class expect {}",
        "export default class expect {}",
        "export const { matcher: expect } = { matcher: (_: unknown) => ({ toBe(_: unknown) {} }) };",
        "export const [expect] = [(_: unknown) => ({ toBe(_: unknown) {} })];",
        "export const { nested: { expect } } = { nested: { expect: (_: unknown) => ({ toBe(_: unknown) {} }) } };",
        "export const { ...expect } = {};",
        "const expect = (_: unknown) => ({ toBe(_: unknown) {} }); export { expect as matcher };",
    ] {
        for declaration_first in [true, false] {
            let test = "test('price', () => { expect(price(150)).toBe(130); });";
            let body = if declaration_first {
                format!("{declaration}\n{test}")
            } else {
                format!("{test}\n{declaration}")
            };
            let source = format!("import {{ price }} from '../src/lib';\n{body}\n");
            let assertions = only_assertions("test/lib.test.ts", &source);
            assert!(assertions.is_empty(), "{source}: {assertions:?}");
        }
    }
}

#[test]
fn export_aliases_and_default_expressions_do_not_bind_local_expect() {
    for export in [
        "const matcher = 1; export { matcher as expect };",
        "export { expect } from './lookalike';",
        "export { matcher as expect } from './lookalike';",
        "export * as expect from './lookalike';",
        "export default function () {}",
        "export default class {}",
        "export default function unrelated() {}",
        "export default (function expect() {});",
        "export default (class expect {});",
        "export const { expect: matcher } = { expect: 1 };",
    ] {
        let source = format!(
            "import {{ price }} from '../src/lib';\n{export}\ntest('price', () => {{ expect(price(150)).toBe(130); }});\n"
        );
        let assertions = only_assertions("test/lib.test.ts", &source);
        assert_eq!(assertions.len(), 1, "{source}: {assertions:?}");
        assert_eq!(
            assertions[0].observed_expression.as_deref(),
            Some("price(150)"),
            "{source}"
        );
        assert_eq!(
            assertions[0].expected_value_or_variant.as_deref(),
            Some("130"),
            "{source}"
        );
        assert_eq!(
            assertions[0].oracle_kind,
            OracleKind::ExactValue,
            "{source}"
        );
        assert_eq!(
            assertions[0].oracle_strength,
            OracleStrength::Strong,
            "{source}"
        );
    }
}

#[test]
fn exported_bindings_preserve_genuine_imported_runner_expect() {
    for module in ["vitest", "@jest/globals", "@playwright/test", "bun:test"] {
        let source = format!(
            "import {{ expect, test }} from '{module}';\nimport {{ price }} from '../src/lib';\nexport {{ expect as matcher }};\nexport const {{ expect: unrelated }} = {{ expect: 1 }};\ntest('price', () => {{ expect(price(150)).toBe(130); }});\n"
        );
        let assertions = only_assertions("test/lib.test.ts", &source);
        assert_eq!(assertions.len(), 1, "{source}: {assertions:?}");
        assert_eq!(
            assertions[0].observed_expression.as_deref(),
            Some("price(150)"),
            "{source}"
        );
        assert_eq!(
            assertions[0].expected_value_or_variant.as_deref(),
            Some("130"),
            "{source}"
        );
        assert_eq!(
            assertions[0].oracle_kind,
            OracleKind::ExactValue,
            "{source}"
        );
        assert_eq!(
            assertions[0].oracle_strength,
            OracleStrength::Strong,
            "{source}"
        );
    }
}

/// #17780: an all-literal array or nested literal object is a fixed expected
/// value for a deep comparison; anything that names a value, and any
/// reference comparison, stays dynamic.
#[test]
fn deep_equality_reads_a_literal_array_or_nested_object_as_expected() {
    let assertions = only_assertions(
        "test/range.test.js",
        r#"
import test from 'node:test'
import assert from 'node:assert/strict'
import { range } from '../range.js'

test('range counts up', () => {
  assert.deepEqual(range(0, 3), [0, 1, 2])
  assert.deepStrictEqual(range(0, 1), { rows: [[0, 'a'], [-1, null]], ok: true })
  assert.deepEqual(range(0, 2), [0, last])
  assert.deepEqual(range(0, 2), [...head, 1])
  assert.deepStrictEqual(range(0, 1), { rows })
  assert.strictEqual(range(0, 1), [0])
  assert.notDeepStrictEqual(range(0, 1), [1])
})
"#,
    );
    let summary: Vec<(OracleKind, Option<&str>, bool)> = assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion.expected_value_or_variant.as_deref(),
                assertion.has_dynamic_matcher_arg,
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (OracleKind::ExactValue, Some("[0, 1, 2]"), false),
            (
                OracleKind::ExactValue,
                Some("{ rows: [[0, 'a'], [-1, null]], ok: true }"),
                false
            ),
            (OracleKind::ExactValue, None, true),
            (OracleKind::ExactValue, None, true),
            (OracleKind::ExactValue, None, true),
            (OracleKind::ExactValue, None, true),
            (OracleKind::RelationalCheck, None, true),
        ]
    );
    // chai's `assert.deepEqual` is a strict deep comparison too.
    let chai = only_assertions(
        "test/range.test.js",
        "const { assert } = require('chai')\nconst { range } = require('../range')\n\nit('range', () => {\n  assert.deepEqual(range(0, 3), [0, 1, 2])\n})\n",
    );
    assert_eq!(chai[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        chai[0].expected_value_or_variant.as_deref(),
        Some("[0, 1, 2]")
    );
    assert!(!chai[0].has_dynamic_matcher_arg);
}

#[test]
fn direct_uvu_tests_distinguish_identity_deep_equality_and_truthiness() {
    let assertions = only_assertions(
        "test/index.js",
        r#"
import { test } from 'uvu';
import * as assert from 'uvu/assert';
import { is as same } from 'uvu/assert';
import clsx from '../src';
test('strings', () => {
  assert.is(clsx('a', 'b'), 'a b', 'separator');
  same(clsx(''), '');
  assert.equal([clsx('a')], ['a']);
  assert.ok(clsx('a'));
  assert.not(clsx(''));
});
test.run();
"#,
    );
    assert_eq!(assertions.len(), 5, "{assertions:?}");
    for (assertion, rendered) in
        assertions
            .iter()
            .zip(["assert.is(...)", "same(...)", "assert.equal(...)"])
    {
        assert_oracle(
            assertion,
            OracleKind::ExactValue,
            OracleStrength::Strong,
            rendered,
        );
    }
    assert_eq!(
        assertions[0].observed_expression.as_deref(),
        Some("clsx('a', 'b')")
    );
    assert_eq!(
        assertions[0].expected_value_or_variant.as_deref(),
        Some("'a b'")
    );
    assert!(assertions[0].compares_reference_identity);
    assert!(assertions[1].compares_reference_identity);
    assert!(!assertions[2].compares_reference_identity);
    assert!(!assertions[2].has_dynamic_matcher_arg);
    for assertion in &assertions[3..] {
        assert_eq!(assertion.oracle_kind, OracleKind::SmokeOnly);
        assert_eq!(assertion.oracle_strength, OracleStrength::Smoke);
    }
}

/// The names and assertion counts of a uvu file with `body` below its imports.
fn uvu_tests(body: &str) -> Vec<(String, usize)> {
    let source = format!(
        "import {{ suite, test }} from 'uvu';\nimport * as a from 'uvu/assert';\nimport {{ f }} from '../src';\n{body}\n"
    );
    extract_tests(Path::new("test/index.js"), &source)
        .into_iter()
        .map(|test| (test.name.clone(), test.assertions.len()))
        .collect()
}

#[test]
fn a_uvu_suite_registers_like_the_test_import() {
    let tests = uvu_tests(
        "const same = (x, y) => a.is(f(x), y);\nconst Dates = suite('Date');\nDates('flat', () => { a.is(f(1), 2); });\nDates.run();\nconst Sets = suite('Set');\nSets('flat', () => { a.is(f(2), 4); a.is(f(3), 6); });\nSets.run();\ntest('other', () => { a.is(f(4), 8); });\ntest.run();",
    );
    let counts: Vec<usize> = tests.iter().map(|(_, count)| *count).collect();
    assert_eq!(counts, [1, 2, 1], "{tests:?}");
}

#[test]
fn a_uvu_suite_needs_its_own_run_after_the_test() {
    let check = "Dates('flat', () => { a.is(f(1), 2); });";
    for body in [
        format!("const Dates = suite('Date');\n{check}"),
        format!("const Dates = suite('Date');\nDates.run();\n{check}"),
        format!("const Dates = suite('Date');\n{check}\ntest.run();"),
        format!(
            "const Dates = suite('Date');\n{check}\nDates.only('b', () => {{}});\nDates.run();"
        ),
        format!("const Dates = suite('Date');\nif (flag) {{ {check} }}\nDates.run();"),
        format!(
            "const make = (n) => (t, fn) => {{}};\nconst Dates = make('Date');\n{check}\nDates.run();"
        ),
        format!("let Dates = suite('Date');\n{check}\nDates.run();"),
        format!(
            "function late() {{ Dates.only('b', () => {{}}); }}\nconst Dates = suite('Date');\n{check}\nDates.run();"
        ),
    ] {
        let tests = uvu_tests(&body);
        assert!(
            tests.iter().all(|(_, count)| *count == 0),
            "{body} {tests:?}"
        );
    }
}

#[test]
fn uvu_only_awaits_the_handler_result() {
    for (head, expected) in [
        ("function* ()", 0),
        ("async function* ()", 0),
        ("function ()", 1),
        ("async function ()", 1),
    ] {
        let source = format!(
            "import {{ test }} from 'uvu';\nimport * as a from 'uvu/assert';\ntest('x', {head} {{ a.is(f(1), 2); }});\ntest.run();"
        );
        let tests = extract_tests(Path::new("test/index.js"), &source);
        let count: usize = tests.iter().map(|test| test.assertions.len()).sum();
        assert_eq!(count, expected, "{head}");
    }
}

#[test]
fn uvu_assertions_need_real_bindings_and_a_run_after_the_test() {
    let namespace = "import * as a from 'uvu/assert';";
    let check = "a.is(f(1), 2)";
    for (binding, assertion, finish) in [
        (namespace, check, ""),
        (namespace, check, "if (flag) test.run();"),
        (
            namespace,
            check,
            "test.only('other', () => {}); test.run();",
        ),
        (namespace, "const a = fake; a.is(f(1), 2)", "test.run();"),
        (namespace, "a.is.not(f(1), 2)", "test.run();"),
        (namespace, "a.is(f(1))", "test.run();"),
        (namespace, "a.is(f(1), ...expected)", "test.run();"),
        (namespace, "a.strictEqual(f(1), 2)", "test.run();"),
        ("import * as a from './uvu/assert';", check, "test.run();"),
        (
            "import {is as same} from 'uvu/assert';",
            "const same = fake; same(f(1), 2)",
            "test.run();",
        ),
        (
            "export {is as same} from 'uvu/assert';",
            "same(f(1), 2)",
            "test.run();",
        ),
    ] {
        let source = format!(
            "import {{ test }} from 'uvu';\n{binding}\ntest('x', () => {{ {assertion}; }});\n{finish}\n"
        );
        let tests = extract_tests(Path::new("test/index.js"), &source);
        assert!(
            tests.iter().all(|test| test.assertions.is_empty()),
            "{source} {tests:?}"
        );
    }
}
