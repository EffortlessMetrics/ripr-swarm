//! The actual-side shapes of a boolean projection (#18871, RIPR-SPEC-0243
//! rule 9b), read through the shared demotion.

use super::*;

const EXACT: (OracleKind, OracleStrength) = (OracleKind::ExactValue, OracleStrength::Strong);
const SMOKE: (OracleKind, OracleStrength) = (OracleKind::SmokeOnly, OracleStrength::Smoke);
const RELATIONAL: (OracleKind, OracleStrength) =
    (OracleKind::RelationalCheck, OracleStrength::Weak);

fn read(observed: &str, expected: &str) -> (OracleKind, OracleStrength) {
    demote_boolean_projection(EXACT, Some(observed), Some(expected))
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
        "get(1) !== 1",
        "!(get(1) === 2)",
        "!!(get(1) !== 2)",
        "Boolean(get(1) === 2)",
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
    ] {
        assert_eq!(read(observed, "true"), EXACT, "{observed}");
    }
}

#[test]
fn only_a_boolean_literal_expected_and_an_exact_grade_are_demoted() {
    assert_eq!(read("Boolean(get(1))", "1"), EXACT);
    assert_eq!(read("Boolean(get(1))", "'true'"), EXACT);
    assert_eq!(read("Boolean(get(1))", "truthy"), EXACT);
    assert_eq!(
        demote_boolean_projection(RELATIONAL, Some("Boolean(get(1))"), Some("true")),
        RELATIONAL
    );
    assert_eq!(demote_boolean_projection(EXACT, None, Some("true")), EXACT);
    assert_eq!(
        demote_boolean_projection(EXACT, Some("Boolean(get(1))"), None),
        EXACT
    );
}
