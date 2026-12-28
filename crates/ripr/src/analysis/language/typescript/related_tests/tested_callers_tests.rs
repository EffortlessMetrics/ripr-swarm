#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::super::tests::test_owner;
use super::*;

fn owner_pair() -> (TypeScriptOwner, TypeScriptOwner) {
    let f = test_owner("f", "src/m.ts");
    let g = test_owner("g", "src/m.ts");
    (f, g)
}

fn test_from(prefix: &str, body: &str) -> Result<TypeScriptTest, String> {
    extract_tests(Path::new("src/m.test.ts"), &format!("{prefix}{body}"))
        .into_iter()
        .next()
        .ok_or_else(|| "expected one extracted test".to_string())
}

fn m_test(body: &str) -> Result<TypeScriptTest, String> {
    test_from(
        "import { expect, it } from 'vitest';\nimport { f, g } from './m';\n",
        body,
    )
}

#[test]
fn bare_entry_call_beside_owner_assertion_is_not_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  expect(f(0)).toBe(0);\n  g(5);\n});")?;
    assert!(!module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}

#[test]
fn direct_assertion_on_entry_counts_as_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  expect(g(5)).toBe(11);\n});")?;
    assert!(module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}

#[test]
fn local_bound_from_entry_call_counts_as_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  const out = g(5);\n  expect(out).toBe(11);\n});")?;
    assert!(module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}

#[test]
fn unused_local_from_entry_call_does_not_count() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  const unused = g(5);\n  expect(f(0)).toBe(0);\n});")?;
    assert!(!module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}

#[test]
fn import_alias_entry_call_still_counts_when_asserted() -> Result<(), String> {
    let (f, mut g) = owner_pair();
    g.name = "helper".into();
    let test = test_from(
        "import { expect, it } from 'vitest';\nimport { f } from './m';\nimport { helper as h } from './m';\n",
        "it('t', () => {\n  expect(h(5)).toBe(11);\n});",
    )?;
    assert!(module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}

#[test]
fn awaited_entry_bound_local_counts_as_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test =
        m_test("it('t', async () => {\n  const out = await g(5);\n  expect(out).toBe(11);\n});")?;
    assert!(module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}

#[test]
fn bare_awaited_entry_beside_owner_assertion_is_not_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', async () => {\n  await g(5);\n  expect(f(0)).toBe(0);\n});")?;
    assert!(!module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}

#[test]
fn side_effect_assertion_after_bare_entry_call_counts_as_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = test_from(
        "import { expect, it } from 'vitest';\nimport { g, totals } from './m';\n",
        "it('g', () => {\n  g(5);\n  expect(totals.sum).toBe(11);\n});",
    )?;
    assert!(module_entry_test_assertion_reads_result(
        &test, &g, &f, None, None
    ));
    Ok(())
}
