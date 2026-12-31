#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::super::tests::test_owner;
use super::*;
use std::collections::HashMap;
use std::path::PathBuf;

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

fn empty_reexports() -> ReExportIndex {
    ReExportIndex::empty()
}

#[test]
fn bare_entry_call_beside_owner_assertion_is_not_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  expect(f(0)).toBe(0);\n  g(5);\n});")?;
    assert!(!module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
    ));
    Ok(())
}

#[test]
fn direct_assertion_on_entry_counts_as_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  expect(g(5)).toBe(11);\n});")?;
    assert!(module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
    ));
    Ok(())
}

#[test]
fn local_bound_from_entry_call_counts_as_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  const out = g(5);\n  expect(out).toBe(11);\n});")?;
    assert!(module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
    ));
    Ok(())
}

#[test]
fn unused_local_from_entry_call_does_not_count() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', () => {\n  const unused = g(5);\n  expect(f(0)).toBe(0);\n});")?;
    assert!(!module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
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
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
    ));
    Ok(())
}

#[test]
fn barrel_renamed_entry_call_counts_when_asserted() -> Result<(), String> {
    const M_SOURCE: &str = "export function f(n: number) { return n * 2; }\nexport function g(n: number) { return f(n) + 1; }\n";
    const BARREL: &str = "export { g } from './m';\n";
    let test_file = Path::new("src/m.test.ts");
    let test_source = "import { expect, it } from 'vitest';\n\
        import { f } from './m';\nimport { g as wrapped } from './barrel';\n\
        it('t', () => {\n  expect(f(0)).toBe(0);\n  expect(wrapped(5)).toBe(11);\n});";
    let mut sources = HashMap::new();
    sources.insert(PathBuf::from("src/m.ts"), M_SOURCE.to_string());
    sources.insert(PathBuf::from("src/barrel.ts"), BARREL.to_string());
    sources.insert(test_file.to_path_buf(), test_source.to_string());
    let paths = [
        PathBuf::from("src/m.ts"),
        PathBuf::from("src/barrel.ts"),
        test_file.to_path_buf(),
    ];
    let index = ReExportIndex::build(&paths, &sources, Path::new(""), None, |path: &Path| {
        path == test_file
    });
    let f = extract_owners(Path::new("src/m.ts"), M_SOURCE)
        .into_iter()
        .find(|owner| owner.name == "f")
        .ok_or("owner f missing")?;
    let g = extract_owners(Path::new("src/m.ts"), M_SOURCE)
        .into_iter()
        .find(|owner| owner.name == "g")
        .ok_or("owner g missing")?;
    let test = extract_tests(test_file, test_source)
        .into_iter()
        .next()
        .ok_or("expected one extracted test")?;
    assert!(module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &index,
        None,
        Some(Path::new("")),
    ));
    Ok(())
}

#[test]
fn awaited_entry_bound_local_counts_as_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test =
        m_test("it('t', async () => {\n  const out = await g(5);\n  expect(out).toBe(11);\n});")?;
    assert!(module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
    ));
    Ok(())
}

#[test]
fn bare_awaited_entry_beside_owner_assertion_is_not_tested() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = m_test("it('t', async () => {\n  await g(5);\n  expect(f(0)).toBe(0);\n});")?;
    assert!(!module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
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
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
    ));
    Ok(())
}

#[test]
fn owner_assertion_beside_side_effect_assertion_still_tests_entry() -> Result<(), String> {
    let (f, g) = owner_pair();
    let test = test_from(
        "import { expect, it } from 'vitest';\nimport { f, g, totals } from './m';\n",
        "it('t', () => {\n  expect(f(0)).toBe(0);\n  g(5);\n  expect(totals.sum).toBe(11);\n});",
    )?;
    assert!(module_entry_test_assertion_reads_result(
        &test,
        &g,
        &f,
        &empty_reexports(),
        None,
        None
    ));
    Ok(())
}
