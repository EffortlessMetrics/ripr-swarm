//! A Python first action is advice about one producer-observed diff. Its
//! persisted route can outlive a checkout, a moving base, or a test edit.
use crate::agent::artifact::resolve_commit_rev;
use crate::domain::EvidenceState;
use crate::output::gap_decision_ledger::{GapRecord, projection_eligible};
use crate::output::gap_source_subject::{self, SourceSubjectCheck};
use serde_json::Value;
use std::path::Path;

pub(crate) fn current_python_gap<'a>(
    ledger: &'a Value,
    root: &Path,
    expected_range: Option<(&str, &str)>,
) -> Option<&'a Value> {
    if ledger["kind"] != "gap_decision_ledger"
        || ledger["schema_version"] != "0.1"
        || !matches!(
            ledger["status"].as_str(),
            Some("advisory" | "advisory_with_warnings")
        )
        || super::is_stale(ledger)
        || ledger["timeout"] == true
        || ledger.pointer("/inputs/source_kind")?.as_str()? != "check_output"
        || !ledger
            .pointer("/analysis_outcome/analysis_complete")?
            .as_bool()?
        || crate::output::gate::discloses_non_consumable_record(ledger)
    {
        return None;
    }
    let records = ledger["records"].as_array()?;
    let candidate = records
        .iter()
        .find(|value| eligible_python_row(value, root))?;
    if records
        .iter()
        .filter(|row| row["gap_id"] == candidate["gap_id"])
        .count()
        != 1
    {
        return None;
    }
    let origin = ledger.get("check_output_provenance")?;
    let ledger_root = Path::new(ledger["root"].as_str()?);
    let check_root = Path::new(ledger["input_root"].as_str()?);
    if !ledger_root.is_absolute()
        || !gap_source_subject::same_root(root, ledger_root)
        || origin["root"] != ledger["input_root"]
        || origin["source_root_raw"] != origin["root"]
        || !check_root.is_absolute()
        || !gap_source_subject::same_root(root, check_root)
        || !matches!(
            origin["head"]["source"].as_str(),
            Some("commit" | "working_tree")
        )
        || origin["head"]["commit"].as_str()? != resolve_commit_rev(root, "HEAD").ok()?
    {
        return None;
    }
    let base = origin["base_commit"].as_str()?;
    if resolve_commit_rev(root, origin["base"].as_str()?).ok()? != base
        || expected_range.is_some_and(|(expected_base, expected_head)| {
            resolve_commit_rev(root, expected_base).ok().as_deref() != Some(base)
                || (expected_head != "HEAD"
                    && resolve_commit_rev(root, expected_head).ok().as_deref()
                        != origin["head"]["commit"].as_str())
        })
    {
        return None;
    }
    let required = gap_source_subject::gap_record_subject_paths(root, candidate);
    // The ledger stamp is derived from the check stamp. A match only on a
    // regenerated ledger cannot rehabilitate stale source or test bytes.
    for stamp in [origin.get("source_subject"), ledger.get("source_subject")] {
        if gap_source_subject::check_source_subject(root, stamp, &required)
            != SourceSubjectCheck::Current
        {
            return None;
        }
    }
    Some(candidate)
}

pub(super) fn eligible_python_row(value: &Value, root: &Path) -> bool {
    let Ok(row) = serde_json::from_value::<GapRecord>(value.clone()) else {
        return false;
    };
    let (Some(anchor), Some(route)) = (&row.anchor, &row.repair_route) else {
        return false;
    };
    row.language == "python"
        && row.language_status == "preview"
        && row.scope == "pr_local"
        && row.gap_state == EvidenceState::Actionable.as_str()
        && row.repairability == "repairable"
        && matches!(row.policy_state.as_str(), "new" | "reintroduced")
        && row.source_currentness.as_deref() == Some("candidate_current")
        && row.authority_boundary == "preview_advisory_only"
        && row.canonical_gap_id.starts_with("gap:python:")
        && row.gap_id.strip_prefix("gap:pr:") == Some(row.canonical_gap_id.as_str())
        && anchor.dedupe_fingerprint.as_deref() == Some(row.canonical_gap_id.as_str())
        && projection_eligible(&row, "agent_packet")
        && projection_eligible(&row, "ci_summary")
        && !route.route_kind.trim().is_empty()
        && anchor
            .file
            .as_deref()
            .and_then(|file| gap_source_subject::subject_relative_path(root, file))
            .is_some()
        && route
            .target_file
            .as_deref()
            .and_then(|file| gap_source_subject::subject_relative_path(root, file))
            .is_some()
        && verify_command(root, value).is_some()
}

/// A nested project's raw verify text is relative to its test runner's
/// directory. Use the existing confined, shell-specific human form.
pub(super) fn verify_command(root: &Path, row: &Value) -> Option<String> {
    let raw = super::first_string_array_item(row, &["verification_commands"])?;
    if row.get("verify_cwd").is_none_or(Value::is_null) {
        return Some(raw);
    }
    let cwd = row["verify_cwd"].as_str()?;
    if cwd.trim().is_empty()
        || row
            .get("typescript_package_root")
            .is_some_and(|v| !v.is_null())
    {
        return None;
    }
    let context =
        crate::output::markdown::selected_nested_verify_command_context(root, row, &raw, "");
    let shell = if cfg!(windows) { "powershell" } else { "bash" };
    context["verify"][shell].as_str().map(str::to_owned)
}
