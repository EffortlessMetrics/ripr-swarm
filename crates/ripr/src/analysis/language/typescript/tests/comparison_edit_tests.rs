//! RIPR-SPEC-0246 rule 11: a ternary-condition comparison edit keeps `exposed`
//! only when a tested input makes the two comparisons differ.

use super::*;

fn edit(old: &str, new: &str) -> Option<(String, String, String)> {
    ts_comparison_edit(old, new).map(|e| (e.parameter, e.old_text, e.new_text))
}

#[test]
fn comparison_edit_reads_one_condition_changed_in_a_template_or_ternary() {
    assert_eq!(
        edit(
            "  return `${n} item${n === 1 ? \"\" : \"s\"}`;",
            "  return `${n} item${n <= 1 ? \"\" : \"s\"}`;"
        ),
        Some(("n".to_string(), "n === 1".to_string(), "n <= 1".to_string()))
    );
    assert_eq!(
        edit(
            "return count > 10 ? \"many\" : \"few\";",
            "return count > 100 ? \"many\" : \"few\";"
        ),
        Some((
            "count".to_string(),
            "count > 10".to_string(),
            "count > 100".to_string()
        ))
    );
    assert_eq!(
        edit(
            "const label = n !== -1 ? a : b;",
            "const label = n > -1 ? a : b;"
        ),
        Some((
            "n".to_string(),
            "n !== -1".to_string(),
            "n > -1".to_string()
        ))
    );
}

#[test]
fn comparison_edit_refuses_everything_but_one_bare_condition() {
    for (old, new) in [
        // Unchanged, or another part of the line changed.
        ("return n === 1 ? a : b;", "return n == 1 ? a : b;"),
        ("return n === 1 ? a : b;", "return n === 1 ? a : b;"),
        ("return n === 1 ? a : b;", "return n === 1 ? a : c;"),
        // Two comparisons change.
        (
            "return n === 1 ? (m === 2 ? a : b) : c;",
            "return n <= 1 ? (m <= 2 ? a : b) : c;",
        ),
        // Another identifier.
        ("return n === 1 ? a : b;", "return m <= 1 ? a : b;"),
        // The comparison is not the whole condition.
        ("return k + n === 1 ? a : b;", "return k + n <= 1 ? a : b;"),
        (
            "return k && n === 1 ? a : b;",
            "return k && n <= 1 ? a : b;",
        ),
        (
            "return k === n === 1 ? a : b;",
            "return k === n <= 1 ? a : b;",
        ),
        // No ternary after it, or a nullish or optional chain instead.
        ("return n === 1;", "return n <= 1;"),
        ("return n === 1 ?? a;", "return n <= 1 ?? a;"),
        ("return n === 1 ?.a : b;", "return n <= 1 ?.a : b;"),
        // A right side that is neither a plain number nor a bare name.
        ("return n === o.m ? a : b;", "return n <= o.m ? a : b;"),
        ("return n === m() ? a : b;", "return n <= m() ? a : b;"),
        ("return n === \"1\" ? a : b;", "return n <= \"1\" ? a : b;"),
        ("return n === 0x1 ? a : b;", "return n <= 0x1 ? a : b;"),
        // The text sits inside a string, or after a line comment.
        (
            "return \"(n === 1 ? a : b)\";",
            "return \"(n <= 1 ? a : b)\";",
        ),
        (
            "return k; // n === 1 ? a : b",
            "return k; // n <= 1 ? a : b",
        ),
        // An arrow or shift is not a comparison.
        ("return (n) => 1 ? a : b;", "return (n) => 2 ? a : b;"),
        ("return n << 1 ? a : b;", "return n << 2 ? a : b;"),
    ] {
        assert_eq!(edit(old, new), None, "{old} -> {new}");
    }
}

fn operand_edit(old: &str, new: &str) -> Option<(String, String, String)> {
    ts_operand_comparison_edit(old, new).map(|e| (e.parameter, e.old_text, e.new_text))
}

#[test]
fn operand_comparison_edit_reads_one_whole_operand_comparison() {
    for (old, new) in [
        ("  return ok && a >= 18;", "  return ok && a > 18;"),
        (
            "  return a >= 18 && a < 100;",
            "  return a > 18 && a < 100;",
        ),
        ("  return flag || a >= 18;", "  return flag || a > 18;"),
        ("  return !(a >= 18);", "  return !(a > 18);"),
        ("  return Boolean(a >= 18);", "  return Boolean(a > 18);"),
        ("  return [a >= 18];", "  return [a > 18];"),
        ("    adult: a >= 18,", "    adult: a > 18,"),
        (
            "  return { adult: a >= 18 };",
            "  return { adult: a > 18 };",
        ),
        ("  return a >= 18;", "  return a > 18;"),
        // The ternary form stays readable here too.
        ("  return a >= 18 ? x : y;", "  return a > 18 ? x : y;"),
        (
            "export function f(a: number): boolean { return a >= 18 && a < 100; }",
            "export function f(a: number): boolean { return a > 18 && a < 100; }",
        ),
    ] {
        assert_eq!(
            operand_edit(old, new),
            Some(("a".to_string(), "a >= 18".to_string(), "a > 18".to_string())),
            "{old} -> {new}"
        );
    }
}

#[test]
fn operand_comparison_edit_refuses_a_comparison_that_is_not_a_whole_operand() {
    for (old, new) in [
        // Something that binds tighter sits on one side.
        ("return k + a >= 18;", "return k + a > 18;"),
        // A bare operand that opens the line: the line above may end in
        // `base +`, which would bind tighter.
        ("    a >= 18;", "    a > 18;"),
        ("    a >= 18 &&", "    a > 18 &&"),
        // The line ends after the number: the next line may continue it
        // with `+ 2`.
        ("  return a >= 18", "  return a > 18"),
        ("  return ok && a >= 18", "  return ok && a > 18"),
        ("return ok && a >= 18 + k;", "return ok && a > 18 + k;"),
        ("return ok && a >= 18 * k;", "return ok && a > 18 * k;"),
        ("return !a >= 18;", "return !a > 18;"),
        ("return o.a >= 18;", "return o.a > 18;"),
        ("return ok & a >= 18;", "return ok & a > 18;"),
        ("return ok | a >= 18;", "return ok | a > 18;"),
        // Another part of the line changed, or two comparisons did.
        ("return ok && a >= 18;", "return no && a > 18;"),
        ("return a >= 18 && b >= 18;", "return a > 18 && b > 18;"),
        // A computed side, text in a string, a nullish chain.
        ("return ok && a >= b.c;", "return ok && a > b.c;"),
        ("return ok && a >= b(1);", "return ok && a > b(1);"),
        ("return ok && a - 18 <= b;", "return ok && a - 18 < b;"),
        ("return ok && x.5 <= b;", "return ok && x.5 < b;"),
        // No name on either side.
        ("return ok && 1 <= 2;", "return ok && 1 < 2;"),
        ("return \"ok && a >= 18\";", "return \"ok && a > 18\";"),
        ("return a >= 18 ?? k;", "return a > 18 ?? k;"),
    ] {
        assert_eq!(operand_edit(old, new), None, "{old} -> {new}");
    }
}

#[test]
fn operand_comparison_edit_reads_a_name_on_either_side() {
    for (old, new, subject) in [
        (
            "  return v <= t || \"no\";",
            "  return v < t || \"no\";",
            "v",
        ),
        ("  return v <= t ? 1 : 2;", "  return v < t ? 1 : 2;", "v"),
        ("  return ok && 18 <= a;", "  return ok && 18 < a;", "a"),
        ("  return ok && 1.5 <= a;", "  return ok && 1.5 < a;", "a"),
        (
            "  return ok && a >= LIMIT;",
            "  return ok && a > LIMIT;",
            "a",
        ),
        (
            "export const f = (v: number, t: number) => v <= t || \"no\";",
            "export const f = (v: number, t: number) => v < t || \"no\";",
            "v",
        ),
    ] {
        assert_eq!(
            operand_edit(old, new).map(|(name, _, _)| name).as_deref(),
            Some(subject),
            "{old} -> {new}"
        );
    }
}

/// Swapping the sides restates the comparison, so no input can tell the two
/// lines apart and there is no case to ask for.
#[test]
fn a_comparison_with_its_sides_swapped_is_no_edit() {
    for (old, new) in [
        ("  return ok && a >= 18;", "  return ok && 18 <= a;"),
        ("  return ok && 18 < a;", "  return ok && a > 18;"),
        ("  return ok && a === 18;", "  return ok && 18 === a;"),
        ("  return ok && v <= t;", "  return ok && t >= v;"),
    ] {
        assert_eq!(operand_edit(old, new), None, "{old} -> {new}");
    }
    // The boundary moves with the sides.
    assert_eq!(
        operand_edit("  return ok && a >= 18;", "  return ok && 18 < a;"),
        Some(("a".to_string(), "a >= 18".to_string(), "18 < a".to_string()))
    );
}

const PLURAL: &str = "export function plural(n: number): string {\n  return `${n} item${n <= 1 ? \"\" : \"s\"}`;\n}\n";
const PLURAL_OLD: &str = "  return `${n} item${n === 1 ? \"\" : \"s\"}`;";
const PLURAL_NEW: &str = "  return `${n} item${n <= 1 ? \"\" : \"s\"}`;";

fn comparison_finding(
    label: &str,
    source: &str,
    old_line: &str,
    new_line: &str,
    test: &str,
) -> Result<Finding, String> {
    comparison_finding_at(label, source, 2, old_line, new_line, test)
}

fn comparison_finding_at(
    label: &str,
    source: &str,
    line: usize,
    old_line: &str,
    new_line: &str,
    test: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/subject.ts"), source)?;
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

fn plural_test(calls: &[(&str, &str)]) -> String {
    let mut text = String::from(
        "import { expect, it } from \"vitest\";\nimport { plural } from \"../src/subject\";\n",
    );
    for (index, (argument, expected)) in calls.iter().enumerate() {
        text.push_str(&format!(
            "\nit(\"counts {index}\", () => {{\n  expect(plural({argument})).toBe({expected});\n}});\n"
        ));
    }
    text
}

fn plural(label: &str, calls: &[(&str, &str)]) -> Result<Finding, String> {
    comparison_finding(label, PLURAL, PLURAL_OLD, PLURAL_NEW, &plural_test(calls))
}

#[test]
fn inputs_both_comparisons_treat_alike_leave_the_edit_unreached() -> Result<(), String> {
    let finding = plural(
        "plural-one-and-three",
        &[("1", "\"1 item\""), ("3", "\"3 items\"")],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding.missing.iter().any(|line| {
            line.contains("`n === 1` into `n <= 1`") && line.contains("Add a case where `n` is `0`")
        }),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn an_input_where_the_comparisons_differ_keeps_the_credit() -> Result<(), String> {
    let finding = plural(
        "plural-with-zero",
        &[
            ("1", "\"1 item\""),
            ("3", "\"3 items\""),
            ("0", "\"0 items\""),
        ],
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let negative = plural(
        "plural-with-negative",
        &[("1", "\"1 item\""), ("-2", "\"-2 items\"")],
    )?;
    assert_eq!(negative.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_unreadable_call_keeps_the_credit() -> Result<(), String> {
    for (label, calls) in [
        (
            "plural-variable",
            vec![("1", "\"1 item\""), ("count", "\"3 items\"")],
        ),
        ("plural-no-argument", vec![("", "\"undefined items\"")]),
    ] {
        let finding = plural(label, &calls)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_argument_only_the_unexercised_reader_folds_demotes_generically() -> Result<(), String> {
    // `1 + 1` is not a plain numeric literal, so the rule 11 reader refuses it
    // and the post-ladder hook stands down; the #9497 unexercised returned-
    // expression arm folds the same input and demotes at the ladder with the
    // generic changed-arm note, not the rule 11 wording.
    let finding = plural(
        "plural-expression",
        &[("1", "\"1 item\""), ("1 + 1", "\"2 items\"")],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("the changed arm or bound is not exercised")),
        "{:?}",
        finding.missing
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("`n === 1` into `n <= 1`")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_rebound_parameter_keeps_the_credit() -> Result<(), String> {
    let source = "export function plural(n: number): string {\n  return `${n} item${n <= 1 ? \"\" : \"s\"}`;\n}\n";
    let rebound = source.replace("{\n  return", "{\n  n = n - 1;\n  return");
    // The rebinding shifts the changed line down by one.
    let line_old = PLURAL_OLD;
    let line_new = PLURAL_NEW;
    let root = ts_unique_tempdir("plural-rebound")?;
    ts_write_file(&root.join("src/subject.ts"), &rebound)?;
    ts_write_file(
        &root.join("tests/subject.test.ts"),
        &plural_test(&[("1", "\"0 item\""), ("3", "\"2 items\"")]),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/subject.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: line_new.to_string(),
            new_side_line: 3,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: line_old.to_string(),
            new_side_line: 3,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 3)
        .ok_or("expected a finding on the changed line")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_literal_beyond_i64_names_no_differing_input() -> Result<(), String> {
    let huge = ts_comparison_edit(
        "n === 99999999999999999999 ? 1 : 2",
        "n <= 99999999999999999999 ? 1 : 2",
    )
    .ok_or("the huge-literal edit should still read")?;
    assert_eq!(huge.differing_value(), None);
    let top = ts_comparison_edit(
        "n === 9223372036854775807 ? 1 : 2",
        "n <= 9223372036854775807 ? 1 : 2",
    )
    .ok_or("the i64::MAX edit should read")?;
    assert_eq!(top.differing_value(), None);
    Ok(())
}

#[test]
fn a_comparison_of_two_names_says_how_they_must_relate() -> Result<(), String> {
    for (old, new, advice) in [
        ("v <= t", "v < t", "Add a case where `v` equals `t`."),
        ("v !== t", "v < t", "Add a case where `v` is above `t`."),
        ("v > t", "v !== t", "Add a case where `v` is below `t`."),
        (
            "v <= t",
            "v <= u",
            "Add a case where `v` separates the two.",
        ),
    ] {
        let edit = ts_operand_comparison_edit(
            &format!("return {old} || no;"),
            &format!("return {new} || no;"),
        )
        .ok_or_else(|| format!("{old} -> {new} should read"))?;
        let limitation = edit.limitation("max");
        assert!(limitation.ends_with(advice), "{limitation}");
        assert!(
            limitation.contains("every tested call passes values of `v` and"),
            "{limitation}"
        );
    }
    Ok(())
}

fn continued_edit(above: &str, old: &str, new: &str, below: Option<&str>) -> bool {
    ts_continued_operand_comparison_edit(above, old, new, below)
        .is_some_and(|e| e.parameter == "a" && e.old_text == "a >= 60" && e.new_text == "a > 60")
}

#[test]
fn continued_operand_edit_reads_a_comparison_the_line_above_leaves_open() {
    for (above, old, new, below) in [
        ("  return ready &&", "    a >= 60;", "    a > 60;", None),
        ("  return ready ||", "    a >= 60;", "    a > 60;", None),
        (
            "  return ready ? // pick",
            "    a >= 60 : false;",
            "    a > 60 : false;",
            None,
        ),
        (
            "  return Boolean(",
            "    a >= 60",
            "    a > 60",
            Some("  );"),
        ),
        ("  return [ready,", "    a >= 60];", "    a > 60];", None),
        (
            "  return ready &&",
            "    a >= 60",
            "    a > 60",
            Some("    && on;"),
        ),
        ("  return ready &&", "    a >= 60 &&", "    a > 60 &&", None),
        (
            "export const f = (a: number) =>",
            "  a >= 60 && ready;",
            "  a > 60 && ready;",
            None,
        ),
        // The changed line opens its own operand, and the line below ends it.
        (
            "export function f(ok: boolean, a: number) {",
            "  return ok && a >= 60",
            "  return ok && a > 60",
            Some("}"),
        ),
    ] {
        assert!(
            continued_edit(above, old, new, below),
            "{above} / {old} -> {new} / {below:?}"
        );
    }
}

#[test]
fn continued_operand_edit_refuses_a_line_that_is_not_shown_to_be_a_whole_operand() {
    for (above, old, new, below) in [
        // The line above binds tighter than the comparison, or ends a statement.
        ("  return base +", "    a >= 60;", "    a > 60;", None),
        ("  const k = base *", "    a >= 60;", "    a > 60;", None),
        ("  const ready = true;", "    a >= 60;", "    a > 60;", None),
        ("  return ready ??", "    a >= 60;", "    a > 60;", None),
        ("  return", "    a >= 60;", "    a > 60;", None),
        ("  // return ready &&", "    a >= 60;", "    a > 60;", None),
        // The comparison runs to the end of the line and the line below may
        // extend its right side.
        (
            "  return ready &&",
            "    a >= 60",
            "    a > 60",
            Some("    + base;"),
        ),
        (
            "  return ready &&",
            "    a >= 60",
            "    a > 60",
            Some("    .5;"),
        ),
        (
            "  return ready &&",
            "    a >= 60",
            "    a > 60",
            Some("    ?.x;"),
        ),
        ("  return ready &&", "    a >= 60", "    a > 60", None),
        (
            "export function f(ok: boolean, a: number) {",
            "  return ok && a >= 60",
            "  return ok && a > 60",
            Some("    + 2"),
        ),
        ("  return ready >=", "    a >= 60;", "    a > 60;", None),
        // Something that binds tighter follows on the changed line.
        (
            "  return ready &&",
            "    a >= 60 + base;",
            "    a > 60 + base;",
            None,
        ),
    ] {
        assert!(
            !continued_edit(above, old, new, below),
            "{above} / {old} -> {new} / {below:?}"
        );
    }
}

const CONTINUED_TEST_HEAD: &str =
    "import { expect, it } from \"vitest\";\nimport { f } from \"../src/subject\";\n";

fn continued(label: &str, above: &str, tail: &str, call: &str) -> Result<Finding, String> {
    let source = format!(
        "export function f(a: number, base = 0): boolean {{\n{above}\n    a > 60{tail}\n}}\n"
    );
    let test = format!(
        "{CONTINUED_TEST_HEAD}\nit(\"case\", () => {{\n  expect({call}).toBe(true);\n}});\n"
    );
    comparison_finding_at(
        label,
        &source,
        3,
        &format!("    a >= 60{tail}"),
        &format!("    a > 60{tail}"),
        &test,
    )
}

#[test]
fn a_continuation_line_comparison_needs_an_input_the_two_treat_differently() -> Result<(), String> {
    for (label, above, tail, call) in [
        ("continued-and", "  return base === 0 &&", ";", "f(100)"),
        ("continued-or", "  return base === 1 ||", ";", "f(100)"),
        (
            "continued-ternary",
            "  return base ?",
            " : false;",
            "f(100, 1)",
        ),
    ] {
        let finding = continued(label, above, tail, call)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            finding.missing.iter().any(|line| {
                line.contains("`a >= 60` into `a > 60`")
                    && line.contains("Add a case where `a` is `60`")
            }),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_continuation_line_comparison_keeps_credit_the_reader_cannot_withhold() -> Result<(), String> {
    // The tested input sits on the boundary.
    for (label, above) in [
        ("continued-and-at-boundary", "  return base === 0 &&"),
        ("continued-or-at-boundary", "  return base === 1 ||"),
    ] {
        let finding = continued(label, above, ";", "f(60)")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    // `base + a >= 60`: the comparison is not a whole operand, and
    // `f(50, 10)` tells the two apart though `a` alone does not. The
    // boundary reader owns this line; the comparison-only reading must not
    // claim it.
    let finding = continued("continued-sum-above", "  return base +", ";", "f(50, 10)")?;
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("the two comparisons treat alike")),
        "{:?}",
        finding.missing
    );
    Ok(())
}
