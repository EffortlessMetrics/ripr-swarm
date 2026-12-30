//! A Python first action is advice about one producer-observed diff. Its
//! persisted route can outlive a checkout, a moving base, or a test edit.
use crate::agent::artifact::resolve_commit_rev;
use crate::domain::EvidenceState;
use crate::output::gap_decision_ledger::{GapRecord, projection_eligible};
use crate::output::gap_source_subject::{self, SourceSubjectCheck};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Ledger locators in persisted reports may be absolute or checkout-relative.
pub(crate) fn same_artifact_path(root: &Path, left: &str, right: &str) -> bool {
    let left = root.join(left);
    let right = root.join(right);
    left == right
        || left
            .canonicalize()
            .is_ok_and(|a| right.canonicalize().is_ok_and(|b| a == b))
}

pub(crate) fn checkout_ledger_path(root: &Path, locator: &str) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let path = root.join(locator).canonicalize().ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

/// Recheck the first action's own producer and projected advice, including
/// when first-pr has since written a blocked packet or used a different ledger.
pub(crate) fn saved_python_action_is_stale(
    action: &Value,
    root: &Path,
    event_base: Option<&str>,
) -> bool {
    let selected = &action["selected"];
    if action["status"] != "actionable"
        || selected["source"] != "gap_ledger"
        || !selected["canonical_gap_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("gap:python:"))
    {
        return false;
    }
    saved_action_matches(action, root, event_base) != Some(true)
}

fn saved_action_matches(action: &Value, root: &Path, event_base: Option<&str>) -> Option<bool> {
    let source = action["selected"]["source_artifact"].as_str()?;
    let locator = action["inputs"]["gap_ledger"].as_str()?;
    if !same_artifact_path(root, source, locator) {
        return Some(false);
    }
    let path = checkout_ledger_path(root, locator)?;
    let text = crate::bounded_input::read_artifact_text(path).ok()?;
    let ledger: Value = serde_json::from_str(&text).ok()?;
    if let Some(locator) = action["inputs"]["pr_guidance"].as_str() {
        // Older mixed actions hashed decoded text. A matching digest cannot
        // distinguish an originally plain file from a subsequently recoded one.
        if action["inputs"]["pr_guidance_digest_basis"] != "file_bytes" {
            return Some(false);
        }
        let (bytes, guidance) = crate::bounded_input::read_artifact_bytes_and_text(
            checkout_ledger_path(root, locator)?,
        )
        .ok()?;
        if action["inputs"]["pr_guidance_sha256"].as_str()? != super::sha256_bytes(&bytes) {
            return Some(false);
        }
        let guidance: Value = serde_json::from_str(&guidance).ok()?;
        if super::has_suppressed_guidance(Some(&guidance))
            && !super::has_card_to_act_on(Some(&guidance))
        {
            super::mixed_guidance::proves_independent_range(root, &guidance, &ledger)?;
        }
    }
    if super::first_actionable_gap_record(&ledger).is_some() {
        return Some(false);
    }
    let base = action["inputs"]["gap_base"].as_str();
    let row = current_python_gap(
        &ledger,
        root,
        base.or(event_base).map(|base| (base, "HEAD")),
    )?;
    if let Some(expected) = event_base
        && base.is_some()
        && resolve_commit_rev(root, expected).ok().as_deref()
            != ledger["check_output_provenance"]["base_commit"].as_str()
    {
        return Some(false);
    }
    let selected = super::selected_from_gap_record(source, row)?;
    let commands = super::ActionCommands {
        verify: Some(verify_command(root, row)?),
        ..super::ActionCommands::default()
    };
    Some(
        serde_json::to_value(selected).ok()? == action["selected"]
            && serde_json::to_value(super::target_from_gap_record(row)?).ok()? == action["target"]
            && serde_json::to_value(commands).ok()? == action["commands"],
    )
}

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
    // Direct first-pr materialization records the CLI spelling. Its "." can
    // only be identified by the absolute producer root and stamps checked
    // below; resolving it against the reader's cwd would rebind the ledger.
    let ledger_root = if ledger["generated_at"] == "first-pr-check-output" && ledger["root"] == "."
    {
        Path::new(ledger["input_root"].as_str()?)
    } else {
        Path::new(ledger["root"].as_str()?)
    };
    if !ledger_root.is_absolute() || !gap_source_subject::same_root(root, ledger_root) {
        return None;
    }
    current_record_subject(ledger, root, candidate, expected_range)
}

/// first-pr may select a different repairable row from a direct check report.
/// Its identity follows the producer stamps for that row, independent of
/// the first-action eligibility and ranking rules.
pub(crate) fn current_record_subject<'a>(
    ledger: &Value,
    root: &Path,
    candidate: &'a Value,
    expected_range: Option<(&str, &str)>,
) -> Option<&'a Value> {
    let origin = ledger.get("check_output_provenance")?;
    let check_root = Path::new(ledger["input_root"].as_str()?);
    if origin["root"] != ledger["input_root"]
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
/// directory. The rooted Bash form is available on Unix and in Git Bash.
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
    context["verify"]["bash"].as_str().map(str::to_owned)
}
