#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Row-local related-test miss controls (#5495, RIPR-SPEC-0224).
//!
//! Each case writes a real owner module and test file under a temporary
//! workspace root and classifies the changed line through the production
//! `classify_change` path, so rows carry the miss the classifier assigned.
//! Cases assert the fixture first (class, relation, admission) and then the
//! per-row miss.

use super::tests::ts_unique_tempdir;
use super::*;
use crate::domain::{ExposureClass, RelatedTestMiss};

mod witness_parity_tests;

const BELOW_EXACT: &str = "test('below', () => {\n  expect(applyDiscount(50)).toBe(50);\n});\n";
const AT_WEAK: &str =
    "test('at boundary weak', () => {\n  expect(applyDiscount(100)).toBeTruthy();\n});\n";

const OWNER_FILE: &str = "src/pricing.ts";
const TEST_FILE: &str = "tests/pricing.test.ts";
const OWNER_SOURCE: &str = concat!(
    "export function applyDiscount(total: number): number {\n", // 1
    "  if (total >= 100) {\n",                                  // 2
    "    return total * 0.9;\n",                                // 3
    "  }\n",                                                    // 4
    "  return total;\n",                                        // 5
    "}\n",                                                      // 6
    "\n",                                                       // 7
    "function calc(n: number): number {\n",                     // 8
    "  return n * 2;\n",                                        // 9
    "}\n",                                                      // 10
    "\n",                                                       // 11
    "export function price(n: number): number {\n",             // 12
    "  return calc(n);\n",                                      // 13
    "}\n",                                                      // 14
);
const IMPORT: &str = "import { applyDiscount } from '../src/pricing';\n";

struct Change {
    line: usize,
    text: &'static str,
}

const RETURN_CHANGE: Change = Change {
    line: 3,
    text: "    return total * 0.9;",
};
const PREDICATE_CHANGE: Change = Change {
    line: 2,
    text: "  if (total >= 100) {",
};
const CALC_CHANGE: Change = Change {
    line: 9,
    text: "  return n * 2;",
};

/// The finding classified from `test_source`, with the tempdir removed.
fn classify(change: &Change, test_source: &str) -> Result<Finding, String> {
    classify_file(change, TEST_FILE, test_source)
}

fn classify_file(change: &Change, test_file: &str, test_source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir("row-miss")?;
    let result = classify_in(&root, change, test_file, test_source);
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn classify_in(
    root: &Path,
    change: &Change,
    test_file: &str,
    test_source: &str,
) -> Result<Finding, String> {
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir src: {err}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|err| format!("mkdir tests: {err}"))?;
    std::fs::write(root.join(OWNER_FILE), OWNER_SOURCE)
        .map_err(|err| format!("write owner: {err}"))?;
    std::fs::write(root.join(test_file), test_source)
        .map_err(|err| format!("write test: {err}"))?;
    let module_line = OWNER_SOURCE.lines().nth(change.line - 1);
    if module_line != Some(change.text) {
        return Err(format!(
            "fixture line {} is {module_line:?}, not {:?}",
            change.line, change.text
        ));
    }
    let owners = extract_owners(Path::new(OWNER_FILE), OWNER_SOURCE);
    let tests = extract_tests(Path::new(test_file), test_source);
    if tests.is_empty() {
        return Err(format!("fixture parsed to no tests: {test_source}"));
    }
    classify_change(
        Path::new(OWNER_FILE),
        change.line,
        change.text,
        &owners,
        &tests,
        Some(root),
        &ReExportIndex::empty(),
        None,
    )
    .ok_or_else(|| "fixture produced no finding".to_string())
}

fn miss_of(finding: &Finding, test: &str) -> Result<Option<RelatedTestMiss>, String> {
    finding
        .related_tests
        .iter()
        .find(|row| row.name == test)
        .map(|row| row.miss)
        .ok_or_else(|| {
            format!(
                "no row `{test}`; rows: {:?}",
                finding
                    .related_tests
                    .iter()
                    .map(|row| &row.name)
                    .collect::<Vec<_>>()
            )
        })
}

/// The relation the production candidate builder assigns `test`.
fn relation_of(
    change: &Change,
    test_source: &str,
    test: &str,
) -> Result<TypeScriptRelationKind, String> {
    let root = ts_unique_tempdir("row-miss-relation")?;
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir src: {err}"))?;
    std::fs::write(root.join(OWNER_FILE), OWNER_SOURCE)
        .map_err(|err| format!("write owner: {err}"))?;
    let owners = extract_owners(Path::new(OWNER_FILE), OWNER_SOURCE);
    let owner = owners
        .iter()
        .find(|owner| change.line >= owner.start_line && change.line <= owner.end_line)
        .ok_or("owner not extracted")?;
    let tests = extract_tests(Path::new(TEST_FILE), test_source);
    let candidates = related_test_candidates(
        owner,
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let _ = std::fs::remove_dir_all(&root);
    candidates
        .iter()
        .find(|candidate| candidate.test.name == test)
        .map(|candidate| candidate.relation)
        .ok_or_else(|| format!("no candidate `{test}`"))
}

fn weakly(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
}

/// ripr does not read what `toBeEven` checks (#17571), so it claims no gap.
fn cannot_tell(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
}

/// A heuristic name-only row never gets `no_call_path`: no literal `owner(`
/// text does not prove the owner is unreached. Each shape below reaches the
/// owner at runtime through an alias, callback or table.
#[test]
fn heuristic_reference_rows_keep_no_miss() -> Result<(), String> {
    let shapes = [
        (
            "alias",
            "test('works', () => {\n  const f = applyDiscount;\n  expect(f(100)).toBe(90);\n});\n",
        ),
        (
            "callback",
            "test('works', () => {\n  expect([100].map(applyDiscount)).toEqual([90]);\n});\n",
        ),
        (
            "table",
            "it.each([[applyDiscount, 90]])('works', (fn, want) => {\n  expect(fn(100)).toBe(want);\n});\n",
        ),
        (
            "reference only",
            "test('works', () => {\n  const fn = applyDiscount;\n  expect(typeof fn).toBe('function');\n});\n",
        ),
    ];
    for (label, body) in shapes {
        let source = format!("{IMPORT}{body}");
        let finding = classify(&RETURN_CHANGE, &source)?;
        let miss = miss_of(&finding, "works")?;
        assert_eq!(miss, None, "{label}: {finding:?}");
    }
    let source = format!(
        "{IMPORT}test('works', () => {{\n  const fn = applyDiscount;\n  expect(typeof fn).toBe('function');\n}});\n"
    );
    assert!(
        relation_of(&RETURN_CHANGE, &source, "works")?.is_uncertain(),
        "fixture must relate by heuristic only"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "works")?, None);
    Ok(())
}

/// Established absence of any assertion-like construct on a real owner-call
/// path still gets no `no_assertion`: the single-file admission scan cannot
/// see setup files or runner plugins (`admission.rs` blind spots).
#[test]
fn established_no_assertion_row_keeps_no_miss() -> Result<(), String> {
    let source = format!("{IMPORT}test('calls only', () => {{\n  applyDiscount(100);\n}});\n");
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "calls only")?, None);
    assert_eq!(
        unread_setup_lines(&finding),
        [
            "No miss reason is given for related test `calls only` (tests/pricing.test.ts:2): \
             ripr saw no assertion in its test file, but it does not check project setup files \
             or runner plugins for assertions, so it cannot tell whether this test asserts"
        ]
    );
    Ok(())
}

fn unread_setup_lines(finding: &Finding) -> Vec<&str> {
    finding
        .missing
        .iter()
        .map(String::as_str)
        .filter(|line| line.contains("project setup files"))
        .collect()
}

/// A setup file the runner config names can require assertions of every test.
/// The admission scan does not read it, so the row states the limit and claims
/// no miss.
#[test]
fn configured_setup_file_row_states_the_limit_and_claims_no_miss() -> Result<(), String> {
    let root = ts_unique_tempdir("row-miss-setup")?;
    let source = format!("{IMPORT}test('calls only', () => {{\n  applyDiscount(100);\n}});\n");
    let result = std::fs::write(
        root.join("vitest.config.ts"),
        "export default { test: { setupFiles: ['./setup.ts'] } };\n",
    )
    .and_then(|()| {
        std::fs::write(
            root.join("setup.ts"),
            "afterEach(() => expect.hasAssertions());\n",
        )
    })
    .map_err(|err| format!("write setup: {err}"))
    .and_then(|()| classify_in(&root, &RETURN_CHANGE, TEST_FILE, &source));
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "calls only")?, None);
    assert_eq!(
        unread_setup_lines(&finding).len(),
        1,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// Several withheld rows share one line; a row with an ordinary reason is not
/// counted in it.
#[test]
fn withheld_rows_share_one_limit_line() -> Result<(), String> {
    let source = format!(
        "{IMPORT}{AT_WEAK}test('first', () => {{\n  applyDiscount(100);\n}});\ntest('second', () => {{\n  applyDiscount(50);\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "at boundary weak")?,
        Some(RelatedTestMiss::WeakAssertion)
    );
    assert_eq!(miss_of(&finding, "first")?, None);
    assert_eq!(miss_of(&finding, "second")?, None);
    let lines = unread_setup_lines(&finding);
    assert!(
        matches!(lines.as_slice(), [line] if line.contains("` (tests/pricing.test.ts:")
            && line.contains(") and 1 more: ripr saw no assertion in their test files")
            && line.ends_with("whether these tests assert")),
        "{lines:?}"
    );
    Ok(())
}

/// Control: a row that carries its ordinary reason gets no limit line, and
/// neither does a row withheld for an unresolved assertion-like helper.
#[test]
fn asserting_and_unresolved_rows_carry_no_setup_limit() -> Result<(), String> {
    let weak = format!("{IMPORT}{AT_WEAK}");
    let helper = format!(
        "{IMPORT}function check(v: number) {{ if (v !== 1) throw new Error('bad'); }}\ntest('helper', () => {{\n  check(applyDiscount(1));\n}});\n"
    );
    for source in [weak, helper] {
        let finding = classify(&RETURN_CHANGE, &source)?;
        weakly(&finding);
        assert!(!finding.related_tests.is_empty(), "{source}");
        assert!(
            unread_setup_lines(&finding).is_empty(),
            "{:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Discriminating negative: a custom matcher is assertion-like but not
/// admitted, so the row keeps no fabricated reason.
#[test]
fn custom_matcher_row_is_not_no_assertion() -> Result<(), String> {
    let source = format!(
        "{IMPORT}test('custom', () => {{\n  expect(applyDiscount(100)).toBeEven();\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    cannot_tell(&finding);
    assert_eq!(miss_of(&finding, "custom")?, None);
    Ok(())
}

/// Discriminating negative: a same-file helper may assert, so admission is
/// unresolved and the row keeps no reason.
#[test]
fn helper_call_row_is_not_no_assertion() -> Result<(), String> {
    let source = format!(
        "{IMPORT}function check(v: number) {{ if (v !== 1) throw new Error('bad'); }}\ntest('helper', () => {{\n  check(applyDiscount(1));\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "helper")?, None);
    Ok(())
}

#[test]
fn weak_family_assertion_row_is_weak_assertion() -> Result<(), String> {
    let source = format!(
        "{IMPORT}test('truthy', () => {{\n  expect(applyDiscount(100)).toBeTruthy();\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "truthy")?,
        Some(RelatedTestMiss::WeakAssertion)
    );
    Ok(())
}

/// A medium oracle (snapshot) is not "too weak": it may pin the changed value.
#[test]
fn medium_snapshot_row_is_not_weak_assertion() -> Result<(), String> {
    let source = format!(
        "{IMPORT}test('snap', () => {{\n  expect(applyDiscount(100)).toMatchSnapshot();\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "snap")?, None);
    Ok(())
}

/// An uncredited mock expectation is medium, never "too weak".
#[test]
fn medium_mock_expectation_row_is_not_weak_assertion() -> Result<(), String> {
    let source = format!(
        "{IMPORT}test('mock', () => {{\n  const sink = jest.fn();\n  sink(applyDiscount(1));\n  expect(sink).toHaveBeenCalledWith(1);\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    let miss = miss_of(&finding, "mock")?;
    assert_eq!(miss, None, "{finding:?}");
    Ok(())
}

/// Two rows in one finding keep their own reason; neither borrows the other.
#[test]
fn mixed_rows_keep_their_own_miss() -> Result<(), String> {
    let source = format!(
        "{IMPORT}function check(v: number) {{ if (v !== 3) throw new Error('bad'); }}\ntest('truthy', () => {{\n  expect(applyDiscount(100)).toBeTruthy();\n}});\ntest('bare', () => {{\n  applyDiscount(100);\n}});\ntest('helper', () => {{\n  check(applyDiscount(3));\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "truthy")?,
        Some(RelatedTestMiss::WeakAssertion)
    );
    assert_eq!(miss_of(&finding, "bare")?, None);
    assert_eq!(miss_of(&finding, "helper")?, None);
    Ok(())
}

fn support_of(finding: &Finding, test: &str) -> Option<String> {
    finding
        .related_tests
        .iter()
        .find(|row| row.name == test)
        .and_then(|row| row.miss_support.as_ref())
        .map(|support| support.value.clone())
}

fn error_message_edit(new: &str, rows: &str) -> Result<Finding, String> {
    error_message_edit_in_module(new, rows, "")
}

fn error_message_edit_in_module(new: &str, rows: &str, tail: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir("message-row")?;
    let source = format!("export function price() {{\n  {new}\n}}\n{tail}");
    let test_source = format!(
        "import {{ test, expect }} from 'vitest';\nimport {{ price }} from '../src/pricing';\n{rows}"
    );
    tests::ts_write_file(&root.join(OWNER_FILE), &source)?;
    tests::ts_write_file(&root.join(TEST_FILE), &test_source)?;
    let owners = extract_owners(Path::new(OWNER_FILE), &source);
    let tests = extract_tests(Path::new(TEST_FILE), &test_source);
    let finding = classify_change_with_alias_state(
        Path::new(OWNER_FILE),
        2,
        new,
        Some("throw new TypeError('before');"),
        &owners,
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        None,
    );
    let _ = std::fs::remove_dir_all(root);
    finding.ok_or_else(|| "message edit produced no finding".to_string())
}

#[test]
fn class_only_check_owns_the_changed_message_beside_other_rows() -> Result<(), String> {
    let class = "test('class', () => { expect(() => price()).toThrow(TypeError); });";
    let broad = "test('broad', () => { expect(() => price()).toThrow(); });";
    let wrong = "test('value', () => { expect(price()).toBe(5); });";
    for rows in [[class, broad, wrong], [wrong, broad, class]] {
        let finding = error_message_edit("throw new TypeError('a == b');", &rows.join("\n"))?;
        weakly(&finding);
        assert_eq!(finding.probe.family, ProbeFamily::ErrorPath);
        assert_eq!(
            miss_of(&finding, "class")?,
            Some(RelatedTestMiss::MissingExactAssertion)
        );
        assert_eq!(
            support_of(&finding, "class").as_deref(),
            Some("throws TypeError matching 'a == b'")
        );
        assert_eq!(
            miss_of(&finding, "broad")?,
            Some(RelatedTestMiss::WeakAssertion)
        );
        assert_eq!(
            miss_of(&finding, "value")?,
            Some(RelatedTestMiss::ObservationUnconfirmed)
        );
        assert_eq!(support_of(&finding, "broad"), None);
        assert_eq!(support_of(&finding, "value"), None);
    }
    Ok(())
}

#[test]
fn unresolved_or_additional_observers_cannot_claim_an_exact_message_omission() -> Result<(), String>
{
    for (new, body) in [
        (
            "throw new TypeError('after');",
            "expect(() => price()).toThrow(RangeError);",
        ),
        (
            "throw new TypeError('after');",
            "expect(() => price()).toThrow(TypeError); checkMessage();",
        ),
        (
            "throw new TypeError('after');",
            "expect(5).toBe(5); expect(() => price()).toThrow(TypeError);",
        ),
        (
            "throw new TypeError('after');",
            "expect(() => price(helper())).toThrow(TypeError);",
        ),
        (
            "throw new TypeError(message);",
            "expect(() => price()).toThrow(TypeError);",
        ),
        (
            "throw new TypeError('before' + ' extension');",
            "expect(() => price()).toThrow(TypeError);",
        ),
        (
            "throw new RangeError('before');",
            "expect(() => price()).toThrow(TypeError);",
        ),
    ] {
        let source = format!("test('check', () => {{ {body} }});");
        let finding = error_message_edit(new, &source)?;
        assert_ne!(
            miss_of(&finding, "check")?,
            Some(RelatedTestMiss::MissingExactAssertion),
            "{body}"
        );
        assert_eq!(support_of(&finding, "check"), None, "{body}");
    }
    let shadow = error_message_edit_in_module(
        "throw new TypeError('after');",
        "test('shadow', () => { expect(() => price()).toThrow(TypeError); });",
        "const TypeError = RangeError;\n",
    )?;
    assert_ne!(
        miss_of(&shadow, "shadow")?,
        Some(RelatedTestMiss::MissingExactAssertion),
    );
    assert_eq!(support_of(&shadow, "shadow"), None);
    let finding = error_message_edit(
        "throw new TypeError('after');",
        "test('class', () => { expect(() => price()).toThrow(TypeError); });\ntest('text', () => { expect(() => price()).toThrow('after'); });",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(
        finding
            .related_tests
            .iter()
            .all(|row| row.miss.is_none() && row.miss_support.is_none())
    );
    Ok(())
}

/// A strong assertion whose own closed-body input misses the boundary the
/// owner pins carries `missing_input` (#10040), the row-owned fact the
/// hedged TypeScript wording stands behind.
#[test]
fn strong_row_off_the_boundary_is_missing_input() -> Result<(), String> {
    let source =
        format!("{IMPORT}test('below', () => {{\n  expect(applyDiscount(50)).toBe(50);\n}});\n");
    let finding = classify(&PREDICATE_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "below")?,
        Some(RelatedTestMiss::MissingInput)
    );
    // The row carries the finding's boundary as its row-owned support.
    let support = support_of(&finding, "below");
    assert_eq!(support.as_deref(), Some("total == 100"));
    Ok(())
}

/// `missing_input` (#10040) is claimed only from the closed-body fact. Each
/// shape is the control with one construct that can reach the owner with
/// another input, or that the fact cannot read; none may carry the miss.
#[test]
fn missing_input_is_withheld_for_every_unclosed_shape() -> Result<(), String> {
    const CONTROL_BODY: &str =
        "test('below', () => {\n  expect(applyDiscount(50)).toBe(50);\n});\n";
    let control = classify(&PREDICATE_CHANGE, &format!("{IMPORT}{CONTROL_BODY}"))?;
    weakly(&control);
    assert_eq!(
        miss_of(&control, "below")?,
        Some(RelatedTestMiss::MissingInput)
    );
    // A control with an inert runner import still emits.
    let finding = classify(
        &PREDICATE_CHANGE,
        &format!("{IMPORT}import {{ describe, expect, test }} from 'vitest';\n{CONTROL_BODY}"),
    )?;
    assert_eq!(
        miss_of(&finding, "below")?,
        Some(RelatedTestMiss::MissingInput),
        "control with a runner import"
    );
    let cases: &[(&str, String)] = &[
        (
            "non-literal argument",
            "test('below', () => {\n  expect(applyDiscount(Number('50'))).toBe(50);\n});\n".to_string(),
        ),
        (
            "owner aliased to a local",
            "test('below', () => {\n  const f = applyDiscount;\n  expect(f(50)).toBe(50);\n});\n".to_string(),
        ),
        (
            "owner passed as a value",
            "test('below', () => {\n  expect([50].map(applyDiscount)).toEqual([50]);\n});\n".to_string(),
        ),
        (
            "owner called again at the boundary",
            "test('below', () => {\n  expect(applyDiscount(50)).toBe(50);\n  applyDiscount(100);\n});\n".to_string(),
        ),
        (
            "owner named outside test bodies",
            "const alias = applyDiscount;\ntest('below', () => {\n  expect(applyDiscount(50)).toBe(50);\n});\n".to_string(),
        ),
        (
            "owner called from a same-file helper",
            "function helper() {\n  return applyDiscount(100);\n}\ntest('below', () => {\n  helper();\n  expect(applyDiscount(50)).toBe(50);\n});\n".to_string(),
        ),
        (
            "unknown constant import",
            "import { BOUND } from '../src/other';\ntest('below', () => {\n  expect(applyDiscount(BOUND)).toBe(50);\n});\n".to_string(),
        ),
        (
            "owner module mocked",
            "jest.mock('../src/pricing');\ntest('below', () => {\n  expect(applyDiscount(50)).toBe(50);\n});\n".to_string(),
        ),
        (
            "table-driven owner call",
            "test.each([[50], [100]])('below %i', (n) => {\n  expect(applyDiscount(n)).toBeDefined();\n});\n".to_string(),
        ),
    ];
    for (label, body) in cases {
        let finding = classify(&PREDICATE_CHANGE, &format!("{IMPORT}{body}"))?;
        // Each shape must still produce a related row, so the check below
        // cannot pass vacuously.
        assert!(
            !finding.related_tests.is_empty(),
            "{label}: the shape produced no related row"
        );
        for row in &finding.related_tests {
            assert_ne!(
                row.miss,
                Some(RelatedTestMiss::MissingInput),
                "{label}: row {} rows {:?}",
                row.name,
                finding
                    .related_tests
                    .iter()
                    .map(|r| (&r.name, r.miss))
                    .collect::<Vec<_>>()
            );
        }
    }
    // A body that rebinds the owner name is not related at all: no row
    // exists to carry the miss.
    let rebound = classify(
        &PREDICATE_CHANGE,
        &format!(
            "{IMPORT}test('below', () => {{\n  const applyDiscount = (n: number) => n;\n  expect(applyDiscount(50)).toBe(50);\n}});\n"
        ),
    )?;
    assert!(
        rebound.related_tests.is_empty(),
        "rebound owner name: {:?}",
        rebound
            .related_tests
            .iter()
            .map(|r| (&r.name, r.miss))
            .collect::<Vec<_>>()
    );
    Ok(())
}

/// Another test's boundary input is never borrowed: the missing-input row
/// keeps its reason beside a weak row that does supply the boundary.
#[test]
fn boundary_input_from_another_row_is_not_borrowed() -> Result<(), String> {
    let source = format!("{IMPORT}{BELOW_EXACT}{AT_WEAK}");
    let finding = classify(&PREDICATE_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "below")?,
        Some(RelatedTestMiss::MissingInput)
    );
    assert_eq!(
        miss_of(&finding, "at boundary weak")?,
        Some(RelatedTestMiss::WeakAssertion)
    );
    Ok(())
}

/// A strong assertion of another behavior family (an error variant for a
/// changed return) observes another sink.
#[test]
fn strong_wrong_family_row_is_observation_unconfirmed() -> Result<(), String> {
    let source = format!(
        "{IMPORT}test('throws', () => {{\n  expect(() => applyDiscount(100)).toThrow(RangeError);\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "throws")?,
        Some(RelatedTestMiss::ObservationUnconfirmed)
    );
    Ok(())
}

/// The reason follows the family-relevant assertion, not the stronger
/// wrong-family one.
#[test]
fn wrong_family_strong_plus_relevant_weak_follows_the_relevant_assertion() -> Result<(), String> {
    let source = format!(
        "{IMPORT}test('both', () => {{\n  expect(() => applyDiscount(100)).toThrow(RangeError);\n  expect(applyDiscount(100)).toBeTruthy();\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "both")?,
        Some(RelatedTestMiss::WeakAssertion)
    );
    Ok(())
}

/// Module-entry reach is a real path: never `no_call_path`. A finding whose
/// rows are all entry rows is `static_unknown`, so the class gate keeps the
/// row at no miss; the mapper's entry arm is defensive.
#[test]
fn module_entry_row_is_static_unknown_with_no_miss() -> Result<(), String> {
    let source = "import { price } from '../src/pricing';\ntest('via entry', () => {\n  expect(price(2)).toBe(4);\n});\n";
    assert_eq!(
        relation_of(&CALC_CHANGE, source, "via entry")?,
        TypeScriptRelationKind::ModuleEntryCall
    );
    let finding = classify(&CALC_CHANGE, source)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(miss_of(&finding, "via entry")?, None);
    Ok(())
}

/// Module-entry reach with an unresolved assertion keeps no reason: the
/// path is real, but no admitted assertion relates to it.
#[test]
fn module_entry_row_with_unresolved_assertion_has_no_miss() -> Result<(), String> {
    let source = "import { price } from '../src/pricing';\ntest('via entry', () => {\n  expect(price(2)).toBeEven();\n});\n";
    let finding = classify(&CALC_CHANGE, source)?;
    cannot_tell(&finding);
    assert_eq!(
        relation_of(&CALC_CHANGE, source, "via entry")?,
        TypeScriptRelationKind::ModuleEntryCall
    );
    assert_eq!(miss_of(&finding, "via entry")?, None);
    Ok(())
}

/// Class gate: an exposed finding keeps every row at `None`.
#[test]
fn exposed_finding_rows_have_no_miss() -> Result<(), String> {
    let source = format!(
        "{IMPORT}test('exact', () => {{\n  expect(applyDiscount(100)).toBe(90);\n}});\ntest('bare', () => {{\n  expect(applyDiscount(2)).toBeTruthy();\n}});\n"
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The weak row would be `weak_assertion` inside a gap finding.
    assert!(
        finding.related_tests.iter().all(|row| row.miss.is_none()),
        "{:?}",
        finding.related_tests
    );
    Ok(())
}

/// Class gate on the mapper itself: the same rows that earn a reason inside a
/// `weakly_exposed` finding earn none under any other class or a static limit.
#[test]
fn class_gate_withholds_every_row_miss() -> Result<(), String> {
    let source =
        format!("{IMPORT}test('bare', () => {{\n  expect(applyDiscount(1)).toBeTruthy();\n}});\n");
    let root = ts_unique_tempdir("row-miss-gate")?;
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir: {err}"))?;
    let owner = extract_owners(Path::new(OWNER_FILE), OWNER_SOURCE)
        .into_iter()
        .find(|owner| owner.name == "applyDiscount")
        .ok_or("owner not extracted")?;
    let tests = extract_tests(Path::new(TEST_FILE), &source);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(candidates.len(), 1);
    let shape = classify_probe_shape_detail(RETURN_CHANGE.text);
    let mock_facts = MockCallFacts::read(RETURN_CHANGE.text, None, &owner.name, &owner.params);
    let pin_facts = PinFacts::default();
    let run = |class: ExposureClass, static_limited: bool| {
        let mut rows = related_tests_for_candidates(&candidates, Some(&shape.family));
        assign_row_misses(
            &TsRowMissContext {
                class: &class,
                static_limited,
                probe_shape: &shape,
                line_text: RETURN_CHANGE.text,
                owner: &owner,
                alias_map: None,
                workspace_root: None,
                credits: CreditFacts {
                    mock_facts: &mock_facts,
                    pin_facts: &pin_facts,
                    push_facts: &Default::default(),
                    returned_array_pins: &pin_facts,
                    old_line_text: None,
                    changed_lines: &[],
                    changed_field: None,
                    changed_fields: &[],
                    unchanged_shorthand: None,
                    changed_return: None,
                    constant_values: None,
                    key_change: None,
                    constant_key: None,
                },
                discriminator: None,
                error_facts: &ErrorChangeFacts::default(),
            },
            &[row_evidence::RowEvidence::new(
                candidates[0],
                Some(&shape.family),
            )],
            &mut rows,
        );
        rows.into_iter().map(|row| row.miss).collect::<Vec<_>>()
    };
    assert_eq!(
        run(ExposureClass::WeaklyExposed, false),
        vec![Some(RelatedTestMiss::WeakAssertion)]
    );
    assert_eq!(run(ExposureClass::WeaklyExposed, true), vec![None]);
    assert_eq!(run(ExposureClass::Exposed, false), vec![None]);
    assert_eq!(run(ExposureClass::StaticUnknown, false), vec![None]);
    assert_eq!(run(ExposureClass::NoStaticPath, false), vec![None]);
    Ok(())
}

/// A `missing_input` row whose finding has no boundary fact keeps its reason
/// and carries no support: the renderer then words it without a value.
#[test]
fn missing_input_without_a_boundary_fact_carries_no_support() -> Result<(), String> {
    let source =
        format!("{IMPORT}test('below', () => {{\n  expect(applyDiscount(50)).toBe(50);\n}});\n");
    let root = ts_unique_tempdir("row-miss-no-fact")?;
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir: {err}"))?;
    let owner = extract_owners(Path::new(OWNER_FILE), OWNER_SOURCE)
        .into_iter()
        .find(|owner| owner.name == "applyDiscount")
        .ok_or("owner not extracted")?;
    let tests = extract_tests(Path::new(TEST_FILE), &source);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(candidates.len(), 1);
    let shape = classify_probe_shape_detail(RETURN_CHANGE.text);
    let mock_facts = MockCallFacts::read(RETURN_CHANGE.text, None, &owner.name, &owner.params);
    let pin_facts = PinFacts::default();
    let mut rows = related_tests_for_candidates(&candidates, Some(&shape.family));
    assign_row_misses(
        &TsRowMissContext::for_test(
            &shape,
            RETURN_CHANGE.text,
            &owner,
            &mock_facts,
            &pin_facts,
            &Default::default(),
            &ErrorChangeFacts::default(),
        ),
        &[row_evidence::RowEvidence {
            activation: TypeScriptPredicateActivation::MissedBoundary,
            ..row_evidence::RowEvidence::new(candidates[0], Some(&shape.family))
        }],
        &mut rows,
    );
    let [row] = rows.as_slice() else {
        return Err(format!("expected one related test, got {rows:?}"));
    };
    assert_eq!(row.miss, Some(RelatedTestMiss::MissingInput));
    assert!(row.miss_support.is_none());
    Ok(())
}

impl<'a> TsRowMissContext<'a> {
    /// The mapper and the discriminator tests start with the same empty
    /// observation inputs. Each caller supplies only its own changed facts.
    pub(super) fn for_test(
        probe_shape: &'a TypeScriptProbeShape,
        line_text: &'a str,
        owner: &'a TypeScriptOwner,
        mock_facts: &'a MockCallFacts,
        pin_facts: &'a PinFacts,
        push_facts: &'a super::push_argument_guard::PushArgumentFacts,
        error_facts: &'a ErrorChangeFacts,
    ) -> Self {
        Self {
            class: &ExposureClass::WeaklyExposed,
            static_limited: false,
            probe_shape,
            line_text,
            owner,
            alias_map: None,
            workspace_root: None,
            credits: CreditFacts {
                mock_facts,
                pin_facts,
                push_facts,
                returned_array_pins: pin_facts,
                old_line_text: None,
                changed_lines: &[],
                changed_field: None,
                changed_fields: &[],
                unchanged_shorthand: None,
                changed_return: None,
                constant_values: None,
                key_change: None,
                constant_key: None,
            },
            discriminator: None,
            error_facts,
        }
    }
}

fn rejected_source(body: &str) -> String {
    format!("import {{ applyDiscount }} from '../src/pricing';\n{body}")
}

/// A body-local declaration shadows the owner name. That refutes only the
/// apparent call; hooks or helpers may still reach the owner, so no
/// `no_call_path` is claimed.
#[test]
fn local_shadow_row_keeps_no_miss() -> Result<(), String> {
    let source = "import { applyDiscount as ad } from '../src/pricing';\ntest('discounts', () => {\n  function applyDiscount(x: number) { return 42; }\n  expect(ad).toBeDefined();\n  expect(applyDiscount(100)).toBe(42);\n});\n";
    let finding = classify(&RETURN_CHANGE, source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "discounts")?, None);
    Ok(())
}

#[test]
fn unrelated_destructure_row_keeps_no_miss() -> Result<(), String> {
    let source = rejected_source(
        "test('discounts', () => {\n  const { applyDiscount } = require('../src/factory');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "discounts")?, None);
    Ok(())
}

/// A mocked owner module or a fabricated spy value is a call to a
/// replacement. It is never `no_call_path` (its prose says no call was
/// found), and never `assertion_not_observing`.
#[test]
fn mock_and_spy_rows_are_never_no_call_path_or_not_observing() -> Result<(), String> {
    let mock = rejected_source(
        "vi.mock('../src/pricing');\ntest('discounts', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n",
    );
    let spy = "import * as pricing from '../src/pricing';\nimport { applyDiscount } from '../src/pricing';\ntest('discounts', () => {\n  vi.spyOn(pricing, 'applyDiscount').mockReturnValue(42);\n  expect(applyDiscount(100)).toBe(42);\n});\n".to_string();
    // The mock registration is assertion-like setup, so admission is
    // unresolved and the row keeps no reason; the spy row has an admitted
    // assertion whose observation of the owner is unconfirmed.
    for (source, expected) in [
        (mock, None),
        (spy, Some(RelatedTestMiss::AssertionNotObserving)),
    ] {
        let finding = classify(&RETURN_CHANGE, &source)?;
        weakly(&finding);
        assert_eq!(miss_of(&finding, "discounts")?, expected, "{source}");
    }
    Ok(())
}

/// A bare owner-name call with no declaration anchor: identity is possible
/// but unproved (the name may be a same-named function in an enclosing
/// scope), so no relationship is claimed and the row keeps no miss.
#[test]
fn unanchored_owner_name_row_keeps_no_miss() -> Result<(), String> {
    let source =
        "test('applyDiscount works', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n";
    let finding = classify_file(&RETURN_CHANGE, "tests/helper.test.ts", source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "applyDiscount works")?, None);
    Ok(())
}

/// An import the resolver cannot place may bind a different module, so no
/// relationship to the changed owner is claimed.
#[test]
fn unresolved_alias_row_keeps_no_miss() -> Result<(), String> {
    let source = "test('discounts', () => {\n  const { applyDiscount } = require('@app/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n";
    let finding = classify(&RETURN_CHANGE, source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "discounts")?, None);
    Ok(())
}

/// A weak assertion of another family says nothing about any sink.
#[test]
fn weak_only_wrong_family_row_keeps_no_miss() -> Result<(), String> {
    let source = rejected_source(
        "test('throws', () => {\n  expect(() => applyDiscount(100)).toThrow();\n});\n",
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(miss_of(&finding, "throws")?, None);
    Ok(())
}

/// A strong predicate row whose boundary input is computed is not the
/// witness; its own observation stays unconfirmed.
#[test]
fn non_witness_predicate_row_is_observation_unconfirmed() -> Result<(), String> {
    let source = rejected_source(
        "test('computed', () => {\n  expect(applyDiscount(Number('100'))).toBe(90);\n});\n",
    );
    let finding = classify(&PREDICATE_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "computed")?,
        Some(RelatedTestMiss::ObservationUnconfirmed)
    );
    Ok(())
}

/// The miss is non-decisional: no row is examined-only, and the decision
/// readers (gap next step, witness) give the same answer with the misses
/// stripped. Row order is the candidate order and is compared too.
#[test]
fn stripping_the_miss_changes_no_decision_surface() -> Result<(), String> {
    let cases = [
        (
            &RETURN_CHANGE,
            rejected_source(
                "test('truthy', () => {\n  expect(applyDiscount(100)).toBeTruthy();\n});\ntest('throws', () => {\n  expect(() => applyDiscount(100)).toThrow(RangeError);\n});\n",
            ),
        ),
        (
            &PREDICATE_CHANGE,
            rejected_source("test('below', () => {\n  expect(applyDiscount(50)).toBe(50);\n});\n"),
        ),
    ];
    for (change, source) in cases {
        let finding = classify(change, &source)?;
        assert!(
            finding.related_tests.iter().any(|row| row.miss.is_some()),
            "fixture must carry a miss: {:?}",
            finding.related_tests
        );
        assert!(
            finding
                .related_tests
                .iter()
                .all(|row| row.is_contributing())
        );
        let mut stripped = finding.clone();
        for row in &mut stripped.related_tests {
            row.miss = None;
        }
        let order = |f: &Finding| {
            f.related_tests
                .iter()
                .map(|row| (row.name.clone(), row.line, row.oracle_strength.rank()))
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&finding), order(&stripped));
        assert_eq!(
            crate::domain::DiagnosticWitness::from_finding(&finding),
            crate::domain::DiagnosticWitness::from_finding(&stripped)
        );
        let next = |f: &Finding| {
            crate::analysis::classify::exact_oracle_gap_next_step(
                &f.probe,
                &f.class,
                &f.related_tests,
                &f.activation.missing_discriminators,
                true,
            )
        };
        assert_eq!(next(&finding), next(&stripped));
    }
    Ok(())
}

/// Pins the blessed `typescript_negated_t_oracle` rows: both negated-`t`
/// rows call an unanchored owner name, so their identity is unproved and
/// neither carries a miss (never a decision-bearing reason).
#[test]
fn negated_t_oracle_fixture_pins_row_misses() -> Result<(), String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/typescript_negated_t_oracle/expected/check.json");
    let text =
        std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let misses: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("\"miss\": \""))
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert!(misses.is_empty(), "{text}");
    Ok(())
}

// ── #5528 changed-sink observation ─────────────────────────────────────────

#[test]
fn sibling_calc_assertion_on_discount_change_is_not_observing() -> Result<(), String> {
    let source = rejected_source(
        "test('bad', () => {\n  applyDiscount(100);\n  expect(calc(1)).toBe(2);\n});\n",
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "bad")?,
        Some(RelatedTestMiss::AssertionNotObserving)
    );
    Ok(())
}

#[test]
fn derived_owner_local_member_stays_observation_unconfirmed() -> Result<(), String> {
    let source = rejected_source(
        "test('derived', () => {\n  const result = applyDiscount(100);\n  expect(result.toFixed(1)).toBe('90.0');\n});\n",
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    weakly(&finding);
    assert_eq!(
        miss_of(&finding, "derived")?,
        Some(RelatedTestMiss::ObservationUnconfirmed)
    );
    Ok(())
}

#[test]
fn one_hop_alias_row_stays_exposed_without_miss() -> Result<(), String> {
    let source = rejected_source(
        "test('alias', () => {\n  const result = applyDiscount(100);\n  expect(result).toBe(90);\n});\n",
    );
    let finding = classify(&RETURN_CHANGE, &source)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(miss_of(&finding, "alias")?, None);
    Ok(())
}
