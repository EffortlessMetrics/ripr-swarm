//! #11034. A boundary input alone cannot establish that a changed boolean
//! travels from a comparison to the assertion.

use super::*;

const SOURCE: &str = "export function price(qty: number): boolean {\n  return qty > 10;\n}\n";
const OLD: &str = "  return qty >= 10;";
const TEST: &str = "import { expect, it } from 'vitest';\nimport { price } from '../src/owner';\nit('checks', () => {\n  expect(price(10)).toBe(true);\n});\n";

fn finding_for(label: &str, source: &str, removed: &str, test: &str) -> Result<Finding, String> {
    finding_with_sibling(label, source, removed, test, None)
}

pub(super) fn finding_with_sibling(
    label: &str,
    source: &str,
    removed: &str,
    test: &str,
    sibling: Option<(&str, &str)>,
) -> Result<Finding, String> {
    finding_in_owner_file(label, "src/owner.ts", source, removed, test, sibling)
}

fn finding_in_owner_file(
    label: &str,
    owner_file: &str,
    source: &str,
    removed: &str,
    test: &str,
    sibling: Option<(&str, &str)>,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    if let Some((path, contents)) = sibling {
        ts_write_file(&root.join(path), contents)?;
    }
    ts_write_file(&root.join(owner_file), source)?;
    ts_write_file(&root.join("tests/owner.test.ts"), test)?;
    let added = source
        .lines()
        .nth(1)
        .ok_or_else(|| "fixture line absent".to_string())?
        .to_string();
    let changed = ChangedFile {
        path: PathBuf::from(owner_file),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: added,
            new_side_line: 2,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: removed.to_string(),
            new_side_line: 2,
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
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn direct_comparison_pins_both_results_to_the_asserted_call() -> Result<(), String> {
    for (label, test) in [
        ("before", TEST.to_string()),
        (
            "after",
            TEST.replace("true", "false")
                .replace("it(", "test(")
                .replace(" it }", " test }"),
        ),
    ] {
        let finding = finding_for(label, SOURCE, OLD, &test)?;
        assert_eq!(finding.class, ExposureClass::Exposed);
        assert_eq!(
            finding.ripr.infect.state,
            StageState::Yes,
            "{:?}",
            finding.evidence
        );
        assert_eq!(finding.ripr.propagate.state, StageState::Yes);
        assert_eq!(
            finding.confidence_basis,
            [crate::domain::ConfidenceCap::SyntaxFirstNoTypeResolution]
        );
        assert!(
            finding.ripr.infect.summary.contains("true")
                && finding.ripr.infect.summary.contains("false")
        );
        assert!(
            finding
                .ripr
                .propagate
                .summary
                .contains("tests/owner.test.ts:4")
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|e| e.starts_with("typescript_direct_comparison: ")
                    && e.contains("price(10)")
                    && e.contains("old true, new false"))
        );
        assert!(
            !finding
                .ripr
                .reveal
                .discriminate
                .summary
                .contains("not asked")
        );
    }
    Ok(())
}

/// #19511: a return with no semicolon ends at the line break and still
/// records both stages. A next line that continues the returned expression
/// makes the comparison only part of the result, so it records neither.
#[test]
fn a_semicolon_free_return_is_read_unless_the_next_line_continues_it() -> Result<(), String> {
    let bare = SOURCE.replace("qty > 10;", "qty > 10");
    let finding = finding_for("semicolon-free", &bare, "  return qty >= 10", TEST)?;
    assert_eq!(
        finding.ripr.infect.state,
        StageState::Yes,
        "{:?}",
        finding.evidence
    );
    assert_eq!(finding.ripr.propagate.state, StageState::Yes);
    assert!(
        finding
            .evidence
            .iter()
            .any(|e| e.starts_with("typescript_direct_comparison: ")
                && e.contains("old true, new false"))
    );
    let continued = SOURCE.replace("qty > 10;", "qty > 10\n    || qty < 0;");
    let finding = finding_for(
        "semicolon-free-continued",
        &continued,
        "  return qty >= 10",
        TEST,
    )?;
    assert_ne!(
        finding.ripr.infect.state,
        StageState::Yes,
        "{:?}",
        finding.evidence
    );
    assert_ne!(finding.ripr.propagate.state, StageState::Yes);
    Ok(())
}

#[test]
fn unrelated_inputs_and_unsupported_observations_cannot_supply_a_witness() -> Result<(), String> {
    for (label, subject) in [
        ("same-result", "expect(price(11)).toBe(true)"),
        ("split", "price(10); expect(price(11)).toBe(true)"),
        ("unused", "expect(price(10) || true).toBe(true)"),
        ("identity", "expect(price(10)).toBe(price(10))"),
        ("wrong-type", "expect(price(10)).toBe('true')"),
        ("wrong-number", "expect(price(10)).toBe(1)"),
        ("different-input", "expect(price(10 + 1)).toBe(true)"),
        ("wrapper", "expect(Boolean(price(10))).toBe(true)"),
        ("optional", "expect(price?.(10)).toBe(true)"),
        ("opaque", "setup(); expect(price(10)).toBe(true)"),
        ("negated", "expect(price(10)).not.toBe(true)"),
        ("weak", "expect(price(10)).toBeDefined()"),
        ("shadow", "const price = fake; expect(price(10)).toBe(true)"),
        ("skipped", "if (false) expect(price(10)).toBe(true)"),
    ] {
        let test = TEST.replace("expect(price(10)).toBe(true)", subject);
        let finding = finding_for(label, SOURCE, OLD, &test)?;
        assert_ne!(finding.ripr.infect.state, StageState::Yes, "{label}");
        assert_ne!(finding.ripr.propagate.state, StageState::Yes, "{label}");
    }
    Ok(())
}

#[test]
fn both_modules_and_the_whole_edit_must_match() -> Result<(), String> {
    for (label, source, old, test) in [
        (
            "preceding",
            SOURCE.replace("{\n", "{ setup();\n"),
            OLD,
            TEST.to_string(),
        ),
        (
            "default",
            SOURCE.replace("qty: number", "qty = 10"),
            OLD,
            TEST.to_string(),
        ),
        (
            "async",
            SOURCE.replace("function", "async function"),
            OLD,
            TEST.to_string(),
        ),
        (
            "rest",
            SOURCE.replace("qty: number", "...qty: number[]"),
            OLD,
            TEST.to_string(),
        ),
        (
            "generator",
            SOURCE.replace("function", "function*"),
            OLD,
            TEST.to_string(),
        ),
        (
            "different-param",
            SOURCE.to_string(),
            "  return other >= 10;",
            TEST.to_string(),
        ),
        (
            "other-owner",
            SOURCE.to_string(),
            OLD,
            TEST.replace("../src/owner", "../src/other"),
        ),
        (
            "setup-mock",
            SOURCE.to_string(),
            OLD,
            TEST.replace("it('checks", "vi.mock('../src/owner');\nit('checks"),
        ),
        (
            "alias",
            SOURCE.to_string(),
            OLD,
            TEST.replace("price }", "price as call }")
                .replace("price(", "call("),
        ),
        (
            "type-only",
            SOURCE.to_string(),
            OLD,
            TEST.replace("import { price", "import type { price"),
        ),
        (
            "unsafe",
            SOURCE.to_string(),
            "  return qty < 9007199254740992;",
            TEST.to_string(),
        ),
        (
            "partial",
            SOURCE.to_string(),
            "  return qty >= 10 || !qty;",
            TEST.to_string(),
        ),
    ] {
        let finding = finding_for(label, &source, old, &test)?;
        assert_ne!(finding.ripr.infect.state, StageState::Yes, "{label}");
        assert_ne!(finding.ripr.propagate.state, StageState::Yes, "{label}");
    }
    Ok(())
}

#[test]
fn a_sibling_does_not_lend_its_input_or_steal_the_assertion_site() -> Result<(), String> {
    let sibling = TEST
        .replace("checks", "other")
        .replace("price(10)", "price(11)");
    let positive = finding_with_sibling(
        "sibling",
        SOURCE,
        OLD,
        TEST,
        Some(("tests/another.test.ts", &sibling)),
    )?;
    assert_eq!(positive.ripr.infect.state, StageState::Yes);
    assert!(
        positive
            .ripr
            .propagate
            .summary
            .contains("tests/owner.test.ts:4")
    );
    let unrelated = TEST.replace("expect(price(10))", "price(10); expect(price(11))");
    let negative = finding_with_sibling(
        "sibling-negative",
        SOURCE,
        OLD,
        &unrelated,
        Some(("tests/another.test.ts", &sibling)),
    )?;
    assert_ne!(negative.ripr.infect.state, StageState::Yes);
    assert_ne!(negative.ripr.propagate.state, StageState::Yes);
    Ok(())
}

#[test]
fn a_reverse_edit_preserves_the_direction_of_the_evidence() -> Result<(), String> {
    let finding = finding_for(
        "reverse",
        &SOURCE.replace("> 10", ">= 10"),
        "  return qty > 10;",
        TEST,
    )?;
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("old false, new true"))
    );
    Ok(())
}

#[test]
fn a_same_named_javascript_file_cannot_supply_the_typescript_result() -> Result<(), String> {
    let sibling = ("src/owner.js", "export function price() { return true; }\n");
    for (label, specifier, positive) in [
        ("explicit-sibling", "../src/owner.js", false),
        ("ambiguous-extension", "../src/owner", false),
        ("outside-root", "../../src/owner.ts", false),
        ("explicit-owner", "../src/owner.ts", true),
    ] {
        let test = TEST.replace("../src/owner", specifier);
        let finding = finding_with_sibling(label, SOURCE, OLD, &test, Some(sibling))?;
        assert_eq!(
            finding
                .confidence_basis
                .contains(&crate::domain::ConfidenceCap::PreviewStagesNotModeled),
            !positive,
            "{label}"
        );
        assert_eq!(
            finding.ripr.infect.state == StageState::Yes,
            positive,
            "{label}"
        );
        assert_eq!(
            finding.ripr.propagate.state == StageState::Yes,
            positive,
            "{label}"
        );
    }
    Ok(())
}

/// Devin review of #19348: a runner alias can load a stub for the written
/// relative specifier, so the assertion never receives the changed boolean.
/// Any config that can remap imports withholds the two affirmative stages;
/// the same workspace without the alias keeps them.
#[test]
fn a_runner_alias_that_can_redirect_the_import_withholds_the_witness() -> Result<(), String> {
    let alias = "import { defineConfig } from 'vitest/config';\nexport default defineConfig({\n  resolve: { alias: [{ find: '../src/owner', replacement: '/stubs/owner.ts' }] },\n});\n";
    let plain = "import { defineConfig } from 'vitest/config';\nexport default defineConfig({ test: { globals: false } });\n";
    let redirected = finding_with_sibling(
        "alias-redirect",
        SOURCE,
        OLD,
        TEST,
        Some(("vitest.config.ts", alias)),
    )?;
    assert_ne!(redirected.ripr.infect.state, StageState::Yes);
    assert_ne!(redirected.ripr.propagate.state, StageState::Yes);
    assert!(
        !redirected
            .evidence
            .iter()
            .any(|e| e.starts_with("typescript_direct_comparison: "))
    );
    let control = finding_with_sibling(
        "alias-free-config",
        SOURCE,
        OLD,
        TEST,
        Some(("vitest.config.ts", plain)),
    )?;
    assert_eq!(control.ripr.infect.state, StageState::Yes);
    assert_eq!(control.ripr.propagate.state, StageState::Yes);
    Ok(())
}

/// #19511: a dotted module name keeps its last dot component. The owner in
/// `price.rules.ts` is reached through `../src/price.rules`, and a same-stem
/// `price.rules.js` beside it makes the specifier ambiguous again.
#[test]
fn a_dotted_module_name_is_the_owner_file_unless_a_same_stem_sibling_exists() -> Result<(), String>
{
    let test = TEST.replace("../src/owner", "../src/price.rules");
    let witnessed =
        finding_in_owner_file("dotted", "src/price.rules.ts", SOURCE, OLD, &test, None)?;
    assert_eq!(
        witnessed.ripr.infect.state,
        StageState::Yes,
        "{:?}",
        witnessed.evidence
    );
    assert_eq!(witnessed.ripr.propagate.state, StageState::Yes);
    assert!(
        witnessed
            .evidence
            .iter()
            .any(|e| e.starts_with("typescript_direct_comparison: ") && e.contains("price(10)"))
    );
    for (label, sibling) in [
        ("dotted-same-stem-js", "src/price.rules.js"),
        ("dotted-same-stem-dir", "src/price.rules/index.ts"),
    ] {
        let finding = finding_in_owner_file(
            label,
            "src/price.rules.ts",
            SOURCE,
            OLD,
            &test,
            Some((sibling, "export function price() { return true; }\n")),
        )?;
        assert_ne!(finding.ripr.infect.state, StageState::Yes, "{label}");
        assert_ne!(finding.ripr.propagate.state, StageState::Yes, "{label}");
    }
    // A sibling that only shares the stem before the last dot is another
    // module: `price.js` cannot answer for `../src/price.rules`.
    let unrelated = finding_in_owner_file(
        "dotted-shorter-sibling",
        "src/price.rules.ts",
        SOURCE,
        OLD,
        &test,
        Some(("src/price.js", "export function price() { return true; }\n")),
    )?;
    assert_eq!(unrelated.ripr.infect.state, StageState::Yes);
    assert_eq!(unrelated.ripr.propagate.state, StageState::Yes);
    Ok(())
}
