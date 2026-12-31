//! #10704: infection the TypeScript preview adapter states for a change.
//! An unmodeled shape reads `infection_unknown` and never a delegatable
//! packet; a changed line under an arm no test input enters reads
//! `reachable_unrevealed` with infection `no`; an entered arm keeps
//! `weakly_exposed`.

use super::*;

const PRICE: &str = "export function price(qty: number, coupon?: string): number {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = total * 3;\n  }\n  return total;\n}\n";

fn finding_for(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    added: &str,
    test: &str,
) -> Result<Finding, String> {
    finding_for_replacement_hunk(label, source, line, &[removed], &[added], line, test)
}

fn finding_for_replacement_hunk(
    label: &str,
    source: &str,
    start: usize,
    removed: &[&str],
    added: &[&str],
    line: usize,
    test: &str,
) -> Result<Finding, String> {
    use crate::analysis::diff::ChangedLine;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/price.ts"), source)?;
    ts_write_file(&root.join("tests/price.test.ts"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/price.ts"),
        added_lines: added
            .iter()
            .enumerate()
            .map(|(offset, text)| ChangedLine {
                line: start + offset,
                new_side_line: start + offset,
                text: (*text).to_owned(),
            })
            .collect(),
        removed_lines: removed
            .iter()
            .enumerate()
            .map(|(offset, text)| ChangedLine {
                line: start + offset,
                new_side_line: start,
                text: (*text).to_owned(),
            })
            .collect(),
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

fn weak_test(call: &str) -> String {
    format!(
        "import {{ price }} from \"../src/price\";\ntest(\"price\", () => {{\n  expect({call}).toBeGreaterThan(0);\n}});\n"
    )
}

fn arm_change(label: &str, call: &str) -> Result<Finding, String> {
    let source = PRICE.replace("total * 3", "total * qty");
    finding_for(
        label,
        &source,
        4,
        "    total = total * 3;",
        "    total = total * qty;",
        &weak_test(call),
    )
}

fn has_evidence(finding: &Finding, line: &str) -> bool {
    finding.evidence.iter().any(|entry| entry == line)
}

#[test]
fn an_arm_no_test_input_enters_reads_infection_no_and_is_not_weakly_exposed() -> Result<(), String>
{
    let finding = arm_change("infect-arm-untaken", "price(2)")?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_eq!(finding.ripr.infect.state, StageState::No);
    // `reachable_unrevealed` does not require a stop reason: the finding is a
    // concrete gap (the arm is never entered), not an unknown.
    assert!(finding.stop_reasons.is_empty());
    assert!(
        finding.ripr.infect.summary.contains("coupon === 'HALF'"),
        "{}",
        finding.ripr.infect.summary
    );
    assert!(has_evidence(
        &finding,
        "typescript_infection: no (branch_not_entered)"
    ));
    // No "assertion too weak" row and no delegatable packet.
    assert!(finding.related_tests.iter().all(|row| row.miss.is_none()));
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("no related test call enters"))
    );
    Ok(())
}

#[test]
fn an_arm_some_test_input_enters_stays_weakly_exposed() -> Result<(), String> {
    let finding = arm_change("infect-arm-entered", "price(3, 'HALF')")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        !finding
            .evidence
            .iter()
            .any(|e| e.starts_with("typescript_infection: "))
    );
    Ok(())
}

/// #23574: Prettier puts brackets around a conditional that an arrow returns.
#[test]
fn a_bracketed_arrow_conditional_reads_like_the_plain_one() -> Result<(), String> {
    let class = |old: &str, new: &str, assertion: &str| {
        let source = format!("export const price = (n: number) => {new};\n");
        finding_for(
            "arrow-conditional",
            &source,
            1,
            &format!("export const price = (n: number) => {old};"),
            source.trim_end(),
            &format!(
                "import {{ price }} from '../src/price';\ntest('price', () => {{\n  {assertion}\n}});\n"
            ),
        )
        .map(|finding| finding.class)
    };
    let enters = "expect(price(5)).toBe(15);";
    let stays_out = "expect(price(1)).toBe(0);";
    for (old, new) in [
        ("n > 3 ? n * 2 : 0", "n > 3 ? n * 3 : 0"),
        ("(n > 3 ? n * 2 : 0)", "(n > 3 ? n * 3 : 0)"),
        ("(n > 3 ? n * 2 : 0)", "((n > 3 ? n * 3 : 0))"),
        ("(n <= 3 ? 0 : (n * 2))", "(n <= 3 ? 0 : (n * 3))"),
    ] {
        assert_eq!(class(old, new, enters)?, ExposureClass::Exposed, "{new}");
        assert_eq!(
            class(old, new, stays_out)?,
            ExposureClass::WeaklyExposed,
            "{new}"
        );
    }
    let (old, new) = ("(n > 3 ? 15 : 0)", "(n > 4 ? 15 : 0)");
    assert_eq!(
        class(old, new, "expect(price(4)).toBe(0);")?,
        ExposureClass::Exposed
    );
    assert_eq!(class(old, new, enters)?, ExposureClass::WeaklyExposed);
    // These brackets hold one arm each, not the whole conditional.
    let (old, new) = ("(n > 3) ? n * 2 : (0)", "(n > 3) ? n * 3 : (0)");
    assert_eq!(class(old, new, stays_out)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn isolated_throw_message_after_a_nonzero_return() -> Result<(), String> {
    let source = "export function price(b: number): number {\n  if (b !== 0) return b;\n  throw new Error(\"nope\");\n}\n";
    let classify_source = |label: &str, source: &str, assertion: &str| {
        let test = format!(
            "import {{ price }} from '../src/price';\ntest('price', () => {{\n  {assertion}\n}});\n"
        );
        finding_for(
            label,
            source,
            3,
            "  throw new Error(\"zero\");",
            "  throw new Error(\"nope\");",
            &test,
        )
    };
    let classify = |label: &str, assertion: &str| classify_source(label, source, assertion);
    let missed = classify("throw-after-return", "expect(price(2)).toBe(2);")?;
    assert_eq!(missed.class, ExposureClass::ReachableUnrevealed);
    assert_eq!(missed.ripr.infect.state, StageState::No);
    assert!(missed.ripr.infect.summary.contains("b !== 0"));
    assert!(missed.activation.missing_discriminators.is_empty());

    let observed = classify(
        "throw-message-observed",
        "expect(() => price(0)).toThrow('nope');",
    )?;
    assert_eq!(observed.class, ExposureClass::Exposed);
    assert_ne!(observed.ripr.infect.state, StageState::No);

    let broad = classify("throw-message-broad", "expect(() => price(0)).toThrow();")?;
    assert_eq!(broad.class, ExposureClass::WeaklyExposed);
    assert_ne!(broad.ripr.infect.state, StageState::No);

    for assertion in [
        "const input = Number(2); expect(price(input)).toBe(2);",
        "expect(price(2)).toBe(2); expect(() => price(0)).toThrow();",
    ] {
        let uncertain = classify("throw-after-return-control", assertion)?;
        assert_ne!(uncertain.ripr.infect.state, StageState::No);
    }
    let named_undefined = "export function price(undefined: number): number {\n  if (undefined !== 0) return undefined;\n  throw new Error(\"nope\");\n}\n";
    let shadow = classify_source(
        "throw-parameter-named-undefined",
        named_undefined,
        "expect(() => price(0)).toThrow('nope');",
    )?;
    assert_eq!(shadow.class, ExposureClass::Exposed);
    let argument = classify(
        "throw-argument-named-undefined",
        "const undefined = 0; expect(() => price(undefined)).toThrow('nope');",
    )?;
    assert_ne!(argument.ripr.infect.state, StageState::No);
    // With the old guard, price(2) fell through and threw. Its return on the
    // new side cannot establish that the same call missed the old throw.
    let guard_changed = finding_for_replacement_hunk(
        "throw-after-changed-return",
        source,
        2,
        &["  if (b === 0) return b;", "  throw new Error(\"zero\");"],
        &["  if (b !== 0) return b;", "  throw new Error(\"nope\");"],
        3,
        &weak_test("price(2)"),
    )?;
    assert_ne!(guard_changed.ripr.infect.state, StageState::No);
    Ok(())
}

fn shape_change(label: &str, old: &str, new: &str) -> Result<Finding, String> {
    let source =
        format!("export function price(flag: boolean, n?: number): number {{\n{new}\n}}\n");
    finding_for(label, &source, 2, old, new, &weak_test("price(true, 1)"))
}

#[test]
fn unmodeled_shapes_read_infection_unknown_and_never_a_packet() -> Result<(), String> {
    for (label, old, new, shape) in [
        (
            "literal-return",
            "  return 5;",
            "  return 6;",
            "literal_return",
        ),
        (
            "fallback",
            "  return n ?? 10;",
            "  return n ?? 20;",
            "fallback_literal",
        ),
        ("noop", "  return n;", "  return n + 0;", "arithmetic_noop"),
        (
            "respell",
            "  return n === 5;",
            "  return n === 5.0;",
            "literal_respell",
        ),
        (
            "floor-factor",
            "  return Math.floor(n * 0.9);",
            "  return Math.floor(n * 0.8);",
            "floor_multiplier",
        ),
    ] {
        let finding = shape_change(label, old, new)?;
        assert_eq!(finding.class, ExposureClass::InfectionUnknown, "{label}");
        assert_eq!(finding.ripr.infect.state, StageState::Unknown, "{label}");
        assert!(
            has_evidence(
                &finding,
                &format!("typescript_infection: unknown ({shape})")
            ),
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding
                .stop_reasons
                .contains(&StopReason::InfectionEvidenceUnknown),
            "{label}"
        );
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}"
        );
        assert!(
            finding.related_tests.iter().all(|row| row.miss.is_none()),
            "{label}"
        );
        assert!(
            !has_evidence(&finding, "actionability_category: complete_repair_packet"),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn rounded_multiplier_edits_keep_exact_checks_and_ordinary_packets() -> Result<(), String> {
    let check = |label, old: &str, new: &str, test: &str| {
        let source = format!("export function price(amount: number) {{\n{new}\n}}\n");
        finding_for(label, &source, 2, old, new, test)
    };
    let old = "  return Math.floor(amount * 0.9);";
    let new = "  return Math.floor(amount * 0.8);";
    let weak = weak_test("price(20)");
    let uncertain = check("floor-weak", old, new, &weak)?;
    assert_eq!(uncertain.class, ExposureClass::InfectionUnknown);
    assert!(uncertain.ripr.infect.summary.contains("Math.floor"));

    let exact = weak.replace("toBeGreaterThan(0)", "toBe(18)");
    let observed = check("floor-exact", old, new, &exact)?;
    assert_eq!(observed.class, ExposureClass::Exposed);

    let ordinary = check(
        "ordinary-subtraction",
        "  return amount - 10;",
        "  return amount - 20;",
        &weak_test("price(30)"),
    )?;
    assert_eq!(ordinary.class, ExposureClass::WeaklyExposed);
    assert!(!ordinary.activation.missing_discriminators.is_empty());
    Ok(())
}

#[test]
fn an_exact_floor_assertion_needs_a_distinguishing_input() -> Result<(), String> {
    let old = "  return Math.floor(amount * 0.9);";
    let new = "  return Math.floor(amount * 0.8);";
    let source = format!("export function price(amount: number) {{\n{new}\n}}\n");
    let exact = weak_test("price(2)").replace("toBeGreaterThan(0)", "toBe(1)");
    let same = finding_for("floor-pinned-same", &source, 2, old, new, &exact)?;
    assert_eq!(same.class, ExposureClass::InfectionUnknown);
    assert!(same.activation.missing_discriminators.is_empty());
    let reverse = finding_for(
        "floor-reverse",
        &source.replace(new, old),
        2,
        new,
        old,
        &exact,
    )?;
    assert_eq!(reverse.class, ExposureClass::InfectionUnknown);

    let mixed = exact.replace("toBe(1);", "toBe(1); expect(price(20)).toBe(18);");
    let separated = finding_for("floor-split", &source, 2, old, new, &mixed)?;
    assert_eq!(separated.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn close_floor_factors_can_separate_at_the_safe_integer_limit() -> Result<(), String> {
    let old = "  return Math.floor(amount * 0.9);";
    let new = "  return Math.floor(amount * 0.9000000000000001);";
    let source = format!("export function price(amount: number) {{\n{new}\n}}\n");
    let exact = weak_test("price(2)").replace("toBeGreaterThan(0)", "toBe(1)");
    let same = finding_for("floor-close", &source, 2, old, new, &exact)?;
    assert_eq!(same.class, ExposureClass::InfectionUnknown);
    assert!(same.activation.missing_discriminators.is_empty());

    let far = weak_test("price(9007199254740991)")
        .replace("toBeGreaterThan(0)", "toBe(8106479329266892)");
    let distinct = finding_for("floor-close-limit", &source, 2, old, new, &far)?;
    assert_eq!(distinct.class, ExposureClass::Exposed);

    // These products agree even at MAX_SAFE_INTEGER, but differ at 2^52.
    let old = "  return Math.floor(amount * 0.3);";
    let new = "  return Math.floor(amount * 0.30000000000000004);";
    let source = format!("export function price(amount: number) {{\n{new}\n}}\n");
    let at_two = weak_test("price(2)").replace("toBeGreaterThan(0)", "toBe(0)");
    let same = finding_for("floor-close-third", &source, 2, old, new, &at_two)?;
    assert_eq!(same.class, ExposureClass::InfectionUnknown);
    let power = weak_test("price(4503599627370496)")
        .replace("toBeGreaterThan(0)", "toBe(1351079888211148)");
    let distinct = finding_for("floor-close-power", &source, 2, old, new, &power)?;
    assert_eq!(distinct.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn floor_probes_require_an_isolated_unshadowed_call() -> Result<(), String> {
    let old = "  return Math.floor(amount * 0.9);";
    let new = "  return Math.floor(amount * 0.8);";
    let exact = weak_test("price(2)").replace("toBeGreaterThan(0)", "toBe(1.8)");
    let source = format!("export function price(amount: number) {{\n{new}\n}}\n");
    for (label, prefix) in [
        ("local", "const Math = { floor: (x: number) => x };"),
        ("escaped", r"const M\u0061th = { floor: (x: number) => x };"),
        ("mutated", "globalThis.Math.floor = (x: number) => x;"),
    ] {
        let module = format!("{prefix}\n{source}");
        let kept = finding_for(label, &module, 3, old, new, &exact)?;
        assert_eq!(kept.class, ExposureClass::Exposed, "{label}");
    }
    let modified = exact.replace("test(", "Math.floor = x => x;\ntest(");
    let kept = finding_for("floor-test-write", &source, 2, old, new, &modified)?;
    assert_eq!(kept.class, ExposureClass::Exposed);
    let changed = source.replace(") {", ") { amount *= 10;");
    let test = exact.replace("toBe(1.8)", "toBe(18)");
    let kept = finding_for("floor-write", &changed, 2, old, new, &test)?;
    assert_eq!(kept.class, ExposureClass::Exposed);

    // A second export rules out the extra probe. The ordinary grid can
    // still separate the two expressions at 6, a neighbour of the call.
    let extra = format!("export const extra = 1;\n{source}");
    let test = exact
        .replace("price(2)", "price(5)")
        .replace("toBe(1.8)", "toBe(4)");
    let same = finding_for("floor-nearby", &extra, 3, old, new, &test)?;
    assert_eq!(same.class, ExposureClass::InfectionUnknown);
    Ok(())
}

fn literal_arm(label: &str, call: &str) -> Result<Finding, String> {
    let source = "export function price(qty: number, coupon?: string): number {\n  if (coupon === 'HALF') {\n    return 7;\n  }\n  return qty;\n}\n";
    finding_for(
        label,
        source,
        3,
        "    return 6;",
        "    return 7;",
        &weak_test(call),
    )
}

fn switch_return(label: &str, test: &str) -> Result<Finding, String> {
    let source = "export function price(kind: string): number {\n  switch (kind) {\n    case 'gold':\n      return 10;\n    case 'silver':\n      return 7;\n    default:\n      return 0;\n  }\n}\n";
    finding_for(label, source, 6, "      return 5;", "      return 7;", test)
}

#[test]
fn selected_switch_literal_return_has_weak_oracle_gap() -> Result<(), String> {
    let test = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(result).toBeLessThan(100); });\n";
    let finding = switch_return("switch-selected", test)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn switch_literal_return_controls() -> Result<(), String> {
    let exact = switch_return(
        "switch-exact",
        "import { price } from '../src/price';\ntest('price', () => { expect(price('silver')).toBe(7); });\n",
    )?;
    assert_eq!(exact.class, ExposureClass::Exposed);
    let other = switch_return("switch-other", &weak_test("price('gold')"))?;
    assert_ne!(other.class, ExposureClass::Exposed);
    let unknown = switch_return("switch-unknown", &weak_test("price(pick())"))?;
    assert_eq!(unknown.class, ExposureClass::InfectionUnknown);
    let unrelated = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(0).toBeLessThan(100); });\n";
    let finding = switch_return("switch-unrelated", unrelated)?;
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    let discriminating = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(result).toBeLessThan(6); });\n";
    let finding = switch_return("switch-discriminating", discriminating)?;
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    let failing = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(result).toBeLessThan(1); });\n";
    let finding = switch_return("switch-failing", failing)?;
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    let shadowed = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const expect = price('silver'); expect(expect).toBeLessThan(100); });\n";
    let finding = switch_return("switch-shadowed-expect", shadowed)?;
    assert_ne!(finding.class, ExposureClass::WeaklyExposed);
    let source = "export function price(kind: string): number {\n  switch (kind) {\n    case 'silver':\n      return 9007199254740993;\n  }\n}\n";
    let test = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(result).toBeLessThan(100); });\n";
    let unsafe_number = finding_for(
        "switch-unsafe-number",
        source,
        4,
        "      return 9007199254740992;",
        "      return 9007199254740993;",
        test,
    )?;
    assert_eq!(unsafe_number.class, ExposureClass::InfectionUnknown);
    Ok(())
}

/// #18074: the witness reads the owner inside a real module, not only a file
/// that is exactly the owner. `before` and `after` surround the switch owner.
fn switch_return_in_module(label: &str, before: &str, after: &str) -> Result<Finding, String> {
    let owner = "export function price(kind: string): number {\n  switch (kind) {\n    case 'gold':\n      return 10;\n    case 'silver':\n      return 7;\n    default:\n      return 0;\n  }\n}\n";
    let source = format!("{before}{owner}{after}");
    let line = 6 + before.matches('\n').count();
    let test = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(result).toBeLessThan(100); });\n";
    finding_for(
        label,
        &source,
        line,
        "      return 5;",
        "      return 7;",
        test,
    )
}

#[test]
fn switch_return_witness_reads_the_owner_among_inert_siblings() -> Result<(), String> {
    for (label, before, after) in [
        ("switch-leading-comment", "// Prices per tier.\n", ""),
        (
            "switch-trailing-function",
            "",
            "function h() { return 7; }\n",
        ),
        (
            "switch-imports-and-types",
            "import { clamp } from './clamp';\nexport type Tier = 'gold' | 'silver';\n/** Tier price. */\n",
            "export const RATE = 3;\nexport function scaled(n: number): number { return clamp(n * RATE); }\nexport interface Quote { tier: Tier }\nclass Book {}\n",
        ),
    ] {
        let finding = switch_return_in_module(label, before, after)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

#[test]
fn switch_return_witness_refuses_siblings_that_can_touch_the_owner() -> Result<(), String> {
    for (label, before, after) in [
        (
            "switch-sibling-names-owner",
            "",
            "export function reset() { price = () => 0; }\n",
        ),
        ("switch-sibling-statement", "", "console.log('loaded');\n"),
        (
            "switch-sibling-eval",
            "",
            "export function run(code: string) { return eval(code); }\n",
        ),
        (
            "switch-sibling-reexport",
            "",
            "export { clamp } from './clamp';\n",
        ),
        ("switch-sibling-default", "", "export default 1;\n"),
        (
            "switch-overload-signature",
            "export function price(kind: 'gold'): number;\n",
            "",
        ),
    ] {
        let finding = switch_return_in_module(label, before, after)?;
        assert_eq!(finding.class, ExposureClass::InfectionUnknown, "{label}");
    }
    Ok(())
}

#[test]
fn switch_return_direct_selector_controls() -> Result<(), String> {
    let test_for = |argument: &str| {
        format!(
            "import {{ test, expect }} from 'vitest';\nimport {{ price }} from '../src/price';\ntest('price', () => {{ const result = price({argument}); expect(result).toBeLessThan(100); }});\n"
        )
    };
    let other = switch_return("switch-direct-other", &test_for("'gold'"))?;
    assert_ne!(other.class, ExposureClass::WeaklyExposed);
    assert_ne!(other.class, ExposureClass::Exposed);
    let computed = switch_return("switch-direct-computed", &test_for("pick()"))?;
    assert_eq!(computed.class, ExposureClass::InfectionUnknown);
    let escaped_match = switch_return("switch-escaped-match", &test_for("'\\x73ilver'"))?;
    assert_eq!(escaped_match.class, ExposureClass::WeaklyExposed);
    let escaped_other = switch_return("switch-escaped-other", &test_for("'\\x67old'"))?;
    assert_eq!(escaped_other.class, ExposureClass::InfectionUnknown);
    Ok(())
}

#[test]
fn switch_return_with_another_changed_line_stays_unknown() -> Result<(), String> {
    let root = ts_unique_tempdir("switch-changed-flow")?;
    let source = "export function price(kind: string): number {\n  switch (kind) {\n    case 'gold':\n      return 10;\n    case 'silver':\n      return 7;\n    default:\n      return 0;\n  }\n}\n";
    let test = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(result).toBeLessThan(100); });\n";
    ts_write_file(&root.join("src/price.ts"), source)?;
    ts_write_file(&root.join("tests/price.test.ts"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/price.ts"),
        added_lines: vec![
            crate::analysis::diff::ChangedLine {
                line: 5,
                new_side_line: 5,
                text: "    case 'silver':".into(),
            },
            crate::analysis::diff::ChangedLine {
                line: 6,
                new_side_line: 6,
                text: "      return 7;".into(),
            },
        ],
        removed_lines: vec![
            crate::analysis::diff::ChangedLine {
                line: 5,
                new_side_line: 5,
                text: "    case 'bronze':".into(),
            },
            crate::analysis::diff::ChangedLine {
                line: 6,
                new_side_line: 5,
                text: "      return 5;".into(),
            },
        ],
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
        .find(|f| f.probe.location.line == 6)
        .ok_or("missing return finding")?;
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    Ok(())
}

#[test]
fn switch_return_with_a_competing_test_stays_unknown() -> Result<(), String> {
    let root = ts_unique_tempdir("switch-competing")?;
    let source = "export function price(kind: string): number {\n  switch (kind) {\n    case 'gold':\n      return 10;\n    case 'silver':\n      return 7;\n    default:\n      return 0;\n  }\n}\n";
    let test = "import { test, expect } from 'vitest';\nimport { price } from '../src/price';\ntest('price', () => { const result = price('silver'); expect(result).toBeLessThan(100); });\n";
    ts_write_file(&root.join("src/price.ts"), source)?;
    ts_write_file(&root.join("tests/price.test.ts"), test)?;
    ts_write_file(
        &root.join("tests/other.test.ts"),
        &weak_test("price('gold')"),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/price.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 6,
            new_side_line: 6,
            text: "      return 7;".into(),
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 6,
            new_side_line: 6,
            text: "      return 5;".into(),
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
        .find(|f| f.probe.location.line == 6)
        .ok_or("missing return finding")?;
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    Ok(())
}

fn guard_decided_change(
    label: &str,
    guard: &str,
    old: &str,
    new: &str,
    test: &str,
) -> Result<Finding, String> {
    let source =
        format!("export function label(hash?: string): string {{\n{guard}  return {new};\n}}\n");
    finding_for(
        label,
        &source,
        5,
        &format!("  return {old};"),
        &format!("  return {new};"),
        test,
    )
}

#[test]
fn a_condition_an_earlier_guard_decides_reads_not_exposed() -> Result<(), String> {
    // #18937 (ufo `withFragment`): past `!hash || hash === "#"` the
    // `hash === ""` arm can never run, so an exact oracle on the live arm
    // does not discriminate an edit to the condition or its dead arm.
    let test = "import { label } from \"../src/price\";\ntest(\"label\", () => {\n  expect(label(\"abc\")).toBe(\"#abc\");\n});\n";
    let guard = "  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n";
    for (label, old, new) in [
        (
            "guard-decided-dead-arm",
            "hash === \"\" ? \"\" : \"#\" + hash",
            "hash === \"\" ? \"Stryker was here!\" : \"#\" + hash",
        ),
        (
            "guard-decided-condition-false",
            "hash === \"\" ? \"\" : \"#\" + hash",
            "false ? \"\" : \"#\" + hash",
        ),
    ] {
        let finding = guard_decided_change(label, guard, old, new, test)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
        assert_eq!(finding.class, ExposureClass::InfectionUnknown, "{label}");
        assert!(
            has_evidence(
                &finding,
                "typescript_infection: unknown (guard_decided_condition)"
            ),
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding.ripr.infect.summary.contains("guard"),
            "{label}: {}",
            finding.ripr.infect.summary
        );
    }
    // Control: `if (!hash) return;` does not decide `hash === "#"`, so an
    // exact test that passes "#" keeps the exposed reading.
    let control_test = "import { label } from \"../src/price\";\ntest(\"label\", () => {\n  expect(label(\"#\")).toBe(\"tag\");\n});\n";
    let control = guard_decided_change(
        "guard-undecided-control",
        "  if (!hash) {\n    return \"none\";\n  }\n",
        "hash === \"#\" ? \"other\" : \"#\" + hash",
        "hash === \"#\" ? \"tag\" : \"#\" + hash",
        control_test,
    )?;
    assert_eq!(
        control.class,
        ExposureClass::Exposed,
        "control: {:?}",
        control.evidence
    );
    // Control: an edit to the live arm past the full guard stays exposed.
    let live = guard_decided_change(
        "guard-decided-live-arm",
        guard,
        "hash === \"\" ? \"\" : \"#\" + hash",
        "hash === \"\" ? \"\" : \"!\" + hash",
        test,
    )?;
    assert_eq!(
        live.class,
        ExposureClass::Exposed,
        "live: {:?}",
        live.evidence
    );
    // Regression (#20073 review): a flipped condition takes the other arm
    // past the guard, so it must not read guard-decided infection_unknown.
    let flipped = guard_decided_change(
        "guard-flipped-condition",
        guard,
        "hash === \"\" ? \"\" : \"#\" + hash",
        "hash !== \"\" ? \"\" : \"#\" + hash",
        test,
    )?;
    assert_eq!(
        flipped.class,
        ExposureClass::WeaklyExposed,
        "flipped: {:?}",
        flipped.evidence
    );
    assert!(
        !has_evidence(
            &flipped,
            "typescript_infection: unknown (guard_decided_condition)"
        ),
        "flipped: {:?}",
        flipped.evidence
    );
    // Regression: a reachable literal replacement is not decided past the
    // guard; it must not read guard-decided infection_unknown.
    let reachable = guard_decided_change(
        "guard-reachable-literal",
        guard,
        "hash === \"\" ? \"\" : \"#\" + hash",
        "hash === \"Stryker was here!\" ? \"\" : \"#\" + hash",
        test,
    )?;
    assert_eq!(
        reachable.class,
        ExposureClass::WeaklyExposed,
        "reachable: {:?}",
        reachable.evidence
    );
    assert!(
        !has_evidence(
            &reachable,
            "typescript_infection: unknown (guard_decided_condition)"
        ),
        "reachable: {:?}",
        reachable.evidence
    );
    // Regression (#20073 review): `flag == hash` is not bare `hash`, so a
    // `!hash` guard decides nothing about it; the edit must stay revealed
    // (exposed or weakly exposed), never guard-decided infection_unknown.
    let comparison = guard_decided_change(
        "guard-loose-comparison",
        guard,
        "flag == hash ? \"\" : \"#\" + hash",
        "flag == hash ? \"\" : \"Stryker was here!\"",
        test,
    )?;
    assert!(
        matches!(
            comparison.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "comparison: {:?} {:?}",
        comparison.class,
        comparison.evidence
    );
    assert!(
        !has_evidence(
            &comparison,
            "typescript_infection: unknown (guard_decided_condition)"
        ),
        "comparison: {:?}",
        comparison.evidence
    );
    Ok(())
}

#[test]
fn an_unmodeled_shape_in_an_untaken_arm_reads_the_stronger_no_fact() -> Result<(), String> {
    let untaken = literal_arm("infect-literal-untaken", "price(2)")?;
    assert_eq!(untaken.class, ExposureClass::ReachableUnrevealed);
    assert!(has_evidence(
        &untaken,
        "typescript_infection: no (branch_not_entered)"
    ));
    // Discriminating control: an input that enters the arm leaves the shape
    // unknown.
    let entered = literal_arm("infect-literal-entered", "price(3, 'HALF')")?;
    assert_eq!(entered.class, ExposureClass::InfectionUnknown);
    assert!(has_evidence(
        &entered,
        "typescript_infection: unknown (literal_return)"
    ));
    Ok(())
}

#[test]
fn a_dropped_semicolon_before_a_comment_is_never_a_neutral_comment_edit() -> Result<(), String> {
    // Production path: `return f // note` followed by `(1);` returns `f(1)`.
    let source = "export function price(n: number): number {\n  const f = (x: number) => x + n;\n  return f // note\n  (1);\n}\n";
    let finding = finding_for(
        "infect-asi",
        source,
        3,
        "  return f;",
        "  return f // note",
        &weak_test("price(2)"),
    )?;
    assert!(
        !has_evidence(&finding, "typescript_infection: unknown (comment_only)"),
        "{:?}",
        finding.evidence
    );
    // Control: the same edit with the semicolon kept is a comment-only edit,
    // which emits no probe at all (#10706).
    let kept = finding_for(
        "infect-comment-kept",
        "export function price(n: number): number {\n  const f = (x: number) => x + n;\n  return f; // note\n}\n",
        3,
        "  return f;",
        "  return f; // note",
        &weak_test("price(2)"),
    );
    assert!(kept.is_err(), "{kept:?}");
    Ok(())
}

#[test]
fn a_trailing_comment_or_whitespace_edit_emits_no_probe_but_a_changed_token_keeps_it() {
    let test = weak_test("price(2)");
    let source_with =
        |line: &str| format!("export function price(n: number): number {{\n{line}\n}}\n");
    for (label, new) in [
        ("noop-comment", "  return n; // fallback"),
        ("noop-comment-edit", "  return n; // other"),
        ("noop-space", "  return n;   "),
    ] {
        let found = finding_for(label, &source_with(new), 2, "  return n;", new, &test);
        assert!(found.is_err(), "{label}: {found:?}");
    }
    // Controls through the same production path: a changed token (with or
    // without a comment) still reads as an edit.
    for (label, new) in [
        ("edit-token", "  return n + 1;"),
        ("edit-token-comment", "  return n + 1; // fallback"),
    ] {
        let found = finding_for(label, &source_with(new), 2, "  return n;", new, &test);
        assert!(found.is_ok(), "{label}: {found:?}");
    }
}

#[test]
fn a_paired_old_line_inside_a_template_keeps_its_probe_when_the_new_line_is_code()
-> Result<(), String> {
    // The real diff pairing sends new line 3 (`return 7;` plus trailing
    // spaces) to old line 3 (`return 7;`, template content). Equal trimmed
    // text is not a no-op: the old line was string content.
    let new_source = "export function price(): number {\n  const s = `old`;\n  return 7;   \n  // formerly the rest of a template\n}\n";
    let patch = "--- a/src/price.ts\n+++ b/src/price.ts\n@@ -1,5 +1,5 @@\n export function price(): number {\n-  const s = `old\n-  return 7;\n-`; return 0;\n+  const s = `old`;\n+  return 7;   \n+  // formerly the rest of a template\n }\n";
    let changed = crate::analysis::diff::parse_unified_diff(patch);
    let file = changed.first().ok_or("no changed file")?;
    let pairs = file.aligned_counterparts();
    assert_eq!(
        pairs.get(&3).map(|removed| removed.text.as_str()),
        Some("  return 7;"),
        "new line 3 must pair with old `  return 7;`"
    );
    let root = ts_unique_tempdir("infect-old-template")?;
    ts_write_file(&root.join("src/price.ts"), new_source)?;
    ts_write_file(&root.join("tests/price.test.ts"), &weak_test("price()"))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &changed,
    );
    let _ = std::fs::remove_dir_all(&root);
    let findings = result?.findings;
    assert!(
        findings.iter().any(|f| f.probe.location.line == 3),
        "line 3 must stay reported: {:?}",
        findings
            .iter()
            .map(|f| f.probe.location.line)
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn old_template_content_is_found_through_a_two_hunk_diff() -> Result<(), String> {
    // Hunk one edits line 1; hunk two (far below) is the template counterexample.
    let pad: String = (1..=9).map(|n| format!("const pad{n} = {n};\n")).collect();
    let new_source = format!(
        "// v2\n{pad}export function price(): number {{\n  const s = `old`;\n  return 7;   \n  // rest\n}}\n"
    );
    let ctx_top: String = (1..=3).map(|n| format!(" const pad{n} = {n};\n")).collect();
    let ctx_mid: String = (7..=9).map(|n| format!(" const pad{n} = {n};\n")).collect();
    let patch = format!(
        "--- a/src/price.ts\n+++ b/src/price.ts\n@@ -1,4 +1,4 @@\n-// v1\n+// v2\n{ctx_top}@@ -8,9 +8,9 @@\n{ctx_mid} export function price(): number {{\n-  const s = `old\n-  return 7;\n-`; return 0;\n+  const s = `old`;\n+  return 7;   \n+  // rest\n }}\n"
    );
    let changed = crate::analysis::diff::parse_unified_diff(&patch);
    let file = changed.first().ok_or("no changed file")?;
    assert_eq!(
        file.aligned_counterparts()
            .get(&13)
            .map(|removed| removed.text.as_str()),
        Some("  return 7;")
    );
    let root = ts_unique_tempdir("infect-old-template-2")?;
    ts_write_file(&root.join("src/price.ts"), &new_source)?;
    ts_write_file(&root.join("tests/price.test.ts"), &weak_test("price()"))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &changed,
    );
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        result?.findings.iter().any(|f| f.probe.location.line == 13),
        "line 13 must stay reported"
    );
    Ok(())
}

#[test]
fn an_inline_throw_message_requires_a_call_entering_the_same_guard() -> Result<(), String> {
    let old = "  if (b === 0) throw new Error(\"zero\");";
    let new = "  if (b === 0) throw new Error(\"nope\");";
    let classify = |label, before: &str, after: &str, assertion: &str| {
        let source = format!(
            "export function price(a: number, b: number): number {{\n{after}\n  return a / b;\n}}\n"
        );
        let test = format!(
            "import {{ price }} from '../src/price';\ntest('price', () => {{\n  {assertion}\n}});\n"
        );
        finding_for(label, &source, 2, before, after, &test)
    };
    let nonzero = "expect(price(0, 2)).toBe(0); expect(price(8, -2)).toBe(-4);";
    let missed = classify("inline-throw-missed", old, new, nonzero)?;
    assert_eq!(
        missed.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        missed.missing
    );
    assert_eq!(missed.ripr.infect.state, StageState::No);
    assert!(missed.ripr.infect.summary.contains("b === 0"));
    assert!(missed.activation.missing_discriminators.is_empty());
    assert!(
        missed
            .missing
            .iter()
            .any(|note| note.contains("changed throw"))
    );
    assert!(
        !missed
            .missing
            .iter()
            .any(|note| note.contains("line never runs"))
    );

    for (label, assertion) in [
        ("entered", "expect(() => price(1, 0)).toThrow('nope');"),
        (
            "mixed",
            "expect(price(8, 2)).toBe(4); expect(() => price(1, 0)).toThrow();",
        ),
        (
            "unknown",
            "const b = Number(0); expect(price(8, b)).toBe(4);",
        ),
        ("spread", "expect(price(...[8, 0])).toBe(4);"),
    ] {
        let finding = classify(label, old, new, assertion)?;
        assert_ne!(finding.ripr.infect.state, StageState::No, "{label}");
    }
    for (label, before, after) in [
        ("guard-only", old.replace("===", "!=="), old.to_string()),
        ("both", old.replace("===", "!=="), new.to_string()),
        (
            "also-return",
            format!("{old} return 0;"),
            format!("{new} return 2;"),
        ),
        ("rebind", format!("  b = 0;{old}"), format!("  b = 0;{new}")),
    ] {
        let finding = classify(label, &before, &after, nonzero)?;
        assert_ne!(finding.ripr.infect.state, StageState::No, "{label}");
    }
    Ok(())
}
