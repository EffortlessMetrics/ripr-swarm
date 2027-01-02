//! #8569: a changed line under an `if` arm no related test call enters keeps
//! `exposed` only when some call's inputs can enter the arm; otherwise it reads
//! `reachable_unrevealed` with infection `no` (#10704).

use super::*;

mod other_exits;

const PRICE: &str = "export function price(qty: number, coupon?: string): number {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = total / 3;\n  }\n  return total;\n}\n";
const ELSE_PRICE: &str = "export function price(qty: number, coupon?: string): number {\n  let total = qty * 10;\n  if (coupon) {\n    total = total / 3;\n  } else {\n    total = total + 7;\n  }\n  return total;\n}\n";

fn finding_at(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    added: &str,
    test: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/price.ts"), source)?;
    ts_write_file(&root.join("tests/price.test.ts"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/price.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added.to_string(),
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

fn then_arm(label: &str, test: &str) -> Result<Finding, String> {
    let source = PRICE.replace("total / 3", "total / 2");
    finding_at(
        label,
        &source,
        4,
        "    total = total / 3;",
        "    total = total / 2;",
        test,
    )
}

fn test_with(calls: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (call, expected) in calls {
        body.push_str(&format!("  expect({call}).toBe({expected});\n"));
    }
    format!("import {{ price }} from \"../src/price\";\ntest(\"price\", () => {{\n{body}}});\n")
}

#[test]
fn a_guard_no_test_input_enters_withdraws_exposed() -> Result<(), String> {
    for (label, calls) in [
        ("guard-missing-arg", vec![("price(2)", "20")]),
        (
            "guard-other-literal",
            vec![("price(2)", "20"), ("price(3, 'FULL')", "30")],
        ),
    ] {
        let finding = then_arm(label, &test_with(&calls))?;
        assert_eq!(finding.class, ExposureClass::ReachableUnrevealed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("`coupon === 'HALF'`")
                    && line.contains("no related test call enters")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// An ESM default import can call the same owner under a different name.
/// Other project imports and calls entering the arm still refuse a miss.
#[test]
fn a_renamed_default_import_can_prove_an_unentered_guard() -> Result<(), String> {
    let source = "export default function price(n: number) {\n  if (n > 100) {\n    return n * 3;\n  }\n  return n;\n}\n";
    for (label, extra, call, expected, class) in [
        (
            "renamed-miss",
            "",
            "cost(5)",
            "5",
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "renamed-hit",
            "",
            "cost(120)",
            "240",
            ExposureClass::Exposed,
        ),
        (
            "other-import",
            "import helper from '../src/helper';\n",
            "cost(5)",
            "5",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let test = format!(
            "import cost from '../src/price';\n{extra}test('price', () => {{ expect({call}).toBe({expected}); }});\n"
        );
        let finding = finding_at(
            label,
            source,
            3,
            "    return n * 2;",
            "    return n * 3;",
            &test,
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

#[test]
fn a_guard_some_test_input_can_enter_keeps_exposed() -> Result<(), String> {
    // Positive control: the entering call keeps the credit.
    let entering = then_arm("guard-entered", &test_with(&[("price(3, 'HALF')", "15")]))?;
    assert_eq!(
        entering.class,
        ExposureClass::Exposed,
        "{:?}",
        entering.missing
    );
    let mixed = then_arm(
        "guard-mixed",
        &test_with(&[("price(2)", "20"), ("price(3, 'HALF')", "15")]),
    )?;
    assert_eq!(mixed.class, ExposureClass::Exposed, "{:?}", mixed.missing);
    // An argument the reader cannot evaluate may enter the guard.
    let computed = then_arm("guard-computed", &test_with(&[("price(2, pick())", "20")]))?;
    assert_eq!(
        computed.class,
        ExposureClass::Exposed,
        "{:?}",
        computed.missing
    );
    Ok(())
}

#[test]
fn an_else_arm_is_entered_by_the_inputs_that_fail_the_guard() -> Result<(), String> {
    let source = ELSE_PRICE.replace("total + 7", "total + 8");
    let run = |label: &str, calls: &[(&str, &str)]| {
        finding_at(
            label,
            &source,
            6,
            "    total = total + 7;",
            "    total = total + 8;",
            &test_with(calls),
        )
    };
    // Every call is truthy, so the `else` arm never runs.
    let weak = run("else-unentered", &[("price(2, 'A')", "6")])?;
    assert_eq!(
        weak.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        weak.missing
    );
    assert!(
        weak.missing.iter().any(|line| line.contains("!(coupon)")),
        "{:?}",
        weak.missing
    );
    // Omitting the coupon enters the `else` arm.
    let strong = run("else-entered", &[("price(2)", "28")])?;
    assert_eq!(strong.class, ExposureClass::Exposed, "{:?}", strong.missing);
    Ok(())
}

#[test]
fn unreadable_entries_keep_exposed() -> Result<(), String> {
    // A spread may carry the coupon at index 1.
    let spread = "import { price } from \"../src/price\";\ntest(\"price\", () => {\n  const args = [3, 'HALF'];\n  expect(price(...args)).toBe(15);\n});\n";
    let finding = then_arm("guard-spread", spread)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );

    // A file-local helper enters the arm; the direct call alone would not.
    let helper = "import { price } from \"../src/price\";\nconst check = (c: string) => price(3, c);\ntest(\"price\", () => {\n  expect(price(2)).toBe(20);\n  expect(check('HALF')).toBe(10);\n});\n";
    let finding = then_arm("guard-helper", helper)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );

    // A member call on a helper object may enter the arm too.
    let member = "import { price } from \"../src/price\";\nconst h = { check: (c: string) => price(3, c) };\ntest(\"price\", () => {\n  expect(price(2)).toBe(20);\n  expect(h.check('HALF')).toBe(10);\n});\n";
    let finding = then_arm("guard-member-helper", member)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );

    // An explicit `undefined` applies the parameter default.
    let source = PRICE
        .replace("coupon?: string", "coupon = 'HALF'")
        .replace("total / 3", "total / 2");
    let test = test_with(&[("price(3, undefined)", "15")]);
    let finding = finding_at(
        "guard-default",
        &source,
        4,
        "    total = total / 3;",
        "    total = total / 2;",
        &test,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );

    // A CRLF source reads as its LF checkout (#14230): `price(2)` never
    // enters the arm on either, so both withhold the same way.
    let lf = PRICE.replace("total / 3", "total / 2");
    let crlf = lf.replace('\n', "\r\n");
    let tests = test_with(&[("price(2)", "20")]);
    let changed = ("    total = total / 3;", "    total = total / 2;");
    let lf_finding = finding_at("guard-lf", &lf, 4, changed.0, changed.1, &tests)?;
    let crlf_finding = finding_at("guard-crlf", &crlf, 4, changed.0, changed.1, &tests)?;
    assert_eq!(
        lf_finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        lf_finding.missing
    );
    assert_eq!(crlf_finding.class, lf_finding.class);
    assert_eq!(crlf_finding.missing, lf_finding.missing);
    Ok(())
}

#[test]
fn file_level_and_hook_calls_keep_exposed() -> Result<(), String> {
    // A file-level call enters the arm even though the test body does not.
    let top = "import { price } from \"../src/price\";\nconst entered = price(3, 'HALF');\ntest(\"price\", () => {\n  expect(price(2)).toBe(20);\n  expect(entered).toBe(15);\n});\n";
    let finding = then_arm("guard-file-level", top)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    let hook = "import { price } from \"../src/price\";\nlet entered: number;\nbeforeAll(() => {\n  entered = price(3, 'HALF');\n});\ntest(\"price\", () => {\n  expect(price(2)).toBe(20);\n  expect(entered).toBe(15);\n});\n";
    let finding = then_arm("guard-hook", hook)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    // An indexed or parenthesized receiver is not a framework object.
    let indexed = "import { price } from \"../src/price\";\nconst helpers = [{ run: (c: string) => price(3, c) }];\ntest(\"price\", () => {\n  expect(price(2)).toBe(20);\n  expect(helpers[0].run('HALF')).toBe(15);\n});\n";
    let finding = then_arm("guard-indexed", indexed)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_deleted_line_is_not_located_by_content() -> Result<(), String> {
    // The deleted `return null;` is gone from the new side; the identical
    // line in the `b` arm must not stand in for it.
    let source = "export function f(mode: string): null | number {\n  if (mode === 'a') {\n    // deleted line was here\n  } else if (mode === 'b') {\n    return null;\n  }\n  return 1;\n}\n";
    let test = "import { f } from \"../src/price\";\ntest(\"f\", () => {\n  expect(f('a')).toBe(1);\n});\n";
    let root = ts_unique_tempdir("guard-deleted")?;
    ts_write_file(&root.join("src/price.ts"), source)?;
    ts_write_file(&root.join("tests/price.test.ts"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/price.ts"),
        added_lines: Vec::new(),
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 3,
            text: "    return null;".to_string(),
            new_side_line: 3,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    for finding in result?.findings {
        assert!(
            !finding
                .missing
                .iter()
                .any(|line| line.contains("no related test call enters")),
            "{:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn arrow_owner_locates_by_position_or_fails_open() -> Result<(), String> {
    let source = "export const price = (qty: number, coupon?: string): number => {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = total / 2;\n  }\n  return total;\n};\n";
    let finding = finding_at(
        "guard-arrow",
        source,
        4,
        "    total = total / 3;",
        "    total = total / 2;",
        &test_with(&[("price(2)", "20")]),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    // An entering call still keeps the credit for an arrow owner.
    let entered = finding_at(
        "guard-arrow-entered",
        source,
        4,
        "    total = total / 3;",
        "    total = total / 2;",
        &test_with(&[("price(3, 'HALF')", "15")]),
    )?;
    assert_eq!(
        entered.class,
        ExposureClass::Exposed,
        "{:?}",
        entered.missing
    );
    Ok(())
}

#[test]
fn a_file_level_getter_that_calls_the_owner_keeps_exposed() -> Result<(), String> {
    let getter = "import { price } from \"../src/price\";\nconst h = { get value() { return price(3, 'HALF'); } };\ntest(\"price\", () => {\n  void h.value;\n  expect(price(2)).toBe(20);\n});\n";
    let finding = then_arm("guard-getter", getter)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn text_outside_the_first_arrow_block_is_read() -> Result<(), String> {
    let head = "import { price } from \"../src/price\";\n";
    for (label, body) in [
        (
            "guard-callback-after",
            "test(\"price\", function () {\n  expect(price(3, \"HALF\")).toBe(15);\n  [1].forEach(() => { expect(price(2)).toBe(20); });\n});\n",
        ),
        (
            "guard-each",
            "test.each([price(3, \"HALF\")])(\"n\", (v) => {\n  expect(price(2)).toBe(20);\n});\n",
        ),
        (
            "guard-title-arrow",
            "test(\"a => { b\", function () {\n  expect(price(3, \"HALF\")).toBe(15);\n  expect(price(2)).toBe(20);\n});\n",
        ),
    ] {
        let finding = then_arm(label, &format!("{head}{body}"))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn comments_before_an_if_keep_the_real_condition() -> Result<(), String> {
    // A comment before the guard once shifted the condition text to `0`,
    // which reads false for every call and demoted a change an entering call
    // covers.
    let source = PRICE
        .replace("  if (coupon", "  // 0\n  if (coupon")
        .replace("total / 3", "total / 2");
    let run = |label: &str, calls: &[(&str, &str)]| {
        finding_at(
            label,
            &source,
            5,
            "    total = total / 3;",
            "    total = total / 2;",
            &test_with(calls),
        )
    };
    let entered = run("guard-comment-entered", &[("price(3, 'HALF')", "15")])?;
    assert_eq!(
        entered.class,
        ExposureClass::Exposed,
        "{:?}",
        entered.missing
    );
    let missed = run("guard-comment-missed", &[("price(2)", "20")])?;
    assert_eq!(
        missed.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        missed.missing
    );
    Ok(())
}

#[test]
fn bracket_calls_and_loaders_keep_exposed() -> Result<(), String> {
    let head =
        "import { price } from \"../src/price\";\nimport * as pricing from \"../src/price\";\n";
    for (label, body) in [
        (
            "guard-bracket-literal",
            "test(\"p\", () => {\n  expect(pricing.price(2)).toBe(20);\n  expect(pricing['price'](3, 'HALF')).toBe(15);\n});\n",
        ),
        (
            "guard-bracket-key",
            "test(\"p\", () => {\n  const k = 'price';\n  expect(price(2)).toBe(20);\n  expect(pricing[k](3, 'HALF')).toBe(15);\n});\n",
        ),
        (
            "guard-require-actual",
            "test(\"p\", () => {\n  expect(price(2)).toBe(20);\n  expect(jest.requireActual('../src/checkout').half()).toBe(15);\n});\n",
        ),
    ] {
        let finding = then_arm(label, &format!("{head}{body}"))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    // A method shorthand's own parameter is not the owner's, annotated or not.
    for (label, method) in [
        ("guard-shadow", "run(coupon: string): void {"),
        (
            "guard-shadow-async",
            "async run(coupon: string): Promise<void> {",
        ),
        ("guard-shadow-plain", "run(coupon: string) {"),
        ("guard-shadow-fn-type", "run(coupon: string): () => void {"),
    ] {
        let source = format!(
            "export function price(qty: number, coupon?: string): number {{\n  let total = qty * 10;\n  const o = {{\n    {method}\n      if (coupon === 'HALF') {{\n        total = total / 2;\n      }}\n    }},\n  }};\n  o.run('HALF');\n  return total;\n}}\n"
        );
        let finding = finding_at(
            label,
            &source,
            6,
            "        total = total / 3;",
            "        total = total / 2;",
            &test_with(&[("price(2)", "20")]),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

const OPTIONS_PRICE: &str = "export function price(qty: number, { preserveOrder = true } = {}): string {\n  let out = \"\";\n  if (preserveOrder) {\n    out = \"ordered\";\n  } else {\n    out = \"unordered\";\n  }\n  return out + qty;\n}\n";

fn options_else_arm(label: &str, test: &str) -> Result<Finding, String> {
    let source = OPTIONS_PRICE.replace("\"unordered\"", "\"loose\"");
    finding_at(
        label,
        &source,
        6,
        "    out = \"unordered\";",
        "    out = \"loose\";",
        test,
    )
}

#[test]
fn an_options_object_guard_no_test_input_enters_withdraws_exposed() -> Result<(), String> {
    for (label, calls) in [
        ("options-omitted", vec![("price(2)", "\"ordered2\"")]),
        (
            "options-other-key",
            vec![
                ("price(2)", "\"ordered2\""),
                ("price(3, { other: 1 })", "\"ordered3\""),
            ],
        ),
        (
            "options-explicit-true",
            vec![("price(2, { preserveOrder: true })", "\"ordered2\"")],
        ),
    ] {
        let finding = options_else_arm(label, &test_with(&calls))?;
        assert_eq!(finding.class, ExposureClass::ReachableUnrevealed, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("!(preserveOrder)")
                    && line.contains("no related test call enters")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn an_options_object_guard_some_test_input_can_enter_keeps_exposed() -> Result<(), String> {
    // Positive control: the call that turns the option off keeps the credit.
    let entering = options_else_arm(
        "options-entered",
        &test_with(&[("price(2, { preserveOrder: false })", "\"unordered2\"")]),
    )?;
    assert_eq!(
        entering.class,
        ExposureClass::Exposed,
        "{:?}",
        entering.missing
    );
    let mixed = options_else_arm(
        "options-mixed",
        &test_with(&[
            ("price(2)", "\"ordered2\""),
            ("price(3, { preserveOrder: false })", "\"unordered3\""),
        ]),
    )?;
    assert_eq!(mixed.class, ExposureClass::Exposed, "{:?}", mixed.missing);
    // Options the reader cannot read may turn the option off.
    for (label, call) in [
        ("options-variable", "price(2, opts)"),
        ("options-spread", "price(2, { ...base })"),
        (
            "options-computed-value",
            "price(2, { preserveOrder: pick() })",
        ),
    ] {
        let finding = options_else_arm(label, &test_with(&[(call, "\"x\"")]))?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

const BRACELESS_PRICE: &str = "export function price(qty: number, coupon?: string): number {\n  let total = qty * 10;\n  if (coupon === 'HALF')\n    total = total / 2;\n  return total;\n}\n";

fn braceless_arm(label: &str, test: &str) -> Result<Finding, String> {
    finding_at(
        label,
        BRACELESS_PRICE,
        4,
        "    total = total / 3;",
        "    total = total / 2;",
        test,
    )
}

#[test]
fn a_braceless_arm_no_test_input_enters_withdraws_exposed() -> Result<(), String> {
    let finding = braceless_arm("braceless-closed", &test_with(&[("price(2)", "20")]))?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    Ok(())
}

#[test]
fn a_braceless_arm_some_test_input_can_enter_keeps_exposed() -> Result<(), String> {
    for (label, calls) in [
        (
            "braceless-entered",
            vec![("price(2)", "20"), ("price(3, 'HALF')", "15")],
        ),
        ("braceless-computed", vec![("price(2, pick())", "20")]),
    ] {
        let finding = braceless_arm(label, &test_with(&calls))?;
        assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_second_statement_on_a_braceless_arm_line_keeps_exposed() -> Result<(), String> {
    let source = "export function price(qty: number, coupon?: string): number {\n  let total = qty * 10;\n  if (coupon === 'HALF')\n    total = total / 2; total += 2;\n  return total;\n}\n";
    let finding = finding_at(
        "braceless-two-statements",
        source,
        4,
        "    total = total / 2; total += 1;",
        "    total = total / 2; total += 2;",
        &test_with(&[("price(2)", "22")]),
    )?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

const SWITCH_PRICE: &str = "export function price(qty: number, mode?: string): number {\n  let total = qty * 10;\n  switch (mode) {\n    case 'half':\n      total = total / 2;\n      break;\n    case 'free':\n      total = 0;\n      break;\n  }\n  return total;\n}\n";

fn switch_clause(label: &str, test: &str) -> Result<Finding, String> {
    finding_at(
        label,
        SWITCH_PRICE,
        5,
        "      total = total / 3;",
        "      total = total / 2;",
        test,
    )
}

#[test]
fn a_switch_clause_no_test_input_selects_withdraws_exposed() -> Result<(), String> {
    for (label, calls) in [
        ("switch-closed", vec![("price(2)", "20")]),
        (
            "switch-other-label",
            vec![("price(2)", "20"), ("price(3, 'free')", "0")],
        ),
    ] {
        let finding = switch_clause(label, &test_with(&calls))?;
        assert_eq!(finding.class, ExposureClass::ReachableUnrevealed, "{label}");
    }
    Ok(())
}

#[test]
fn a_switch_clause_some_test_input_can_select_keeps_exposed() -> Result<(), String> {
    for (label, calls) in [
        (
            "switch-selected",
            vec![("price(2)", "20"), ("price(3, 'half')", "15")],
        ),
        ("switch-computed", vec![("price(2, pick())", "20")]),
    ] {
        let finding = switch_clause(label, &test_with(&calls))?;
        assert_ne!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

const SHAPE: &str = "export function size(x: unknown): number {\n  if (Array.isArray(x)) {\n    return 1;\n  }\n  return 2;\n}\n";

fn shape_arm(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    calls: &[(&str, &str)],
) -> Result<Finding, String> {
    let added = removed.replace("1", "99");
    let source = source.replace(removed.trim(), added.trim());
    let test = format!(
        "import {{ size }} from \"../src/price\";\ntest(\"size\", () => {{\n{}}});\n",
        calls
            .iter()
            .map(|(call, expected)| format!("  expect({call}).toBe({expected});\n"))
            .collect::<String>()
    );
    finding_at(label, &source, line, removed, &added, &test)
}

#[test]
fn array_is_array_and_typeof_guards_withdraw_exposed_for_other_inputs() -> Result<(), String> {
    let typeof_source = SHAPE.replace("Array.isArray(x)", "typeof x === 'object'");
    for (label, source) in [("is-array", SHAPE), ("typeof", typeof_source.as_str())] {
        let skipped = shape_arm(
            &format!("{label}-skipped"),
            source,
            3,
            "    return 1;",
            &[("size(5)", "2")],
        )?;
        assert_eq!(skipped.class, ExposureClass::ReachableUnrevealed, "{label}");
        let entered = shape_arm(
            &format!("{label}-entered"),
            source,
            3,
            "    return 1;",
            &[("size([1])", "1")],
        )?;
        assert_eq!(entered.class, ExposureClass::Exposed, "{label}");
        let computed = shape_arm(
            &format!("{label}-computed"),
            source,
            3,
            "    return 1;",
            &[("size(make())", "2")],
        )?;
        assert_ne!(
            computed.class,
            ExposureClass::ReachableUnrevealed,
            "{label}"
        );
    }
    Ok(())
}

/// #16435: a test registered through a renamed root reads like its `test`
/// spelling. The outer registration callee is the runner; any other call
/// through the alias inside the test is still unread.
fn renamed_registration(prelude: &str, root: &str, body: &str) -> String {
    format!(
        "{prelude}\nimport {{ price }} from \"../src/price\";\n{root}(\"price\", () => {{\n{body}}});\n"
    )
}

#[test]
fn a_renamed_registration_root_withdraws_exposed_like_its_test_spelling() -> Result<(), String> {
    let unentered = "  expect(price(2)).toBe(20);\n";
    for (label, prelude, root) in [
        (
            "alias-test-reference",
            "import { test, expect } from 'vitest';",
            "test",
        ),
        (
            "alias-test-as-t",
            "import { test as t, expect } from 'vitest';",
            "t",
        ),
        (
            "alias-it-as-spec",
            "import { it as spec, expect } from 'vitest';",
            "spec",
        ),
        (
            "alias-only-member",
            "import { test as t, expect } from 'vitest';",
            "t.only",
        ),
    ] {
        let finding = then_arm(label, &renamed_registration(prelude, root, unentered))?;
        assert_eq!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("no related test call enters")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_renamed_registration_root_keeps_exposed_when_entered_or_unread() -> Result<(), String> {
    let prelude = "import { test as t, expect } from 'vitest';";
    for (label, body, class) in [
        // Positive control: the entering call keeps the credit.
        (
            "alias-entered",
            "  expect(price(3, 'HALF')).toBe(15);\n",
            ExposureClass::Exposed,
        ),
        // A nested call through the alias is not the registration callee.
        // Running both versions shows that `price(2)` gives 20 with each.
        (
            "alias-nested-call",
            "  t(\"inner\", () => {});\n  expect(price(2)).toBe(20);\n",
            ExposureClass::WeaklyExposed,
        ),
        // A commented owner call the call reader cannot parse may enter the
        // arm, so the guard keeps the verdict (#16438 review).
        (
            "alias-commented-call",
            "  expect(price(2)).toBe(20);\n  expect(price /* discounted */ (3, 'HALF')).toBe(15);\n",
            ExposureClass::Exposed,
        ),
    ] {
        let finding = then_arm(label, &renamed_registration(prelude, "t", body))?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

/// #21149: the guard is read after an earlier statement that ends at its
/// line break, as it is after one that ends in a semicolon.
#[test]
fn a_guard_after_a_semicolon_free_statement_is_read() -> Result<(), String> {
    let source = PRICE.replace(";\n", "\n").replace("total / 3", "total / 2");
    for (label, call, expected, class) in [
        (
            "nosemi-miss",
            "price(6, 'NO')",
            "60",
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "nosemi-hit",
            "price(6, 'HALF')",
            "30",
            ExposureClass::Exposed,
        ),
        (
            "nosemi-computed",
            "price(6, pick())",
            "60",
            ExposureClass::Exposed,
        ),
    ] {
        let finding = finding_at(
            label,
            &source,
            4,
            "    total = total / 3",
            "    total = total / 2",
            &test_with(&[(call, expected)]),
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    // A parameter written by the earlier statement is not read from the call.
    let rebound = source.replace(
        "let total = qty * 10",
        "let total = qty * 10\n  coupon = 'HALF'",
    );
    let finding = finding_at(
        "nosemi-rebound",
        &rebound,
        5,
        "    total = total / 3",
        "    total = total / 2",
        &test_with(&[("price(6, 'NO')", "30")]),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// #21961: `if (!opts) return` without a semicolon is an early exit, read as
/// `return;` is. A test that only leaves through it cannot see the edit.
#[test]
fn a_guard_after_a_bare_return_is_read() -> Result<(), String> {
    for (form, guard) in [
        ("same-line", "if (!coupon) return"),
        ("own-line", "if (!coupon)\n    return"),
        (
            "braced-dead-text",
            "if (!coupon) {\n    return\n    null\n  }",
        ),
        (
            "after-decrement",
            "if (!coupon) return null\n  if (qty > 5) qty--",
        ),
    ] {
        let source = format!(
            "export function price(qty: number, coupon?: string) {{\n  {guard}\n  if (qty === 1) {{\n    return 'uno'\n  }}\n  return 'other'\n}}\n"
        );
        let line = source
            .lines()
            .position(|line| line.trim() == "return 'uno'")
            .ok_or("changed line")?
            + 1;
        for (label, calls, class) in [
            (
                "leaves",
                vec![("price(1)", "undefined")],
                ExposureClass::ReachableUnrevealed,
            ),
            (
                "passes",
                vec![("price(1, 'x')", "'one'")],
                ExposureClass::Exposed,
            ),
            (
                "sibling-passes",
                vec![("price(1)", "undefined"), ("price(1, 'x')", "'one'")],
                ExposureClass::Exposed,
            ),
        ] {
            let finding = finding_at(
                &format!("bare-return-{form}-{label}"),
                &source,
                line,
                "    return 'one'",
                "    return 'uno'",
                &test_with(&calls),
            )?;
            assert_eq!(
                finding.class, class,
                "{form} {label}: {:?}",
                finding.missing
            );
        }
    }
    Ok(())
}

#[test]
fn entry_typeof_member_credits_only_possible_calls() -> Result<(), String> {
    let source = "export function price(opts: { kind?: unknown }): number {\n  if (typeof opts.kind === 'string') {\n    return opts.kind.length + 1;\n  }\n  return 2;\n}\n";
    for (label, argument, expected, class) in [
        (
            "skipped",
            "{ kind: 7 }",
            "2",
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "trailing-comma",
            "{ kind: 7, }",
            "2",
            ExposureClass::ReachableUnrevealed,
        ),
        ("entered", "{ kind: 'paper' }", "5", ExposureClass::Exposed),
        ("binding", "opts", "2", ExposureClass::Exposed),
        ("missing-key", "{}", "2", ExposureClass::Exposed),
        (
            "spread",
            "{ kind: 7, ...opts }",
            "2",
            ExposureClass::Exposed,
        ),
        ("computed-key", "{ [key]: 7 }", "2", ExposureClass::Exposed),
        (
            "getter",
            "{ get kind() { return 'paper'; } }",
            "5",
            ExposureClass::Exposed,
        ),
        (
            "undefined-binding",
            "{ kind: undefined }",
            "2",
            ExposureClass::Exposed,
        ),
    ] {
        let test = test_with(&[(&format!("price({argument})"), expected)]).replace(
            "  expect(",
            "  const opts = { kind: 7 };\n  const key = 'kind';\n  expect(",
        );
        let finding = finding_at(
            &format!("member-{label}"),
            source,
            3,
            "    return opts.kind.length;",
            "    return opts.kind.length + 1;",
            &test,
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }

    let commented = source.replace("  if", "  /* type check */ if");
    let skipped = finding_at(
        "member-comment-before-if",
        &commented,
        3,
        "    return opts.kind.length;",
        "    return opts.kind.length + 1;",
        &test_with(&[("price({ kind: 7 })", "2")]),
    )?;
    assert_eq!(skipped.class, ExposureClass::ReachableUnrevealed);

    // A prior statement can mutate the literal through an alias. Even the
    // same guard text at entry cannot prove the value at its second read.
    for prefix in [
        "  const alias = opts;\n  alias.kind = 'paper';\n",
        "  `${opts.kind = 'paper'}`\n",
        "  if (typeof opts.kind === 'string') {}\n  Object.assign(opts, { kind: 'paper' });\n",
    ] {
        let mutated = source.replacen("  if", &format!("{prefix}  if"), 1);
        let finding = finding_at(
            "member-after-write",
            &mutated,
            3 + prefix.lines().count(),
            "    return opts.kind.length;",
            "    return opts.kind.length + 1;",
            &test_with(&[("price({ kind: 7 })", "5")]),
        )?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{prefix}");
    }
    Ok(())
}

#[test]
fn first_guard_reads_its_input_before_later_writes() -> Result<(), String> {
    let derived = "  const k = x && x.kind;\n  if (k === 'a') {\n";
    let rebound = "  if (typeof x === 'object') {\n    x = x.kind;\n";
    for (label, before_guard, guarded, argument, expected, class) in [
        (
            "derived-skips",
            "",
            derived,
            "{ kind: 'b' }",
            "2",
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "derived-enters",
            "",
            derived,
            "{ kind: 'a' }",
            "1",
            ExposureClass::Exposed,
        ),
        (
            "derived-prior-write",
            "  x.kind = 'a';\n",
            derived,
            "{ kind: 'b' }",
            "1",
            ExposureClass::Exposed,
        ),
        (
            "derived-other-receiver",
            "  const other = { kind: 'a' };\n",
            "  const k = x && other.kind;\n  if (k === 'a') {\n",
            "{ kind: 'b' }",
            "1",
            ExposureClass::Exposed,
        ),
        (
            "rebound-skips",
            "",
            rebound,
            "7",
            "2",
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "rebound-enters",
            "",
            rebound,
            "{ kind: 'a' }",
            "1",
            ExposureClass::Exposed,
        ),
        (
            "rebound-earlier",
            "  x = { kind: 'a' };\n",
            rebound,
            "7",
            "1",
            ExposureClass::Exposed,
        ),
    ] {
        let old = if guarded == rebound {
            "    return x.length;"
        } else {
            "    return x.kind.length;"
        };
        let new = old.replace(".length;", ".length + 1;");
        let source = format!(
            "export function price(x: any): number {{\n{before_guard}{guarded}{new}\n  }}\n  return 2;\n}}\n"
        );
        let line = before_guard.lines().count() + guarded.lines().count() + 2;
        let finding = finding_at(
            label,
            &source,
            line,
            old,
            &new,
            &test_with(&[(&format!("price({argument})"), expected)]),
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

/// #15261: a first-level guard reads a parameter's own property and locals
/// derived from it when only inert declarations precede it.
fn member_guard(
    label: &str,
    params: &str,
    prefix: &str,
    guard: &str,
    calls: &[(&str, &str)],
) -> Result<Finding, String> {
    let source = format!(
        "const M = 1;\nexport function price({params}): number {{\n{prefix}  if ({guard}) {{\n    return M + 1;\n  }}\n  return 2;\n}}\n"
    );
    let line = prefix.lines().count() + 4;
    finding_at(
        label,
        &source,
        line,
        "    return M;",
        "    return M + 1;",
        &test_with(calls),
    )
}

#[test]
fn first_level_guard_reads_members_and_derived_locals_after_inert_declarations()
-> Result<(), String> {
    let pre = "  const base = 2;\n";
    for (label, params, prefix, guard, skip, enter) in [
        (
            "member-eq",
            "opts: any",
            "",
            "opts.kind === 'a'",
            "{ kind: 'b' }",
            "{ kind: 'a' }",
        ),
        (
            "member-eq-after-const",
            "opts: any",
            pre,
            "opts.kind === 'a'",
            "{ kind: 'b' }",
            "{ kind: 'a' }",
        ),
        (
            "member-typeof-after-const",
            "opts: any",
            pre,
            "typeof opts.kind === 'string'",
            "{ kind: 7 }",
            "{ kind: 's' }",
        ),
        (
            "member-is-array",
            "opts: any",
            "",
            "Array.isArray(opts.items)",
            "{ items: 7 }",
            "{ items: [] }",
        ),
        (
            "member-truthy",
            "opts: any",
            "",
            "opts.flag",
            "{ flag: false, other: 1 }",
            "{ flag: true }",
        ),
        (
            "derived-plain",
            "x: any",
            "  const n = x.kind;\n",
            "n === 'a'",
            "{ kind: 'b' }",
            "{ kind: 'a' }",
        ),
        (
            "derived-and-after-const",
            "x: any",
            "  const n = x && x.kind;\n  let m = 3;\n",
            "n === 'a'",
            "{ kind: 'b' }",
            "{ kind: 'a' }",
        ),
        (
            "derived-without-semicolons",
            "x: any",
            "  const n = x && x.kind\n  let m = 3\n  let scratch: number\n",
            "n === 'a'",
            "{ kind: 'b' }",
            "{ kind: 'a' }",
        ),
        (
            "derived-typeof",
            "x: any",
            "  const v: unknown = x.value;\n",
            "typeof v === 'string'",
            "{ value: 7 }",
            "{ value: 's' }",
        ),
        (
            "derived-destructure",
            "x: any",
            "  const { kind, size: n } = x;\n",
            "kind === 'a' && n > 1",
            "{ kind: 'a', size: 1 }",
            "{ kind: 'a', size: 2 }",
        ),
        (
            "rebound-later-after-let",
            "x: any",
            "  let flag = false;\n",
            "typeof x === 'object'",
            "7",
            "{ kind: 'a' }",
        ),
    ] {
        let skipped = member_guard(
            &format!("{label}-skip"),
            params,
            prefix,
            guard,
            &[(&format!("price({skip})"), "2")],
        )?;
        assert_eq!(
            skipped.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            skipped.missing
        );
        let entered = member_guard(
            &format!("{label}-enter"),
            params,
            prefix,
            guard,
            &[(&format!("price({enter})"), "1")],
        )?;
        assert_eq!(
            entered.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            entered.missing
        );
    }
    // The second parameter's property decides; the first's does not.
    let second = member_guard(
        "second-param",
        "a: any, b: any",
        "  const n = b.kind;\n",
        "n === 'a'",
        &[("price({ kind: 'b' }, { kind: 'a' })", "1")],
    )?;
    assert_eq!(second.class, ExposureClass::Exposed, "{:?}", second.missing);
    Ok(())
}

#[test]
fn entry_member_guards_keep_exposed_when_anything_could_run_first() -> Result<(), String> {
    let guard = "opts.kind === 'a'";
    for (label, params, prefix, argument) in [
        (
            "prefix-write",
            "opts: any",
            "  opts.kind = 'a';\n",
            "{ kind: 'b' }",
        ),
        (
            "prefix-call",
            "opts: any",
            "  Object.assign(opts, { kind: 'a' });\n",
            "{ kind: 'b' }",
        ),
        (
            "let-then-write",
            "opts: any",
            "  let n = opts.kind;\n  opts.kind = 'a';\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-write",
            "opts: any",
            "  const n = opts.kind\n  opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-typed-write",
            "opts: any",
            "  let scratch: number\n  opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-bare-write",
            "opts: any",
            "  let scratch\n  opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-alias-write",
            "opts: any",
            "  const o = opts\n  opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-generic-annotation-write",
            "opts: any",
            "  let seen: Array<string>\n  opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-void-annotation-write",
            "opts: any",
            "  let seen: void\n  opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-object-annotation-write",
            "opts: any",
            "  let seen: { a: number }\n  opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-annotation-then-call",
            "opts: any",
            "  let seen: Array<string>\n  mutate(opts)\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-block-comment-break-then-call",
            "opts: any",
            "  let seen: string /* note\n  */ mutate(opts)\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-block-comment-break-then-write",
            "opts: any",
            "  let seen: string /* note\n  */ opts.kind = 'a'\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-initializer-then-parenthesized-write",
            "opts: any",
            "  const n = 1\n  ;(opts.kind = 'a')\n",
            "{ kind: 'b' }",
        ),
        (
            "asi-call",
            "opts: any",
            "  let scratch: number\n  Object.assign(opts, { kind: 'a' })\n",
            "{ kind: 'b' }",
        ),
        (
            "var-redeclare",
            "opts: any",
            "  var opts = { kind: 'a' };\n",
            "{ kind: 'b' }",
        ),
        (
            "earlier-if",
            "opts: any",
            "  if (opts) {\n    opts.kind = 'a';\n  }\n",
            "{ kind: 'b' }",
        ),
        (
            "default-runs",
            "opts: any, _: any = (opts.kind = 'a')",
            "",
            "{ kind: 'b' }",
        ),
        (
            "default-undefined",
            "opts: any = { kind: 'a' }",
            "",
            "undefined",
        ),
        ("getter", "opts: any", "", "{ get kind() { return 'a'; } }"),
        ("spread", "opts: any", "", "{ kind: 'b', ...{ kind: 'a' } }"),
        ("duplicate-key", "opts: any", "", "{ kind: 'b', kind: 'a' }"),
        ("inherited", "opts: any", "", "{ __proto__: { kind: 'a' } }"),
        ("absent", "opts: any", "", "{}"),
        ("undefined-binding", "opts: any", "", "{ kind: undefined }"),
    ] {
        let finding = member_guard(
            label,
            params,
            prefix,
            guard,
            &[(&format!("price({argument})"), "1")],
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    // A local that is not a projection of a parameter, or is reassigned.
    // The rule leaves both alone; where the guard stays closed on the tested
    // input, running both versions still shows that nothing changed.
    for (label, prefix, guard, expected) in [
        (
            "alias",
            "  const o = opts;\n",
            "o.kind === 'a'",
            ExposureClass::WeaklyExposed,
        ),
        (
            "optional-chain",
            "  const n = opts?.kind;\n",
            "n === 'a'",
            ExposureClass::WeaklyExposed,
        ),
        (
            "reassigned",
            "  let n = opts.kind;\n  n = 'a';\n",
            "n === 'a'",
            ExposureClass::Exposed,
        ),
        (
            "nested-member",
            "",
            "opts.inner.kind === 'a'",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = member_guard(
            label,
            "opts: any",
            prefix,
            guard,
            &[("price({ kind: 'b', inner: { kind: 'b' } })", "2")],
        )?;
        assert_eq!(finding.class, expected, "{label}: {:?}", finding.missing);
    }
    // A hoisted function replaces the parameter before the guard reads it.
    let source = "const M = 1;\nexport function price(x: any): number {\n  if (typeof x === 'function') {\n    return M + 1;\n  }\n  return 2;\n  function x() {}\n}\n";
    let hoisted = finding_at(
        "hoisted",
        source,
        4,
        "    return M;",
        "    return M + 1;",
        &test_with(&[("price(5)", "1")]),
    )?;
    assert_eq!(
        hoisted.class,
        ExposureClass::Exposed,
        "{:?}",
        hoisted.missing
    );
    Ok(())
}

fn test_with_prelude(prelude: &str, calls: &[(&str, &str)]) -> String {
    test_with(calls).replacen("test(\"price\"", &format!("{prelude}test(\"price\""), 1)
}

#[test]
fn literal_test_file_constants_do_not_block_an_unentered_guard() -> Result<(), String> {
    // #15261 follow-up: a file-level literal constant cannot change what a
    // test passes the owner, so a skipping call still withdraws `exposed`.
    for (label, test) in [
        (
            "const-empty-object",
            test_with_prelude("const extra: any = {};\n", &[("price(2)", "20")]),
        ),
        (
            "const-empty-array",
            test_with_prelude("const seen: number[] = [];\n", &[("price(2)", "20")]),
        ),
        (
            "const-primitive-read-in-body",
            test_with_prelude("const EXPECTED = 20;\n", &[("price(2)", "EXPECTED")]),
        ),
        (
            "const-primitives",
            test_with_prelude(
                "const LABEL = 'unused';\nconst RATE: number = -1.5;\nconst BIG = 10n;\nconst NONE = null;\nconst ON = true;\n",
                &[("price(3, 'FULL')", "30")],
            ),
        ),
    ] {
        let finding = then_arm(label, &test)?;
        assert_eq!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("`coupon === 'HALF'`")
                    && line.contains("no related test call enters")),
            "{label}: {:?}",
            finding.missing
        );
    }
    let options = options_else_arm(
        "const-options-skip",
        &test_with_prelude("const extra: any = {};\n", &[("price(2)", "\"ordered2\"")]),
    )?;
    assert_eq!(
        options.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        options.missing
    );
    Ok(())
}

#[test]
fn test_file_constants_keep_exposed_when_entered_or_unread() -> Result<(), String> {
    let cases: Vec<(&str, String)> = vec![
        // Entering calls keep the credit beside an inert constant.
        (
            "const-enter",
            test_with_prelude("const extra: any = {};\n", &[("price(3, 'HALF')", "10")]),
        ),
        (
            "const-mixed",
            test_with_prelude(
                "const extra: any = {};\n",
                &[("price(2)", "20"), ("price(3, 'HALF')", "10")],
            ),
        ),
        // A constant argument is not read as its literal, either way.
        (
            "const-arg-enters",
            test_with_prelude("const COUPON = 'HALF';\n", &[("price(3, COUPON)", "10")]),
        ),
        // Shadowing a name the reader treats as a known literal.
        (
            "const-undefined-shadow",
            test_with_prelude(
                "const undefined = 'HALF';\n",
                &[("price(3, undefined)", "10")],
            ),
        ),
        (
            "const-nan-shadow",
            test_with_prelude("const NaN = 'HALF';\n", &[("price(3, NaN)", "10")]),
        ),
        (
            "const-object-with-entry",
            test_with_prelude("const h = { c: 'HALF' };\n", &[("price(3, h.c)", "10")]),
        ),
        // A statement that calls the owner outside the test, or names it.
        (
            "const-arrow",
            test_with_prelude(
                "const go = () => price(3, 'HALF');\n",
                &[("price(2)", "20")],
            ),
        ),
        (
            "const-second-statement",
            test_with_prelude("const K = 'a'; price(3, 'HALF');\n", &[("price(2)", "20")]),
        ),
        (
            "const-string-names-owner",
            test_with_prelude("const K = 'price';\n", &[("price(2)", "20")]),
        ),
    ];
    for (label, test) in cases {
        let finding = then_arm(label, &test)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    // The entry reader does not read these files, but the one call of the owner
    // that the file holds stays out of the changed branch.
    let not_entered: Vec<(&str, String)> = vec![
        (
            "const-object-mutated",
            test_with_prelude(
                "const extra: any = {};\n",
                &[("(extra.c = 'HALF')", "'HALF'"), ("price(2)", "20")],
            ),
        ),
        (
            "const-template",
            test_with_prelude("const C = `HALF`;\n", &[("price(2)", "20")]),
        ),
        (
            "const-call",
            test_with_prelude("const C = String(1);\n", &[("price(2)", "20")]),
        ),
        (
            "const-function-type",
            test_with_prelude("const f: () => void = () => {};\n", &[("price(2)", "20")]),
        ),
        (
            "const-two-declarators",
            test_with_prelude("const a = 1, b = 2;\n", &[("price(2)", "20")]),
        ),
        (
            "let-literal",
            test_with_prelude("let K = 1;\n", &[("price(2)", "20")]),
        ),
        (
            "const-no-semicolon",
            test_with_prelude("const K = 1\n", &[("price(2)", "20")]),
        ),
        (
            "const-trailing-comment",
            test_with_prelude("const K = 1; // note\n", &[("price(2)", "20")]),
        ),
        (
            "const-hidden-statement",
            test_with_prelude("const K = 'a'; x = 'b';\n", &[("price(2)", "20")]),
        ),
        (
            "const-hex",
            test_with_prelude("const K = 0x10;\n", &[("price(2)", "20")]),
        ),
    ];
    for (label, test) in not_entered {
        let finding = then_arm(label, &test)?;
        // `price(2)` alone never takes the changed branch. Where running both
        // versions shows that, the credit goes; the entry reader stays silent.
        let blind = test.contains("price(2)") && !test.contains("'HALF'");
        if blind && finding.class == ExposureClass::WeaklyExposed {
            continue;
        }
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    // The entry reader does not read a constant argument, but running both
    // versions does: `FULL` stays out of the changed branch.
    let test = test_with_prelude("const COUPON = 'FULL';\n", &[("price(3, COUPON)", "30")]);
    let finding = then_arm("const-arg-other", &test)?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_body_binding_of_a_literal_name_keeps_exposed() -> Result<(), String> {
    // `undefined`, `NaN` and `Infinity` bound inside the body are local values:
    // `price(3, undefined)` then passes `'HALF'` and enters the arm, with or
    // without a file-level constant beside the test.
    for (label, prelude, binding, argument) in [
        (
            "body-undefined",
            "",
            "const undefined = 'HALF';",
            "undefined",
        ),
        (
            "body-undefined-beside-const",
            "const EXPECTED = 10;\n",
            "const undefined = 'HALF';",
            "undefined",
        ),
        ("body-nan", "", "let NaN = 'HALF';", "NaN"),
        ("body-infinity", "", "var Infinity = 'HALF';", "Infinity"),
    ] {
        let test = format!(
            "import {{ price }} from \"../src/price\";\n{prelude}test(\"price\", () => {{\n  {binding}\n  expect(price(3, {argument})).toBe(10);\n}});\n"
        );
        let finding = then_arm(label, &test)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    // Without the binding the same argument is the literal and skips the arm.
    let skip = then_arm(
        "body-no-binding",
        &test_with_prelude(
            "const EXPECTED = 30;\n",
            &[("price(3, undefined)", "EXPECTED")],
        ),
    )?;
    assert_eq!(
        skip.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        skip.missing
    );
    Ok(())
}

/// The class of the changed-arm finding when the working tree holds
/// `worktree_test` and the committed overlay serves `committed_test` for the
/// same path, as a dirty tree under committed-history analysis does.
fn committed_then_arm(
    label: &str,
    worktree_test: &str,
    committed_test: &'static [u8],
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    let source = PRICE.replace("total / 3", "total / 2");
    let written = ts_write_file(&root.join("src/price.ts"), &source)
        .and_then(|()| ts_write_file(&root.join("tests/price.test.ts"), worktree_test));
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &root,
        [("tests/price.test.ts", Some(committed_test))],
    );
    let changed = ChangedFile {
        path: PathBuf::from("src/price.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 4,
            text: "    total = total / 2;".to_string(),
            new_side_line: 4,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 4,
            text: "    total = total / 3;".to_string(),
            new_side_line: 4,
        }],
    };
    let result = written.and_then(|()| {
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            TypeScriptAdapter.analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[changed],
            )
        })
    });
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 4)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

const COMMITTED_SHADOW_TEST: &[u8] = b"import { price } from \"../src/price\";\nconst undefined = 'HALF';\ntest(\"price\", () => {\n  expect(price(3, undefined)).toBe(15);\n});\n";
const WORKTREE_CONSTANT_TEST: &str = "import { price } from \"../src/price\";\nconst COUPON = 'HALF';\ntest(\"price\", () => {\n  expect(price(3, undefined)).toBe(15);\n});\n";
const COMMITTED_SKIP_TEST: &[u8] = b"import { price } from \"../src/price\";\nconst EXPECTED = 20;\ntest(\"price\", () => {\n  expect(price(2)).toBe(EXPECTED);\n});\n";
const WORKTREE_HOOK_TEST: &str = "import { price } from \"../src/price\";\nbeforeAll(() => {});\ntest(\"price\", () => {\n  expect(price(2)).toBe(EXPECTED);\n});\n";

/// Under committed-history analysis the constant gate reads HEAD's test file,
/// the same text as the parsed bodies: HEAD's `undefined` shadow keeps the
/// entering call `exposed` though the working tree declares a harmless
/// constant instead, and HEAD's inert constant withholds although the
/// working tree adds a hook.
#[test]
fn the_constant_gate_reads_the_committed_test_file() -> Result<(), String> {
    assert_eq!(
        committed_then_arm(
            "committed-shadow",
            WORKTREE_CONSTANT_TEST,
            COMMITTED_SHADOW_TEST
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        committed_then_arm("committed-skip", WORKTREE_HOOK_TEST, COMMITTED_SKIP_TEST)?,
        ExposureClass::ReachableUnrevealed
    );
    Ok(())
}

const COMMITTED_RECURSIVE_PRICE: &[u8] = b"export function price(qty: number, coupon?: string): number {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = total / 2;\n  }\n  if (coupon === undefined) {\n    return price(qty, 'HALF');\n  }\n  return total;\n}\n";

/// The class of the changed-arm finding when the committed overlay serves
/// `committed_owner` for the owner module and the working tree holds the
/// nonrecursive owner.
fn committed_owner_then_arm(
    label: &str,
    committed_owner: &'static [u8],
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    let source = PRICE.replace("total / 3", "total / 2");
    let test = test_with_prelude("const EXPECTED = 15;\n", &[("price(3)", "EXPECTED")]);
    let written = ts_write_file(&root.join("src/price.ts"), &source)
        .and_then(|()| ts_write_file(&root.join("tests/price.test.ts"), &test));
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &root,
        [("src/price.ts", Some(committed_owner))],
    );
    let changed = ChangedFile {
        path: PathBuf::from("src/price.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 4,
            text: "    total = total / 2;".to_string(),
            new_side_line: 4,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 4,
            text: "    total = total / 3;".to_string(),
            new_side_line: 4,
        }],
    };
    let result = written.and_then(|()| {
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            TypeScriptAdapter.analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[changed],
            )
        })
    });
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 4)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

/// The recursion check reads the owner module from the analyzed snapshot:
/// HEAD's `price(qty, 'HALF')` re-entry keeps `price(3)` `exposed` beside an
/// inert test constant, though the working tree owner no longer recurses.
/// The same owner without recursion at HEAD still withholds.
#[test]
fn the_recursion_check_reads_the_committed_owner() -> Result<(), String> {
    assert_eq!(
        committed_owner_then_arm("committed-recursive-owner", COMMITTED_RECURSIVE_PRICE)?,
        ExposureClass::Exposed
    );
    let plain: &'static [u8] = b"export function price(qty: number, coupon?: string): number {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = total / 2;\n  }\n  return total;\n}\n";
    assert_eq!(
        committed_owner_then_arm("committed-plain-owner", plain)?,
        ExposureClass::ReachableUnrevealed
    );
    Ok(())
}

/// #20152 case 4: a label before `if` does not hide the guard. Every call
/// passes a falsy `vip`, so the changed return never runs; a truthy call
/// keeps `exposed`.
#[test]
fn a_labeled_guard_no_test_input_enters_withdraws_exposed() -> Result<(), String> {
    let source = "export function tier(p: number, vip: boolean): string {\n  out: if (vip) {\n    return \"VIP\";\n  }\n  return \"base\" + p;\n}\n";
    let run = |label: &str, calls: &str| {
        let test = format!(
            "import {{ tier }} from \"../src/price\";\nimport {{ it, expect }} from \"vitest\";\nit(\"tier\", () => {{\n{calls}}});\n"
        );
        finding_at(
            label,
            source,
            3,
            "    return \"vip\";",
            "    return \"VIP\";",
            &test,
        )
    };
    let skipped = run(
        "labeled-guard-skipped",
        "  expect(tier(5, false)).toBe(\"base5\");\n  expect(tier(6, false)).toBe(\"base6\");\n",
    )?;
    assert_eq!(
        skipped.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        skipped.missing
    );
    let entered = run(
        "labeled-guard-entered",
        "  expect(tier(5, false)).toBe(\"base5\");\n  expect(tier(6, true)).toBe(\"VIP\");\n",
    )?;
    assert_eq!(
        entered.class,
        ExposureClass::Exposed,
        "{:?}",
        entered.missing
    );
    Ok(())
}

/// #20152: a labeled arm that ends in `return` is not an early exit, because
/// `break out` leaves it for the next statement. Each test below fails when
/// the changed line is wrong, so `exposed` stays.
#[test]
fn a_labeled_arm_left_through_its_label_keeps_exposed() -> Result<(), String> {
    let left = "  expect(tier(6, true)).toBe(\"BASE6\");\n";
    let left_and_returned =
        "  expect(tier(5, true)).toBe(\"vip5\");\n  expect(tier(6, true)).toBe(\"BASE6\");\n";
    for (label, arm, calls) in [
        ("plain", "    if (p > 5) break out;\n", left),
        ("block", "    if (p > 5) {\n      break out;\n    }\n", left),
        (
            "loop",
            "    for (let i = 0; i < p; i++) {\n      if (i > 4) break out;\n    }\n",
            left,
        ),
        ("both", "    if (p > 5) break out;\n", left_and_returned),
    ] {
        let source = format!(
            "export function tier(p: number, vip: boolean): string {{\n  out: if (vip) {{\n{arm}    return \"vip\" + p;\n  }}\n  return \"BASE\" + p;\n}}\n"
        );
        let line = source.lines().count() - 1;
        let test = format!(
            "import {{ tier }} from \"../src/price\";\nimport {{ it, expect }} from \"vitest\";\nit(\"tier\", () => {{\n{calls}}});\n"
        );
        let finding = finding_at(
            &format!("labeled-arm-left-{label}"),
            &source,
            line,
            "  return \"base\" + p;",
            "  return \"BASE\" + p;",
            &test,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Fuzz finding: a CRLF checkout of the same files must read like the LF
/// one. The unentered-guard witness refuses `\r` text, so before sources were
/// folded to LF a skipped guard kept the ladder's `exposed`.
#[test]
fn crlf_sources_read_the_unentered_guard_like_lf() -> Result<(), String> {
    let source = "export function price(opts: { kind?: unknown }): number {\n  if (typeof opts.kind === 'string') {\n    return opts.kind.length + 1;\n  }\n  return 2;\n}\n";
    for (label, argument, expected, class) in [
        (
            "skipped",
            "{ kind: 7 }",
            "2",
            ExposureClass::ReachableUnrevealed,
        ),
        ("entered", "{ kind: 'paper' }", "5", ExposureClass::Exposed),
    ] {
        let test = test_with(&[(&format!("price({argument})"), expected)]);
        let finding = finding_at(
            &format!("crlf-{label}"),
            &source.replace('\n', "\r\n"),
            3,
            "    return opts.kind.length;\r",
            "    return opts.kind.length + 1;\r",
            &test.replace('\n', "\r\n"),
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

/// #20152: the arm of `if (input.startsWith("data:"))` runs only for a tested
/// string that passes the test. An argument the reader cannot evaluate keeps
/// the verdict.
#[test]
fn a_string_prefix_guard_is_read_against_the_tested_strings() -> Result<(), String> {
    let source = "export function withProtocol(input: string, proto: string): string {\n  if (input.startsWith(\"data:\")) {\n    return input;\n  }\n  return proto + input.replace(/^[a-z]+:\\/\\//, \"\");\n}\n";
    for (label, argument, expected, class) in [
        (
            "prefix-unentered",
            "\"http://a.com\"",
            "\"https://a.com\"",
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "prefix-entered",
            "\"data:x\"",
            "\"data:x\"",
            ExposureClass::Exposed,
        ),
        (
            "prefix-unread-argument",
            "\"data\" + \":x\"",
            "\"data:x\"",
            ExposureClass::Exposed,
        ),
    ] {
        let test = format!(
            "import {{ withProtocol }} from \"../src/price\";\ntest(\"t\", () => {{\n  expect(withProtocol({argument}, \"https://\")).toBe({expected});\n}});\n"
        );
        let finding = finding_at(
            label,
            source,
            3,
            "    return proto;",
            "    return input;",
            &test,
        )?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.missing);
    }
    Ok(())
}
