//! #16325: an exact assertion whose literal call input the old and new
//! one-line `return` evaluate differently witnesses a changed conditional
//! that gains a comparison clause.

use super::*;

const OWNER: &str = "export function discount(years: number): number {\n  return years > 5 ? 20 : years === 5 ? 15 : 0;\n}\n";
const OLD_LINE: &str = "  return years >= 5 ? 20 : 0;";
const NEW_LINE: &str = "  return years > 5 ? 20 : years === 5 ? 15 : 0;";

fn test_source(body: &str) -> String {
    format!(
        "import {{ expect, it }} from \"vitest\";\nimport {{ discount }} from \"../src/pricing\";\n\nit(\"discounts\", async () => {{\n{body}\n}});\n"
    )
}

/// Whether the edit from `old_line` to `new_line` of `owner_source` is
/// separated by an assertion of `test_source`.
fn separated_with(
    label: &str,
    owner_source: &str,
    old_line: &str,
    new_line: &str,
    test_source: &str,
    single_line_replacement: bool,
) -> Result<bool, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/pricing.ts"), owner_source)?;
    ts_write_file(&root.join("tests/pricing.test.ts"), test_source)?;
    let owner = extract_owners(Path::new("src/pricing.ts"), owner_source)
        .into_iter()
        .find(|owner| owner.name == "discount")
        .ok_or_else(|| format!("{label}: owner discount not extracted"))?;
    let line = owner_source
        .lines()
        .position(|text| text == new_line)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: changed line not found"))?;
    let tests = extract_tests(Path::new("tests/pricing.test.ts"), test_source);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let separated = ts_changed_return_observer_index(
        line,
        new_line,
        Some(old_line),
        single_line_replacement,
        &owner,
        &candidates,
        None,
        Some(&root),
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(separated.is_some())
}

fn separated(label: &str, body: &str) -> Result<bool, String> {
    separated_with(label, OWNER, OLD_LINE, NEW_LINE, &test_source(body), true)
}

#[test]
fn an_exact_assertion_at_an_input_the_edit_changes_witnesses_it() -> Result<(), String> {
    // 5 gives 20 before and 15 after.
    for (label, body) in [
        ("tobe", "  expect(discount(5)).toBe(20);"),
        ("toequal", "  expect(discount(5)).toEqual(20);"),
        ("new value", "  expect(discount(5)).toBe(15);"),
        ("await", "  expect(await discount(5)).toBe(20);"),
        (
            "one of several",
            "  expect(discount(6)).toBe(20);\n  expect(discount(5)).toBe(20);",
        ),
    ] {
        assert!(separated(label, body)?, "{label}");
    }
    Ok(())
}

#[test]
fn inputs_on_which_both_versions_agree_witness_nothing() -> Result<(), String> {
    // 6 gives 20 and 4 gives 0 on both sides.
    for (label, body) in [
        ("above", "  expect(discount(6)).toBe(20);"),
        ("below", "  expect(discount(4)).toBe(0);"),
    ] {
        assert!(!separated(label, body)?, "{label}");
    }
    Ok(())
}

#[test]
fn a_weak_negated_loose_or_partial_read_witnesses_nothing() -> Result<(), String> {
    for (label, body) in [
        ("negated", "  expect(discount(5)).not.toBe(7);"),
        ("relational", "  expect(discount(5)).toBeGreaterThan(10);"),
        ("truthy", "  expect(discount(5)).toBeTruthy();"),
        ("wrapped", "  expect(discount(5) > 10).toBe(true);"),
        ("arithmetic", "  expect(discount(5) + 1).toBe(21);"),
        (
            "asymmetric",
            "  expect(discount(5)).toEqual(expect.any(Number));",
        ),
        (
            "variable expected",
            "  const want = 20;\n  expect(discount(5)).toBe(want);",
        ),
        (
            "non-literal input",
            "  const years = 5;\n  expect(discount(years)).toBe(20);",
        ),
        ("promise", "  await expect(discount(5)).resolves.toBe(20);"),
        (
            "spaced promise",
            "  await expect(discount(5)). resolves.toBe(20);",
        ),
        // 20 before and 15 after: an expected value matching neither fails
        // on both versions.
        ("neither value", "  expect(discount(5)).toBe(99);"),
        (
            "shadowed",
            "  const discount = (years: number) => years;\n  expect(discount(5)).toBe(20);",
        ),
    ] {
        assert!(!separated(label, body)?, "{label}");
    }
    Ok(())
}

#[test]
fn an_input_off_every_compared_literal_witnesses_nothing() -> Result<(), String> {
    // 150 gives 120 before and 130 after, but only because an arm value
    // changed: 150 is on the same side of 100 in both versions.
    let old = "  return years >= 100 ? 120 : years;";
    let new = "  return years > 100 ? 130 : years;";
    let owner = format!("export function discount(years: number): number {{\n{new}\n}}\n");
    assert!(!separated_with(
        "moved condition",
        &owner,
        old,
        new,
        &test_source("  expect(discount(150)).toBe(130);"),
        true
    )?);
    // A comparison inside a comment compares nothing: 6 gives 20 before and
    // 25 after, and only the comment mentions it.
    let commented = "  return years >= 5 ? 25 : 0 /* years === 6 */;";
    let commented_owner =
        format!("export function discount(years: number): number {{\n{commented}\n}}\n");
    assert!(!separated_with(
        "commented comparison",
        &commented_owner,
        "  return years >= 5 ? 20 : 0;",
        commented,
        &test_source("  expect(discount(6)).toBe(20);"),
        true
    )?);
    // The same edit read at the compared literal is witnessed.
    assert!(separated_with(
        "moved condition at the boundary",
        &owner,
        old,
        new,
        &test_source("  expect(discount(100)).toBe(120);"),
        true
    )?);
    Ok(())
}

#[test]
fn a_sign_only_change_or_a_global_fold_witnesses_nothing() -> Result<(), String> {
    // `0` and `-0` both pass a `===` comparison against `0`.
    let zero_old = "  return years >= 5 ? 0 : 1;";
    let zero_new = "  return years > 5 ? 0 : years === 5 ? -0 : 1;";
    let zero_owner =
        format!("export function discount(years: number): number {{\n{zero_new}\n}}\n");
    assert!(!separated_with(
        "signed zero",
        &zero_owner,
        zero_old,
        zero_new,
        &test_source("  expect(discount(5)).toBe(0);"),
        true
    )?);
    // A module binding can rebind `String`, which the evaluator folds as the
    // built-in.
    let fold_old = "  return years >= 5 ? String(years) : '';";
    let fold_new = "  return years > 5 ? String(years) : years === 5 ? 'member' : '';";
    let fold_owner = format!(
        "const String = (_: number) => 'member';\nexport function discount(years: number): string {{\n{fold_new}\n}}\n"
    );
    assert!(!separated_with(
        "global fold",
        &fold_owner,
        fold_old,
        fold_new,
        &test_source("  expect(discount(5)).toBe('member');"),
        true
    )?);
    Ok(())
}

#[test]
fn an_owner_the_return_may_not_decide_witnesses_nothing() -> Result<(), String> {
    let test = test_source("  expect(discount(5)).toBe(20);");
    for (label, owner) in [
        (
            "early return",
            "export function discount(years: number): number {\n  if (years === 5) return 20;\n  return years > 5 ? 20 : years === 5 ? 15 : 0;\n}\n",
        ),
        (
            "rebound parameter",
            "export function discount(years: number): number {\n  years = years + 1;\n  return years > 5 ? 20 : years === 5 ? 15 : 0;\n}\n",
        ),
        (
            "statement on the declaration line",
            "export function discount(years: number): number { years += 1;\n  return years > 5 ? 20 : years === 5 ? 15 : 0;\n}\n",
        ),
        (
            "call before the return",
            "export function discount(years: number): number {\n  audit();\n  return years > 5 ? 20 : years === 5 ? 15 : 0;\n}\n",
        ),
        (
            "async",
            "export async function discount(years: number): Promise<number> {\n  return years > 5 ? 20 : years === 5 ? 15 : 0;\n}\n",
        ),
    ] {
        assert!(
            !separated_with(label, owner, OLD_LINE, NEW_LINE, &test, true)?,
            "{label}"
        );
    }
    // A change that is not a one-for-one line replacement has no reliable
    // old line to evaluate.
    assert!(!separated_with(
        "multi-line",
        OWNER,
        OLD_LINE,
        NEW_LINE,
        &test,
        false
    )?);
    // An expression the evaluator cannot read on the asserted input keeps
    // the verdict.
    let opaque = "export function discount(years: number): number {\n  return years > 5 ? 20 : years === 5 ? rate() : 0;\n}\n";
    assert!(!separated_with(
        "opaque",
        opaque,
        OLD_LINE,
        "  return years > 5 ? 20 : years === 5 ? rate() : 0;",
        &test,
        true
    )?);
    Ok(())
}

#[test]
fn dropped_deep_disjunct_does_not_witness_assertion_before_call() -> Result<(), String> {
    let owner_src = "export function freezeShallow(obj) {\n\tif (Object.isFrozen(obj) || typeof obj !== 'object') return false\n\tObject.freeze(obj)\n\treturn true\n}\nexport function freeze(obj, deep = false) {\n\tif (!freezeShallow(obj)) return obj\n\tObject.values(obj).forEach(v => freeze(v, true))\n\treturn obj\n}\n";
    let old_line = "\tif (!freezeShallow(obj) || !deep) return obj";
    let new_line = "\tif (!freezeShallow(obj)) return obj";
    let test_src = "import { expect, test } from 'vitest';\nimport { freeze } from '../src/lib';\ntest('assert first', () => {\n  const x = { a: { b: 1 } };\n  expect(Object.isFrozen(x.a)).toBe(false);\n  freeze(x);\n});\n";
    let root = ts_unique_tempdir("freeze-assert-order")?;
    ts_write_file(&root.join("src/lib.ts"), owner_src)?;
    ts_write_file(&root.join("tests/lib.test.ts"), test_src)?;
    let owner = extract_owners(Path::new("src/lib.ts"), owner_src)
        .into_iter()
        .find(|owner| owner.name == "freeze")
        .ok_or_else(|| "freeze owner not extracted".to_string())?;
    let line = owner_src
        .lines()
        .position(|line| line == new_line)
        .map(|index| index + 1)
        .ok_or_else(|| "changed line missing".to_string())?;
    let tests = extract_tests(Path::new("tests/lib.test.ts"), test_src);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let witness = super::returned_value_witness::ts_dropped_disjunct_argument_state_observer_index(
        line,
        new_line,
        old_line,
        true,
        &owner,
        &candidates,
        None,
        Some(&root),
    );
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        witness.is_none(),
        "assert-before-freeze must not witness, got index {witness:?}"
    );
    Ok(())
}
