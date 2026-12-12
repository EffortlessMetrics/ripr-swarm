mod gap_command_projection;

use self::gap_command_projection::with_gap_verify_command_spec;
use super::{
    ActionInputs, FirstUsefulActionInput, FirstUsefulActionReport, ParsedSources,
    acknowledged_report, actionable_report, baseline_only_report, gap_record_report,
    missing_assistant_proof_report, no_actionable_report, read_error_report, receipt_report,
    repair_start_report, stale_report, suppressed_report, waived_report,
};

pub(super) fn select_report(
    input: &FirstUsefulActionInput,
    parsed: &ParsedSources,
    inputs: &ActionInputs,
    generated_at: &str,
) -> FirstUsefulActionReport {
    if let Some(report) = stale_report(input, parsed, inputs, generated_at) {
        report
    } else if let Some(report) = read_error_report(input, parsed, inputs, generated_at) {
        report
    } else if let Some(report) = receipt_report(input, parsed, inputs, generated_at) {
        report
    } else if let Some(report) = suppressed_report(input, parsed, inputs, generated_at) {
        independent_python_repair(input, parsed, inputs, generated_at).unwrap_or(report)
    } else if let Some(report) = acknowledged_report(input, parsed, inputs, generated_at) {
        report
    } else if let Some(report) = waived_report(input, parsed, inputs, generated_at) {
        report
    } else if let Some(report) = gap_record_report(input, parsed, inputs, generated_at) {
        with_gap_verify_command_spec(report, parsed)
    } else if let Some(report) = repair_start_report(input, parsed, inputs, generated_at) {
        report
    } else if let Some(report) = missing_assistant_proof_report(input, parsed, inputs, generated_at)
    {
        report
    } else if let Some(report) = actionable_report(input, parsed, inputs, generated_at) {
        report
    } else if let Some(report) = baseline_only_report(input, parsed, inputs, generated_at) {
        report
    } else {
        no_actionable_report(input, parsed, inputs, generated_at)
    }
}

/// A missing TypeScript package invalidates that package's command. Only let
/// a separately validated Python ledger through for the same checkout/range.
fn independent_python_repair(
    input: &FirstUsefulActionInput,
    parsed: &ParsedSources,
    inputs: &ActionInputs,
    generated_at: &str,
) -> Option<FirstUsefulActionReport> {
    use crate::output::review_comments::UNAVAILABLE_TYPESCRIPT_PACKAGE_ROOT;
    use std::path::Path;

    let guidance = parsed.pr_guidance.as_ref()?;
    let ledger = parsed.gap_ledger.as_ref()?;
    let suppressed = guidance["suppressed"].as_array()?;
    if guidance["status"] != "advisory"
        || super::is_stale(guidance)
        || guidance["analysis_scope"]["downstream_consumable"] != true
        || !guidance["comments"].as_array()?.is_empty()
        || !guidance["summary_only"].as_array()?.is_empty()
        || !guidance["warnings"].as_array()?.is_empty()
        || suppressed.is_empty()
        || !suppressed.iter().all(|row| {
            row["reason"] == UNAVAILABLE_TYPESCRIPT_PACKAGE_ROOT
                && row["canonical_gap_id"].as_str().is_some_and(|id| {
                    id.strip_prefix("gap:typescript:")
                        .is_some_and(|tail| !tail.is_empty())
                        && row["gap_id"]
                            .as_str()
                            .and_then(|id| id.strip_prefix("gap:pr:"))
                            == Some(id)
                })
        })
        || super::selected_acknowledged(input, parsed).is_some()
        || super::selected_waived(input, parsed).is_some()
        || super::first_actionable_gap_record(ledger).is_some()
    {
        return None;
    }
    // With no stable Rust candidate this path selects only current_python_gap,
    // which checks both producer stamps, Git identities and the repair target.
    super::mixed_guidance::proves_independent_range(Path::new(&input.root), guidance, ledger)?;
    let report = gap_record_report(input, parsed, inputs, generated_at)?;
    Some(with_gap_verify_command_spec(report, parsed))
}
