//! RIPR-SPEC-0247 rule 5: a truthiness assertion on a literal-argument call
//! to an owner declared to return `boolean` is an exact pin.

use super::*;

const ADULT: &str = "export function isAdult(age: number): boolean {\n  return age >= 18;\n}\n";

fn node_test(body: &str) -> String {
    format!(
        "import {{ test }} from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport {{ isAdult }} from \"../src/adult\";\n\ntest(\"adult\", () => {{\n{body}\n}});\n"
    )
}

/// Related candidates and assertions read as the plain exact check for `isAdult` as declared by
/// `owner_source`, read against `test_source`.
fn boolean_pin_credits(
    label: &str,
    owner_source: &str,
    test_source: &str,
) -> Result<(usize, usize), String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/adult.ts"), owner_source)?;
    ts_write_file(&root.join("tests/adult.test.ts"), test_source)?;
    let owner = extract_owners(Path::new("src/adult.ts"), owner_source)
        .into_iter()
        .find(|owner| owner.name == "isAdult")
        .ok_or_else(|| format!("{label}: owner isAdult not extracted"))?;
    let tests = extract_tests(Path::new("tests/adult.test.ts"), test_source);
    let candidates = related_test_candidates(
        &owner,
        &tests,
        Some(&root),
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    let sources = std::collections::HashMap::from([(
        PathBuf::from("tests/adult.test.ts"),
        test_source.to_string(),
    )]);
    let readings =
        ts_boolean_answer_readings(&owner, &candidates, Some(&sources), None, Some(&root));
    // Each rewritten check must be an exact one of the call without its `!`.
    let credited = readings
        .iter()
        .flat_map(|(index, copy)| {
            let written = &candidates[*index].test.assertions;
            copy.assertions.iter().zip(written)
        })
        .filter(|(read, written)| {
            matches!(read.oracle_kind, OracleKind::ExactValue)
                && (matches!(written.oracle_kind, OracleKind::SmokeOnly)
                    || read.observed_expression != written.observed_expression)
                && !read
                    .observed_expression
                    .as_deref()
                    .is_some_and(|text| text.starts_with('!'))
        })
        .count();
    let _ = std::fs::remove_dir_all(&root);
    Ok((candidates.len(), credited))
}

#[test]
fn boolean_return_annotation_reads_only_an_exact_boolean() {
    for owner in [
        ADULT,
        "(age: number): boolean => age >= 18",
        "function f(cb: (x: number) => void): boolean {\n  return true;\n}",
    ] {
        assert!(ts_owner_declares_boolean_return(owner), "{owner}");
    }
    for owner in [
        "function f(age: number) {\n  return age >= 18;\n}",
        "function f(age: number): boolean | undefined {\n  return undefined;\n}",
        "function f(age: number): Promise<boolean> {\n  return Promise.resolve(true);\n}",
        "async function f(age: number): boolean {\n  return true;\n}",
        "function f(age: number): number {\n  return 1;\n}",
        "function f<T>(age: T): boolean {\n  return true;\n}",
    ] {
        assert!(!ts_owner_declares_boolean_return(owner), "{owner}");
    }
}

#[test]
fn truthiness_assertions_on_literal_calls_are_pins() -> Result<(), String> {
    let test = node_test("  assert.ok(isAdult(18));\n  assert.ok(!isAdult(17));");
    assert_eq!(boolean_pin_credits("bool-pin-node", ADULT, &test)?, (1, 2));
    let jest = "import { isAdult } from \"../src/adult\";\n\nit(\"adult\", () => {\n  expect(isAdult(18)).toBeTruthy();\n  expect(isAdult(17)).toBeFalsy();\n});\n";
    assert_eq!(boolean_pin_credits("bool-pin-jest", ADULT, jest)?, (1, 2));
    Ok(())
}

#[test]
fn a_non_boolean_owner_or_a_wrapped_call_is_not_a_pin() -> Result<(), String> {
    let test = node_test("  assert.ok(isAdult(18));\n  assert.ok(!isAdult(17));");
    for (label, owner) in [
        (
            "number",
            "export function isAdult(age: number): number {\n  return age >= 18 ? 1 : 0;\n}\n",
        ),
        (
            "unannotated",
            "export function isAdult(age: number) {\n  return age >= 18;\n}\n",
        ),
        (
            "union",
            "export function isAdult(age: number): boolean | null {\n  return age >= 18;\n}\n",
        ),
    ] {
        assert_eq!(boolean_pin_credits(label, owner, &test)?, (1, 0), "{label}");
    }
    for (label, body) in [
        (
            "dynamic argument",
            "  const age = 20;\n  assert.ok(isAdult(age));",
        ),
        ("conjunction", "  assert.ok(isAdult(18) && true);"),
        ("member", "  assert.ok(isAdult(18).valueOf());"),
        ("wrapper call", "  assert.ok(Boolean(isAdult(18)));"),
        (
            "shadowed",
            "  const isAdult = (age: number) => age;\n  assert.ok(isAdult(18));",
        ),
    ] {
        let test = node_test(body);
        assert_eq!(boolean_pin_credits(label, ADULT, &test)?.1, 0, "{label}");
    }
    Ok(())
}

/// #21991: comparing the negated answer of a `boolean` owner with a fixed
/// boolean fails for exactly the other answer.
#[test]
fn a_negated_answer_compared_with_a_boolean_is_a_pin() -> Result<(), String> {
    for (label, body) in [
        ("negated", "  assert.equal(!isAdult(17), true);"),
        (
            "negated twice",
            "  assert.strictEqual(!!isAdult(18), true);",
        ),
        (
            "held",
            "  const minor = !isAdult(17);\n  assert.equal(minor, true);",
        ),
        (
            "result held",
            "  const adult = isAdult(17);\n  assert.equal(!adult, true);",
        ),
        (
            "held, truthiness",
            "  const minor = !isAdult(17);\n  assert.ok(minor);",
        ),
    ] {
        let test = node_test(body);
        assert_eq!(boolean_pin_credits(label, ADULT, &test)?, (1, 1), "{label}");
    }
    let unannotated = "export function isAdult(age: number) {\n  return age >= 18;\n}\n";
    let test = node_test("  assert.equal(!isAdult(17), true);");
    assert_eq!(
        boolean_pin_credits("negated, unannotated", unannotated, &test)?,
        (1, 0)
    );
    for (label, body) in [
        (
            "held, reassigned",
            "  let minor = !isAdult(17);\n  minor = true;\n  assert.equal(minor, true);",
        ),
        (
            "held, joined",
            "  const minor = !isAdult(17) || true;\n  assert.equal(minor, true);",
        ),
        (
            "held, dynamic argument",
            "  const age = 17;\n  const minor = !isAdult(age);\n  assert.equal(minor, true);",
        ),
        (
            "held, read twice",
            "  const minor = !isAdult(17);\n  if (!minor) return;\n  assert.equal(minor, true);",
        ),
        ("relational", "  assert.equal(!isAdult(17) > false, true);"),
    ] {
        let test = node_test(body);
        assert_eq!(boolean_pin_credits(label, ADULT, &test)?.1, 0, "{label}");
    }
    Ok(())
}

#[test]
fn a_same_named_function_from_another_module_is_not_a_pin() -> Result<(), String> {
    let test = node_test("  assert.ok(isAdult(18));").replace("../src/adult", "../src/other-adult");
    assert_eq!(boolean_pin_credits("bool-pin-foreign", ADULT, &test)?.1, 0);
    Ok(())
}

#[test]
fn renamed_and_namespace_imports_of_the_owner_are_pins() -> Result<(), String> {
    let renamed =
        node_test("  assert.ok(adult(18));").replace("{ isAdult }", "{ isAdult as adult }");
    assert_eq!(
        boolean_pin_credits("bool-pin-renamed", ADULT, &renamed)?,
        (1, 1)
    );
    let namespace =
        node_test("  assert.ok(!adults.isAdult(17));").replace("{ isAdult }", "* as adults");
    assert_eq!(
        boolean_pin_credits("bool-pin-namespace", ADULT, &namespace)?,
        (1, 1)
    );
    Ok(())
}
