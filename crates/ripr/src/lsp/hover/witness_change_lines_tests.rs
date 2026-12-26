#![cfg(not(ripr_lib_test_skip = "lsp"))]
//! #17414 finding 4: the hover's "Missing check details" change lines.
//! TypeScript and Python witnesses carry `after` equal to the changed
//! expression with no `before`, and sometimes a leading tab.

use super::push_diagnostic_witness;
use crate::domain::{DiagnosticConfidence, DiagnosticWitness};

fn witness(
    changed: &str,
    before: Option<&str>,
    before_condition: Option<&str>,
    after: Option<&str>,
) -> DiagnosticWitness {
    DiagnosticWitness {
        kind: "static_discriminator_gap".to_string(),
        probe_family: "predicate".to_string(),
        changed_expression: changed.to_string(),
        before: before.map(str::to_string),
        before_condition: before_condition.map(str::to_string),
        after: after.map(str::to_string),
        expected_sink: None,
        missing_discriminators: Vec::new(),
        fix_site: None,
        suggested_assertion: None,
        explain_command: "ripr explain src/lib.rs:3".to_string(),
        confidence: DiagnosticConfidence {
            value: None,
            basis: "static_only".to_string(),
        },
        limitations: Vec::new(),
    }
}

fn change_lines(witness: &DiagnosticWitness) -> Vec<String> {
    let mut lines = Vec::new();
    push_diagnostic_witness(
        &mut lines,
        witness,
        crate::lsp::diagnostics::FixSiteRole::FixSite,
    );
    lines
        .into_iter()
        .filter(|line| {
            line.starts_with("- changed expression:")
                || line.starts_with("- before:")
                || line.starts_with("- old condition:")
                || line.starts_with("- after:")
        })
        .collect()
}

#[test]
fn after_repeating_the_changed_expression_without_an_old_side_is_not_printed() {
    let lines = change_lines(&witness(
        "\tif abs_bytes <= base:",
        None,
        None,
        Some("\tif abs_bytes <= base:"),
    ));
    assert_eq!(lines, vec!["- changed expression: `if abs_bytes <= base:`"]);
}

#[test]
fn after_is_kept_when_it_differs_from_the_changed_expression() {
    let lines = change_lines(&witness("if sim >= 0.7 {", None, None, Some("sim >= 0.7")));
    assert_eq!(
        lines,
        vec![
            "- changed expression: `if sim >= 0.7 {`",
            "- after: `sim >= 0.7`",
        ]
    );
}

#[test]
fn after_is_kept_next_to_an_old_side_even_when_it_repeats() {
    let lines = change_lines(&witness(
        "value >= limit",
        Some("value > limit"),
        None,
        Some("value >= limit"),
    ));
    assert_eq!(
        lines,
        vec![
            "- changed expression: `value >= limit`",
            "- before: `value > limit`",
            "- after: `value >= limit`",
        ]
    );

    let lines = change_lines(&witness(
        "value >= limit",
        None,
        Some("value > limit"),
        Some("value >= limit"),
    ));
    assert_eq!(
        lines,
        vec![
            "- changed expression: `value >= limit`",
            "- old condition: `value > limit`",
            "- after: `value >= limit`",
        ]
    );
}

#[test]
fn change_lines_trim_source_indentation() {
    let lines = change_lines(&witness(
        "\t  return method.toUpperCase();",
        Some("\t  return method;"),
        None,
        Some("\t  return method.toUpperCase();"),
    ));
    assert_eq!(
        lines,
        vec![
            "- changed expression: `return method.toUpperCase();`",
            "- before: `return method;`",
            "- after: `return method.toUpperCase();`",
        ]
    );
}
