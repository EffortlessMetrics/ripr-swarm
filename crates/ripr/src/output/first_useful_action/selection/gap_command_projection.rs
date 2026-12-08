use super::super::{ActionCommandSpecs, FirstUsefulActionReport, ParsedSources, gap_records};
use crate::domain::CommandSpec;
use crate::output::gap_decision_ledger::GapRecord;
use serde_json::Value;

const MAX_WARNING_GAP_ID_CHARS: usize = 128;
const MAX_WARNING_CHARS: usize = 256;

/// Preserve producer-owned typed command authority when first-action selects a
/// gap record.
///
/// The report's display command remains compatibility text for humans. Machine
/// authority is projected only from the selected record's validated
/// `command_specs.verify` collection, and only when exactly one typed route
/// matches the display route already selected by `gap_record_report`.
pub(super) fn with_gap_verify_command_spec(
    mut report: FirstUsefulActionReport,
    parsed: &ParsedSources,
) -> FirstUsefulActionReport {
    let Some(gap_id) = report
        .selected
        .as_ref()
        .and_then(|selected| selected.gap_id.as_deref())
        .map(str::to_string)
    else {
        clear_verify_command_spec(&mut report);
        return report;
    };
    let Some(display) = report.commands.verify.clone() else {
        clear_verify_command_spec(&mut report);
        return report;
    };

    match producer_gap_verify_spec(parsed.gap_ledger.as_ref(), &gap_id, &display) {
        Ok(Some(spec)) => match report.commands.command_specs.as_mut() {
            Some(command_specs) => command_specs.verify = Some(spec),
            None => {
                report.commands.command_specs = Some(ActionCommandSpecs {
                    verify: Some(spec),
                    receipt: None,
                });
            }
        },
        Ok(None) => clear_verify_command_spec(&mut report),
        Err(reason) => {
            clear_verify_command_spec(&mut report);
            let warning = format!(
                "typed gap verification route unavailable for {}: {reason}",
                bounded_gap_id(&gap_id)
            );
            report.warnings.push(bounded_warning(&warning));
        }
    }

    report
}

fn bounded_gap_id(gap_id: &str) -> String {
    let mut bounded: String = gap_id.chars().take(MAX_WARNING_GAP_ID_CHARS).collect();
    if bounded.chars().count() < gap_id.chars().count() {
        bounded.push_str("...");
    }
    bounded
}

fn bounded_warning(warning: &str) -> String {
    let suffix = "...";
    let limit = MAX_WARNING_CHARS.saturating_sub(suffix.chars().count());
    let mut bounded: String = warning.chars().take(limit).collect();
    if bounded.chars().count() < warning.chars().count() {
        bounded.push_str(suffix);
    }
    bounded
}

fn clear_verify_command_spec(report: &mut FirstUsefulActionReport) {
    let receipt = report
        .commands
        .command_specs
        .take()
        .and_then(|specs| specs.receipt);
    report.commands.command_specs = receipt.map(|receipt| ActionCommandSpecs {
        verify: None,
        receipt: Some(receipt),
    });
}

/// Resolve the one producer-owned verify route corresponding to the selected
/// compatibility display command.
///
/// Deserializing the selected record through `GapRecord` reuses the producer
/// boundary's `CommandSpec::validate` and role checks. Legacy string-only
/// records remain readable, but they do not gain synthesized machine authority.
fn producer_gap_verify_spec(
    gap_ledger: Option<&Value>,
    gap_id: &str,
    display: &str,
) -> Result<Option<CommandSpec>, String> {
    let gap_ledger =
        gap_ledger.ok_or_else(|| "selected gap report has no gap ledger input; regenerate the input with the command that wrote it, then rerun".to_string())?;
    let mut matching_records = gap_records(gap_ledger)
        .into_iter()
        .filter(|record| record.get("gap_id").and_then(Value::as_str) == Some(gap_id));
    let record_value = matching_records
        .next()
        .ok_or_else(|| format!("selected gap record {gap_id} is missing from the gap ledger; regenerate the input with the command that wrote it, then rerun"))?;
    if matching_records.next().is_some() {
        return Err(format!(
            "selected gap id {gap_id} is ambiguous in the gap ledger"
        ));
    }

    let record: GapRecord = serde_json::from_value(record_value.clone())
        .map_err(|error| format!("selected gap record {gap_id} is invalid: {error}; regenerate the input with the command that wrote it, then rerun"))?;
    if record.language == "python"
        || record.source_currentness.as_deref() != Some("candidate_current")
    {
        return Ok(None);
    }
    let Some(command_specs) = record.command_specs else {
        return Ok(None);
    };
    if command_specs.verify.is_empty() {
        return Ok(None);
    }

    let mut matching_specs = command_specs
        .verify
        .into_iter()
        .filter(|spec| spec.display.as_str() == display);
    let spec = matching_specs.next().ok_or_else(|| {
        "producer-owned verify specs do not match the selected display route".to_string()
    })?;
    if matching_specs.next().is_some() {
        return Err(
            "multiple producer-owned verify specs match the selected display route".to_string(),
        );
    }

    Ok(Some(spec))
}

#[cfg(test)]
mod tests;
