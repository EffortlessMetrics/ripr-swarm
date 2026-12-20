#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Row-local predicate-boundary activation controls (#5527).
//!
//! Each case writes a real owner module under a temporary workspace root,
//! parses a real test source, relates the two through the production
//! `related_test_candidates` path, and evaluates every row with
//! `ts_predicate_boundary_row_activation` against the module-derived
//! boundary fact the classifier reads. Cases assert the fixture first (the
//! fact exists or not, each row has the relation the case depends on), then
//! the per-row activation, and finally that the finding-wide witness is the
//! reduction of those rows.

use super::tests::ts_unique_tempdir;
use super::*;

const OWNER_FILE: &str = "src/pricing.ts";
const TEST_FILE: &str = "tests/pricing.test.ts";
const OWNER_SOURCE: &str = concat!(
    "export const FEE_THRESHOLD = 50;\n",
    "export let SOFT_LIMIT = 10;\n",
    "\n",
    "export function applyDiscount(total: number): number {\n",
    "  if (total >= 100) {\n",
    "    return total * 0.9;\n",
    "  }\n",
    "  return total;\n",
    "}\n",
    "\n",
    "export function applyFee(total: number): number {\n",
    "  if (total >= FEE_THRESHOLD) {\n",
    "    return 0;\n",
    "  }\n",
    "  return 5;\n",
    "}\n",
    "\n",
    "export function inRange(amount: number, limit: number): boolean {\n",
    "  if (amount >= limit) {\n",
    "    return true;\n",
    "  }\n",
    "  return false;\n",
    "}\n",
    "\n",
    "export function isSoft(total: number): boolean {\n",
    "  if (total >= SOFT_LIMIT) {\n",
    "    return true;\n",
    "  }\n",
    "  return false;\n",
    "}\n",
    "\n",
    "export function tier(total: number): number {\n",
    "  if (total >= 10) {\n",
    "    return 1;\n",
    "  }\n",
    "  return tier(total + 1);\n",
    "}\n",
    "\n",
    "export const SMALL = 50;\n",
    "\n",
    "export function band(total: number): number {\n",
    "  if (total >= 10) {\n",
    "    return 1;\n",
    "  }\n",
    "  return step(total);\n",
    "}\n",
    "\n",
    "function step(total: number): number {\n",
    "  return band(total + 5);\n",
    "}\n",
    "\n",
    "export function polarity(n: number): number {\n",
    "  if (n <= 0) {\n",
    "    return -1;\n",
    "  }\n",
    "  return 1;\n",
    "}\n",
    "\n",
    "export function resolveValue(input: unknown): unknown {\n",
    "  return typeof input !== \"function\" ? (input as any)() : input;\n",
    "}\n",
    "\n",
    "export function label(total: number): string {\n",
    "  if (total >= 100) {\n",
    "    return \"label(100)\";\n",
    "  }\n",
    "  return \"default\";\n",
    "}\n",
    "\n",
    "export function strictPick(x: number | bigint): string {\n",
    "  if (x === 4) {\n",
    "    return \"a\";\n",
    "  }\n",
    "  return \"b\";\n",
    "}\n",
    "\n",
    "export function orderingPick(x: number | bigint): string {\n",
    "  if (x >= 4) {\n",
    "    return \"a\";\n",
    "  }\n",
    "  return \"b\";\n",
    "}\n",
    "\n",
    "export function loosePick(x: number | bigint): string {\n",
    "  if (x == 4) {\n",
    "    return \"a\";\n",
    "  }\n",
    "  return \"b\";\n",
    "}\n",
    "\n",
    "export function strictNotPick(x: number | bigint): string {\n",
    "  if (x !== 4) {\n",
    "    return \"a\";\n",
    "  }\n",
    "  return \"b\";\n",
    "}\n",
    "\n",
    "export const BIGINT_LIMIT = 4n;\n",
    "export const NUMBER_INPUT = 4;\n",
    "\n",
    "export function strictOwnerConstPick(x: number | bigint): string {\n",
    "  if (x === BIGINT_LIMIT) {\n",
    "    return \"a\";\n",
    "  }\n",
    "  return \"b\";\n",
    "}\n",
    "\n",
    "export function strictObjectPick(input: { x: number | bigint }): string {\n",
    "  if (input.x === 4) {\n",
    "    return \"a\";\n",
    "  }\n",
    "  return \"b\";\n",
    "}\n",
    "\n",
    "export const FOLDED_LIMIT = 2 + 2;\n",
    "\n",
    "export function strictFoldedConstPick(x: number | bigint): string {\n",
    "  if (x === FOLDED_LIMIT) {\n",
    "    return \"a\";\n",
    "  }\n",
    "  return \"b\";\n",
    "}\n",
);

/// A changed line of `OWNER_SOURCE`, with the owner it belongs to.
struct Change {
    owner: &'static str,
    line: usize,
    text: &'static str,
}

const DISCOUNT: Change = Change {
    owner: "applyDiscount",
    line: 5,
    text: "  if (total >= 100) {",
};
const LABEL: Change = Change {
    owner: "label",
    line: 64,
    text: "  if (total >= 100) {",
};
const FEE: Change = Change {
    owner: "applyFee",
    line: 12,
    text: "  if (total >= FEE_THRESHOLD) {",
};
const RANGE: Change = Change {
    owner: "inRange",
    line: 19,
    text: "  if (amount >= limit) {",
};
const SOFT: Change = Change {
    owner: "isSoft",
    line: 26,
    text: "  if (total >= SOFT_LIMIT) {",
};

const TIER: Change = Change {
    owner: "tier",
    line: 33,
    text: "  if (total >= 10) {",
};

const BAND: Change = Change {
    owner: "band",
    line: 42,
    text: "  if (total >= 10) {",
};

const POLARITY: Change = Change {
    owner: "polarity",
    line: 53,
    text: "  if (n <= 0) {",
};

const STRICT_PICK: Change = Change {
    owner: "strictPick",
    line: 71,
    text: "  if (x === 4) {",
};

const ORDERING_PICK: Change = Change {
    owner: "orderingPick",
    line: 78,
    text: "  if (x >= 4) {",
};

const LOOSE_PICK: Change = Change {
    owner: "loosePick",
    line: 85,
    text: "  if (x == 4) {",
};

const STRICT_NOT_PICK: Change = Change {
    owner: "strictNotPick",
    line: 92,
    text: "  if (x !== 4) {",
};

const STRICT_OWNER_CONST_PICK: Change = Change {
    owner: "strictOwnerConstPick",
    line: 102,
    text: "  if (x === BIGINT_LIMIT) {",
};

const STRICT_OBJECT_PICK: Change = Change {
    owner: "strictObjectPick",
    line: 109,
    text: "  if (input.x === 4) {",
};

const STRICT_FOLDED_CONST_PICK: Change = Change {
    owner: "strictFoldedConstPick",
    line: 118,
    text: "  if (x === FOLDED_LIMIT) {",
};

/// #12281: the citty `resolveValue` guard, negated from `===` by the edit.
const RESOLVE: Change = Change {
    owner: "resolveValue",
    line: 60,
    text: "  return typeof input !== \"function\" ? (input as any)() : input;",
};

/// One evaluated finding: each row's test name, relation and activation,
/// in candidate order, plus the finding-wide witness.
struct Evaluated {
    rows: Vec<(
        String,
        TypeScriptRelationKind,
        TypeScriptPredicateActivation,
    )>,
    witnessed: bool,
}

impl Evaluated {
    /// The row recorded for `test`, or an error naming every row present.
    fn row(
        &self,
        test: &str,
    ) -> Result<
        &(
            String,
            TypeScriptRelationKind,
            TypeScriptPredicateActivation,
        ),
        String,
    > {
        self.rows
            .iter()
            .find(|(name, _, _)| name == test)
            .ok_or_else(|| format!("no related row for `{test}`: {:?}", self.rows))
    }

    /// The activation recorded on `test`'s row.
    fn activation(&self, test: &str) -> Result<TypeScriptPredicateActivation, String> {
        Ok(self.row(test)?.2)
    }
}

/// Runs the classifier on `change` against `test_source` in a fresh
/// tempdir, removing the tempdir afterwards.
fn evaluate(change: &Change, test_source: &str, expect_fact: bool) -> Result<Evaluated, String> {
    evaluate_negation(change, test_source, expect_fact, false)
}

/// [`evaluate`] with the row context's `equality_negation` set as given
/// (#12281).
fn evaluate_negation(
    change: &Change,
    test_source: &str,
    expect_fact: bool,
    equality_negation: bool,
) -> Result<Evaluated, String> {
    let root = ts_unique_tempdir("predicate-activation")?;
    let result = evaluate_in(
        &root,
        change,
        test_source,
        expect_fact,
        equality_negation,
        None,
    );
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// [`evaluate`] with constant-only equality witness literals supplied, as
/// the production classifier does after reading the removed and added
/// comparison constants (#18978).
fn evaluate_with_witness_literals(
    change: &Change,
    test_source: &str,
    expect_fact: bool,
    witness_literals: &[String],
) -> Result<Evaluated, String> {
    let root = ts_unique_tempdir("predicate-activation-witnesses")?;
    let result = evaluate_in(
        &root,
        change,
        test_source,
        expect_fact,
        false,
        Some(witness_literals),
    );
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// Writes the owner module and test file under `root`, checks the fixture
/// (changed line text and boundary-fact presence), then classifies.
fn evaluate_in(
    root: &Path,
    change: &Change,
    test_source: &str,
    expect_fact: bool,
    equality_negation: bool,
    witness_literals: Option<&[String]>,
) -> Result<Evaluated, String> {
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir src: {err}"))?;
    std::fs::write(root.join(OWNER_FILE), OWNER_SOURCE)
        .map_err(|err| format!("write owner: {err}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|err| format!("mkdir tests: {err}"))?;
    std::fs::write(root.join(TEST_FILE), test_source)
        .map_err(|err| format!("write test file: {err}"))?;
    let owner = extract_owners(Path::new(OWNER_FILE), OWNER_SOURCE)
        .into_iter()
        .find(|owner| owner.name == change.owner)
        .ok_or_else(|| format!("fixture owner `{}` not extracted", change.owner))?;
    let module_line = OWNER_SOURCE.lines().nth(change.line - 1);
    if module_line != Some(change.text) {
        return Err(format!(
            "fixture changed line {} is {module_line:?}, not {:?}",
            change.line, change.text
        ));
    }
    let tests = extract_tests(Path::new(TEST_FILE), test_source);
    if tests.is_empty() {
        return Err(format!("fixture parsed to no tests: {test_source}"));
    }
    let candidates = related_test_candidates(
        &owner,
        &tests,
        Some(root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let shape = classify_probe_shape_detail(change.text);
    let boundary = ts_predicate_boundary(&shape, change.text);
    let fact = ts_boundary_fact_for_change(&shape, change.line, change.text, &owner, Some(root));
    if fact.is_some() != expect_fact {
        return Err(format!(
            "fixture boundary fact for `{}`: expected present={expect_fact}, got {fact:?}",
            change.text
        ));
    }
    let context = |boundary_fact| TsBoundaryRowContext {
        boundary: &boundary,
        boundary_fact,
        line_text: change.text,
        source_line: change.text,
        owner: &owner,
        sibling_tests: &tests,
        alias_map: None,
        workspace_root: Some(root),
        pin_facts: None,
        equality_negation,
        reexport_index: None,
        witness_literals,
    };
    let activations: Vec<TypeScriptPredicateActivation> = candidates
        .iter()
        .map(|candidate| ts_predicate_boundary_row_activation(&context(fact.as_ref()), candidate))
        .collect();
    let witnessed = ts_predicate_boundary_witnessed_by_rows(&boundary, &activations);
    // The fact only splits non-witnessing rows: evaluating without it never
    // moves a row into or out of `Witnessed`.
    for (candidate, activation) in candidates.iter().zip(&activations) {
        let without_fact = ts_predicate_boundary_row_activation(&context(None), candidate);
        assert_eq!(
            without_fact == TypeScriptPredicateActivation::Witnessed,
            *activation == TypeScriptPredicateActivation::Witnessed,
            "`{}`: the boundary fact must not decide the witness",
            candidate.test.name
        );
        assert_ne!(
            without_fact,
            TypeScriptPredicateActivation::MissedBoundary,
            "`{}`: a miss needs the module-derived boundary fact",
            candidate.test.name
        );
    }
    Ok(Evaluated {
        rows: candidates
            .iter()
            .zip(activations)
            .map(|(candidate, activation)| {
                (candidate.test.name.clone(), candidate.relation, activation)
            })
            .collect(),
        witnessed,
    })
}

/// A test file holding `imports` and one `test(name, ...)` with `body`.
fn one_test(name: &str, imports: &str, body: &str) -> String {
    format!("{imports}\ntest('{name}', () => {{\n{body}\n}});\n")
}

const IMPORT_DISCOUNT: &str = "import { applyDiscount } from '../src/pricing';";
const IMPORT_POLARITY: &str = "import { polarity } from '../src/pricing';";
const IMPORT_NUMERIC_PICKS: &str =
    "import { loosePick, orderingPick, strictNotPick, strictPick } from '../src/pricing';";

use TypeScriptPredicateActivation as A;
use TypeScriptRelationKind as R;

/// Control 1: the exact boundary literal reaches the read parameter.
#[test]
fn exact_boundary_argument_is_witnessed() -> Result<(), String> {
    let source = one_test(
        "at boundary",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(100)).toBe(90);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("at boundary")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("at boundary")?, A::Witnessed);
    assert!(evaluated.witnessed);
    Ok(())
}

/// #19508: strict numeric equality requires the same numeric kind. A BigInt
/// argument does not witness a Number strict-equality boundary, while the
/// same value still witnesses a same-kind strict boundary and mixed numeric
/// ordering or loose-equality boundaries.
#[test]
fn numeric_kind_gates_only_strict_equality_boundary_witnesses() -> Result<(), String> {
    let bigint_strict = one_test(
        "bigint strict",
        IMPORT_NUMERIC_PICKS,
        "  expect(strictPick(4n)).toBe(\"b\");",
    );
    let evaluated = evaluate(&STRICT_PICK, &bigint_strict, true)?;
    assert_ne!(evaluated.activation("bigint strict")?, A::Witnessed);
    assert!(!evaluated.witnessed);

    let bigint_strict_not = one_test(
        "bigint strict not",
        IMPORT_NUMERIC_PICKS,
        "  expect(strictNotPick(4n)).toBe(\"a\");",
    );
    let evaluated = evaluate(&STRICT_NOT_PICK, &bigint_strict_not, true)?;
    assert_ne!(evaluated.activation("bigint strict not")?, A::Witnessed);
    assert!(!evaluated.witnessed);

    for (title, change, body) in [
        (
            "number strict",
            &STRICT_PICK,
            "  expect(strictPick(4)).toBe(\"a\");",
        ),
        (
            "number strict not",
            &STRICT_NOT_PICK,
            "  expect(strictNotPick(4)).toBe(\"b\");",
        ),
        (
            "bigint ordering",
            &ORDERING_PICK,
            "  expect(orderingPick(4n)).toBe(\"a\");",
        ),
        (
            "bigint loose",
            &LOOSE_PICK,
            "  expect(loosePick(4n)).toBe(\"a\");",
        ),
    ] {
        let evaluated = evaluate(change, &one_test(title, IMPORT_NUMERIC_PICKS, body), true)?;
        assert_eq!(evaluated.activation(title)?, A::Witnessed, "{title}");
        assert!(evaluated.witnessed, "{title}");
    }
    Ok(())
}

/// Constant-mediated literals keep their JavaScript numeric kind: a BigInt
/// test-body or imported constant does not witness a Number strict boundary,
/// a Number argument does not witness a BigInt owner-module boundary, and
/// same-kind constants still witness. Arithmetic-folded owner constants stay
/// Numbers. The object-pin control covers the recursive object-literal path
/// named by the strict-equality spec.
#[test]
fn constant_mediated_numeric_kind_gates_strict_boundary_witnesses() -> Result<(), String> {
    const IMPORTS: &str = "import { BIGINT_LIMIT, NUMBER_INPUT, strictFoldedConstPick, strictObjectPick, strictOwnerConstPick, strictPick } from '../src/pricing';";

    for (title, change, expect_fact, body) in [
        (
            "test constant bigint against number boundary",
            &STRICT_PICK,
            true,
            "  const INPUT = 4n;\n  expect(strictPick(INPUT)).toBe(\"b\");",
        ),
        (
            "imported bigint against number boundary",
            &STRICT_PICK,
            true,
            "  expect(strictPick(BIGINT_LIMIT)).toBe(\"b\");",
        ),
        (
            "number against owner bigint boundary",
            &STRICT_OWNER_CONST_PICK,
            false,
            "  expect(strictOwnerConstPick(4)).toBe(\"b\");",
        ),
        (
            "object-pinned bigint against number boundary",
            &STRICT_OBJECT_PICK,
            false,
            "  expect(strictObjectPick({ x: 4n })).toBe(\"b\");",
        ),
        (
            "bigint against folded number boundary",
            &STRICT_FOLDED_CONST_PICK,
            false,
            "  expect(strictFoldedConstPick(4n)).toBe(\"b\");",
        ),
    ] {
        let evaluated = evaluate(change, &one_test(title, IMPORTS, body), expect_fact)?;
        assert_ne!(evaluated.activation(title)?, A::Witnessed, "{title}");
        assert!(!evaluated.witnessed, "{title}");
    }

    for (title, change, expect_fact, body) in [
        (
            "test constant bigint same kind",
            &STRICT_OWNER_CONST_PICK,
            false,
            "  const INPUT = 4n;\n  expect(strictOwnerConstPick(INPUT)).toBe(\"a\");",
        ),
        (
            "imported bigint same kind",
            &STRICT_OWNER_CONST_PICK,
            false,
            "  expect(strictOwnerConstPick(BIGINT_LIMIT)).toBe(\"a\");",
        ),
        (
            "imported number strict control",
            &STRICT_PICK,
            true,
            "  expect(strictPick(NUMBER_INPUT)).toBe(\"a\");",
        ),
        (
            "object-pinned number strict control",
            &STRICT_OBJECT_PICK,
            false,
            "  expect(strictObjectPick({ x: 4 })).toBe(\"a\");",
        ),
        (
            "number against folded number boundary",
            &STRICT_FOLDED_CONST_PICK,
            false,
            "  expect(strictFoldedConstPick(4)).toBe(\"a\");",
        ),
    ] {
        let evaluated = evaluate(change, &one_test(title, IMPORTS, body), expect_fact)?;
        assert_eq!(evaluated.activation(title)?, A::Witnessed, "{title}");
        assert!(evaluated.witnessed, "{title}");
    }
    Ok(())
}

/// #16458: a boundary input that reaches the owner only inside a wrapper
/// call (`Math.max(...)`) or a nested owner call does not witness the
/// boundary. The wrapper may map both sides to one value, and a nested call
/// asserts the outer result, which the inner input need not move. A helper
/// in the owner's own arguments is not a wrapper, and the whole owner call
/// keeps its witness after a wrapped boundary assertion.
#[test]
fn wrapped_or_nested_owner_call_does_not_witness() -> Result<(), String> {
    let source = one_test(
        "wrapped owner",
        IMPORT_DISCOUNT,
        "  expect(Math.max(applyDiscount(100), 100)).toBe(100);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("wrapped owner")?.1, R::DirectOwnerCall);
    assert_eq!(
        evaluated.activation("wrapped owner")?,
        A::ReachedWithoutDiscriminator,
        "the boundary input reaches the owner, but the wrapper hides it"
    );
    assert!(!evaluated.witnessed);

    let source = one_test(
        "nested owner",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(90, applyDiscount(100))).toBe(90);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("nested owner")?.1, R::DirectOwnerCall);
    assert_ne!(evaluated.activation("nested owner")?, A::Witnessed);
    assert!(!evaluated.witnessed);

    let source = one_test(
        "same-named member wrapper",
        IMPORT_DISCOUNT,
        "  expect(other.applyDiscount(applyDiscount(100))).toBe(90);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(
        evaluated.activation("same-named member wrapper")?,
        A::ReachedWithoutDiscriminator,
        "a same-named method on an unrelated receiver is still a wrapper"
    );
    assert!(!evaluated.witnessed);

    for (title, import, body) in [
        (
            "generic nested owner",
            IMPORT_DISCOUNT,
            "  expect(applyDiscount<number>(90, applyDiscount(100))).toBe(90);",
        ),
        (
            "namespace nested owner",
            "import * as ns from '../src/pricing';",
            "  expect(ns.applyDiscount(90, ns.applyDiscount(100))).toBe(90);",
        ),
    ] {
        let evaluated = evaluate(&DISCOUNT, &one_test(title, import, body), true)?;
        assert_ne!(evaluated.activation(title)?, A::Witnessed, "{title}");
        assert!(!evaluated.witnessed, "{title}");
    }

    // Positive controls: a helper inside the owner's own arguments is not a
    // wrapper, and a boundary wrapper before a direct whole call does not
    // veto the later witness.
    let source = one_test(
        "argument helper",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(100, getTier())).toBe(90);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.activation("argument helper")?, A::Witnessed);
    assert!(evaluated.witnessed);

    let source = one_test(
        "whole owner call",
        IMPORT_DISCOUNT,
        "  expect(Math.max(applyDiscount(100), 100)).toBe(100);\n  expect(applyDiscount(100)).toBe(90);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(
        evaluated.activation("whole owner call")?,
        A::Witnessed,
        "a wrapped boundary assertion first does not veto the whole call"
    );
    assert!(evaluated.witnessed);
    Ok(())
}

/// #16458: only an assertion's own expected side can veto its witness. A
/// sibling with the same observed call and an owner-calling matcher
/// (`toBeLessThan(applyDiscount(200))`, or a tautology) leaves the pinned
/// assertion witnessed; an assertion whose own matcher calls the owner never
/// witnesses, and a quoted expectation that spells a call is not one.
#[test]
fn only_the_assertions_own_expected_side_vetoes_its_witness() -> Result<(), String> {
    for (title, body) in [
        (
            "sibling ordering matcher",
            "  expect(applyDiscount(100)).toBe(100);\n  expect(applyDiscount(100)).toBeLessThan(applyDiscount(200));",
        ),
        (
            "sibling tautology",
            "  expect(applyDiscount(100)).toBe(90);\n  expect(applyDiscount(100)).toBe(applyDiscount(99));",
        ),
    ] {
        let evaluated = evaluate(&DISCOUNT, &one_test(title, IMPORT_DISCOUNT, body), true)?;
        assert_eq!(evaluated.activation(title)?, A::Witnessed, "{title}");
        assert!(evaluated.witnessed, "{title}");
    }

    let title = "own expected side";
    let source = one_test(
        title,
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(100)).toBe(applyDiscount(99));",
    );
    let tests = extract_tests(Path::new(TEST_FILE), &source);
    assert_eq!(
        tests
            .iter()
            .flat_map(|test| test.assertions.iter())
            .map(|assertion| assertion.dynamic_expected_text.clone())
            .collect::<Vec<_>>(),
        vec![Some("applyDiscount(99)".to_string())],
        "the extractor must carry the assertion's own expected side"
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_ne!(evaluated.activation(title)?, A::Witnessed);
    assert!(!evaluated.witnessed);

    // A quoted expectation that spells an owner call is a string, not a
    // call: it pins the boundary branch's return and keeps the witness.
    for (title, imports, body) in [
        (
            "quoted expectation",
            "import { label } from '../src/pricing';",
            "  expect(label(100)).toBe(\"label(100)\");",
        ),
        (
            "node assert quoted expectation",
            "import assert from 'node:assert';\nimport { label } from '../src/pricing';",
            "  assert.strictEqual(label(100), \"label(100)\");",
        ),
    ] {
        let evaluated = evaluate(&LABEL, &one_test(title, imports, body), true)?;
        assert_eq!(evaluated.activation(title)?, A::Witnessed, "{title}");
        assert!(evaluated.witnessed, "{title}");
    }
    Ok(())
}

/// A body-local `ns` at the boundary is not an owner call. The real owner
/// pin is off the boundary, but `const ns = fakePricing()` keeps the body
/// from a definite miss, so the row stays unresolved rather than witnessed.
#[test]
fn shadowed_namespace_boundary_call_does_not_witness() -> Result<(), String> {
    let source = one_test(
        "shadowed namespace",
        "import * as ns from '../src/pricing';\nimport { applyDiscount } from '../src/pricing';",
        "  const ns = fakePricing();\n  expect(applyDiscount(150)).toBe(135);\n  expect(ns.applyDiscount(100)).toBe(90);",
    );
    let tests = extract_tests(Path::new(TEST_FILE), &source);
    assert_eq!(
        tests
            .iter()
            .flat_map(|test| test.assertions.iter())
            .map(|assertion| assertion.observed_expression.clone())
            .collect::<Vec<_>>(),
        vec![
            Some("applyDiscount(150)".to_string()),
            Some("ns.applyDiscount(100)".to_string())
        ]
    );
    if !local_identifier_declared_in_test_body(&tests[0].body_text, "ns") {
        return Err("body-local `ns` must read as a shadow".to_string());
    }
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("shadowed namespace")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("shadowed namespace")?, A::Unresolved);
    assert!(!evaluated.witnessed);
    Ok(())
}

/// Control 2: an off-boundary plain integer is a definite miss.
#[test]
fn off_boundary_argument_misses_the_boundary() -> Result<(), String> {
    let source = one_test(
        "above boundary",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(150)).toBe(135);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("above boundary")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("above boundary")?, A::MissedBoundary);
    assert!(!evaluated.witnessed);
    Ok(())
}

/// Control 3: the boundary literal parked in an argument the owner never
/// reads is no activation; the read argument is off the boundary.
#[test]
fn dead_extra_argument_with_the_boundary_literal_misses() -> Result<(), String> {
    let source = one_test(
        "dead argument",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(150, 100)).toBe(135);",
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("dead argument")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("dead argument")?, A::MissedBoundary);
    assert!(!evaluated.witnessed);
    Ok(())
}

/// Control 4: arithmetic text holding the literal is not folded, so its
/// runtime value stays unknown, never a miss and never a witness.
#[test]
fn nested_arithmetic_argument_is_unresolved() -> Result<(), String> {
    for (name, call) in [
        ("folds to boundary", "applyDiscount(50 + 50)"),
        ("contains boundary text", "applyDiscount(100 + 1)"),
    ] {
        let source = one_test(
            name,
            IMPORT_DISCOUNT,
            &format!("  expect({call}).toBe(90);"),
        );
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{call}");
        assert_eq!(evaluated.activation(name)?, A::Unresolved, "{call}");
        assert!(!evaluated.witnessed, "{call}");
    }
    Ok(())
}

/// Control 5: a same-name method on an unrelated receiver is not the owner,
/// so its boundary literal never witnesses. The miss check cannot prove the
/// receiver is not the owner module either (a `require` namespace looks the
/// same), so the row stays unresolved rather than missed.
#[test]
fn unrelated_receiver_same_name_call_is_not_owner_activation() -> Result<(), String> {
    let source = one_test(
        "other receiver",
        IMPORT_DISCOUNT,
        concat!(
            "  const cart = makeCart();\n",
            "  expect(cart.applyDiscount(100)).toBe(90);\n",
            "  expect(applyDiscount(150)).toBe(135);",
        ),
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("other receiver")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("other receiver")?, A::Unresolved);
    assert!(!evaluated.witnessed);
    Ok(())
}

/// Control 6: a body-local declaration of the owner name shadows it, so a
/// boundary-shaped bare call activates the shadow, not the owner. Alone it
/// is not related at all. Beside a trusted namespace call, the shadowed
/// boundary call cannot donate a witness, and the row stays unresolved; a
/// declaration with no bare use leaves the namespace call's own answer.
#[test]
fn body_local_shadow_is_not_owner_activation() -> Result<(), String> {
    let shadow = "  const applyDiscount = (total: number) => total;\n";
    let bare = one_test(
        "shadowed",
        IMPORT_DISCOUNT,
        &format!("{shadow}  expect(applyDiscount(100)).toBe(100);"),
    );
    let evaluated = evaluate(&DISCOUNT, &bare, true)?;
    assert!(
        evaluated.rows.is_empty(),
        "fixture: a shadowed bare call is not related, got {:?}",
        evaluated.rows
    );
    assert!(!evaluated.witnessed);
    for (name, body, activation) in [
        (
            "shadowed boundary call beside namespace call",
            "  expect(applyDiscount(100)).toBe(100);\n  expect(pricing.applyDiscount(150)).toBe(135);",
            A::Unresolved,
        ),
        (
            "unused shadow beside namespace boundary call",
            "  expect(pricing.applyDiscount(100)).toBe(90);",
            A::Witnessed,
        ),
    ] {
        let source = one_test(
            name,
            "import * as pricing from '../src/pricing';",
            &format!("{shadow}{body}"),
        );
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::ImportedOwnerCall, "{body}");
        assert_eq!(evaluated.activation(name)?, activation, "{body}");
    }
    Ok(())
}

/// Control 6b: the same shadow written on one physical line with the use
/// (after `;` or `{`) is just as much a shadow, so a bare call stays unrelated
/// to the owner at the relation level (#11521), while a same-line declaration
/// in a sibling block that closed before the use leaves the call related.
#[test]
fn same_line_body_local_shadow_is_not_owner_activation() -> Result<(), String> {
    for (name, body) in [
        (
            "after semicolon",
            "const a = 1; const applyDiscount = (total: number) => total; expect(applyDiscount(100)).toBe(100);",
        ),
        (
            "function in block",
            "{ function applyDiscount(total: number) { return total; } expect(applyDiscount(100)).toBe(100); }",
        ),
    ] {
        let source = one_test(name, IMPORT_DISCOUNT, body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert!(
            evaluated.rows.is_empty(),
            "{name}: a same-line shadowed bare call is not related, got {:?}",
            evaluated.rows
        );
    }
    let sibling = one_test(
        "sibling block",
        IMPORT_DISCOUNT,
        "{ function applyDiscount(total: number) { return total; } } expect(applyDiscount(100)).toBe(90);",
    );
    let evaluated = evaluate(&DISCOUNT, &sibling, true)?;
    assert!(
        !evaluated.rows.is_empty(),
        "positive control: a closed sibling-block declaration must not shadow"
    );
    Ok(())
}

/// Control 7: genuine owner calls through a namespace import or an import
/// alias keep their real answer. A renamed import of the owner is a bare
/// call of the owner itself, so an alias call at the boundary witnesses it
/// exactly like the owner's own spelling (#16452), and an alias call can
/// never hide a boundary input from the miss check.
#[test]
fn namespace_and_alias_owner_calls_keep_their_answer() -> Result<(), String> {
    let namespace = "import * as pricing from '../src/pricing';";
    let cases = [
        (
            "namespace at boundary",
            namespace,
            "pricing.applyDiscount(100)",
            R::ImportedOwnerCall,
            A::Witnessed,
        ),
        (
            "namespace off boundary",
            namespace,
            "pricing.applyDiscount(150)",
            R::ImportedOwnerCall,
            A::MissedBoundary,
        ),
    ];
    for (name, imports, call, relation, activation) in cases {
        let source = one_test(name, imports, &format!("  expect({call}).toBe(90);"));
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, relation, "{call}");
        assert_eq!(evaluated.activation(name)?, activation, "{call}");
    }
    let alias = "import { applyDiscount as discount } from '../src/pricing';";
    for (name, call, activation) in [
        ("alias at boundary", "discount(100)", A::Witnessed),
        ("alias off boundary", "discount(150)", A::MissedBoundary),
    ] {
        let source = one_test(name, alias, &format!("  expect({call}).toBe(90);"));
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::ImportAliasOwnerCall, "{call}");
        assert_eq!(evaluated.activation(name)?, activation, "{call}");
        assert_eq!(
            evaluated.witnessed,
            activation == A::Witnessed,
            "{call}: the finding-wide witness follows the alias row"
        );
    }
    Ok(())
}

/// #16452: every spelling of a renamed owner binding the test file resolves
/// to the owner module witnesses the boundary like the owner's own name: an
/// ESM `as` rename, a CommonJS destructuring rename, and the one-hop
/// `const result = alias(...)` idiom. The same alias stays unwitnessed when
/// the test body redeclares it, when the expected side calls it (a
/// tautology), when the asserted value only wraps the alias call
/// (`Math.max(discount(100), 100)`), when the call is a member of another
/// receiver, or when an
/// enclosing `describe` scope shadows it beside a real off-boundary call.
#[test]
fn renamed_owner_import_witnesses_like_the_owner_name() -> Result<(), String> {
    let esm = "import { applyDiscount as discount } from '../src/pricing';";
    let cjs = "const { applyDiscount: discount } = require('../src/pricing');";
    for (name, imports, body) in [
        ("esm alias", esm, "  expect(discount(100)).toBe(90);"),
        ("cjs alias", cjs, "  expect(discount(100)).toBe(90);"),
        (
            "alias one hop",
            esm,
            "  const result = discount(100);\n  expect(result).toBe(90);",
        ),
    ] {
        let source = one_test(name, imports, body);
        let tests = extract_tests(Path::new(TEST_FILE), &source);
        assert!(
            tests.iter().any(|test| test
                .imports_in_file
                .iter()
                .any(|import| import.local == "discount"
                    && import.imported.as_deref() == Some("applyDiscount"))),
            "{name}: the fixture must bind `discount` to `applyDiscount`"
        );
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.activation(name)?, A::Witnessed, "{name}");
        assert!(evaluated.witnessed, "{name}");
    }
    for (name, body) in [
        (
            "alias redeclared in the body",
            "  const discount = (total: number) => total;\n  expect(discount(100)).toBe(90);",
        ),
        (
            "alias on the expected side",
            "  expect(discount(100)).toBe(discount(99));",
        ),
        (
            "alias inside a wrapper",
            "  expect(Math.max(discount(100), 100)).toBe(100);",
        ),
        (
            "alias nested in its own call",
            "  expect(discount(90, discount(100))).toBe(90);",
        ),
        (
            "alias as a foreign member",
            "  const cart = makeCart();\n  expect(cart.discount(100)).toBe(90);",
        ),
    ] {
        let source = one_test(name, esm, body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        if let Ok(row) = evaluated.row(name) {
            assert_ne!(row.2, A::Witnessed, "{name}");
        }
        assert!(!evaluated.witnessed, "{name}");
    }
    let name = "enclosing shadow";
    let source = format!(
        "import {{ applyDiscount }} from '../src/pricing';\n{esm}\n\
         describe('pricing', () => {{\n\
         \x20 const discount = (total: number) => total - 10;\n\
         \x20 test('{name}', () => {{\n\
         \x20   expect(applyDiscount(150)).toBe(135);\n\
         \x20   expect(discount(100)).toBe(90);\n\
         \x20 }});\n\
         }});\n"
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    // The row carries the enclosing describe title.
    let row_name = format!("pricing {name}");
    assert_eq!(
        evaluated.row(&row_name)?.1,
        R::DirectOwnerCall,
        "the real off-boundary call relates the test"
    );
    assert_ne!(evaluated.activation(&row_name)?, A::Witnessed, "{name}");
    assert!(!evaluated.witnessed, "{name}");
    Ok(())
}

/// Control 8: the owner module's named constant resolves the boundary, and
/// a test-scope constant argument resolves to its value.
#[test]
fn owner_module_named_constant_resolves_the_boundary() -> Result<(), String> {
    let imports = "import { applyFee, FEE_THRESHOLD } from '../src/pricing';";
    for (name, body, activation) in [
        (
            "imported constant",
            "  expect(applyFee(FEE_THRESHOLD)).toBe(0);",
            A::Witnessed,
        ),
        (
            "local constant",
            "  const LIMIT = 50;\n  expect(applyFee(LIMIT)).toBe(0);",
            A::Witnessed,
        ),
        (
            "literal at constant",
            "  expect(applyFee(50)).toBe(0);",
            A::Witnessed,
        ),
        (
            "off constant",
            "  expect(applyFee(20)).toBe(5);",
            A::MissedBoundary,
        ),
        (
            "constant arithmetic",
            "  expect(applyFee(FEE_THRESHOLD - 1)).toBe(5);",
            A::Unresolved,
        ),
    ] {
        let source = one_test(name, imports, body);
        let evaluated = evaluate(&FEE, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{body}");
        assert_eq!(evaluated.activation(name)?, activation, "{body}");
    }
    Ok(())
}

/// Control 9: a boundary operand the module does not pin (a mutable `let`)
/// leaves an off-boundary-looking call unresolved, never a miss.
#[test]
fn unpinned_boundary_operand_is_unresolved_not_missed() -> Result<(), String> {
    let source = one_test(
        "mutable limit",
        "import { isSoft } from '../src/pricing';",
        "  expect(isSoft(3)).toBe(false);",
    );
    let evaluated = evaluate(&SOFT, &source, false)?;
    assert_eq!(evaluated.row("mutable limit")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("mutable limit")?, A::Unresolved);
    Ok(())
}

/// Two-parameter comparison: equal plain arguments hit the boundary, and
/// distinct plain arguments miss it.
#[test]
fn parameter_pair_boundary_splits_rows() -> Result<(), String> {
    let source = format!(
        "{}\ntest('equal pair', () => {{\n  expect(inRange(7, 7)).toBe(true);\n}});\ntest('distinct pair', () => {{\n  expect(inRange(5, 10)).toBe(false);\n}});\n",
        "import { inRange } from '../src/pricing';"
    );
    let evaluated = evaluate(&RANGE, &source, true)?;
    assert_eq!(evaluated.row("equal pair")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.row("distinct pair")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("equal pair")?, A::Witnessed);
    assert_eq!(evaluated.activation("distinct pair")?, A::MissedBoundary);
    assert!(evaluated.witnessed);
    Ok(())
}

/// BigInt and Number ordering constants compare by numeric value, so an
/// equal mixed-kind constant pair still witnesses a parameter-pair ordering
/// boundary.
#[test]
fn mixed_kind_constant_pair_witnesses_an_ordering_boundary() -> Result<(), String> {
    let source = format!(
        "{}\ntest('mixed pair', () => {{\n  const AMOUNT = 7n;\n  const LIMIT = 7;\n  expect(inRange(AMOUNT, LIMIT)).toBe(true);\n}});\n",
        "import { inRange } from '../src/pricing';"
    );
    let evaluated = evaluate(&RANGE, &source, true)?;
    assert_eq!(evaluated.row("mixed pair")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("mixed pair")?, A::Witnessed);
    Ok(())
}

/// Above the contiguous-integer precision boundary, matching decimal text is
/// not numeric equality: the Number literal rounds while the BigInt remains
/// exact, so the mixed pair must not witness the ordering boundary.
#[test]
fn unsafe_mixed_kind_constant_pair_does_not_witness_an_ordering_boundary() -> Result<(), String> {
    let source = format!(
        "{}\ntest('unsafe mixed pair', () => {{\n  const AMOUNT = 9007199254740993n;\n  const LIMIT = 9007199254740993;\n  expect(inRange(AMOUNT, LIMIT)).toBe(true);\n}});\n",
        "import { inRange } from '../src/pricing';"
    );
    let evaluated = evaluate(&RANGE, &source, true)?;
    assert_eq!(evaluated.row("unsafe mixed pair")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("unsafe mixed pair")?, A::Unresolved);
    assert!(!evaluated.witnessed);
    Ok(())
}

/// Controls 10 and 11: in one finding, the row at the boundary witnesses
/// and the off-boundary row misses; neither donates to the other, and
/// permuting the test order keeps every row's own result.
#[test]
fn mixed_rows_keep_their_own_activation_in_any_order() -> Result<(), String> {
    let at = "test('at boundary', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n";
    let off = "test('above boundary', () => {\n  expect(applyDiscount(150)).toBe(135);\n});\n";
    let mut seen = Vec::new();
    for order in [[at, off], [off, at]] {
        let source = format!("{IMPORT_DISCOUNT}\n{}{}", order[0], order[1]);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.rows.len(), 2, "fixture: two related rows");
        assert_eq!(evaluated.activation("at boundary")?, A::Witnessed);
        assert_eq!(evaluated.activation("above boundary")?, A::MissedBoundary);
        assert!(evaluated.witnessed);
        let mut by_name: Vec<(String, TypeScriptPredicateActivation)> = evaluated
            .rows
            .iter()
            .map(|(name, _, activation)| (name.clone(), *activation))
            .collect();
        by_name.sort_by(|left, right| left.0.cmp(&right.0));
        seen.push(by_name);
    }
    assert_eq!(
        seen[0], seen[1],
        "row attribution must not depend on test order"
    );
    Ok(())
}

/// A boundary input that reaches the owner without a discriminating
/// assertion is present, so it is never a miss: a weak assertion at the
/// boundary, an unobserved call at the boundary beside an observed
/// off-boundary call, and a dead expected side.
#[test]
fn boundary_input_without_discriminator_is_reached_not_missed() -> Result<(), String> {
    for (name, body) in [
        (
            "weak at boundary",
            "  expect(applyDiscount(100)).toBeTruthy();",
        ),
        (
            "unobserved boundary call",
            "  applyDiscount(100);\n  expect(applyDiscount(150)).toBe(135);",
        ),
        (
            "dead expected side",
            "  expect(applyDiscount(100)).toBe(999);",
        ),
        (
            "dead signed expected side",
            "  expect(applyDiscount(100)).toBe(-1);",
        ),
        (
            "dead plus expected side",
            "  expect(applyDiscount(100)).toBe(+1);",
        ),
    ] {
        let source = one_test(name, IMPORT_DISCOUNT, body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{body}");
        assert_eq!(
            evaluated.activation(name)?,
            A::ReachedWithoutDiscriminator,
            "{body}"
        );
        assert!(!evaluated.witnessed, "{body}");
    }
    Ok(())
}

/// A constant-only equality edit has two discriminating literal ends. The
/// boundary-input fact names the new end for the repair packet, while the
/// row reader still recognizes a weakly observed input at the old end; a
/// wrong-kind strict BigInt input remains unread rather than reached.
#[test]
fn equality_witness_literals_reach_both_ends_without_a_discriminator() -> Result<(), String> {
    let literals = vec!["4".to_string(), "5".to_string()];
    for (name, argument) in [
        ("weak new equality end", "4"),
        ("weak old equality end", "5"),
    ] {
        let source = one_test(
            name,
            IMPORT_NUMERIC_PICKS,
            &format!("  expect(strictPick({argument})).toBeTruthy();"),
        );
        let evaluated = evaluate_with_witness_literals(&STRICT_PICK, &source, true, &literals)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(
            evaluated.activation(name)?,
            A::ReachedWithoutDiscriminator,
            "{name}"
        );
    }

    let decimal_literals = vec!["4".to_string(), "5.0".to_string()];
    let decimal = one_test(
        "weak decimal old equality end",
        IMPORT_NUMERIC_PICKS,
        "  expect(strictPick(5)).toBeTruthy();",
    );
    let evaluated =
        evaluate_with_witness_literals(&STRICT_PICK, &decimal, true, &decimal_literals)?;
    assert_eq!(
        evaluated.activation("weak decimal old equality end")?,
        A::ReachedWithoutDiscriminator
    );

    let bigint = one_test(
        "weak bigint strict kind control",
        IMPORT_NUMERIC_PICKS,
        "  expect(strictPick(4n)).toBeTruthy();",
    );
    let evaluated = evaluate_with_witness_literals(&STRICT_PICK, &bigint, true, &literals)?;
    assert_eq!(
        evaluated.activation("weak bigint strict kind control")?,
        A::Unresolved
    );

    let decimal_bigint = one_test(
        "weak bigint decimal strict kind control",
        IMPORT_NUMERIC_PICKS,
        "  expect(strictPick(5n)).toBeTruthy();",
    );
    let evaluated =
        evaluate_with_witness_literals(&STRICT_PICK, &decimal_bigint, true, &decimal_literals)?;
    assert_eq!(
        evaluated.activation("weak bigint decimal strict kind control")?,
        A::Unresolved
    );
    Ok(())
}

/// A signed numeric `toBe(-1)` is a pinned literal, but `-x` stays a dynamic
/// matcher argument and cannot witness the boundary (#7647).
#[test]
fn signed_numeric_literal_is_pinned_and_dynamic_unary_stays_excluded() -> Result<(), String> {
    let live = one_test(
        "live unsigned",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(100)).toBe(90);",
    );
    let evaluated = evaluate(&DISCOUNT, &live, true)?;
    assert_eq!(evaluated.activation("live unsigned")?, A::Witnessed);
    assert!(evaluated.witnessed);

    let live_signed = one_test(
        "live signed",
        IMPORT_POLARITY,
        "  expect(polarity(0)).toBe(-1);",
    );
    let evaluated = evaluate(&POLARITY, &live_signed, true)?;
    assert_eq!(evaluated.activation("live signed")?, A::Witnessed);
    assert!(evaluated.witnessed);

    let dynamic = one_test(
        "dynamic unary",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(100)).toBe(-x);",
    );
    let evaluated = evaluate(&DISCOUNT, &dynamic, true)?;
    assert_ne!(
        evaluated.activation("dynamic unary")?,
        A::Witnessed,
        "a dynamic unary expected argument must not witness"
    );
    assert!(!evaluated.witnessed);
    Ok(())
}

/// An owner reference that is not a plain call hides its inputs, so the row
/// stays unresolved even beside an observed off-boundary call.
#[test]
fn non_call_owner_reference_is_unresolved() -> Result<(), String> {
    for (name, extra) in [
        ("callback reference", "  [100].map(applyDiscount);"),
        ("apply call", "  applyDiscount.apply(null, [100]);"),
    ] {
        let body = format!("{extra}\n  expect(applyDiscount(150)).toBe(135);");
        let source = one_test(name, IMPORT_DISCOUNT, &body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{extra}");
        assert_eq!(evaluated.activation(name)?, A::Unresolved, "{extra}");
    }
    Ok(())
}

/// A changed line that is not a predicate has no boundary to activate, and
/// the finding-wide witness does not gate it.
#[test]
fn non_predicate_change_is_not_applicable() -> Result<(), String> {
    let change = Change {
        owner: "applyDiscount",
        line: 6,
        text: "    return total * 0.9;",
    };
    let source = one_test(
        "return value",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(150)).toBe(135);",
    );
    let evaluated = evaluate(&change, &source, false)?;
    assert_eq!(evaluated.activation("return value")?, A::NotApplicable);
    assert!(evaluated.witnessed);
    Ok(())
}

/// Review B1 (#5527): a boundary input that reaches the owner outside the
/// test body (a hook, a describe-level binding, a test helper, or another
/// production function) is invisible to the body scan, so a row whose
/// assertions observe anything but one owner call stays unresolved.
#[test]
fn input_built_outside_the_body_is_unresolved_not_missed() -> Result<(), String> {
    let cases = [
        (
            "hook value",
            concat!(
                "import { applyDiscount } from '../src/pricing';\n",
                "let atBoundary: number;\n",
                "beforeEach(() => {\n  atBoundary = applyDiscount(100);\n});\n",
            ),
            "  expect(applyDiscount(150)).toBe(135);\n  expect(atBoundary).toBe(90);",
        ),
        (
            "test helper",
            concat!(
                "import { applyDiscount } from '../src/pricing';\n",
                "const discounted = (n: number) => applyDiscount(n);\n",
            ),
            "  expect(applyDiscount(150)).toBe(135);\n  expect(discounted(100)).toBe(90);",
        ),
        (
            "production caller",
            "import { applyDiscount, checkoutTotal } from '../src/pricing';\n",
            "  expect(applyDiscount(150)).toBe(135);\n  expect(checkoutTotal(100)).toBe(90);",
        ),
        (
            "compound observation",
            "import { applyDiscount } from '../src/pricing';\n",
            "  expect(applyDiscount(150) + bonus(100)).toBe(135);",
        ),
    ];
    for (name, imports, body) in cases {
        let source = one_test(name, imports, body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, A::Unresolved, "{name}");
    }
    Ok(())
}

/// Review B2 (#5527): a receiver or import that may reach the owner never
/// hides a boundary input. A `require` namespace the resolver places on the
/// owner module counts as an owner call (present, so reached); an alias
/// through a barrel it cannot place refuses the miss check.
#[test]
fn unproven_receiver_or_barrel_import_never_hides_a_boundary_input() -> Result<(), String> {
    let cases = [
        (
            "require namespace",
            "import { applyDiscount } from '../src/pricing';\nconst pricing = require('../src/pricing');\n",
            "  expect(applyDiscount(150)).toBe(135);\n  pricing.applyDiscount(100);",
            A::ReachedWithoutDiscriminator,
        ),
        (
            "barrel alias",
            "import { applyDiscount } from '../src/pricing';\nimport { applyDiscount as viaBarrel } from '../src';\n",
            "  expect(applyDiscount(150)).toBe(135);\n  viaBarrel(100);",
            A::Unresolved,
        ),
        (
            "unplaced receiver",
            "import { applyDiscount } from '../src/pricing';\n",
            "  const lib = loadPricing();\n  expect(applyDiscount(150)).toBe(135);\n  lib.applyDiscount(100);",
            A::Unresolved,
        ),
    ];
    for (name, imports, body, activation) in cases {
        let source = one_test(name, imports, body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, activation, "{name}");
    }
    Ok(())
}

/// Review (#5527): a describe-level binding of a constant name shadows the
/// imported constant, so the miss check never substitutes the module's
/// value (50, off the boundary) for the describe-level 100 the test passes.
#[test]
fn constant_rebound_in_an_enclosing_scope_is_unresolved() -> Result<(), String> {
    let source = concat!(
        "import { applyDiscount, SMALL } from '../src/pricing';\n",
        "describe('discounts', () => {\n",
        "  const SMALL = 100;\n",
        "  test('rebound constant', () => {\n",
        "    expect(applyDiscount(SMALL)).toBe(90);\n",
        "  });\n",
        "});\n",
    );
    let evaluated = evaluate(&DISCOUNT, source, true)?;
    let (_, relation, activation) = evaluated.row("discounts rebound constant")?;
    assert_eq!(*relation, R::DirectOwnerCall);
    assert_eq!(*activation, A::Unresolved);
    Ok(())
}

/// Review (#5527): only a closed body can establish a miss. An unobserved
/// boundary call in a hook, a helper that asserts, a hand-written check, a
/// nested block, an unrecognized matcher, or a test with no assertion all
/// leave inputs or checks the row cannot see.
#[test]
fn open_test_body_or_file_is_unresolved_not_missed() -> Result<(), String> {
    let observed = "  expect(applyDiscount(150)).toBe(135);";
    let cases = [
        (
            "unobserved hook call",
            format!("{IMPORT_DISCOUNT}\nbeforeEach(() => {{\n  applyDiscount(100);\n}});\n"),
            observed.to_string(),
        ),
        (
            "asserting helper",
            format!(
                "{IMPORT_DISCOUNT}\nfunction expectDiscountAt(n: number, e: number) {{\n  const got = applyDiscount(n);\n  expect(got).toBe(e);\n}}\n"
            ),
            format!("{observed}\n  expectDiscountAt(100, 90);"),
        ),
        (
            "hand-written check",
            "import { applyDiscount, checkoutTotal } from '../src/pricing';\n".to_string(),
            format!(
                "{observed}\n  if (checkoutTotal(100) !== 90) {{\n    throw new Error('bad');\n  }}"
            ),
        ),
        (
            "nested block constant",
            format!("{IMPORT_DISCOUNT}\n"),
            format!("  {{\n    const LIMIT = 50;\n  }}\n{observed}"),
        ),
        (
            "custom matcher only",
            format!("{IMPORT_DISCOUNT}\n"),
            "  expect(applyDiscount(150)).toBeDiscounted();".to_string(),
        ),
        (
            "no assertion",
            format!("{IMPORT_DISCOUNT}\n"),
            "  applyDiscount(150);".to_string(),
        ),
    ];
    for (name, imports, body) in cases {
        let source = one_test(name, &imports, &body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, A::Unresolved, "{name}");
    }
    Ok(())
}

/// Review (#5527): a sibling test's text repeated outside the tests (here
/// inside a hook) cannot be blanked without also blanking that copy, so the
/// file scan refuses rather than miss the hook's boundary call.
#[test]
fn repeated_sibling_test_text_is_unresolved_not_missed() -> Result<(), String> {
    let sibling = "test('sibling', () => {\n  applyDiscount(100);\n});";
    let source = format!(
        "{IMPORT_DISCOUNT}\nbeforeAll(() => {{\n{sibling}\n}});\n{sibling}\ntest('target', () => {{\n  expect(applyDiscount(150)).toBe(135);\n}});\n"
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("target")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("target")?, A::Unresolved);
    Ok(())
}

/// Review (#5527): an UPPER_CASE import from a module other than the
/// owner's may be a function, getter or object that reaches the owner, so
/// neither a hook call, an unread argument call nor a matcher member read
/// through it can stand beside a miss.
#[test]
fn foreign_constant_shaped_import_is_unresolved_not_missed() -> Result<(), String> {
    let import = format!("{IMPORT_DISCOUNT}\nimport {{ HELPER, PROBE }} from './helpers';");
    let cases = [
        (
            "hook",
            format!("{import}\nbeforeEach(() => {{\n  HELPER(100);\n}});"),
            "  expect(applyDiscount(150)).toBe(135);",
        ),
        (
            "argument call",
            import.clone(),
            "  expect(applyDiscount(150, HELPER(100))).toBe(135);",
        ),
        (
            "matcher getter",
            import.clone(),
            "  expect(applyDiscount(150)).toBe(PROBE.V);",
        ),
    ];
    for (name, imports, body) in cases {
        let source = one_test(name, &imports, body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, A::Unresolved, "{name}");
    }
    Ok(())
}

/// The same body-only shapes reach the closed rule without the foreign
/// import: an unread non-literal argument or a non-literal matcher argument
/// still refuses a miss, and a literal one keeps it.
#[test]
fn non_literal_call_or_matcher_argument_is_unresolved_not_missed() -> Result<(), String> {
    let cases = [
        (
            "unread object argument",
            "  expect(applyDiscount(150, { a: 1 })).toBe(135);",
            A::Unresolved,
        ),
        (
            "matcher identifier",
            "  expect(applyDiscount(150)).toBe(expected);",
            A::Unresolved,
        ),
        (
            "matcher template",
            "  expect(applyDiscount(150)).toBe(`${135}`);",
            A::Unresolved,
        ),
        (
            "literal matcher object",
            "  expect(applyDiscount(150)).toEqual({ total: 135, ok: true });",
            A::MissedBoundary,
        ),
    ];
    for (name, body, expected) in cases {
        let source = one_test(name, IMPORT_DISCOUNT, body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, expected, "{name}");
    }
    Ok(())
}

/// Review (#5527): a side-effect import runs a module the row cannot see,
/// and an unterminated one must not swallow the semicolon-free helper after
/// it; an `import x = require(...)` loads a module the same way.
#[test]
fn side_effect_or_require_import_is_unresolved_not_missed() -> Result<(), String> {
    let cases = [
        (
            "side effect without semicolon",
            format!(
                "{IMPORT_DISCOUNT}\nimport './setup'\nconst discounted = (n: number) => applyDiscount(n)\n"
            ),
        ),
        (
            "side effect",
            format!("{IMPORT_DISCOUNT}\nimport \"./setup\";\n"),
        ),
        (
            "import require",
            format!("{IMPORT_DISCOUNT}\nimport fs = require('fs');\n"),
        ),
    ];
    for (name, imports) in cases {
        let source = one_test(name, &imports, "  expect(applyDiscount(150)).toBe(135);");
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, A::Unresolved, "{name}");
    }
    Ok(())
}

/// Review (#5527): code outside the test bodies can load the owner module
/// and call the owner by a computed key without spelling its name or a
/// loader the scan knows, so any non-inert statement there refuses. Inside
/// the body, `_` is no integer and a ternary branch is no object key.
#[test]
fn computed_owner_access_outside_the_body_is_unresolved_not_missed() -> Result<(), String> {
    let observed = "  expect(applyDiscount(150)).toBe(135);";
    let getter = |name: &str| {
        format!(
            "{IMPORT_DISCOUNT}\nObject.defineProperty(globalThis, '{name}', {{ get: () => require ('../src/pricing')['apply' + 'Discount'](100) }});\n"
        )
    };
    let cases = [
        (
            "spaced require",
            format!(
                "{IMPORT_DISCOUNT}\nbeforeEach(() => {{\n  const m = require ('../src/pricing');\n  m['apply' + 'Discount'](100);\n}});\n"
            ),
            observed.to_string(),
        ),
        (
            "framework loader",
            format!(
                "{IMPORT_DISCOUNT}\nimport {{ vi }} from 'vitest';\nbeforeEach(async () => {{\n  const m: any = await vi.importActual('../src/pricing');\n  m['apply' + 'Discount'](100);\n}});\n"
            ),
            observed.to_string(),
        ),
        (
            "underscore global argument",
            getter("_"),
            "  expect(applyDiscount(150, _)).toBe(135);".to_string(),
        ),
        (
            "ternary branch matcher",
            getter("Q"),
            "  expect(applyDiscount(150)).toBe(true ? Q : 135);".to_string(),
        ),
    ];
    for (name, imports, body) in cases {
        let source = one_test(name, &imports, &body);
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, A::Unresolved, "{name}");
    }
    Ok(())
}

/// The inert-residue rule still admits a miss inside a `describe` wrapper
/// with comments around it.
#[test]
fn describe_wrapper_and_comments_keep_a_closed_miss() -> Result<(), String> {
    let source = format!(
        "{IMPORT_DISCOUNT}\n// pricing tests\n/* off-boundary only */\ndescribe('pricing', () => {{\n  test('wrapped', () => {{\n    expect(applyDiscount(150)).toBe(135);\n  }});\n}});\n"
    );
    let evaluated = evaluate(&DISCOUNT, &source, true)?;
    assert_eq!(evaluated.row("pricing wrapped")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("pricing wrapped")?, A::MissedBoundary);
    Ok(())
}

/// Review (#5527): an import line is dropped only when it is exactly one
/// complete static import, so code after its `;`, a `from'...'` with no
/// semicolon followed by a hook, or a spaced dynamic `import (` refuses.
/// A multi-line named import still keeps a closed miss.
#[test]
fn only_complete_static_imports_are_dropped_from_the_file_scan() -> Result<(), String> {
    let hook = "beforeEach(() => { applyDiscount(100); });";
    let cases = [
        (
            "code after import",
            format!("{IMPORT_DISCOUNT} {hook}"),
            A::Unresolved,
        ),
        (
            "unspaced from",
            format!("import {{ applyDiscount }} from'../src/pricing'\n{hook}"),
            A::Unresolved,
        ),
        (
            "spaced dynamic import",
            format!(
                "{IMPORT_DISCOUNT}\nimport ('../src/pricing').then((m) => m['apply' + 'Discount'](100));"
            ),
            A::Unresolved,
        ),
        (
            "multi-line import",
            "import {\n  applyDiscount,\n} from '../src/pricing'".to_string(),
            A::MissedBoundary,
        ),
    ];
    for (name, imports, expected) in cases {
        let source = one_test(name, &imports, "  expect(applyDiscount(150)).toBe(135);");
        let evaluated = evaluate(&DISCOUNT, &source, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_eq!(evaluated.activation(name)?, expected, "{name}");
    }
    Ok(())
}

/// Review (#5527): a boundary-shaped call in the test title runs nothing,
/// so it neither reaches the boundary nor hides the body's miss; and an
/// argument past `Number.MAX_SAFE_INTEGER` may run as a different value, so
/// it never establishes a miss.
#[test]
fn title_text_and_unsafe_integers_do_not_decide_activation() -> Result<(), String> {
    let titled = format!(
        "{IMPORT_DISCOUNT}\ntest('applyDiscount(100)', () => {{\n  expect(applyDiscount(150)).toBe(135);\n}});\n"
    );
    let evaluated = evaluate(&DISCOUNT, &titled, true)?;
    assert_eq!(evaluated.row("applyDiscount(100)")?.1, R::DirectOwnerCall);
    assert_ne!(
        evaluated.activation("applyDiscount(100)")?,
        A::ReachedWithoutDiscriminator
    );
    let unsafe_integer = one_test(
        "unsafe integer",
        IMPORT_DISCOUNT,
        "  expect(applyDiscount(9007199254740993)).toBe(1);",
    );
    let evaluated = evaluate(&DISCOUNT, &unsafe_integer, true)?;
    assert_eq!(evaluated.row("unsafe integer")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("unsafe integer")?, A::Unresolved);
    Ok(())
}

/// Review (#5527): an owner reached again through another function (mutual
/// recursion) can carry an off-boundary input to the boundary.
#[test]
fn mutually_recursive_owner_is_unresolved_not_missed() -> Result<(), String> {
    let source = one_test(
        "mutual recursion",
        "import { band } from '../src/pricing';",
        "  expect(band(5)).toBe(1);",
    );
    let evaluated = evaluate(&BAND, &source, true)?;
    assert_eq!(evaluated.row("mutual recursion")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("mutual recursion")?, A::Unresolved);
    Ok(())
}

/// Review (#5527): an owner that calls itself can carry an off-boundary
/// input to the boundary internally, so its rows never miss.
#[test]
fn recursive_owner_is_unresolved_not_missed() -> Result<(), String> {
    let source = one_test(
        "recursive",
        "import { tier } from '../src/pricing';",
        "  expect(tier(5)).toBe(1);",
    );
    let evaluated = evaluate(&TIER, &source, true)?;
    assert_eq!(evaluated.row("recursive")?.1, R::DirectOwnerCall);
    assert_eq!(evaluated.activation("recursive")?, A::Unresolved);
    Ok(())
}

const IMPORT_RESOLVE: &str = "import { resolveValue } from '../src/pricing';";

/// #12281: under a negated `typeof` guard an argument of any written kind
/// witnesses the flip, and only the negation fact makes it do so: the same
/// row without the fact is not witnessed.
#[test]
fn negated_typeof_guard_credits_a_written_input_of_another_kind() -> Result<(), String> {
    let source = one_test(
        "number input",
        IMPORT_RESOLVE,
        "  expect(resolveValue(42)).toBe(42);",
    );
    let negated = evaluate_negation(&RESOLVE, &source, false, true)?;
    assert_eq!(negated.row("number input")?.1, R::DirectOwnerCall);
    assert_eq!(negated.activation("number input")?, A::Witnessed);
    assert!(negated.witnessed);
    let exact_kind_only = evaluate_negation(&RESOLVE, &source, false, false)?;
    assert_eq!(exact_kind_only.row("number input")?.1, R::DirectOwnerCall);
    assert_ne!(exact_kind_only.activation("number input")?, A::Witnessed);
    assert!(!exact_kind_only.witnessed);
    Ok(())
}

/// #12281 review: the negation fact never credits an argument whose kind the
/// text does not fix (a call result, a mutable local).
#[test]
fn negated_typeof_guard_credits_no_unreadable_argument() -> Result<(), String> {
    for (name, body) in [
        (
            "call argument",
            "  expect(resolveValue(makeValue())).toBe(42);",
        ),
        (
            "mutable local",
            "  let value = pick();\n  expect(resolveValue(value)).toBe(42);",
        ),
    ] {
        let source = one_test(name, IMPORT_RESOLVE, body);
        let evaluated = evaluate_negation(&RESOLVE, &source, false, true)?;
        assert_eq!(evaluated.row(name)?.1, R::DirectOwnerCall, "{name}");
        assert_ne!(evaluated.activation(name)?, A::Witnessed, "{name}");
        assert!(!evaluated.witnessed, "{name}");
    }
    Ok(())
}
