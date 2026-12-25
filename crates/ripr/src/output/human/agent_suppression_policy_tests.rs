//! Explicit `--suppression-policy` disclosure for `check --format agent` (#13185).

use super::{finding, output, rendered, weak_gap};
use crate::app::{CheckDiffProvenance, CheckOutput};
use crate::config::RiprConfig;
use crate::domain::ExposureClass;
use crate::output::human::agent::{MAX_POLICY_WARNING_LINES, MAX_SUPPRESSED_PREVIEW_LINES, render};
use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};

fn with_suppression(
    mut report: CheckOutput,
    policy_path: &str,
    suppressed: Vec<SuppressedCheckFinding>,
    warnings: Vec<String>,
) -> CheckOutput {
    report.suppression = Some(CheckSuppressionOutcome {
        policy_path: policy_path.to_string(),
        suppressed,
        warnings,
    });
    report
}

#[test]
fn no_explicit_policy_leaves_bytes_unchanged() {
    let text = rendered(&output(vec![
        weak_gap("probe:a", 2),
        weak_gap("probe:b", 3),
    ]));
    assert!(!text.contains("\npolicy="), "{text}");
    assert!(!text.contains("policy_warning="), "{text}");
}

#[test]
fn empty_policy_match_still_discloses_policy_presence() {
    let report = with_suppression(
        output(vec![weak_gap("probe:a", 2)]),
        "policy/empty.toml",
        vec![],
        vec![],
    );
    let text = rendered(&report);
    assert!(
        text.contains("\npolicy=policy/empty.toml|original=1|considered=1|suppressed=0\n"),
        "{text}"
    );
    assert!(text.contains("\nweakly_exposed|"), "{text}");
}

#[test]
fn mixed_suppression_keeps_unsuppressed_gap_and_discloses_policy() {
    let open = weak_gap("probe:open", 2);
    let hidden = weak_gap("probe:hidden", 4);
    let hidden_id = hidden.id.clone();
    let report = with_suppression(
        output(vec![open, hidden]),
        "policy/mixed.toml",
        vec![SuppressedCheckFinding {
            finding_id: hidden_id,
            selector: "probe:hidden".to_string(),
        }],
        vec![],
    );
    let text = rendered(&report);
    assert!(
        text.contains("\npolicy=policy/mixed.toml|original=2|considered=1|suppressed=1\n"),
        "{text}"
    );
    assert!(
        text.contains("\nsuppressed=probe:hidden|selector=probe:hidden\n"),
        "{text}"
    );
    assert!(text.contains("\nweakly_exposed|"), "{text}");
    assert!(!text.contains("\nweakly_exposed|src/lib.rs:4|"), "{text}");
    assert!(!text.contains("\ndone="), "{text}");
}

#[test]
fn all_suppressed_is_a_policy_stop_not_done_or_clean() {
    let gap = weak_gap("probe:only", 2);
    let id = gap.id.clone();
    let report = with_suppression(
        output(vec![gap]),
        "policy/all.toml",
        vec![SuppressedCheckFinding {
            finding_id: id,
            selector: "probe:only".to_string(),
        }],
        vec![],
    );
    let text = rendered(&report);
    assert!(
        text.contains("\npolicy=policy/all.toml|original=1|considered=0|suppressed=1\n"),
        "{text}"
    );
    assert!(
        text.contains("\nstop=all findings are suppressed by policy\n"),
        "{text}"
    );
    assert!(!text.contains("\ndone="), "{text}");
    assert!(!text.contains("|probe:only|"), "{text}");
}

#[test]
fn policy_warnings_are_bounded_with_exact_omitted_count() {
    let warnings: Vec<String> = (0..MAX_POLICY_WARNING_LINES + 2)
        .map(|index| format!("warning {index}"))
        .collect();
    let report = with_suppression(
        output(vec![weak_gap("probe:a", 2)]),
        "policy/warnings.toml",
        vec![],
        warnings,
    );
    let text = rendered(&report);
    for index in 0..MAX_POLICY_WARNING_LINES {
        assert!(
            text.contains(&format!("policy_warning=warning {index}")),
            "{text}"
        );
    }
    assert!(
        !text.contains(&format!(
            "policy_warning=warning {MAX_POLICY_WARNING_LINES}\n"
        )),
        "{text}"
    );
    assert!(
        text.contains("\n+2 more policy warnings; `--format json` lists all\n"),
        "{text}"
    );
}

#[test]
fn suppressed_preview_lines_are_bounded_with_exact_omitted_count() {
    let findings: Vec<_> = (0..MAX_SUPPRESSED_PREVIEW_LINES + 2)
        .map(|index| weak_gap(&format!("probe:s{index}"), index + 1))
        .collect();
    let suppressed: Vec<_> = findings
        .iter()
        .map(|finding| SuppressedCheckFinding {
            finding_id: finding.id.clone(),
            selector: finding.id.clone(),
        })
        .collect();
    let report = with_suppression(output(findings), "policy/many.toml", suppressed, vec![]);
    let text = rendered(&report);
    assert!(
        text.matches("\nsuppressed=").count() == MAX_SUPPRESSED_PREVIEW_LINES,
        "{text}"
    );
    assert!(
        text.contains("\n+2 more suppressed findings; `--format json` lists all\n"),
        "{text}"
    );
    assert!(
        text.contains("\nstop=all findings are suppressed by policy\n"),
        "{text}"
    );
}

#[test]
fn incomplete_analysis_survives_explicit_policy() -> Result<(), String> {
    use super::outcome_output;
    use crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations;
    let gap = weak_gap("probe:partial", 2);
    let id = gap.id.clone();
    let report = with_suppression(
        outcome_output(PartialWithLimitations, vec![gap])?,
        "policy/partial.toml",
        vec![SuppressedCheckFinding {
            finding_id: id,
            selector: "probe:partial".to_string(),
        }],
        vec![],
    );
    let text = render(
        &report,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        text.contains("\nanalysis=incomplete|outcome=partial_with_limitations\n"),
        "{text}"
    );
    assert!(
        text.contains("\npolicy=policy/partial.toml|original=1|considered=0|suppressed=1\n"),
        "{text}"
    );
    assert!(
        text.contains("\nstop=analysis incomplete; retained findings are advisory"),
        "{text}"
    );
    assert!(!text.contains("\ndone="), "{text}");
    Ok(())
}

#[test]
fn exposed_only_run_without_policy_stays_done() {
    let text = rendered(&output(vec![finding(
        "probe:ok",
        ExposureClass::Exposed,
        4,
    )]));
    assert!(
        text.contains("\ndone=no weak or unobserved gap left"),
        "{text}"
    );
    let gap = finding("probe:ok", ExposureClass::Exposed, 4);
    let id = gap.id.clone();
    let suppressed = with_suppression(
        output(vec![gap]),
        "policy/exposed.toml",
        vec![SuppressedCheckFinding {
            finding_id: id,
            selector: "probe:ok".to_string(),
        }],
        vec![],
    );
    let text = rendered(&suppressed);
    assert!(
        text.contains("\nstop=all findings are suppressed by policy\n"),
        "{text}"
    );
}
