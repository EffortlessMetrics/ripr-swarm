use crate::agent::loop_commands::{
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_SEAM_PACKETS_ARTIFACT,
    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, agent_seam_packets_command, agent_verify_command,
    anchored_redirect_target, bound_root, check_repo_exposure_command, display_path,
    root_path_display, shell_arg,
};
use crate::analysis::canonical_gap::canonical_gap_identities;
use crate::app::Mode;
use crate::app::agent_brief::{
    AgentBriefResolvedWorkingSet, AgentBriefSelectedSeam, AgentBriefSelection,
    AgentBriefWorkingSetSource,
};
use crate::app::causal_projection::{CausalDeltaArtifact, insert_canonical_delta_fields};
use crate::config::{RiprConfig, config_text_identity};
use crate::output::agent_seam_packets;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod line_ranges;

pub(crate) const AGENT_BRIEF_SCHEMA_VERSION: &str = "0.2";

const WORKFLOW_DIR: &str = "target/ripr/workflow";

/// Says which side of the diff the seam values describe. In a real-agent
/// trial an agent read `arm_result: "450"`, doubted the change and pinned the
/// pre-change `400`, so its test failed on the changed code (#12078). Stated
/// once per brief, only when it names a seam, and only while a changed line
/// reaches every seam it names ([`AgentBriefSelection::every_seam_is_on_a_changed_line`]).
/// An input whose behavior the change left alone keeps its value, so that
/// value is the one to assert. `candidate_values` mix missing-discriminator
/// records with values observed in existing tests without recording which is
/// which, so the note calls them candidates and does not promise that all are
/// inputs or all are expected values. Every byte is spent against the brief's
/// ceiling (`agent_brief_states_workflow_commands_once`): the note says these
/// three things and nothing else.
pub(crate) const VALUE_BASIS_NOTE: &str = "`expression`/`arm_result`: changed code: assert what the change is meant to do (if the code does otherwise, report it); an input the change left alone keeps its value. `candidate_values`: inputs or values to assert, not all of one kind.";

/// The note for every other brief that names a seam (#15361 review): after a
/// comment-only or an unrelated change the repository fallback returns the
/// source's existing value, and a seam asked for by its ID, or chosen for
/// its owner, its test or its file, is not shown to be changed by the diff.
/// Calling those values changed code would tell an agent to assert a change
/// that is not there, so the note calls them the current source's behavior
/// and counts a seam as changed code only where the brief itself says a
/// changed line reaches it. A brief that mixes a changed-line seam with
/// others, or names a changed seam by its ID, prints this note too, so it
/// asks for what the code is meant to do and for a report on a mismatch,
/// like the changed-code note (#20247).
pub(crate) const VALUE_BASIS_SOURCE_NOTE: &str = "`expression`/`arm_result`: current source behavior; a seam counts as changed code here only where its `why_now.reason` is `changed_line_intersects_seam`; assert what it is meant to do (if it does otherwise, report it). `candidate_values`: inputs or values to assert, not all of one kind.";

#[derive(Clone, Copy)]
enum WorkingSetEncoding {
    Full,
    LineRanges,
}

#[cfg(test)]
std::thread_local! {
    static CHANGED_LINE_RECORDS_CONSTRUCTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn render_agent_brief_json(
    root: &Path,
    mode: &Mode,
    config: &RiprConfig,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
) -> Result<String, String> {
    serde_json::to_string_pretty(&agent_brief_value(
        root,
        mode,
        config,
        working_set,
        selection,
        WorkingSetEncoding::Full,
    ))
    .map_err(|err| err.to_string())
}

pub(crate) fn render_agent_brief_line_ranges_json(
    root: &Path,
    mode: &Mode,
    config: &RiprConfig,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
) -> Result<String, String> {
    let mut value = agent_brief_value(
        root,
        mode,
        config,
        working_set,
        selection,
        WorkingSetEncoding::LineRanges,
    );
    value["rendering_profile"] = json!("agent-brief-line-ranges-v1");
    serde_json::to_string(&value).map_err(|err| err.to_string())
}

fn agent_brief_value(
    root: &Path,
    mode: &Mode,
    config: &RiprConfig,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &AgentBriefSelection<'_>,
    encoding: WorkingSetEncoding,
) -> Value {
    let (causal_projection, causal_projection_warning) = CausalDeltaArtifact::load_optional(
        root,
        crate::app::causal_projection::CausalDeltaSubject::checkout_head(root).as_ref(),
    );
    let mut warnings = selection.warnings.clone();
    if let Some(warning) = causal_projection_warning {
        warnings.push(warning);
    }
    // `root_path_display` before `bound_root`, like the CLI recovery route:
    // `display_path` would turn a literal backslash in a Unix path into a
    // separator, so the pasted command would target a different directory
    // (#4287, #8995).
    let command_root = bound_root(&root_path_display(root));
    let mut value = json!({
        "schema_version": AGENT_BRIEF_SCHEMA_VERSION,
        "tool": "ripr",
        "scope": "working_set",
        "root": display_path(root),
        "mode": mode.as_str(),
        "config": config_json(config),
        "working_set": working_set_json(working_set, encoding),
        "limits": {
            "requested": selection.requested,
            "returned": selection.returned,
            "default": selection.default,
            "hard_cap": selection.hard_cap,
        },
        "top_seams": selection
            .top_seams
            .iter()
            .zip(brief_recommendations(&selection.top_seams))
            .map(|(entry, recommendation)| top_seam_json(entry, recommendation, config, causal_projection.as_ref()))
            .collect::<Vec<_>>(),
        "next": {
            "inspect_packet": prepare_workflow_command(
                &command_root,
                agent_seam_packets_command(
                    &command_root,
                    mode.as_str(),
                    WORKFLOW_AGENT_SEAM_PACKETS_ARTIFACT,
                ),
            ),
            // #13673: the snapshot and verify commands are identical for every
            // seam, so they are stated once here instead of per top seam.
            "before_snapshot_command": prepare_workflow_command(
                &command_root,
                check_repo_exposure_command(
                    &command_root,
                    mode.as_str(),
                    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
                ),
            ),
            "after_snapshot_command": prepare_workflow_command(
                &command_root,
                check_repo_exposure_command(
                    &command_root,
                    mode.as_str(),
                    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                ),
            ),
            "verify_after_edit": agent_verify_command(
                &command_root,
                WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
                WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                None,
            ),
        },
        "warnings": warnings,
    });
    // #17072 (the #16534 rationale, applied to the brief): with no seam selected there is
    // no packet to inspect and no focused test to measure, so the snapshot
    // and verify pair would only measure an edit nobody was asked to make.
    // The keys stay (null) so consumers read one shape; `warnings` carries
    // the route, such as the diff-first check for preview-language code.
    if selection.top_seams.is_empty()
        && let Some(next) = value.get_mut("next").and_then(Value::as_object_mut)
    {
        for command in next.values_mut() {
            *command = Value::Null;
        }
    }
    if !selection.top_seams.is_empty()
        && let Some(object) = value.as_object_mut()
    {
        let note = if selection.every_seam_is_on_a_changed_line() {
            VALUE_BASIS_NOTE
        } else {
            VALUE_BASIS_SOURCE_NOTE
        };
        object.insert("value_basis".to_string(), Value::from(note));
    }
    if selection.top_seams.is_empty()
        && matches!(
            working_set.source,
            AgentBriefWorkingSetSource::Files
                | AgentBriefWorkingSetSource::Base
                | AgentBriefWorkingSetSource::Diff
        )
    {
        let limits = &mut value["limits"];
        limits["cap_omitted_seams"] = json!(selection.omitted_by_cap);
        limits["omitted_by_policy"] = json!(selection.omitted_by_policy);
        limits["static_limited_omitted_seams"] = json!(selection.omitted_static_limited);
    }
    if let Some(projection) = causal_projection
        && let Some(object) = value.as_object_mut()
    {
        projection.insert_comparison_fields(object);
    }
    value
}

fn config_json(config: &RiprConfig) -> Value {
    json!({
        "state": if config.source_path().is_some() { "loaded" } else { "missing" },
        "path": config.source_path().map(display_path),
        "fingerprint": config.source_text().map(config_text_identity),
    })
}

fn working_set_json(
    working_set: &AgentBriefResolvedWorkingSet,
    encoding: WorkingSetEncoding,
) -> Value {
    let (location_field, locations) = match encoding {
        WorkingSetEncoding::Full => (
            "changed_lines",
            Value::Array(
                working_set
                    .changed_lines
                    .iter()
                    .map(|line| {
                        #[cfg(test)]
                        CHANGED_LINE_RECORDS_CONSTRUCTED.with(|count| {
                            count.set(count.get().saturating_add(1));
                        });
                        json!({
                            "file": display_path(&line.file),
                            "line": line.line,
                        })
                    })
                    .collect(),
            ),
        ),
        WorkingSetEncoding::LineRanges => (
            "changed_line_ranges",
            line_ranges::render(&working_set.changed_lines),
        ),
    };
    json!({
        "source": working_set.source.as_str(),
        "files": working_set.files.iter().map(|path| display_path(path)).collect::<Vec<_>>(),
        (location_field): locations,
        "base": working_set.base.as_deref(),
        "diff": working_set.diff.as_ref().map(|path| display_path(path)),
        "seam_id": working_set.seam_id.as_deref(),
    })
}

/// Allocate sibling proposals together so following the brief produces a
/// compilable test module even when several seams share an owner and kind.
fn brief_recommendations(
    seams: &[AgentBriefSelectedSeam<'_>],
) -> Vec<agent_seam_packets::RecommendedTest> {
    let mut recommendations: Vec<_> = seams
        .iter()
        .map(|selected| agent_seam_packets::recommended_test_for(selected.seam))
        .collect();
    let mut groups = BTreeMap::<(String, String), Vec<usize>>::new();
    let mut reserved = BTreeMap::<String, BTreeSet<String>>::new();
    for (index, (selected, rec)) in seams.iter().zip(&recommendations).enumerate() {
        if rec.name == "not_applicable" {
            continue;
        }
        groups
            .entry((rec.file.clone(), rec.name.clone()))
            .or_default()
            .push(index);
        reserved
            .entry(rec.file.clone())
            .or_default()
            .insert(rec.name.clone());
        for test in &selected.seam.evidence.related_tests {
            reserved
                .entry(display_path(&test.file))
                .or_default()
                .insert(test.test_name.clone());
        }
    }
    for ((file, base), mut indices) in groups {
        if indices.len() < 2 {
            continue;
        }
        indices.sort_by_key(|&i| seams[i].seam.seam.id().as_str());
        let taken = reserved.entry(file).or_default();
        for i in indices {
            let line = seams[i].seam.seam.display_line();
            let stem = format!("{base}_line_{line}");
            let mut name = stem.clone();
            let mut suffix = 2;
            while !taken.insert(name.clone()) {
                name = format!("{stem}_{suffix}");
                suffix += 1;
            }
            recommendations[i].name = name;
        }
    }
    recommendations
}

fn top_seam_json(
    selected: &AgentBriefSelectedSeam<'_>,
    recommended: agent_seam_packets::RecommendedTest,
    config: &RiprConfig,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> Value {
    let entry = selected.seam;
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    let missing = agent_seam_packets::missing_discriminator_records_for(entry);
    let nearest = agent_seam_packets::nearest_strong_test_to_imitate(seam.kind(), evidence);
    let candidate_values = agent_seam_packets::candidate_values_for(entry, &missing);
    let assertion_shape = agent_seam_packets::assertion_shape_for_entry(entry);

    let mut value = json!({
        "seam_id": seam.id().as_str(),
        "owner": seam.owner(),
        "seam_kind": seam.kind().as_str(),
        "file": display_path(seam.file()),
        "line": seam.display_line(),
        "expression": seam.expression(),
        "grip_class": entry.class.as_str(),
        "severity": config
            .severity_for_file(seam.file())
            .for_seam(entry.class)
            .as_str(),
        "headline_eligible": entry.class.is_headline_eligible(),
        "why_now": {
            "reason": selected.why_now.reason.as_str(),
            "confidence": selected.why_now.confidence.as_str(),
            "evidence": selected.why_now.evidence.as_str(),
        },
        "evidence": {
            "reach": evidence.reach.state.as_str(),
            "activate": evidence.activate.state.as_str(),
            "propagate": evidence.propagate.state.as_str(),
            "observe": evidence.observe.state.as_str(),
            "discriminate": crate::output::gap_vocabulary::seam_discriminate_evidence_token(
                entry.class,
                &evidence.discriminate.state,
            ),
        },
        "recommended_test": {
            "name": recommended.name,
            "file": display_text_path(&recommended.file),
            "reason": recommended.reason,
        },
        "nearest_strong_test_to_imitate": nearest.map(|test| json!({
            "name": test.test_name.as_str(),
            "file": display_path(&test.file),
            "line": test.line,
            "oracle_kind": test.oracle_kind.as_str(),
            "oracle_strength": test.oracle_strength.as_str(),
            "relation_reason": test.relation_reason.as_str(),
            "relation_confidence": test.relation_confidence.as_str(),
        })),
        "candidate_values": candidate_values.iter().map(|record| json!({
            "value": record.value.as_str(),
            "reason": record.reason.as_str(),
        })).collect::<Vec<_>>(),
        "missing_discriminators": missing.iter().map(|record| json!({
            "value": record.value.as_str(),
            "reason": record.reason.as_str(),
        })).collect::<Vec<_>>(),
        "assertion_shape": agent_seam_packets::assertion_guidance_json(&assertion_shape),
        "packet_ref": {
            "format": "agent-seam-packets-json",
            "seam_id": seam.id().as_str(),
        },
        "verification": verification_json(&recommended.name),
    });
    if let Some(projection) = causal_projection
        && let Some(delta) = projection.delta_for(
            canonical_gap_identities(std::slice::from_ref(entry))
                .get(seam.id())
                .map(|identity| identity.id.as_str()),
        )
        && let Some(object) = value.as_object_mut()
    {
        insert_canonical_delta_fields(object, delta);
    }
    // #14683: a head-only match-arm seam (`Size::Medium =>`) also names the
    // arm's result (`450`), the value a test must pin. Present only when
    // read, so every other seam keeps its bytes; `expression` stays the head.
    if let (Some(result), Some(object)) = (&selected.arm_result, value.as_object_mut()) {
        object.insert("arm_result".to_string(), Value::from(result.as_str()));
    }
    value
}

fn verification_json(recommended_name: &str) -> Value {
    json!({
        // #7391: a `not_applicable` repair target names no test, so a
        // literal `cargo test not_applicable` command would silently
        // select zero tests (exit 0) and read as success. Only a real
        // recommended test name earns a suggested command.
        "suggested_test_command": (recommended_name != "not_applicable")
            .then(|| format!("cargo test {recommended_name}")),
    })
}

/// Each artifact command may be pasted first in a fresh checkout. Bind its
/// directory preparation to the same selected root as the shell redirect.
fn prepare_workflow_command(root: &str, command: String) -> String {
    format!(
        "mkdir -p {} && {command}",
        shell_arg(&anchored_redirect_target(root, WORKFLOW_DIR)),
    )
}

fn display_text_path(path: &str) -> String {
    path.replace('\\', "/")
}

#[cfg(test)]
mod tests;
