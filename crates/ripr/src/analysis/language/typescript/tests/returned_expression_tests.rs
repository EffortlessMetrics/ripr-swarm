//! #9497 (RIPR-SPEC-0243 rule 18): a changed `return` expression whose old
//! and new values agree on every literal input the strong assertions use is
//! unexercised, so its finding is `weakly_exposed`; any input that separates
//! the two, or anything the evaluator cannot decide, keeps the verdict.

use super::*;

const CLAMP: &str = "export function clamp(n: number, lo: number, hi: number): number {\n  return Math.min(hi, Math.max(lo + 1, n));\n}\n";
const CLAMP_OLD: &str = "  return Math.min(hi, Math.max(lo, n));";
const RANK: &str = "export function rank(score: number): string {\n  return score >= 90 ? \"gold\" : \"bronze\";\n}\n";
const RANK_OLD: &str = "  return score >= 90 ? \"gold\" : \"silver\";";

fn finding_for(label: &str, source: &str, removed: &str, test: &str) -> Result<Finding, String> {
    finding_on_line(label, source, 2, removed, test)
}

fn finding_on_line(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    test: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/owner.ts"), source)?;
    ts_write_file(&root.join("tests/owner.test.ts"), test)?;
    let added = source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| "fixture line absent".to_string())?
        .to_string();
    let changed = ChangedFile {
        path: PathBuf::from("src/owner.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added,
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: removed.to_string(),
            new_side_line: line,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

/// The verdict may still be weak for another reason; what must not appear is
/// this rule's own limitation.
fn assert_not_decided_by_evaluation(finding: &Finding) {
    assert!(
        !finding
            .missing
            .iter()
            .any(|text| text.contains("evaluate to the same value")),
        "{:?}",
        finding.missing
    );
}

fn clamp_test(calls: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (call, expected) in calls {
        body.push_str(&format!("  expect({call}).toBe({expected});\n"));
    }
    format!("import {{ clamp }} from \"../src/owner\";\ntest(\"clamp\", () => {{\n{body}}});\n")
}

#[test]
fn clamp_inputs_that_miss_the_changed_lower_arm_withdraw_exposed() -> Result<(), String> {
    let test = clamp_test(&[("clamp(15, 0, 10)", "10"), ("clamp(5, 0, 10)", "5")]);
    let finding = finding_for("clamp-unexercised", CLAMP, CLAMP_OLD, &test)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("evaluate to the same value")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn an_input_that_reaches_the_changed_lower_arm_keeps_exposed() -> Result<(), String> {
    let test = clamp_test(&[("clamp(5, 0, 10)", "5"), ("clamp(-3, 0, 10)", "0")]);
    let finding = finding_for("clamp-exercised", CLAMP, CLAMP_OLD, &test)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_ternary_changed_on_the_arm_no_input_selects_withdraws_exposed() -> Result<(), String> {
    let test = "import { rank } from \"../src/owner\";\ntest(\"rank\", () => {\n  expect(rank(90)).toBe(\"gold\");\n});\n";
    let finding = finding_for("rank-unexercised", RANK, RANK_OLD, test)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    let test = "import { rank } from \"../src/owner\";\ntest(\"rank\", () => {\n  expect(rank(90)).toBe(\"gold\");\n  expect(rank(89)).toBe(\"silver\");\n});\n";
    let finding = finding_for("rank-exercised", RANK, RANK_OLD, test)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_input_the_evaluator_cannot_decide_keeps_the_existing_verdict() -> Result<(), String> {
    // A computed argument, a second assertion the evaluator cannot read, and
    // a free identifier in the expression each leave the verdict alone.
    let computed = clamp_test(&[("clamp(pick(), 0, 10)", "5")]);
    let finding = finding_for("clamp-computed", CLAMP, CLAMP_OLD, &computed)?;
    assert_not_decided_by_evaluation(&finding);

    let free = "export function clamp(n: number, lo: number, hi: number): number {\n  return Math.min(hi, Math.max(lo + OFFSET, n));\n}\n";
    let test = clamp_test(&[("clamp(5, 0, 10)", "5")]);
    let finding = finding_for("clamp-free-identifier", free, CLAMP_OLD, &test)?;
    assert_not_decided_by_evaluation(&finding);
    Ok(())
}

#[test]
fn a_parameter_rebound_before_the_return_keeps_the_existing_verdict() -> Result<(), String> {
    let rebound = "export function clamp(n: number, lo: number, hi: number): number {\n  return Math.min(hi, Math.max(lo + 1, n));\n  lo = lo - 5;\n}\n";
    let test = clamp_test(&[("clamp(5, 0, 10)", "5")]);
    let finding = finding_for("clamp-rebound", rebound, CLAMP_OLD, &test)?;
    assert_not_decided_by_evaluation(&finding);
    Ok(())
}

#[test]
fn a_return_inside_a_nested_function_that_shadows_a_parameter_keeps_the_verdict()
-> Result<(), String> {
    let nested = "export function f(n: number) { return [1, 2].map(function (n) {\n  return n >= 1 ? \"a\" : \"b\";\n}); }\n";
    let old = "  return n > 1 ? \"a\" : \"b\";";
    let test = "import { f } from \"../src/owner\";\ntest(\"f\", () => {\n  expect(f(5)).toEqual([\"b\", \"a\"]);\n});\n";
    let finding = finding_for("nested-shadow", nested, old, test)?;
    assert_not_decided_by_evaluation(&finding);
    Ok(())
}

#[test]
fn an_indirect_owner_call_in_the_observed_value_keeps_the_verdict() -> Result<(), String> {
    let test = clamp_test(&[("clamp(5, 0, 10) + wrap(2)", "7")]);
    let finding = finding_for("clamp-indirect", CLAMP, CLAMP_OLD, &test)?;
    assert_not_decided_by_evaluation(&finding);
    Ok(())
}

#[test]
fn one_agreeing_and_one_differing_call_list_in_one_assertion_keeps_exposed() -> Result<(), String> {
    // `clamp(5, 0, 10)` agrees on both versions; `clamp(-3, 0, 10)` reaches the
    // changed lower arm, so the assertion discriminates and is not withdrawn.
    let test = clamp_test(&[("clamp(5, 0, 10) + clamp(-3, 0, 10)", "5")]);
    let finding = finding_for("clamp-mixed-lists", CLAMP, CLAMP_OLD, &test)?;
    assert_not_decided_by_evaluation(&finding);
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_identity_operand_needs_a_numeric_difference_to_earn_credit() -> Result<(), String> {
    let exact = clamp_test(&[("clamp(8, 2)", "4"), ("clamp(6, 3)", "2")]);
    for suffix in ["+ 0", "- 0", "* 1", "/ 1"] {
        let before = "  return a / b;";
        let after = format!("  return a / b {suffix};");
        for (old, new) in [(before, after.as_str()), (after.as_str(), before)] {
            let source = format!("export function clamp(a: number, b: number) {{\n{new}\n}}\n");
            let finding = finding_for("identity", &source, old, &exact)?;
            // RIPR-SPEC-0248 leaves a dropped literal zero term outside.
            if old == after && matches!(suffix, "+ 0" | "- 0") {
                assert_eq!(finding.class, ExposureClass::Exposed, "{old} -> {new}");
                assert_not_decided_by_evaluation(&finding);
                continue;
            }
            assert_eq!(
                finding.class,
                ExposureClass::InfectionUnknown,
                "{old} -> {new}: {:?}",
                finding.missing
            );
            assert_eq!(finding.ripr.infect.state, StageState::Unknown);
            assert!(finding.ripr.infect.summary.contains("same number"));
            assert!(
                finding
                    .missing
                    .iter()
                    .any(|note| note.contains("same number"))
            );
            assert!(finding.activation.missing_discriminators.is_empty());
            assert!(
                finding
                    .evidence
                    .iter()
                    .any(|item| item == "typescript_infection: unknown (arithmetic_noop)")
            );
        }
    }
    Ok(())
}

#[test]
fn identity_operands_refuse_coercion_and_respect_negative_zero() -> Result<(), String> {
    let source = "export function clamp(a: number, b: number) {\n  return a / b + 0;\n}\n";
    for (label, calls) in [
        ("minus-zero", vec![("clamp(0, -1)", "-0")]),
        ("mixed", vec![("clamp(8, 2)", "4"), ("clamp(0, -1)", "-0")]),
        ("opaque", vec![("clamp(amount, 2)", "4")]),
    ] {
        let finding = finding_for(label, source, "  return a / b;", &clamp_test(&calls))?;
        if label != "opaque" {
            assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        }
        assert_ne!(finding.class, ExposureClass::InfectionUnknown, "{label}");
        assert_not_decided_by_evaluation(&finding);
    }
    for (label, signature) in [
        ("rebound-default", "a: number, b = (a = -0)"),
        ("async", "a: number"),
    ] {
        let modifier = if label == "async" { "async " } else { "" };
        let source =
            format!("export {modifier}function clamp({signature}) {{\n  return a + 0;\n}}\n");
        let finding = finding_for(
            label,
            &source,
            "  return a;",
            &clamp_test(&[("clamp(2)", "2")]),
        )?;
        assert!(
            !finding.ripr.infect.summary.contains("same number"),
            "{label}"
        );
    }
    for (label, input, expected) in [("string", "'abc'", "'abc'"), ("bigint", "1n", "1n")] {
        let source = "export function clamp(a: any) {\n  return a + 0;\n}\n";
        let test = clamp_test(&[(&format!("clamp({input})"), expected)]);
        let finding = finding_for(label, source, "  return a;", &test)?;
        assert_not_decided_by_evaluation(&finding);
        assert_ne!(finding.class, ExposureClass::InfectionUnknown, "{label}");
    }
    Ok(())
}

#[test]
fn an_edited_literal_the_result_hides_withdraws_exposed() -> Result<(), String> {
    // #23613: both versions give the asserted value for every number.
    for (index, (old, new, expected)) in [
        ("(n > 3 ? n * 2 : 0) * 0", "(n > 3 ? n * 3 : 0) * 0", "0"),
        ("(n > 3 ? n * 2 : 0, 7)", "(n > 3 ? n * 3 : 0, 7)", "7"),
        ("(n > 3 ? n * 2 : 0) && 5", "(n > 3 ? n * 3 : 0) && 5", "5"),
        ("n * 2 * 0", "n * 3 * 0", "0"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("export function f(n: number) {{\n  return {new};\n}}\n");
        let test = format!(
            "import {{ f }} from \"../src/owner\";\ntest(\"f\", () => {{\n  expect(f(5)).toBe({expected});\n}});\n"
        );
        let finding = finding_for(
            &format!("hidden-literal-{index}"),
            &source,
            &format!("  return {old};"),
            &test,
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{new}");
        assert!(
            finding
                .missing
                .iter()
                .any(|text| text.contains("ripr found no input on which the two versions differ")),
            "{new}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn numeric_identity_needs_a_whole_call_without_global_folds() -> Result<(), String> {
    let owner = "export function clamp(a: number) {\n  return a + 0;\n}\n";
    for assertion in [
        "expect(clamp(2) * clamp?.(-0)).toBe(-0);",
        "const n = clamp(-0); expect(clamp(2) * n).toBe(-0);",
        "expect(clamp(Math.min(0, -0))).toBe(-0);",
    ] {
        let test = format!(
            "import {{ clamp }} from '../src/owner';\ntest('signed', () => {{ {assertion} }});\n"
        );
        let finding = finding_for("partial", owner, "  return a;", &test)?;
        assert!(
            !finding.ripr.infect.summary.contains("same number"),
            "{assertion}"
        );
    }
    let shadowed = "export function clamp(a: number) {\n  return Math.abs(a) + 0;\n}\nconst Math = { abs: (_: number) => -0 };\n";
    let finding = finding_for(
        "shadowed-math",
        shadowed,
        "  return Math.abs(a);",
        &clamp_test(&[("clamp(2)", "-0")]),
    )?;
    assert!(!finding.ripr.infect.summary.contains("same number"));
    Ok(())
}

const PRICE: &str = "export function price(amount: number) {\n  return amount - 20;\n}\n";
const OLD_PRICE: &str = "  return amount - 10;";

fn price_test(body: &str) -> String {
    format!("import {{ price }} from '../src/owner';\ntest('price', () => {{\n  {body}\n}});\n")
}

#[test]
fn a_numeric_expectation_that_fails_on_both_versions_does_not_pin_an_offset() -> Result<(), String>
{
    for (label, source, old, check) in [
        (
            "wrong-price",
            PRICE,
            OLD_PRICE,
            "expect(price(150)).toBe(131);",
        ),
        (
            "reversed",
            "export function price(amount: number) {\n  return amount - 10;\n}\n",
            "  return amount - 20;",
            "expect(price(150)).toStrictEqual(131);",
        ),
        (
            "addition",
            "export function price(amount: number) {\n  return amount + 20;\n}\n",
            "  return amount + 10;",
            "expect(price(150)).toEqual(131);",
        ),
        (
            "two-wrong",
            PRICE,
            OLD_PRICE,
            "expect(price(150)).toBe(131); expect(price(200)).toBe(191);",
        ),
    ] {
        let finding = finding_for(label, source, old, &price_test(check))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|reason| reason.contains("fails on both versions") && reason.contains("131")),
            "{:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn either_direct_pin_and_a_distinguishing_sibling_keep_credit() -> Result<(), String> {
    for check in [
        "expect(price(150)).toBe(140);",
        "expect(price(150)).toBe(130);",
        "expect(price(150)).toBe(131); expect(price(200)).toBe(180);",
        "expect(price(150)).toBe(131); expect(price(200)).toBe(190);",
    ] {
        let finding = finding_for("price-pin", PRICE, OLD_PRICE, &price_test(check))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{check}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn numeric_pin_mismatch_requires_a_complete_result_and_plain_owner() -> Result<(), String> {
    for (source, check) in [
        (PRICE.to_owned(), "expect(price(150) + 1).toBe(131);"),
        (PRICE.to_owned(), "expect(price(150)).toBe(expected);"),
        (PRICE.to_owned(), "expect(price(n)).toBe(131);"),
        (PRICE.to_owned(), "expect(price(4294967296)).toBe(131);"),
        (PRICE.to_owned(), "expect(price(150)).toBe(131.5);"),
        (PRICE.to_owned(), "expect(price(150)).toBe(131, 140);"),
        (PRICE.to_owned(), "expect(price('150')).toBe(131);"),
        (PRICE.to_owned(), "expect(price(150)).toBeCloseTo(131, 0);"),
        (
            PRICE.to_owned(),
            "expect(price(150)).toBe(131); expect(price(n)).toBe(180);",
        ),
        (
            PRICE.replace("function", "async function"),
            "await expect(price(150)).resolves.toBe(131);",
        ),
        (
            PRICE.replace("function", "function*"),
            "expect(price(150)).toBe(131);",
        ),
        (
            PRICE.replace(") {", ") { amount++;"),
            "expect(price(150)).toBe(131);",
        ),
        (
            PRICE.replace("amount - 20", "amount - other"),
            "expect(price(150)).toBe(131);",
        ),
    ] {
        let test = price_test(check).replace("() =>", "async () =>");
        let finding = finding_for("price-opaque", &source, OLD_PRICE, &test)?;
        assert!(
            !finding
                .missing
                .iter()
                .any(|reason| reason.contains("fails on both versions")),
            "{source}: {check}"
        );
    }
    Ok(())
}

#[test]
fn a_different_export_or_ambiguous_file_can_change_the_answer() -> Result<(), String> {
    let check = "expect(price(150)).toBe(131);";
    for (source, test, sibling) in [
        (
            format!(
                "{PRICE}\nconst original = price;\nfunction reset() {{ price = n => original(n) + 1; }}\nreset();\n"
            ),
            price_test(check),
            None,
        ),
        (
            PRICE.to_string(),
            price_test(check),
            Some((
                "src/owner.js",
                "export function price(n) { return n - 19; }",
            )),
        ),
        (
            PRICE.to_string(),
            price_test(check).replace("../src/owner", "../src/owner.js"),
            None,
        ),
    ] {
        let finding = super::direct_comparison_tests::finding_with_sibling(
            "ambiguous-offset",
            &source,
            OLD_PRICE,
            &test,
            sibling,
        )?;
        assert!(
            !finding
                .missing
                .iter()
                .any(|reason| reason.contains("fails on both versions")),
            "{:?}",
            finding.missing
        );
    }
    Ok(())
}

const SHOW_OLD: &str = "    return `\"${input}\"`;";

fn show(guard: &str) -> String {
    format!(
        "export function show(input: unknown): string {{\n  const type = typeof input;\n  if ({guard}) {{\n    return `\"${{(input as string).slice(0, 100)}}\"`;\n  }}\n  return type;\n}}\n"
    )
}

fn show_test(calls: &[(&str, &str)]) -> String {
    let body: String = calls
        .iter()
        .map(|(input, expected)| format!("  expect(show({input})).toBe({expected});\n"))
        .collect();
    format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ show }} from \"../src/owner\";\ntest(\"show\", () => {{\n{body}}});\n"
    )
}

/// #20446: no test passes a string the added `.slice(0, 100)` would cut, and
/// the call with a number never runs the line.
#[test]
fn a_cut_longer_than_every_tested_string_withdraws_exposed() -> Result<(), String> {
    let short = show_test(&[("\"foo\"", "'\"foo\"'"), ("1", "\"number\"")]);
    for guard in ["type === \"string\"", "typeof input === \"string\""] {
        // A module written without semicolons reads the same.
        for source in [show(guard), show(guard).replace(";\n", "\n")] {
            let line = source.lines().nth(3).unwrap_or_default();
            let old = if line.ends_with(';') {
                SHOW_OLD
            } else {
                SHOW_OLD.trim_end_matches(';')
            };
            // The number alone: its one call never runs the changed line.
            let number = show_test(&[("1", "\"number\"")]);
            for test in [&short, &number] {
                let finding = finding_on_line("ts-returned-cut", &source, 4, old, test)?;
                assert_ne!(finding.class, ExposureClass::Exposed, "{source}\n{test}");
            }
        }
        let finding = finding_on_line("ts-returned-cut-short", &show(guard), 4, SHOW_OLD, &short)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{guard}");
        assert!(
            finding
                .missing
                .iter()
                .any(|text| text.contains("Add an input longer than 100 characters")),
            "{:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_cut_string_or_an_unread_guard_keeps_exposed() -> Result<(), String> {
    let guard = show("type === \"string\"");
    let long = format!("\"{}\"", "x".repeat(120));
    let expected = format!("'\"{}\"'", "x".repeat(120));
    let cut = show_test(&[(&long, &expected), ("1", "\"number\"")]);
    let finding = finding_on_line("ts-returned-cut-long", &guard, 4, SHOW_OLD, &cut)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    // The number's own call is not shown to skip the line: `type` may be
    // another binding here.
    let rebound = guard.replace(
        "  if (type",
        "  for (const type of [\"string\"]) log(type);\n  if (type",
    );
    let short = show_test(&[("\"foo\"", "'\"foo\"'"), ("1", "\"number\"")]);
    let finding = finding_on_line("ts-returned-cut-rebound", &rebound, 5, SHOW_OLD, &short)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
