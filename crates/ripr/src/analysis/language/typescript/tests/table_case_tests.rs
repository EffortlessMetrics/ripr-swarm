//! Inline literal `test.each` / `it.each` tables read one concrete case per
//! row: the row's input literals reach the predicate boundary witness and
//! its expected literal is the assertion's expected value. Each test pins
//! the parsed per-row assertions before the class.

use super::*;

const TIER: &str = "export function loyaltyTier(points: number): string {\n  if (1000 <= points) {\n    return \"gold\";\n  }\n  return \"silver\";\n}\n";
const TIER_LINE: (usize, &str) = (2, "  if (1000 <= points) {");

fn table_test(rows: &str) -> String {
    format!(
        "import {{ loyaltyTier }} from \"../src/tier\";\n\ntest.each([\n{rows}\n])(\"%i points earn %s\", (points, tier) => {{\n  expect(loyaltyTier(points)).toBe(tier);\n}});\n"
    )
}

fn observed_and_expected(source: &str) -> Vec<(Option<String>, Option<String>, bool, usize)> {
    extract_tests(Path::new("tests/tier.test.ts"), source)
        .iter()
        .flat_map(|test| test.assertions.iter())
        .map(|assertion| {
            (
                assertion.observed_expression.clone(),
                assertion.expected_value_or_variant.clone(),
                assertion.has_dynamic_matcher_arg,
                assertion.line,
            )
        })
        .collect()
}

fn tier_finding(label: &str, source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/tier.ts"), TIER)?;
    ts_write_file(&root.join("tests/tier.test.ts"), source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/tier.ts", &[TIER_LINE])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == TIER_LINE.0)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn literal_table_rows_pinning_the_boundary_are_exposed() -> Result<(), String> {
    let source = table_test("  [999, \"silver\"],\n  [1000, \"gold\"],");
    assert_eq!(
        observed_and_expected(&source),
        vec![
            (
                Some("loyaltyTier(999)".to_string()),
                Some("\"silver\"".to_string()),
                false,
                7
            ),
            (
                Some("loyaltyTier(1000)".to_string()),
                Some("\"gold\"".to_string()),
                false,
                7
            ),
        ]
    );
    let finding = tier_finding("table-boundary-pinned", &source)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_evidence_lacks(&finding, "typescript_table_case_unresolved");
    Ok(())
}

#[test]
fn each_generator_callbacks_contribute_no_assertions() {
    let source = r#"import { test, expect } from "vitest";
import { loyaltyTier } from "../src/tier";
const rows = [[1000, "gold"]];
test.each([[999, "silver"], [1000, "gold"]])("generator", function* (points, tier) {
    expect(loyaltyTier(points)).toBe(tier);
});
test.each(rows)("fallback", function* (points, tier) {
    expect(loyaltyTier(points)).toBe("gold");
});
test.each([[1000, "gold"]])("ordinary", function (points, tier) {
    expect(loyaltyTier(points)).toBe(tier);
});
"#;
    let tests = extract_tests(Path::new("tests/tier.test.ts"), source);
    let registrations: Vec<_> = tests
        .iter()
        .map(|test| (test.local_name.as_str(), test.assertions.len()))
        .collect();
    assert_eq!(
        registrations,
        [("generator", 0), ("fallback", 0), ("ordinary", 1)]
    );
    assert_eq!(
        observed_and_expected(source),
        [(
            Some("loyaltyTier(1000)".into()),
            Some(r#""gold""#.into()),
            false,
            11
        )]
    );
}

#[test]
fn only_the_ordinary_table_callback_exposes_the_changed_boundary() -> Result<(), String> {
    let rows = table_test(r#"  [999, "silver"], [1000, "gold"],"#);
    let ordinary = rows.replace("(points, tier) =>", "function (points, tier)");
    let generator = rows.replace("(points, tier) =>", "function* (points, tier)");

    let live = tier_finding("each-ordinary-function-boundary", &ordinary)?;
    assert_eq!(live.class, ExposureClass::Exposed);
    let dormant = tier_finding("each-generator-function-boundary", &generator)?;
    assert_ne!(dormant.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn literal_table_rows_missing_the_boundary_stay_a_gap() -> Result<(), String> {
    let source = table_test("  [500, \"silver\"],\n  [2000, \"gold\"],");
    assert_eq!(
        observed_and_expected(&source),
        vec![
            (
                Some("loyaltyTier(500)".to_string()),
                Some("\"silver\"".to_string()),
                false,
                7
            ),
            (
                Some("loyaltyTier(2000)".to_string()),
                Some("\"gold\"".to_string()),
                false,
                7
            ),
        ]
    );
    let finding = tier_finding("table-boundary-missed", &source)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// A table that is neither an inline array of literal rows nor a constant
/// holding one keeps the row parameter, so the expected value stays dynamic and unresolved.
#[test]
fn non_literal_table_stays_unresolved() -> Result<(), String> {
    let source = "import { loyaltyTier } from \"../src/tier\";\n\nlet rows = [\n  [999, \"silver\"],\n  [1000, \"gold\"],\n];\ntest.each(rows)(\"%i points earn %s\", (points, tier) => {\n  expect(loyaltyTier(points)).toBe(tier);\n});\n";
    assert_eq!(
        observed_and_expected(source),
        vec![(Some("loyaltyTier(points)".to_string()), None, true, 8)]
    );
    let finding = tier_finding("table-variable", source)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_evidence_contains(&finding, "typescript_table_case_unresolved");

    let computed = table_test("  [999, \"silver\"],\n  [base + 1, \"gold\"],");
    assert_eq!(
        observed_and_expected(&computed),
        vec![(Some("loyaltyTier(points)".to_string()), None, true, 7)]
    );
    Ok(())
}

/// A non-ASCII parameter or body fails closed: the row substitution scans
/// ASCII identifiers only.
#[test]
fn non_ascii_table_stays_unresolved() {
    let parameter = "import { loyaltyTier } from \"../src/tier\";\n\ntest.each([\n  [999, \"silver\"],\n])(\"%i\", (pointsé, tier) => {\n  expect(loyaltyTier(pointsé)).toBe(tier);\n});\n";
    assert_eq!(
        observed_and_expected(parameter),
        vec![(Some("loyaltyTier(pointsé)".to_string()), None, true, 6)]
    );
    let body = "import { loyaltyTier } from \"../src/tier\";\n\ntest.each([\n  [999, \"silver\"],\n])(\"%i\", (points, tier) => {\n  const pointsé = 1;\n  expect(loyaltyTier(points)).toBe(tier);\n});\n";
    assert_eq!(
        observed_and_expected(body),
        vec![(Some("loyaltyTier(points)".to_string()), None, true, 7)]
    );
}

// Independent literal-oracle additions for tests/table_case_tests.rs.
// Reuses its retained public analyze_diff helper `tier_finding`.
#[test]
fn empty_parameter_tables_register_no_test_evidence() -> Result<(), String> {
    for registration in [
        r#"test.each([])("dead", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"it.each([])("dead", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"test.only.each([])("dead", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"test.concurrent.each([])("dead", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"test.each(([] as const))("dead", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"describe.each([])("dead suite", () => { test("dead child", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });"#,
        r#"suite.each([])("dead suite", () => { test("dead child", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });"#,
        r#"describe.each(([] satisfies readonly unknown[]))("dead suite", () => { test("dead child", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });"#,
        r#"test.skip("dead", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"test.todo("dead", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
    ] {
        let source = format!("import {{ loyaltyTier }} from \"../src/tier\";\n{registration}\n");
        let file = Path::new("tests/tier.test.ts");
        let tests = extract_tests(file, &source);
        assert_eq!(tests.len(), 0, "{registration}");
        assert_eq!(observed_and_expected(&source), Vec::new(), "{registration}");
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_none(),
            "{registration}"
        );
        let finding = tier_finding("empty-parameter-table", &source)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{registration}");
        assert_eq!(finding.ripr.reach.state, StageState::No, "{registration}");
        assert_eq!(finding.related_tests.len(), 0, "{registration}");
        assert_evidence_lacks(&finding, "typescript_test_extraction_partial");
    }
    Ok(())
}

#[test]
fn nonempty_zero_parameter_cases_and_ordinary_siblings_retain_exact_credit() -> Result<(), String> {
    for registration in [
        r#"test.each([[]])("live", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"test.only.each([[]])("live", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"test.each([1000])("live", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
        r#"describe("live suite", () => { test("live", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });"#,
        r#"describe.each([])("dead suite", () => { test("dead child", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });
           test("live", () => { expect(loyaltyTier(1000)).toBe("gold"); });"#,
    ] {
        let source = format!("import {{ loyaltyTier }} from \"../src/tier\";\n{registration}\n");
        let file = Path::new("tests/tier.test.ts");
        let tests = extract_tests(file, &source);
        assert_eq!(tests.len(), 1, "{registration}");
        assert_eq!(tests[0].local_name, "live", "{registration}");
        assert_eq!(tests[0].assertions.len(), 1, "{registration}");
        assert_eq!(
            tests[0].assertions[0].observed_expression.as_deref(),
            Some("loyaltyTier(1000)")
        );
        assert_eq!(
            tests[0].assertions[0].expected_value_or_variant.as_deref(),
            Some("\"gold\"")
        );
        assert!(!tests[0].assertions[0].has_dynamic_matcher_arg);
        let finding = tier_finding("nonempty-or-ordinary-parameter-table", &source)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{registration}");
        assert_eq!(finding.ripr.reach.state, StageState::Yes, "{registration}");
        assert_eq!(finding.related_tests.len(), 1, "{registration}");
        assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::ExactValue);
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Strong
        );
        assert_evidence_lacks(&finding, "typescript_test_extraction_partial");
    }
    Ok(())
}

#[test]
fn empty_tables_preserve_partial_disclosure_for_evaluated_title_expressions() -> Result<(), String>
{
    let file = Path::new("tests/tier.test.ts");
    let source = r#"import { loyaltyTier } from "../src/tier";
describe.each([])(class EvaluatedTitle {
    static { test("evaluated live test", () => { expect(loyaltyTier(1000)).toBe("gold"); }); }
}, () => { test("dead child", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });
"#;
    let tests = extract_tests(file, source);
    assert_eq!(tests.len(), 0);
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.is_some(),
        "evaluated title expressions can register a live test"
    );
    if let Some(gap) = gap {
        assert_eq!(gap.sample_line, 3);
        assert_eq!(gap.shape, "test/it call in loop/callback/nested body");
        assert!(gap.snippet.contains("evaluated live test"));
        assert!(!gap.snippet.contains("dead child"));
    }
    let root = ts_unique_tempdir("empty-table-evaluated-title")?;
    ts_write_file(&root.join("src/tier.ts"), TIER)?;
    ts_write_file(&root.join("tests/tier.test.ts"), source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/tier.ts", &[TIER_LINE])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    assert!(result.limitations.iter().any(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
    }));
    let finding = result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == TIER_LINE.0)
        .ok_or_else(|| "missing evaluated-title finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert_eq!(finding.related_tests.len(), 0);
    Ok(())
}

#[test]
fn empty_tables_preserve_partial_disclosure_for_evaluated_sequence_titles() -> Result<(), String> {
    let file = Path::new("tests/tier.test.ts");
    let source = r#"import { test, describe, expect } from "vitest";
import { loyaltyTier } from "../src/tier";
describe.each([])((test("evaluated live test", () => { expect(loyaltyTier(1000)).toBe("gold"); }), "dead suite"), () => { test("dead child", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });
"#;
    let tests = extract_tests(file, source);
    assert_eq!(tests.len(), 0);
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.is_some(),
        "evaluated sequence titles register a live test"
    );
    if let Some(gap) = gap {
        assert_eq!(gap.sample_line, 3);
        assert_eq!(gap.shape, "test/it call in loop/callback/nested body");
        assert!(gap.snippet.contains("evaluated live test"));
        assert!(!gap.snippet.contains("dead child"));
    }
    let root = ts_unique_tempdir("empty-table-evaluated-sequence-title")?;
    ts_write_file(&root.join("src/tier.ts"), TIER)?;
    ts_write_file(&root.join("tests/tier.test.ts"), source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/tier.ts", &[TIER_LINE])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    assert!(result.limitations.iter().any(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
    }));
    let finding = result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == TIER_LINE.0)
        .ok_or_else(|| "missing evaluated-sequence-title finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert_eq!(finding.related_tests.len(), 0);
    Ok(())
}

#[test]
fn empty_tables_ignore_discarded_function_values_in_sequence_titles() -> Result<(), String> {
    let file = Path::new("tests/tier.test.ts");
    let source = r#"import { test, describe, expect } from "vitest";
import { loyaltyTier } from "../src/tier";
describe.each([])((() => { test("dead title callback", () => { expect(loyaltyTier(1000)).toBe("gold"); }); }, "dead suite"), () => { test("dead child", () => { expect(loyaltyTier(1000)).toBe("gold"); }); });
"#;
    let tests = extract_tests(file, source);
    assert_eq!(tests.len(), 0);
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.is_none(),
        "discarded function values cannot register tests"
    );
    let root = ts_unique_tempdir("empty-table-discarded-sequence-function")?;
    ts_write_file(&root.join("src/tier.ts"), TIER)?;
    ts_write_file(&root.join("tests/tier.test.ts"), source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/tier.ts", &[TIER_LINE])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    assert!(result.limitations.iter().all(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_none_or(|detail| !detail.contains("typescript_test_extraction_partial"))
    }));
    let finding = result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == TIER_LINE.0)
        .ok_or_else(|| "missing discarded-sequence-function finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(finding.ripr.reach.state, StageState::No);
    assert_eq!(finding.related_tests.len(), 0);
    Ok(())
}

#[test]
fn empty_tables_disclose_only_executed_inline_title_functions() -> Result<(), String> {
    let file = Path::new("tests/tier.test.ts");
    let cases = [
        (
            "arrow-block",
            r#"(() => { test("live arrow title", () => { expect(loyaltyTier(1000)).toBe("gold"); }); return "dead suite"; })()"#,
            true,
        ),
        (
            "ordinary-function",
            r#"(function () { test("live function title", () => { expect(loyaltyTier(1000)).toBe("gold"); }); return "dead suite"; })()"#,
            true,
        ),
        (
            "expression-arrow",
            r#"(() => (test("live concise title", () => { expect(loyaltyTier(1000)).toBe("gold"); }), "dead suite"))()"#,
            true,
        ),
        (
            "generator-not-advanced",
            r#"(function* () { test("dead generator title", () => { expect(loyaltyTier(1000)).toBe("gold"); }); return "dead suite"; })()"#,
            false,
        ),
        (
            "returned-dormant-function",
            r#"(() => (() => { test("dead returned function title", () => { expect(loyaltyTier(1000)).toBe("gold"); }); }))()"#,
            false,
        ),
        (
            "uninvoked-dormant-function",
            r#"(() => { test("dead uninvoked function title", () => { expect(loyaltyTier(1000)).toBe("gold"); }); return "dead suite"; })"#,
            false,
        ),
    ];
    for (label, title, partial_warning) in cases {
        let source = format!(
            "import {{ test, describe, expect }} from \"vitest\";\n\
             import {{ loyaltyTier }} from \"../src/tier\";\n\
             describe.each([])({title}, () => {{ test(\"dead empty callback\", () => {{ expect(loyaltyTier(1000)).toBe(\"gold\"); }}); }});\n"
        );
        let tests = extract_tests(file, &source);
        assert_eq!(tests.len(), 0, "{label}");
        let gap = detect_partial_test_extraction(file, &source, &tests);
        assert_eq!(gap.is_some(), partial_warning, "{label}");
        if let Some(gap) = gap {
            assert!(gap.snippet.contains("live"), "{label}: {}", gap.snippet);
            assert!(!gap.snippet.contains("dead empty callback"), "{label}");
        }
        let root = ts_unique_tempdir(&format!("empty-table-iife-{label}"))?;
        ts_write_file(&root.join("src/tier.ts"), TIER)?;
        ts_write_file(&root.join("tests/tier.test.ts"), &source)?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines("src/tier.ts", &[TIER_LINE])],
        );
        let _ = std::fs::remove_dir_all(&root);
        let result = result?;
        let actual_partial = result.limitations.iter().any(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("typescript_test_extraction_partial"))
        });
        assert_eq!(actual_partial, partial_warning, "{label}");
        assert_eq!(result.findings.len(), 1, "{label}");
        let finding = result
            .findings
            .into_iter()
            .find(|finding| finding.probe.location.line == TIER_LINE.0)
            .ok_or_else(|| format!("missing IIFE finding: {label}"))?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
        assert_eq!(finding.ripr.reach.state, StageState::No, "{label}");
        assert_eq!(finding.related_tests.len(), 0, "{label}");
    }
    Ok(())
}

#[test]
fn row_writes_withhold_each_literals_and_disclose_for_registrations() {
    fn assert_for_disclosed(source: &str, statement: &str) {
        let file = Path::new("tests/tier.test.ts");
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{statement}: {tests:?}");
        let gap = detect_partial_test_extraction(file, source, &tests);
        assert!(
            gap.is_some_and(|gap| gap.shape == "test.for registration"),
            "{statement}"
        );
    }

    for write in [
        "[p] = [5]",
        "({ p } = value)",
        "[a, p] = value",
        "({ key: [p] } = value)",
        "delete (p)[0]",
        "(p = 5)",
        "(p++)",
    ] {
        // Unlike a number, the literal cell `undefined` still parses as an
        // assignment target after substitution. Reparse alone cannot guard it.
        let cell = if write.starts_with("delete") {
            "999"
        } else {
            "undefined"
        };
        for (method, binding) in [("each", "p, tier"), ("for", "[p, tier]")] {
            let source = format!(
                "import {{ test, expect }} from 'vitest';\ntest.{method}([[{cell}, 'silver']])('tier', ({binding}) => {{\n  {write};\n  expect(loyaltyTier(p)).toBe(tier);\n}});"
            );
            if method == "each" {
                assert_eq!(
                    observed_and_expected(&source),
                    vec![(Some("loyaltyTier(p)".into()), None, true, 4)],
                    "{write}"
                );
            } else {
                assert_for_disclosed(&source, write);
            }
        }
    }

    for (statement, concrete) in [
        ("[row[0]] = [5]", false),
        ("delete row[0]", false),
        ("[other] = [row[0]]", true),
        ("[other[row[0]]] = [5]", true),
        ("delete other[row[0]]", true),
        ("[other = f(row[0])] = []", true),
    ] {
        let source = format!(
            "import {{ test, expect }} from 'vitest';\ntest.for([[999, 'silver']])('tier', (row) => {{\n  {statement};\n  expect(loyaltyTier(row[0])).toBe(row[1]);\n}});"
        );
        if concrete {
            assert_eq!(
                observed_and_expected(&source),
                vec![(
                    Some("loyaltyTier(999)".into()),
                    Some("'silver'".into()),
                    false,
                    4
                )],
                "{statement}"
            );
        } else {
            assert_for_disclosed(&source, statement);
        }
    }
}

#[test]
fn object_each_row_writes_keep_dynamic_expected_values() {
    // Both substitutions parse. Only the role of `actual` distinguishes
    // writing the callback binding from reading it on the right-hand side.
    for (statement, observed, expected, dynamic) in [
        ("[actual] = [5]", "f(actual)", None, true),
        ("[other] = [actual]", "f(undefined)", Some("17"), false),
    ] {
        let source = format!(
            "test.each([{{out: undefined, want: 17}}])('result', ({{out: actual, want}}) => {{\n  {statement};\n  expect(f(actual)).toBe(want);\n}});"
        );
        assert_eq!(
            observed_and_expected(&source),
            vec![(
                Some(observed.into()),
                expected.map(str::to_owned),
                dynamic,
                3
            )],
            "{statement}"
        );
    }
}

/// Types are erased before a test runs, so a table with a cast holds the same
/// rows as the table without one (#21475).
#[test]
fn a_type_on_the_table_leaves_its_rows_readable() {
    let test = |table: &str| {
        format!(
            "import {{ loyaltyTier }} from \"../src/tier\";\ntest.each({table})(\"%i\", (points, tier) => {{\n  expect(loyaltyTier(points)).toBe(tier);\n}});\n"
        )
    };
    let plain = observed_and_expected(&test("[[999, \"silver\"]]"));
    assert_eq!(
        plain,
        [(
            Some("loyaltyTier(999)".to_string()),
            Some("\"silver\"".to_string()),
            false,
            3
        )]
    );
    for table in [
        "[[999, \"silver\"]] as const",
        "[[999, \"silver\"]] as any[]",
        "([[999, \"silver\"]])",
        "[[999, \"silver\"]] satisfies Row[]",
        "<Row[]>[[999, \"silver\"]]",
        "[[999, \"silver\"] as const]",
        "[[999, \"silver\" as Tier]]",
    ] {
        assert_eq!(observed_and_expected(&test(table)), plain, "{table}");
    }
    // A cast over something that is not a literal table reads as before.
    for table in ["rows as any[]", "[[limit, \"silver\"]] as const"] {
        let read = observed_and_expected(&test(table));
        assert!(read.iter().all(|row| row.2), "{table}: {read:?}");
    }
}

/// Each element of a table of plain values is the callback's one argument.
#[test]
fn a_table_of_plain_values_reads_one_case_per_value() {
    let test = |table: &str, params: &str| {
        format!(
            "import {{ loyaltyTier }} from \"../src/tier\";\ntest.each({table})(\"%i\", ({params}) => {{\n  expect(loyaltyTier(points)).toBe(\"silver\");\n}});\n"
        )
    };
    for table in ["[1, 999]", "[1, 999] as const"] {
        let read: Vec<_> = observed_and_expected(&test(table, "points"))
            .into_iter()
            .map(|row| row.0)
            .collect();
        assert_eq!(
            read,
            [
                Some("loyaltyTier(1)".to_string()),
                Some("loyaltyTier(999)".to_string())
            ],
            "{table}"
        );
    }
    // A second parameter gets no value from such a table.
    let read = observed_and_expected(&test("[1, 999]", "points, tier"));
    assert_eq!(
        read.into_iter().map(|row| row.0).collect::<Vec<_>>(),
        [Some("loyaltyTier(points)".to_string())]
    );
}

/// `(observed, expected)` of every assertion in `body`, after the usual import.
fn rows_read(body: &str) -> Vec<(String, String)> {
    let source = format!("import {{ loyaltyTier }} from \"../src/tier\";\n{body}\n");
    observed_and_expected(&source)
        .into_iter()
        .map(|row| (row.0.unwrap_or_default(), row.1.unwrap_or_default()))
        .collect()
}

/// A table held in a constant, and a loop over a table, read row by row like
/// the table written in the call (#21502).
#[test]
fn a_table_constant_and_a_loop_over_rows_read_one_case_per_row() {
    let expected = [
        ("loyaltyTier(999)".to_string(), "\"silver\"".to_string()),
        ("loyaltyTier(1000)".to_string(), "\"gold\"".to_string()),
    ];
    let array = "[[999, \"silver\"], [1000, \"gold\"]]";
    let object = "[{ n: 999, want: \"silver\" }, { n: 1000, want: \"gold\" }]";
    let check = "expect(loyaltyTier(n)).toBe(want);";
    for body in [
        format!("const rows = {array};\nit.each(rows)(\"%i\", (n, want) => {{ {check} }});"),
        format!(
            "const rows = {array} as const;\ndescribe(\"d\", () => {{\n  it.each(rows)(\"%i\", (n, want) => {{ {check} }});\n}});"
        ),
        format!("const rows = {object};\nit.each(rows)(\"%i\", ({{ n, want }}) => {{ {check} }});"),
        format!(
            "const rows = {array};\nfor (const [n, want] of rows) {{\n  it(`tier of ${{n}}`, () => {{ {check} }});\n}}"
        ),
        format!(
            "for (const [n, want] of {array}) {{\n  it(\"tier of \" + n, () => {{ {check} }});\n}}"
        ),
        format!(
            "const rows = {object};\nfor (const {{ n, want }} of rows) {{\n  it(\"tier of \" + n, () => {{ {check} }});\n}}"
        ),
        format!("it(\"t\", () => {{\n  for (const [n, want] of {array}) {{ {check} }}\n}});"),
        format!(
            "const rows = {array};\nit(\"t\", () => {{\n  for (const [n, want] of rows) {{ {check} }}\n}});"
        ),
    ] {
        assert_eq!(rows_read(&body), expected, "{body}");
    }
    assert_eq!(
        rows_read(
            "it(\"t\", () => {\n  for (const n of [1, 999]) { expect(loyaltyTier(n)).toBe(\"silver\"); }\n});"
        ),
        [
            ("loyaltyTier(1)".to_string(), "\"silver\"".to_string()),
            ("loyaltyTier(999)".to_string(), "\"silver\"".to_string()),
        ]
    );
}

/// A table that something else could change, or that has a cell which is not a
/// literal, keeps the names the test wrote.
#[test]
fn a_table_constant_that_could_change_stays_unread() {
    let table = "[[999, \"silver\"]]";
    let each = "it.each(rows)(\"%i\", (n, want) => { expect(loyaltyTier(n)).toBe(want); });";
    for body in [
        format!("const rows = {table};\nrows.push([1000, \"gold\"]);\n{each}"),
        format!("let rows = {table};\n{each}"),
        format!("export const rows = {table};\n{each}"),
        format!("const rows = {table};\nexport {{ rows }};\n{each}"),
        format!("const rows = {table};\neval(\"rows.pop()\");\n{each}"),
        format!("const limit = 999;\nconst rows = [[limit, \"silver\"]];\n{each}"),
        format!("{each}\nconst rows = {table};"),
        "it(\"t\", () => {\n  for (const n of [1, 2]) { if (n > 1) continue; expect(loyaltyTier(n)).toBe(\"silver\"); }\n});".to_string(),
        "for (const [n, title] of [[1, null]]) {\n  it(title, () => { expect(loyaltyTier(n)).toBe(\"silver\"); });\n}".to_string(),
    ] {
        let read = rows_read(&body);
        assert!(!read.is_empty(), "{body}");
        assert!(
            read.iter().all(|(observed, _)| observed == "loyaltyTier(n)"),
            "{body}: {read:?}"
        );
    }
}
