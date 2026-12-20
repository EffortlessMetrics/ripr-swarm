//! RIPR-SPEC-0248 rule 2: a rounding-function swap keeps `exposed` only when
//! a tested input makes the two functions differ.

use super::*;

fn swap(old: &str, new: &str) -> Option<(&'static str, &'static str, String)> {
    ts_rounding_swap(old, new).map(|s| (s.old_function, s.new_function, s.operand))
}

#[test]
fn rounding_swap_reads_one_function_replaced_by_another() {
    assert_eq!(
        swap(
            "    return new Temperature(Math.round(((f - 32) * 5) / 9));",
            "    return new Temperature(Math.floor(((f - 32) * 5) / 9));"
        ),
        Some(("round", "floor", "((f - 32) * 5) / 9".to_string()))
    );
    assert_eq!(
        swap("return Math.trunc(x / 2);", "return Math.ceil(x / 2);"),
        Some(("trunc", "ceil", "x / 2".to_string()))
    );
    for (old, new) in [
        ("return Math.round(x);", "return Math.round(x);"),
        ("return Math.round(x);", "return Math.abs(x);"),
        ("return Math.round(x);", "return Math.floor(x + 1);"),
        ("return Math.round(x);", "return Math.floor(y);"),
        ("return Math.round(x);", "return x;"),
        (
            "return Math.round(a) + Math.round(b);",
            "return Math.floor(a) + Math.floor(b);",
        ),
        ("return Math.round(a, b);", "return Math.floor(a, b);"),
        ("return xMath.round(x);", "return xMath.floor(x);"),
    ] {
        assert_eq!(swap(old, new), None, "{old} -> {new}");
    }
}

const TEMPERATURE: &str = "export class Temperature {\n  constructor(readonly celsius: number) {}\n\n  static fromFahrenheit(f: number): Temperature {\n    return new Temperature(Math.round(((f - 32) * 5) / 9));\n  }\n}\n";
const TEMPERATURE_OLD: &str = "    return new Temperature(Math.round(((f - 32) * 5) / 9));";

const SCALE: &str = "export function scale(x: number): number {\n  return Math.round(x / 2);\n}\n";
const SCALE_OLD: &str = "  return Math.round(x / 2);";

fn rounding_finding(
    label: &str,
    source: &str,
    old_line: &str,
    new_line: &str,
    line: usize,
    test: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let module = source.replace(old_line, new_line);
    ts_write_file(&root.join("src/subject.ts"), &module)?;
    ts_write_file(&root.join("tests/subject.test.ts"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/subject.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: new_line.to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: old_line.to_string(),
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

fn temperature_test(calls: &[(&str, &str)]) -> String {
    let mut text = String::from(
        "import { expect, it } from \"vitest\";\nimport { Temperature } from \"../src/subject\";\n",
    );
    for (index, (argument, expected)) in calls.iter().enumerate() {
        text.push_str(&format!(
            "\nit(\"converts {index}\", () => {{\n  expect(Temperature.fromFahrenheit({argument}).celsius).toBe({expected});\n}});\n"
        ));
    }
    text
}

fn temperature(label: &str, new_fn: &str, calls: &[(&str, &str)]) -> Result<Finding, String> {
    rounding_finding(
        label,
        TEMPERATURE,
        TEMPERATURE_OLD,
        &TEMPERATURE_OLD.replace("Math.round", &format!("Math.{new_fn}")),
        5,
        &temperature_test(calls),
    )
}

#[test]
fn whole_pre_rounding_values_leave_the_rounding_mode_unreached() -> Result<(), String> {
    let finding = temperature("round-whole", "floor", &[("212", "100"), ("32", "0")])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("pre-rounding value is whole")
                && line.contains("`Math.round` for `Math.floor`")),
        "{:?}",
        finding.missing
    );
    let summary = &finding.ripr.reveal.discriminate.summary;
    assert!(
        summary.contains("withdrew the discrimination credit"),
        "{summary}"
    );
    Ok(())
}

#[test]
fn a_fractional_input_where_the_functions_differ_keeps_the_credit() -> Result<(), String> {
    // (100 - 32) * 5 / 9 = 37.77..: round is 38, floor is 37.
    let finding = temperature(
        "round-fractional",
        "floor",
        &[("212", "100"), ("100", "38")],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    // The same input does not tell round from ceil apart.
    let finding = temperature("round-ceil-same", "ceil", &[("212", "100"), ("100", "38")])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("rounds the same way under both functions")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_fractional_input_both_functions_round_alike_stays_unreached() -> Result<(), String> {
    // (34 - 32) * 5 / 9 = 1.11..: round and floor are both 1.
    let finding = temperature("round-alike", "floor", &[("34", "1")])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn an_unreadable_call_keeps_the_credit() -> Result<(), String> {
    let finding = temperature(
        "round-variable",
        "floor",
        &[("212", "100"), ("boiling", "100")],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let finding = temperature("round-expression", "floor", &[("100 + 0", "38")])?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

fn scale_test(calls: &[(&str, &str)]) -> String {
    let mut text = String::from(
        "import { expect, it } from \"vitest\";\nimport { scale } from \"../src/subject\";\n",
    );
    for (index, (argument, expected)) in calls.iter().enumerate() {
        text.push_str(&format!(
            "\nit(\"scales {index}\", () => {{\n  expect(scale({argument})).toBe({expected});\n}});\n"
        ));
    }
    text
}

fn scale(
    label: &str,
    old_fn: &str,
    new_fn: &str,
    calls: &[(&str, &str)],
) -> Result<Finding, String> {
    let source = SCALE.replace("Math.round", &format!("Math.{old_fn}"));
    let old_line = SCALE_OLD.replace("Math.round", &format!("Math.{old_fn}"));
    rounding_finding(
        label,
        &source,
        &old_line,
        &old_line.replace(&format!("Math.{old_fn}"), &format!("Math.{new_fn}")),
        2,
        &scale_test(calls),
    )
}

#[test]
fn negative_halves_follow_each_functions_direction() -> Result<(), String> {
    // -3 / 2 = -1.5: round gives -1 (halves go up), floor -2, ceil -1, trunc -1.
    let finding = scale("neg-round-floor", "round", "floor", &[("-3", "-1")])?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let finding = scale("neg-round-ceil", "round", "ceil", &[("-3", "-1")])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    let finding = scale("neg-trunc-floor", "trunc", "floor", &[("-3", "-1")])?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    // 3 / 2 = 1.5: trunc and floor agree, round and trunc do not.
    let finding = scale("pos-trunc-floor", "trunc", "floor", &[("3", "1")])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    let finding = scale("pos-round-trunc", "round", "trunc", &[("3", "2")])?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    // Even inputs are whole.
    let finding = scale(
        "even-round-floor",
        "round",
        "floor",
        &[("4", "2"), ("-8", "-4")],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_module_function_with_a_non_literal_input_keeps_the_credit() -> Result<(), String> {
    let finding = scale(
        "fn-variable",
        "round",
        "floor",
        &[("4", "2"), ("half", "2")],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

fn loop_scale_test(table: &str, extra: &str) -> String {
    format!(
        "import {{ expect, it }} from \"vitest\";\nimport {{ scale }} from \"../src/subject\";\n\nconst rows: Array<[number, number]> = [{table}];\n{extra}\nfor (const [input, expected] of rows) {{\n  it(`scales ${{input}}`, () => {{\n    expect(scale(input)).toBe(expected);\n  }});\n}}\n"
    )
}

fn loop_scale(label: &str, test: &str) -> Result<Finding, String> {
    rounding_finding(
        label,
        SCALE,
        SCALE_OLD,
        &SCALE_OLD.replace("Math.round", "Math.floor"),
        2,
        test,
    )
}

#[test]
fn rounding_reads_named_callbacks_and_unicode_imports() -> Result<(), String> {
    for name in ["scale", "échelle", "scaleπ", "πscaleβ"] {
        let import = if name == "scale" {
            name.to_owned()
        } else {
            format!("scale as {name}")
        };
        for (input, expected, class) in [
            (4, 2, ExposureClass::WeaklyExposed),
            (3, 1, ExposureClass::Exposed),
        ] {
            let assertion = format!("expect({name}({input})).toBe({expected});");
            for body in [
                format!("it('half', () => {{ {assertion} }});"),
                format!("function run() {{ {assertion} }}\nit('half', run);"),
                format!("it('half', run);\nfunction run() {{ {assertion} }}"),
            ] {
                let text = format!(
                    "import {{ expect, it }} from 'vitest';\nimport {{ {import} }} from '../src/subject';\n{body}\n"
                );
                let finding = loop_scale("round-registration", &text)?;
                assert_eq!(finding.class, class, "{text}");
                assert_eq!(finding.related_tests.len(), 1, "{text}");
                assert_eq!(
                    finding
                        .missing
                        .iter()
                        .any(|line| line.contains("rounding mode is not discriminated")),
                    input == 4,
                    "{text}"
                );
            }
        }
    }
    // A different function whose name ends in the owner's entire name
    // cannot supply the missing fractional input.
    let other = loop_scale(
        "round-other-identifier",
        "import { it, expect } from 'vitest';\nimport { scale } from '../src/subject';\nit('half', () => { const πscale = (n: number) => n; πscale(3); expect(scale(4)).toBe(2); });\n",
    )?;
    assert_eq!(other.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn rounding_keeps_credit_for_additional_or_uncertain_inputs() -> Result<(), String> {
    for extra in [
        "it('shared', run);",
        "it('odd', () => { expect(scale(3)).toBe(1); });",
        "function helper() { return scale(3); }",
        "beforeEach(() => { scale(3); });",
        "scale(3);",
    ] {
        let test = format!(
            "import {{ it, expect, beforeEach }} from 'vitest';\nimport {{ scale }} from '../src/subject';\nfunction run() {{ expect(scale(4)).toBe(2); }}\nit('half', run);\n{extra}\n"
        );
        let finding = loop_scale("round-more-inputs", &test)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{extra}");
    }
    // Without a semicolon the first registration and callback declaration
    // happen to match the extractor's joined text exactly.
    let shared = loop_scale(
        "round-shared-callback",
        "import { it, expect } from 'vitest';\nimport { scale } from '../src/subject';\nit('first', run)\nfunction run() { expect(scale(4)).toBe(2); }\nit('second', run);\n",
    )?;
    assert_eq!(shared.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn loop_registered_whole_rows_leave_the_rounding_mode_unreached() -> Result<(), String> {
    let finding = loop_scale("loop-whole", &loop_scale_test("[4, 2], [-8, -4]", ""))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    // 3 / 2 = 1.5: round gives 2, floor 1.
    let finding = loop_scale("loop-fraction", &loop_scale_test("[4, 2], [3, 2]", ""))?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_loop_table_that_is_touched_or_computed_keeps_the_credit() -> Result<(), String> {
    let touched = loop_scale_test("[4, 2]", "rows.push([3, 2]);");
    assert_eq!(
        loop_scale("loop-pushed", &touched)?.class,
        ExposureClass::Exposed
    );
    let computed = loop_scale_test("[4, 2], [half, 2]", "");
    assert_eq!(
        loop_scale("loop-computed", &computed)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn loop_rows_resolve_only_a_single_untouched_literal_table() {
    use super::super::loop_rows::ts_enclosing_loop_rows;
    let body = "it(\"x\", () => {\n  expect(f(a)).toBe(b);\n});";
    let file = |header: &str, table: &str| format!("{table}\n{header} {{\n  {body}\n}}\n");
    let table = "const rows = [[1, 100], [2.5, 250],];";
    let rows = ts_enclosing_loop_rows(&file("for (const [a, b] of rows)", table), body);
    assert_eq!(
        rows.as_ref().map(|r| r.expand(&["a".to_string()])),
        Some(vec![vec!["1".to_string()], vec!["2.5".to_string()]])
    );
    for (header, table) in [
        ("for (const [a, b] of rows)", "let rows = [[1, 100]];"),
        ("for (const [a, b] of other)", table),
        ("for (const {a, b} of rows)", table),
        ("for (let [a, b] of rows)", table),
        ("for (const [a, b] of rows.slice())", table),
        ("for (const [a = 1, b] of rows)", table),
        (
            "for (const [a, b] of rows)",
            "const rows = [[1, 100], row];",
        ),
        ("for (const [a, b] of rows)", "const rows = [[1]];"),
    ] {
        assert_eq!(
            ts_enclosing_loop_rows(&file(header, table), body),
            None,
            "{header} / {table}"
        );
    }
    assert_eq!(
        ts_enclosing_loop_rows(&format!("{table}\n{body}\n"), body),
        None
    );
}

const HALF: &str =
    "export function half(a: number, b: number): number {\n  return Math.round(b / 2);\n}\n";
const HALF_OLD: &str = "  return Math.round(b / 2);";

fn half(label: &str, call: &str) -> Result<Finding, String> {
    rounding_finding(
        label,
        HALF,
        HALF_OLD,
        &HALF_OLD.replace("Math.round", "Math.floor"),
        2,
        &format!(
            "import {{ expect, it }} from \"vitest\";\nimport {{ half }} from \"../src/subject\";\n\nit(\"halves\", () => {{\n  expect({call}).toBe(3);\n}});\n"
        ),
    )
}

#[test]
fn a_spread_argument_leaves_later_positions_unread() -> Result<(), String> {
    // Without the spread, `half(4, 5)` binds b = 5: 2.5 rounds to 3 and floors
    // to 2, so the call tells the functions apart.
    let plain = half("round-plain", "half(4, 5)")?;
    assert_eq!(plain.class, ExposureClass::Exposed);
    // An empty spread shifts `4` into `a` and `5` into `b`, but by position
    // alone `4` would bind `b` (2, whole) and withdraw the credit.
    let spread = half("round-spread", "half(...[], 4, 5)")?;
    assert_eq!(spread.class, ExposureClass::Exposed, "{:?}", spread.missing);
    Ok(())
}

#[test]
fn every_positional_reader_marks_positions_after_a_spread_unreadable() {
    // `owner_call_arguments`, the whole-call reader and the member-call reader
    // feed the rounding, dropped-term, boundary, boolean-pin, lookup-table and
    // object-argument guards (#9645).
    let unreadable_after = |prefix: &[&str]| {
        let mut arguments: Vec<String> = prefix.iter().map(|a| a.to_string()).collect();
        let start = arguments.len();
        arguments.extend((start..16).map(|position| format!("...#{position}")));
        arguments
    };
    let calls = owner_call_arguments(
        "half(1, 2) + half(...xs, 4, 5) + half(1, ...xs, 5)",
        "half",
        &[],
    );
    assert_eq!(
        calls,
        vec![
            vec!["1".to_string(), "2".to_string()],
            unreadable_after(&[]),
            unreadable_after(&["1"]),
        ]
    );
    assert_eq!(
        positional_prefix(vec![
            "1".to_string(),
            " ...rest".to_string(),
            "3".to_string()
        ]),
        unreadable_after(&["1"])
    );
    assert_eq!(
        positional_prefix(vec!["a".to_string(), "b".to_string()]),
        vec!["a".to_string(), "b".to_string()]
    );
}

#[test]
fn equal_mixed_numeric_kinds_witness_ordering_but_not_strict_equality() {
    let params = vec!["count".to_string(), "limit".to_string()];
    let arguments = vec!["4n".to_string(), "4".to_string()];
    assert!(call_has_identical_arguments(
        &arguments, &params, "count", "limit", ">="
    ));
    assert!(!call_has_identical_arguments(
        &arguments, &params, "count", "limit", "==="
    ));
}

#[test]
fn unsafe_mixed_numeric_spellings_compare_their_javascript_values() {
    let params = vec!["count".to_string(), "limit".to_string()];
    // The Number spelling rounds down to 9007199254740992 while the BigInt
    // remains exactly 9007199254740993, so the inputs are not equal even
    // though their canonical decimal text matches.
    let unsafe_pair = vec![
        "9007199254740993n".to_string(),
        "9007199254740993".to_string(),
    ];
    for operator in [">=", "==", "==="] {
        assert!(!call_has_identical_arguments(
            &unsafe_pair,
            &params,
            "count",
            "limit",
            operator
        ));
    }

    // 2^53 is exactly representable as a Number, so this mixed pair still
    // witnesses ordering and loose equality but not strict equality.
    let exact_pair = vec![
        "9007199254740992n".to_string(),
        "9007199254740992".to_string(),
    ];
    for operator in [">=", "=="] {
        assert!(call_has_identical_arguments(
            &exact_pair,
            &params,
            "count",
            "limit",
            operator
        ));
    }
    assert!(!call_has_identical_arguments(
        &exact_pair,
        &params,
        "count",
        "limit",
        "==="
    ));

    // Two Number spellings compare after the same rounding, even when their
    // decimal texts differ above the contiguous-integer precision boundary.
    let rounded_number_pair = vec![
        "9007199254740993".to_string(),
        "9007199254740992".to_string(),
    ];
    assert!(call_has_identical_arguments(
        &rounded_number_pair,
        &params,
        "count",
        "limit",
        "==="
    ));
}

#[test]
fn unreadable_spread_positions_never_witness_equal_arguments() {
    // `isAllowed(...xs)` may pass any values, so no two of its positions are
    // known to be equal (#10476 review); a real duplicate before the spread is.
    let params = vec!["count".to_string(), "limit".to_string()];
    let spread = positional_prefix(vec!["...xs".to_string()]);
    assert!(!call_has_identical_arguments(
        &spread, &params, "count", "limit", ">="
    ));
    let after = positional_prefix(vec!["5".to_string(), "...xs".to_string()]);
    assert!(!call_has_identical_arguments(
        &after, &params, "count", "limit", ">="
    ));
    let before = positional_prefix(vec!["5".to_string(), "5".to_string(), "...xs".to_string()]);
    assert!(call_has_identical_arguments(
        &before, &params, "count", "limit", ">="
    ));
}

#[test]
fn a_spread_past_the_fixed_count_still_reads_as_unreadable() {
    let mut arguments: Vec<String> = (0..20).map(|n| n.to_string()).collect();
    arguments.push("...xs".to_string());
    let got = positional_prefix(arguments);
    assert_eq!(got.len(), 21);
    assert_eq!(got[20], "...#20");
}

#[test]
fn a_comment_before_the_spread_does_not_hide_it() {
    for spread in [
        "/* items */ ...xs",
        "// items\n...xs",
        " /* a */ /* b */ ...xs",
    ] {
        let got = positional_prefix(vec!["1".to_string(), spread.to_string(), "5".to_string()]);
        assert_eq!(got[0], "1", "{spread}");
        assert_eq!(got[1], "...#1", "{spread}");
        assert_eq!(got[2], "...#2", "{spread}");
    }
    // A comment alone, or around a plain argument, is not a spread.
    let plain = positional_prefix(vec!["/* x */ 4".to_string(), "5".to_string()]);
    assert_eq!(plain, vec!["/* x */ 4".to_string(), "5".to_string()]);
}

/// #17778: a rounding call added or removed around an unchanged operand.
#[test]
fn rounding_wrap_reads_one_call_added_or_removed() {
    let wrap = |old: &str, new: &str| {
        ts_rounding_wrap(old, new).map(|s| (s.old_function, s.new_function, s.operand))
    };
    assert_eq!(
        wrap("  return value;", "  return Math.trunc(value);"),
        Some((ROUNDING_IDENTITY, "trunc", "value".to_string()))
    );
    assert_eq!(
        wrap("return Math.round(x / 2);", "return x / 2;"),
        Some(("round", ROUNDING_IDENTITY, "x / 2".to_string()))
    );
    assert_eq!(
        wrap(
            "return Math.floor(a) + b;",
            "return Math.floor(a) + Math.ceil(b);"
        ),
        Some((ROUNDING_IDENTITY, "ceil", "b".to_string()))
    );
    for (old, new) in [
        ("return value;", "return value;"),
        ("return value;", "return Math.abs(value);"),
        ("return value;", "return Math.trunc(value + 1);"),
        ("return value;", "return Math.trunc(other);"),
        ("return value;", "return Math.trunc(value, 2);"),
        ("return value;", "return xMath.trunc(value);"),
        ("return Math.round(x);", "return Math.floor(x);"),
        ("return value;", "return Math.trunc(Math.round(value));"),
    ] {
        assert_eq!(wrap(old, new), None, "{old} -> {new}");
    }
}

const KEEP: &str = "export function keep(value: number): number {\n  return value;\n}\n";

fn keep_finding(label: &str, new_line: &str, calls: &[(&str, &str)]) -> Result<Finding, String> {
    let mut test = String::from(
        "import { expect, it } from \"vitest\";\nimport { keep } from \"../src/subject\";\n",
    );
    for (index, (argument, expected)) in calls.iter().enumerate() {
        test.push_str(&format!(
            "\nit(\"keeps {index}\", () => {{\n  expect(keep({argument})).toBe({expected});\n}});\n"
        ));
    }
    rounding_finding(label, KEEP, "  return value;", new_line, 2, &test)
}

#[test]
fn an_added_rounding_call_over_whole_inputs_is_not_discriminated() -> Result<(), String> {
    let finding = keep_finding("wrap-whole", "  return Math.trunc(value);", &[("5", "5")])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("wraps `value` in `Math.trunc`")
                && line.contains("pre-rounding value is whole")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn an_added_rounding_call_over_a_fractional_input_keeps_the_credit() -> Result<(), String> {
    // trunc(5.2) is 5, not 5.2: the difference is under one half.
    let finding = keep_finding(
        "wrap-fraction",
        "  return Math.trunc(value);",
        &[("5", "5"), ("5.2", "5.2")],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    // An input the reader cannot fold keeps the credit too.
    let finding = keep_finding(
        "wrap-unreadable",
        "  return Math.trunc(value);",
        &[("5", "5"), ("five", "5")],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_removed_rounding_call_follows_the_same_witness() -> Result<(), String> {
    let source = SCALE;
    let old_line = SCALE_OLD;
    let new_line = "  return x / 2;";
    let finding = rounding_finding(
        "unwrap-even",
        source,
        old_line,
        new_line,
        2,
        &scale_test(&[("4", "2"), ("-8", "-4")]),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("removes the `Math.round` call around `x / 2`")),
        "{:?}",
        finding.missing
    );
    let finding = rounding_finding(
        "unwrap-odd",
        source,
        old_line,
        new_line,
        2,
        &scale_test(&[("4", "2"), ("3", "2")]),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
