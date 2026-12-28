//! The actual-side shapes of a boolean projection (#18871, RIPR-SPEC-0243
//! rule 9b), read through the shared demotion.

use super::*;

const EXACT: (OracleKind, OracleStrength) = (OracleKind::ExactValue, OracleStrength::Strong);
const SMOKE: (OracleKind, OracleStrength) = (OracleKind::SmokeOnly, OracleStrength::Smoke);
const RELATIONAL: (OracleKind, OracleStrength) =
    (OracleKind::RelationalCheck, OracleStrength::Weak);

fn read(observed: &str, expected: &str) -> (OracleKind, OracleStrength) {
    read_in(observed, expected, observed)
}

fn read_in(observed: &str, expected: &str, file: &str) -> (OracleKind, OracleStrength) {
    let allocator = Allocator::default();
    let actual = Parser::new(&allocator, observed, SourceType::ts()).parse_expression();
    assert!(actual.is_ok());
    let expected = Parser::new(&allocator, expected, SourceType::ts()).parse_expression();
    assert!(expected.is_ok());
    demote_boolean_projection(
        EXACT,
        actual.as_ref().ok(),
        expected.as_ref().ok(),
        &[],
        "toBe",
        false,
        file,
    )
}

#[test]
fn truthiness_projections_read_smoke() {
    for observed in [
        "Boolean(get(1))",
        "(Boolean(get(1)))",
        "!get(1)",
        "!!get(1)",
        "Number.isInteger(get(1))",
        "Number.isFinite(get(1))",
        "Number.isNaN(get(1))",
        "Array.isArray(get(1))",
        "isNaN(get(1))",
        "isFinite(get(1))",
        "Boolean (get(1))",
        "window.Boolean(get(1))",
        "globalThis.isNaN(get(1))",
        "Boolean?.(get(1))",
        "Number['isInteger'](get(1))",
        "Number.isSafeInteger(get(1))",
        "Object.hasOwn(get(1), 'k')",
        "String(get(1)).startsWith('2')",
        "String(get(1)).includes('>')",
        "/^[0-9]+$/.test(String(get(1)))",
        "get(1) ? true : false",
        "!!get(1) || false",
        "Boolean(get(1)) && Boolean(2)",
        "Boolean(get(1)) === true",
    ] {
        assert_eq!(read(observed, "true"), SMOKE, "{observed}");
        assert_eq!(read(observed, "false"), SMOKE, "{observed}");
    }
}

#[test]
fn relational_projections_read_relational() {
    for observed in [
        "get(1) > 0",
        "get(1) >= 0",
        "get(1)<0",
        "get(1) <= 0",
        "(get(1) > 0)",
        "'a' in get(1)",
        "get(1) instanceof Map",
        "get<number>(1) > 0",
        "get(1) + 1 > 0",
        "get(1) >> 1 > 0",
        "get(1) > 0 && true",
        "get(1) > 0 === true",
        "[get(1)].some(v => v > 0)",
        "[get(1)].every(v => v > 0)",
    ] {
        assert_eq!(read(observed, "true"), RELATIONAL, "{observed}");
    }
}

#[test]
fn other_actual_sides_keep_the_exact_grade() {
    for observed in [
        "get(1)",
        "isReady()",
        "get(1) === 1",
        "!(get(1) === 2)",
        "Boolean(get(1) === 2)",
        "!Boolean(get(1) === 2)",
        "Boolean(Boolean(get(1) === 2))",
        "Boolean (get(1) == 2)",
        "get(1) == 1",
        "get(1) > 0 && ok",
        "get(1) > 0 || ok",
        "get(1) ?? Boolean(x)",
        "ok ? get(1) > 0 : false",
        "get(1) >> 1",
        "get(1) << 1",
        "get<number>(1)",
        "get<Map<string, number>>(1)",
        "[get(1)].map((v) => v > 0)",
        "get(1, (v) => v > 0)",
        "get(1, 'a > 0')",
        "get(1, `Boolean(${x})`)",
        "get(1) /* > 0 */",
        "Boolean(get(1)) + 1",
        "new Boolean(get(1))",
        "obj.in",
        "min(1)",
        "x?.y",
        "typeof get(1)",
        "Math.sign(get(1))",
        "new Set([get(1)]).has(2)",
        "get(1) === 2 ? true : false",
        "Boolean(get(1)) && get(1) === 2",
        "(get(1) === 2) === true",
        "obj.Boolean(get(1))",
        "obj[method](get(1))",
        "[get(1)].some(v => v === 2)",
        "/^2$/.test(String(get(1)))",
    ] {
        assert_eq!(read(observed, "true"), EXACT, "{observed}");
    }
}

#[test]
fn only_a_boolean_literal_expected_and_an_exact_grade_are_demoted() {
    assert_eq!(read("Boolean(get(1))", "1"), EXACT);
    assert_eq!(read("Boolean(get(1))", "'true'"), EXACT);
    assert_eq!(read("Boolean(get(1))", "truthy"), EXACT);
    let allocator = Allocator::default();
    let actual = Parser::new(&allocator, "Boolean(get(1))", SourceType::ts()).parse_expression();
    assert!(actual.is_ok());
    let expected = Parser::new(&allocator, "true", SourceType::ts()).parse_expression();
    assert!(expected.is_ok());
    assert_eq!(
        demote_boolean_projection(
            RELATIONAL,
            actual.as_ref().ok(),
            expected.as_ref().ok(),
            &[],
            "toBe",
            false,
            ""
        ),
        RELATIONAL
    );
    assert_eq!(
        demote_boolean_projection(EXACT, None, expected.as_ref().ok(), &[], "toBe", false, ""),
        EXACT
    );
    assert_eq!(
        demote_boolean_projection(EXACT, actual.as_ref().ok(), None, &[], "toBe", false, ""),
        EXACT
    );
}

#[test]
fn exclusions_are_weak_only_when_the_comparison_succeeds() {
    for observed in [
        "get(1) !== 1",
        "get(1) != null",
        "get(1) !== undefined",
        "1 !== get(1)",
    ] {
        assert_eq!(read(observed, "true"), RELATIONAL, "{observed}");
        assert_eq!(read(observed, "false"), EXACT, "{observed}");
    }
    assert_eq!(read("new Set([get(1)]).has(2)", "false"), RELATIONAL);
    assert_eq!(read("get(1) !== false", "true"), RELATIONAL);
    assert_eq!(read("(get(1) > 0) !== true", "false"), RELATIONAL);
    assert_eq!(read("false !== (get(1) > 0)", "true"), RELATIONAL);
    assert_eq!(read("true !== Boolean(get(1))", "false"), SMOKE);
    for observed in [
        "(get(1) === 2) !== false",
        "false !== (get(1) === 2)",
        "(get(1) !== 2) !== true",
        "!(get(1) === 2) !== true",
        "Boolean(get(1) === 2) !== false",
        "new Set([get(1)]).has(2) !== false",
        "[get(1)].some(v => v === 2) !== false",
        "(get(1) === 2 ? true : false) !== false",
        "/^2$/.test(String(get(1))) !== false",
    ] {
        assert_eq!(read(observed, "true"), EXACT, "{observed}");
    }
}

#[test]
fn a_wrapper_passes_the_required_outcome_to_its_comparison() {
    for (observed, expected) in [
        ("!!(get(1) !== 2)", "true"),
        ("!(get(1) !== 4)", "false"),
        ("Boolean(get(1) !== 4)", "true"),
        ("get(1) !== 4 ? false : true", "false"),
        ("new Set([get(1), 2]).has(2)", "true"),
        ("new Set([1, 2]).has(get(1))", "true"),
        ("/^2$/.test(String(get(1)))", "false"),
        ("[get(1), 2].some(v => v === 2)", "true"),
    ] {
        assert_eq!(read(observed, expected), RELATIONAL, "{observed}");
    }
    for observed in ["[get(1)].some(Boolean)", "[get(1)].every(Number.isInteger)"] {
        assert_eq!(read(observed, "true"), SMOKE, "{observed}");
    }
}

#[test]
fn boolean_expectations_require_a_fixed_boolean() {
    for expected in [
        "(true)",
        "!0",
        "!!1",
        "Boolean(true)",
        "!false",
        "true as boolean",
    ] {
        assert_eq!(read("get(1) > 0", expected), RELATIONAL, "{expected}");
    }
    for expected in [
        "Boolean(flag)",
        "flag as boolean",
        "1 as unknown as boolean",
    ] {
        assert_eq!(read("get(1) > 0", expected), EXACT, "{expected}");
    }
}

#[test]
fn projections_resolve_only_direct_const_bindings_in_the_callback() -> Result<(), String> {
    for (body, expected) in [
        (
            "const ok: boolean = get(1) > 0; return expect(ok).toBe(true);",
            RELATIONAL,
        ),
        (
            "const ok = Boolean(\nget(1)\n)\nexpect(ok).toBe(true)",
            SMOKE,
        ),
        (
            "const ok = get(1) > 0; { const ok = get(1) === 2; expect(ok).toBe(true); }",
            EXACT,
        ),
        (
            "let ok = get(1) > 0; ok = get(1) === 2; expect(ok).toBe(true);",
            EXACT,
        ),
        ("expect(ok).toBe(true); const ok = get(1) > 0;", EXACT),
        (
            "const ok = get(1) > 0; const alias = ok; expect(alias).toBe(true);",
            EXACT,
        ),
        (
            "const yes = true; { const yes = flag; expect(get(1) > 0).toBe(yes); }",
            EXACT,
        ),
        (
            "const ok = get(1) > 0; await expect(Promise.resolve(ok)).resolves.toBe(true);",
            RELATIONAL,
        ),
        (
            "await expect(helper(get(1) > 0)).resolves.toBe(true);",
            EXACT,
        ),
        (
            "await expect(Promise.resolve(get(1) === 2)).resolves.toBe(true);",
            EXACT,
        ),
    ] {
        let source = format!(
            "import {{ expect, test }} from 'vitest';\ntest('check', async () => {{ {body} }});"
        );
        let tests = extract_tests(Path::new("test/get.test.ts"), &source);
        let [test] = tests.as_slice() else {
            return Err(format!("expected one test for {body}"));
        };
        let [assertion] = test.assertions.as_slice() else {
            return Err(format!("expected one assertion for {body}"));
        };
        assert_eq!(
            (&assertion.oracle_kind, &assertion.oracle_strength),
            (&expected.0, &expected.1),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_joined_comparison_under_a_wrapper_stays_exact_when_every_clause_pins() {
    for (observed, expected) in [
        ("Boolean(get(1) === 2 && get(2) === 3)", "true"),
        ("!!(get(1) === 2 && get(2) === 3)", "true"),
        ("!(get(1) !== 2 || get(2) !== 3)", "true"),
        ("!(get(1) === 2 && get(2) === 3)", "false"),
        ("(get(1) === 2 && get(2) === 3) ? true : false", "true"),
        (
            "Boolean(get(1) === 2 && (get(2) === 3 && !(get(3) !== 4)))",
            "true",
        ),
    ] {
        assert_eq!(read(observed, expected), EXACT, "{observed}");
    }
    for (observed, expected) in [
        // Either clause may be the one that failed or held.
        ("Boolean(get(1) === 2 && get(2) === 3)", "false"),
        ("Boolean(get(1) === 2 || get(2) === 3)", "true"),
        // One value ruled out, not one pinned.
        ("!(get(1) === 5 || get(1) === 6)", "true"),
        ("Boolean((get(1) === 5) === false && n === 2)", "true"),
        ("Boolean(get(1) == 2 && get(2) === 3)", "true"),
        // The clause that reads the owner leaves its value open.
        ("Boolean(get(1) > 0 && n === 2)", "true"),
        ("Boolean(get(1) && n === 2)", "true"),
        ("Boolean(get(1) ?? n === 2)", "true"),
        // Two readings that agree, or one part of the result.
        ("Boolean(get(1) === get(1) && get(2) === 3)", "true"),
        (
            "Boolean((get(1) > 0) === (get(1) < 10) && get(2) === 3)",
            "true",
        ),
        ("Boolean(get(1).length === 2 && get(2) === 3)", "true"),
        ("Boolean(String(get(1)) === '2' && get(2) === 3)", "true"),
        ("Boolean(parseInt(get(1)) === 2 && get(2) === 3)", "true"),
        ("Boolean(pick(get(1)) === 2 && get(2) === 3)", "true"),
        (
            "[1].some(() => Boolean(get(1) === 2 && get(2) === 3))",
            "true",
        ),
        // Another function may be one that no reader follows.
        ("Boolean(get(1) === 2 && xs.indexOf(2) === 1)", "true"),
        ("Boolean(api.get(1) === 2 && api.put(2) === 3)", "true"),
        // The names of types.
        ("Boolean((get(1) as any) === 2 && get(2) === 3)", "true"),
        ("Boolean((get(1) === 2 && get(2) === 3) as boolean)", "true"),
        ("Boolean(get(1) === 2 && get(2) === 3) as boolean", "true"),
        ("!!(get(1) === 2 && get(2) === 3) satisfies boolean", "true"),
        ("Boolean(get<number>(1) === 2 && get(2) === 3)", "true"),
        ("Boolean(get(1 as const) === 2 && get(2) === 3)", "true"),
        ("Boolean(1 === 1 && get(1) === 2)", "true"),
    ] {
        assert_ne!(read(observed, expected), EXACT, "{observed}");
    }
}

#[test]
fn a_join_under_boolean_stays_smoke_where_the_file_may_rename_it() {
    let observed = "Boolean(get(1) === 2 && get(2) === 3)";
    for beside in [
        "",
        "xs.filter(Boolean);",
        "isBoolean(1);",
        "// a Boolean value",
        "const kind = 'Boolean';",
        "Boolean(1);",
    ] {
        let file = format!("{beside}\n{observed}");
        assert_eq!(read_in(observed, "true", &file), EXACT, "{beside}");
    }
    for beside in [
        "interface Boolean { x?: number }",
        "import { Boolean } from './own';",
        "const { Boolean } = own;",
        "function Boolean(v: any) { return v; }",
        "function* Boolean(v: any) { yield v; }",
        "const echo = (Boolean) => Boolean;",
        "function echo(Boolean) { return 1; }",
        "Boolean = own;",
        "try { run(); } catch (Boolean) {}",
    ] {
        let file = format!("{beside}\n{observed}");
        assert_ne!(read_in(observed, "true", &file), EXACT, "{beside}");
    }
}
