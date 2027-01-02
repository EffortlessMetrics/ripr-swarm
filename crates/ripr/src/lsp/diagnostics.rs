use super::component_outcome::{AnalysisComponent, ComponentOutcome};
use super::config::LspAnalysisConfig;
use super::gap_artifacts::{
    GapArtifactKind, GapArtifactRejection, GapArtifactValidationContext, bind_portable_command,
    bound_command_spec, bound_editor_command, validate_gap_artifact,
    validate_workspace_gap_artifact_report, workspace_path_is_safe,
};
use super::progress_stages::OutputStageHold;
use super::state::{
    AnalysisFailureKind, AnalysisSnapshot, CommittedDiagnostics, DocumentStalenessReason,
    HarnessFactsOnSnapshot, RefreshMetadata,
};
use super::uri::{
    CappedArtifactRead, TRACKED_REPORT_RECOVERY, absolute_join, display_path, file_uri_for_path,
    path_from_file_uri, path_is_within_root, read_artifact_capped,
};
use crate::agent::command_specs::{command_display_is_nonblank, command_displays_are_complete};
use crate::analysis::ClassifiedSeam;
use crate::analysis::cancellation::AnalysisCancellationToken;
use crate::analysis::inventory_classified_seams_at_with_config;
use crate::analysis::language_outcome::LanguageCompletenessView;
use crate::analysis::seams::SeamGripClass;
use crate::analysis_outcome::AnalysisOutcome;
use crate::app::causal_projection::{
    CANONICAL_DELTA_RECOVERY, CanonicalDeltaLoad, CausalDeltaArtifact,
    insert_canonical_delta_fields,
};
use crate::app::check_workspace_worktree_with_sources_open_rust_paths_and_progress;
use crate::config::{ConfigSeverity, LspDiagnosticProfile, SeverityConfig};
use crate::core_error::{CheckFailureKind, CoreError};
#[cfg(test)]
use crate::domain::RelatedTest;
use crate::domain::{DiagnosticWitness, ExposureClass, Finding, LanguageId, LanguageStatus};
use crate::output::gap_decision_ledger::{
    DEFAULT_GAP_DECISION_LEDGER_OUT, GapRecord, projection_eligible,
};
use crate::output::next_step::reconcile_next_step;
use crate::output::preview_actionability::{
    preview_actionability_for, preview_actionability_json_value,
};
use crate::output::related_test_window::{
    MAX_RELATED_TESTS_WITH_EVIDENCE, bounded_evidence, headline_first_related_tests,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(test)]
use tower_lsp_server::ls_types::Position;
use tower_lsp_server::ls_types::{
    Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString,
    PositionEncodingKind, Range, Uri,
};

pub struct DiagnosticBatch {
    pub uri: Uri,
    pub diagnostics: Vec<Diagnostic>,
}

pub(super) struct WorkspaceDiagnostics {
    pub(super) snapshot: AnalysisSnapshot,
    pub(super) batches: Vec<DiagnosticBatch>,
}

pub(super) struct DiagnosticRefreshPlan {
    pub(super) publish_batches: Vec<DiagnosticBatch>,
    pub(super) clear_uris: Vec<Uri>,
    pub(super) current_uris: BTreeSet<Uri>,
    pub(super) unchanged_uri_count: usize,
    pub(super) published_payload_bytes: usize,
    pub(super) suppressed_payload_bytes: usize,
}

pub(super) fn diagnostic_refresh_plan(
    previous: &CommittedDiagnostics,
    batches: Vec<DiagnosticBatch>,
) -> DiagnosticRefreshPlan {
    let batches = canonicalize_diagnostic_batches(batches);
    let current = batches
        .iter()
        .map(|batch| (batch.uri.clone(), batch.diagnostics.clone()))
        .collect::<BTreeMap<_, _>>();
    let current_uris = current.keys().cloned().collect::<BTreeSet<_>>();
    let previous_uris = previous.uris();
    let clear_uris = previous_uris
        .difference(&current_uris)
        .cloned()
        .collect::<Vec<_>>();
    let mut publish_batches = Vec::new();
    let mut unchanged_uri_count = 0;
    let mut published_payload_bytes: usize = 0;
    let mut suppressed_payload_bytes: usize = 0;
    for batch in batches {
        let payload_bytes = diagnostic_payload_bytes(&batch.diagnostics);
        if previous.get(&batch.uri) == Some(batch.diagnostics.as_slice()) {
            unchanged_uri_count += 1;
            suppressed_payload_bytes = suppressed_payload_bytes.saturating_add(payload_bytes);
        } else {
            published_payload_bytes = published_payload_bytes.saturating_add(payload_bytes);
            publish_batches.push(batch);
        }
    }
    DiagnosticRefreshPlan {
        publish_batches,
        clear_uris,
        current_uris,
        unchanged_uri_count,
        published_payload_bytes,
        suppressed_payload_bytes,
    }
}

/// Canonicalize the order and exact duplicates in every URI's diagnostic list.
///
/// The analysis pipeline is allowed to discover evidence in implementation
/// order. LSP publication and refresh comparison are not: they need a stable
/// semantic order so traversal or map-order changes do not create churn.
pub(super) fn canonicalize_diagnostic_batches(
    mut batches: Vec<DiagnosticBatch>,
) -> Vec<DiagnosticBatch> {
    for batch in &mut batches {
        batch.diagnostics.sort_by_key(diagnostic_sort_key);
        batch.diagnostics.dedup();
    }
    batches.sort_by(|left, right| left.uri.cmp(&right.uri));
    batches
}

/// Group diff findings by the producer-owned canonical gap identity used by
/// the CLI/report alignment layer. Findings without that identity remain
/// individual report items; LSP must not invent a semantic grouping key.
pub(super) fn canonical_finding_groups(findings: &[Finding]) -> Vec<(Finding, Vec<Finding>)> {
    canonical_group_members(findings)
        .into_iter()
        .map(|(primary, members)| (primary.clone(), members.into_iter().cloned().collect()))
        .collect()
}

/// Borrowing form of [`canonical_finding_groups`]: the same grouping key,
/// primary selection, and ordering without cloning the findings, so count
/// and class summaries can read the same group structure the listing and
/// publishing paths see.
pub(super) fn canonical_group_members(findings: &[Finding]) -> Vec<(&Finding, Vec<&Finding>)> {
    let count = findings.len();
    if count == 0 {
        return Vec::new();
    }
    let mut parent = (0..count).collect::<Vec<_>>();
    let find = |index: usize, parent: &mut [usize]| -> usize {
        let mut root = index;
        while parent[root] != root {
            root = parent[root];
        }
        let mut current = index;
        while current != root {
            let next = parent[current];
            parent[current] = root;
            current = next;
        }
        root
    };
    let union = |left: usize, right: usize, parent: &mut [usize]| {
        let left_root = find(left, parent);
        let right_root = find(right, parent);
        if left_root != right_root {
            parent[right_root] = left_root;
        }
    };

    // Gap-less findings that are one behavior seeded under several probe
    // families (#11453) share the lowest member id as their group key, so a
    // singleton keeps the `raw:<id>` key and ordering it always had.
    let mut overlap_anchor = BTreeMap::<String, &str>::new();
    for finding in findings {
        if let Some(key) = overlap_signature(finding) {
            let anchor = overlap_anchor.entry(key).or_insert(finding.id.as_str());
            if finding.id.as_str() < *anchor {
                *anchor = finding.id.as_str();
            }
        }
    }

    let mut buckets = BTreeMap::<String, Vec<usize>>::new();
    // Group order must not depend on the order the snapshot lists findings in
    // (that order is an analysis detail and shifts with unrelated changes).
    // Each finding contributes the key it had before groups could merge
    // (`canonical:<gap>` or `raw:<anchor>`), and a group sorts by the lowest
    // key among its members.
    let mut order_key = vec![String::new(); count];
    for (index, finding) in findings.iter().enumerate() {
        order_key[index] = match &finding.canonical_gap {
            Some(gap) => format!("canonical:{}", gap.id),
            None => {
                let anchor = overlap_signature(finding)
                    .and_then(|key| overlap_anchor.get(&key).copied())
                    .unwrap_or(finding.id.as_str());
                format!("raw:{anchor}")
            }
        };
        if let Some(gap) = &finding.canonical_gap {
            buckets
                .entry(format!("canonical:{}", gap.id))
                .or_default()
                .push(index);
        }
        if let Some(label) = site_missing_group_label(finding) {
            buckets
                .entry(format!("site-missing:{label}"))
                .or_default()
                .push(index);
        }
        if finding.canonical_gap.is_none()
            && let Some(key) = overlap_signature(finding)
        {
            let anchor = overlap_anchor
                .get(&key)
                .copied()
                .unwrap_or(finding.id.as_str());
            buckets
                .entry(format!("overlap:{anchor}"))
                .or_default()
                .push(index);
        }
    }
    for indices in buckets.values() {
        let Some(&head) = indices.first() else {
            continue;
        };
        for &member in &indices[1..] {
            union(head, member, &mut parent);
        }
    }

    let mut grouped = BTreeMap::<usize, Vec<usize>>::new();
    for index in 0..count {
        let root = find(index, &mut parent);
        grouped.entry(root).or_default().push(index);
    }
    let mut ordered = grouped.into_values().collect::<Vec<_>>();
    ordered.sort_by_cached_key(|indices| {
        let lowest = indices
            .iter()
            .map(|&index| order_key[index].as_str())
            .min()
            .unwrap_or_default()
            .to_string();
        (lowest, indices.first().copied().unwrap_or_default())
    });

    ordered
        .into_iter()
        .filter_map(|mut indices| {
            indices.sort_unstable();
            let mut group = indices
                .iter()
                .map(|&index| &findings[index])
                .collect::<Vec<_>>();
            group.sort_by_key(|finding| finding_primary_sort_key(finding));
            let primary = *group.first()?;
            Some((primary, group))
        })
        .collect()
}

/// Same file/line/column/owner/expression as [`overlap_signature`], without
/// requiring gap-less findings or full repair-signal equality (#11796).
fn site_fingerprint(finding: &Finding) -> String {
    let owner = finding
        .probe
        .owner
        .as_ref()
        .map(|owner| owner.0.as_str())
        .unwrap_or("");
    let file = finding
        .probe
        .location
        .file
        .to_string_lossy()
        .replace('\\', "/");
    format!(
        "{file}\0{}\0{}\0{owner}\0{}",
        finding.probe.location.line, finding.probe.location.column, finding.probe.expression
    )
}

fn primary_missing_discriminator_value(finding: &Finding) -> Option<String> {
    finding
        .activation
        .missing_discriminators
        .first()
        .map(|fact| fact.value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Canonical-gap findings at one site that name the same missing discriminator
/// collapse for LSP publication (#11796) while each probe stays in
/// `raw_findings`.
fn site_missing_group_label(finding: &Finding) -> Option<String> {
    finding.canonical_gap.as_ref()?;
    let missing = primary_missing_discriminator_value(finding)?;
    Some(format!("{}\0{missing}", site_fingerprint(finding)))
}

/// Signature under which gap-less findings describe one behavior at one site
/// (#11453): same file, line, column, owner and expression, and equal in every
/// field other than the identity and the probe-family-derived seeding
/// (`id`, `probe.id`, `probe.family`, `probe.delta`,
/// `probe.expected_sinks`, `probe.required_oracles`). Everything else, including class, RIPR stages,
/// confidence, evidence, missing facts, related tests, next step, static-limit
/// and currentness state, must be equal, so any differing repair signal keeps
/// the findings separate. Findings that carry a canonical gap are grouped by
/// that gap instead and never take this path. `None` if the finding cannot be
/// fingerprinted, which leaves it ungrouped.
fn overlap_signature(finding: &Finding) -> Option<String> {
    if finding.canonical_gap.is_some() {
        return None;
    }
    let mut value = serde_json::to_value(finding).ok()?;
    let object = value.as_object_mut()?;
    object.remove("id");
    object.remove("canonical_gap");
    let probe = object.get_mut("probe")?.as_object_mut()?; // user-text-exempt: JSON key of the finding, not shown
    for field in [
        "id",
        "family",
        "delta",
        "expected_sinks",
        "required_oracles",
    ] {
        probe.remove(field);
    }
    serde_json::to_string(&value).ok()
}

fn finding_primary_sort_key(finding: &Finding) -> String {
    let canonical_file = finding
        .canonical_gap
        .as_ref()
        .map(|gap| gap.file.as_str())
        .unwrap_or("");
    let file = finding
        .probe
        .location
        .file
        .to_string_lossy()
        .replace('\\', "/");
    let owner = finding
        .probe
        .owner
        .as_ref()
        .map(|owner| owner.0.as_str())
        .unwrap_or("");
    format!(
        "{}\0{}\0{}\0{:010}\0{}",
        if file == canonical_file { "0" } else { "1" },
        if owner.is_empty() { "1" } else { "0" },
        file,
        finding.probe.location.line,
        finding.id
    )
}

pub(super) fn add_canonical_group_data(
    root: &Path,
    diagnostic: &mut Diagnostic,
    primary: &Finding,
    raw_findings: &[Finding],
) {
    let Some(data) = diagnostic
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    let mut raw = raw_findings
        .iter()
        .map(|finding| {
            // #21107: this data counts against the document's byte budget, so
            // a finding with a hundred related tests would push the others out.
            let retained = headline_first_related_tests(finding);
            let (evidence, evidence_omitted) = bounded_evidence(
                &finding.evidence,
                &finding.related_tests,
                &retained[..retained.len().min(MAX_RELATED_TESTS_WITH_EVIDENCE)],
            );
            serde_json::json!({
                "finding_id": finding.id,
                "file": display_repo_path(root, &finding.probe.location.file),
                "line": finding.probe.location.line,
                "class": finding.class.as_str(),
                "probe_family": finding.probe.family.as_str(),
                "probe_id": finding.probe.id.to_string(),
                "missing_discriminators": finding
                    .activation
                    .missing_discriminators
                    .iter()
                    .map(|fact| serde_json::json!({ "value": fact.value, "reason": fact.reason }))
                    .collect::<Vec<_>>(),
                "related_tests_total": finding.related_tests_total(),
                "related_tests": retained
                    .into_iter()
                    .map(|test| serde_json::json!({
                        "name": test.name,
                        "file": display_repo_path(root, &test.file),
                        "line": test.line,
                        "oracle_kind": test.oracle_kind.as_str(),
                        "oracle_strength": test.oracle_strength.as_str(),
                        "miss": test.miss.map(|miss| miss.as_str()),
                        "why": crate::output::related_test_miss::related_test_miss_reason(
                            test,
                            &finding.probe.family,
                        ),
                    }))
                    .collect::<Vec<_>>(),
                "evidence": evidence,
                "evidence_omitted": evidence_omitted,
                "missing": finding.missing,
                "recommended_next_step": finding.recommended_next_step,
            })
        })
        .collect::<Vec<_>>();
    raw.sort_by_key(|finding| {
        finding
            .get("finding_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    });
    let related_tests = sorted_unique_json_values(raw.iter().flat_map(|finding| {
        finding
            .get("related_tests")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .cloned()
    }));
    let evidence = sorted_unique_json_values(raw.iter().flat_map(|finding| {
        finding
            .get("evidence")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .cloned()
    }));
    let missing = sorted_unique_json_values(raw.iter().flat_map(|finding| {
        finding
            .get("missing")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .cloned()
    }));
    let recommended_next_steps = sorted_unique_json_values(
        raw.iter()
            .filter_map(|finding| finding.get("recommended_next_step"))
            .filter(|value| !value.is_null())
            .cloned(),
    );
    let owner = primary
        .canonical_gap
        .as_ref()
        .map(|gap| gap.owner.clone())
        .or_else(|| primary.probe.owner.as_ref().map(|owner| owner.0.clone()));
    data.insert("raw_signal_count".to_string(), serde_json::json!(raw.len()));
    data.insert(
        "group_reason".to_string(),
        serde_json::json!(if raw.len() > 1 && primary.canonical_gap.is_none() {
            "same_site_and_repair_signal"
        } else if raw.len() > 1 {
            "same_canonical_owner_and_missing_discriminator"
        } else {
            "single_canonical_item"
        }),
    );
    data.insert(
        "primary_anchor".to_string(),
        serde_json::json!({
            "file": display_repo_path(root, &primary.probe.location.file),
            "line": primary.probe.location.line,
            "owner": owner,
        }),
    );
    data.insert("raw_findings".to_string(), serde_json::Value::Array(raw));
    // Siblings on one site mostly share their tests, so the largest count is
    // the group's; a sum would count one test twice.
    let related_tests_total = raw_findings
        .iter()
        .map(Finding::related_tests_total)
        .max()
        .unwrap_or_default()
        .max(related_tests.len());
    data.insert(
        "related_tests_total".to_string(),
        serde_json::json!(related_tests_total),
    );
    data.insert(
        "related_tests".to_string(),
        serde_json::Value::Array(related_tests),
    );
    data.insert("evidence".to_string(), serde_json::Value::Array(evidence));
    data.insert("missing".to_string(), serde_json::Value::Array(missing));
    data.insert(
        "recommended_next_steps".to_string(),
        serde_json::Value::Array(recommended_next_steps),
    );
}

fn sorted_unique_json_values(
    values: impl IntoIterator<Item = serde_json::Value>,
) -> Vec<serde_json::Value> {
    let mut keyed = BTreeMap::<String, serde_json::Value>::new();
    for value in values {
        if let Ok(key) = serde_json::to_string(&value) {
            keyed.entry(key).or_insert(value);
        }
    }
    keyed.into_values().collect()
}

pub(super) fn canonical_group_has_mixed_classes(raw_findings: &[Finding]) -> bool {
    raw_findings
        .iter()
        .map(|finding| finding.class.as_str())
        .collect::<BTreeSet<_>>()
        .len()
        > 1
}

/// Profile, encoding, and producer-owned ranges for one finding diagnostic
/// projection. Bundled so the grouping function stays under the arity gate.
pub(super) struct FindingDiagnosticProjection<'a> {
    pub analysis_outcome: Option<&'a AnalysisOutcome>,
    pub profile: LspDiagnosticProfile,
    pub position_encoding: &'a PositionEncodingKind,
    pub origins: &'a crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
    pub causal_projection: Option<&'a CausalDeltaArtifact>,
    /// The session's drill-in route. When present, the witness's
    /// `explain_command` names the workspace root and the session's diff
    /// source instead of the domain's portable `--root .` (#3948): a client
    /// runs it from wherever the editor's terminal happens to be.
    pub navigation: Option<&'a crate::app::FindingNavigation>,
    /// Findings whose Python repair record `ripr check` would start from
    /// (#21064). Only these publish `python_repair_card`; without the set no
    /// finding does.
    pub startable_python_findings: Option<&'a std::collections::BTreeSet<String>>,
}

impl<'a> FindingDiagnosticProjection<'a> {
    pub(super) fn new(
        profile: LspDiagnosticProfile,
        position_encoding: &'a PositionEncodingKind,
        origins: &'a crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
    ) -> Self {
        Self {
            analysis_outcome: None,
            profile,
            position_encoding,
            origins,
            causal_projection: None,
            navigation: None,
            startable_python_findings: None,
        }
    }

    pub(super) fn with_startable_python_findings(
        mut self,
        ids: &'a std::collections::BTreeSet<String>,
    ) -> Self {
        self.startable_python_findings = Some(ids);
        self
    }

    pub(super) fn with_analysis_outcome(mut self, outcome: Option<&'a AnalysisOutcome>) -> Self {
        self.analysis_outcome = outcome;
        self
    }

    fn with_causal(mut self, causal_projection: Option<&'a CausalDeltaArtifact>) -> Self {
        self.causal_projection = causal_projection;
        self
    }

    pub(super) fn with_navigation(
        mut self,
        navigation: Option<&'a crate::app::FindingNavigation>,
    ) -> Self {
        self.navigation = navigation;
        self
    }
}

#[cfg(test)]
pub(super) fn finding_diagnostics_by_uri(
    root: &Path,
    findings: &[Finding],
    severity: &SeverityConfig,
    is_full_run: bool,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> Result<BTreeMap<Uri, Vec<Diagnostic>>, String> {
    finding_diagnostics_by_uri_with_profile(
        root,
        findings,
        severity,
        is_full_run,
        FindingDiagnosticProjection::new(
            LspDiagnosticProfile::Full,
            &PositionEncodingKind::UTF16,
            &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
        )
        .with_causal(causal_projection),
    )
}

pub(super) fn finding_diagnostics_by_uri_with_profile(
    root: &Path,
    findings: &[Finding],
    severity: &SeverityConfig,
    is_full_run: bool,
    projection: FindingDiagnosticProjection<'_>,
) -> Result<BTreeMap<Uri, Vec<Diagnostic>>, String> {
    let mut grouped = BTreeMap::<Uri, Vec<Diagnostic>>::new();
    for (primary, raw_findings) in canonical_finding_groups(findings) {
        // A class configured `off` (only `exposed` can be, #17602) has no
        // diagnostic: one without a severity reads as an error in clients.
        if severity.for_exposure_in(&primary.class, &primary.probe.location.file)
            == crate::config::ConfigSeverity::Off
            || !finding_is_visible_in_profile(projection.profile, &primary)
            || file_has_parse_failure(
                root,
                &primary.probe.location.file,
                projection.analysis_outcome,
            )
        {
            continue;
        }
        let path = absolute_finding_path(root, &primary);
        let uri = file_uri_for_path(&path)?;
        let mut diagnostic = diagnostic_for_finding_with_causal(
            root,
            &primary,
            severity,
            projection.causal_projection,
            projection.position_encoding,
            projection.origins,
        );
        if let Some(navigation) = projection.navigation {
            bind_witness_explain_command(&mut diagnostic, navigation, &primary.id);
        }
        // #21064: the repair-instructions code action is built from this card.
        // The shared validator decided readiness on the whole run, so a card
        // on a finding it refuses stays out of the diagnostic.
        if projection
            .startable_python_findings
            .is_some_and(|ids| ids.contains(&primary.id))
            && let Some(card) = crate::output::python_repair_card::python_repair_card(&primary)
            && let Some(data) = diagnostic
                .data
                .as_mut()
                .and_then(serde_json::Value::as_object_mut)
        {
            data.insert(
                "python_repair_card".to_string(),
                crate::output::python_repair_card::python_repair_card_json_value(&card),
            );
        }
        // Producer authority: reaching this point means the finding passed
        // `finding_is_visible_in_profile`. The delivery budget consumes this
        // explicit ordinary-finding signal after the more specific gap/seam
        // family authorities; it must not infer eligibility from diagnostic
        // shape or identity. A preview finding's
        // `preview_actionability.repair_packet_ready` gates the repair-packet
        // surface (code actions), not this delivery signal (#6847).
        if let Some(data) = diagnostic
            .data
            .as_mut()
            .and_then(serde_json::Value::as_object_mut)
        {
            data.insert(
                "delivery_eligible".to_string(),
                serde_json::Value::Bool(true),
            );
        }
        if primary.canonical_gap.is_some() || raw_findings.len() > 1 {
            add_canonical_group_data(root, &mut diagnostic, &primary, &raw_findings);
            if canonical_group_has_mixed_classes(&raw_findings) {
                diagnostic.severity = Some(DiagnosticSeverity::INFORMATION);
                diagnostic.message = format!(
                    "{}; findings for this change disagree about test evidence; inspect the individual findings",
                    diagnostic.message
                );
                if let Some(data) = diagnostic
                    .data
                    .as_mut()
                    .and_then(serde_json::Value::as_object_mut)
                {
                    data.insert(
                        "canonical_limitation".to_string(),
                        serde_json::json!("mixed_static_classes"),
                    );
                }
            }
        }
        // #21212: a row about removed code only is a Hint, also when its
        // findings disagree; one with any current finding never is.
        if raw_findings
            .iter()
            .all(|finding| finding.source_currentness.is_base_side())
        {
            diagnostic.severity = Some(DiagnosticSeverity::HINT);
        } else if diagnostic.severity == Some(DiagnosticSeverity::HINT) {
            diagnostic.severity = Some(DiagnosticSeverity::INFORMATION);
        }
        // Policy: clamp advisory findings to INFORMATION (never WARNING).
        // Also downgrade WARNING to INFORMATION when run is not "full".
        if diagnostic.severity == Some(DiagnosticSeverity::WARNING)
            && (finding_is_advisory(&primary) || !is_full_run)
        {
            diagnostic.severity = Some(DiagnosticSeverity::INFORMATION);
        }
        grouped.entry(uri).or_default().push(diagnostic);
    }
    Ok(grouped)
}

/// Replace the witness's portable `explain_command` with the session's
/// drill-in route, in both places the diagnostic data carries it, so hover,
/// code actions and the raw payload agree.
fn bind_witness_explain_command(
    diagnostic: &mut Diagnostic,
    navigation: &crate::app::FindingNavigation,
    finding_id: &str,
) {
    let Some(data) = diagnostic
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    if !data.contains_key("explain_command") {
        return;
    }
    let command = serde_json::Value::String(navigation.explain_command(finding_id));
    if let Some(witness) = data
        .get_mut("witness")
        .and_then(serde_json::Value::as_object_mut)
    {
        witness.insert("explain_command".to_string(), command.clone());
    }
    data.insert("explain_command".to_string(), command);
}

/// The three gap classes an actionable-profile finding may carry. One owner
/// for visibility and for the withheld-preview disclosure, so the two cannot
/// drift apart (#11296).
pub(super) fn is_actionable_gap_class(class: &ExposureClass) -> bool {
    matches!(
        class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath
    )
}

/// How many canonical findings the diagnostic profile withholds from
/// publication. Zero under `full`; under `actionable`, every canonical
/// finding without a producer-backed repair route. The backend uses this to
/// disclose filtered findings once per completed refresh, so a quiet editor
/// never reads as zero findings.
pub(super) fn profile_filtered_finding_count(
    findings: &[Finding],
    profile: LspDiagnosticProfile,
) -> usize {
    if profile == LspDiagnosticProfile::Full {
        return 0;
    }
    canonical_finding_groups(findings)
        .into_iter()
        .filter(|(primary, _)| !finding_is_visible_in_profile(profile, primary))
        .count()
}

pub(super) fn finding_is_visible_in_profile(
    profile: LspDiagnosticProfile,
    finding: &Finding,
) -> bool {
    match profile {
        // The Full profile keeps base-side evidence visible as historical
        // context; the Actionable profile is an obligation surface and only
        // candidate-current findings qualify (#3281).
        LspDiagnosticProfile::Full => true,
        LspDiagnosticProfile::Actionable => {
            finding.is_candidate_actionable()
                && is_actionable_gap_class(&finding.class)
                && DiagnosticWitness::from_finding(finding).is_some_and(|witness| {
                    !witness.missing_discriminators.is_empty() && witness.fix_site.is_some()
                })
        }
    }
}

/// Return a root-independent digest of a canonical diagnostic payload.
///
/// Navigation URIs remain absolute in the LSP wire payload, but the cache
/// identity must be comparable for equivalent checkouts. Path-bearing data is
/// therefore rewritten to `repo://` relative paths before hashing.
pub(super) fn normalized_diagnostic_payload_digest(
    root: &Path,
    diagnostics: &[Diagnostic],
) -> String {
    let normalized = diagnostics
        .iter()
        .map(|diagnostic| {
            serde_json::to_value(diagnostic).unwrap_or_else(|_| {
                serde_json::json!({
                    "debug": format!("{diagnostic:?}")
                })
            })
        })
        .map(|mut value| {
            normalize_path_values(root, &mut value, None);
            value
        })
        .collect::<Vec<_>>();
    let serialized = serde_json::to_vec(&normalized).unwrap_or_else(|_| Vec::new());
    let digest = Sha256::digest(serialized);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn project_bound_root(root: &Path, command: &str) -> String {
    let bound = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.display().to_string(),
    ));
    let raw = crate::agent::loop_commands::bound_root(&root.display().to_string());
    // The root argument first, then a redirect anchored under the root. The
    // redirect is compared unquoted: one checkout's path may need quoting
    // where another's does not, and both name the same artifact.
    let projected = command.replace(&format!("--root {bound}"), "--root repo://");
    let Some((body, tail)) = projected.rsplit_once(" > ") else {
        return projected;
    };
    match super::gap_artifacts::shell_arg_token(tail)
        .and_then(|target| target.strip_prefix(&format!("{raw}/")))
    {
        Some(artifact) => format!("{body} > repo://{artifact}"),
        None => projected,
    }
}

fn normalize_path_values(root: &Path, value: &mut serde_json::Value, key: Option<&str>) {
    match value {
        serde_json::Value::Object(object) => {
            for (child_key, child_value) in object {
                normalize_path_values(root, child_value, Some(child_key.as_str()));
            }
        }
        serde_json::Value::Array(values) => {
            for child in values {
                normalize_path_values(root, child, key);
            }
        }
        serde_json::Value::String(string) => {
            if matches!(key, Some("file" | "gap_ledger")) {
                *string = display_repo_path(root, Path::new(string)).to_string();
            } else if matches!(
                key,
                Some(
                    "explain_command"
                        | "verification_commands"
                        | "receipt_command"
                        | "regeneration_commands"
                        | "human_display"
                )
            ) {
                // The drill-in, the gap verify/receipt/regeneration commands
                // and a typed spec's display name the checkout (#3948,
                // #4001); equivalent checkouts must still share one cache
                // identity.
                *string = project_bound_root(root, string);
            } else if key == Some("uri")
                && let Ok(uri) = string.parse::<Uri>()
                && let Some(path) = path_from_file_uri(&uri)
            {
                *string = format!("repo://{}", display_repo_path(root, &path));
            }
        }
        _ => {}
    }
}

/// Build the stable identity for one document's current diagnostic report.
///
/// The identity is scoped to the document's delivered payload and the stored
/// selection identity. Equivalent values retain an unchanged report. The
/// digest covers exactly the diagnostics the document serves under the stored
/// delivery selection (#1973), and the selection identity is part of the
/// derivation, so a budget/profile/input change produces a new result
/// identity without renumbering canonical evidence — and a selection change
/// can never be hidden by an `unchanged` report. The canonical payload digest
/// removes checkout-root-specific paths before hashing, while the snapshot
/// inputs capture changes that affect the whole projection.
pub(super) fn document_diagnostic_result_id(snapshot: &AnalysisSnapshot, uri: &Uri) -> String {
    document_diagnostic_result_id_with_omissions(snapshot, uri, &delivery_omissions(snapshot))
}

fn document_diagnostic_result_id_with_omissions(
    snapshot: &AnalysisSnapshot,
    uri: &Uri,
    omissions: &BTreeMap<String, super::diagnostic_budget::DocumentDeliveryOmission>,
) -> String {
    let relative_uri = normalized_document_uri(&snapshot.root, uri);
    let served = delivered_diagnostics_for_uri(snapshot, uri, omissions);
    let payload_digest = normalized_diagnostic_payload_digest(&snapshot.root, &served);
    stable_diagnostic_id(
        "ripr-document-diagnostics-v2",
        [
            snapshot.mode.as_str(),
            snapshot.diagnostic_profile.as_str(),
            derive_run_status_with_outcome(
                &snapshot.findings,
                &snapshot.gap_artifact_rejections,
                &snapshot.gap_artifacts,
                snapshot.seams_deferred,
                snapshot.partial_scope.is_some(),
                &snapshot.component_outcomes,
                snapshot.analysis_outcome.as_ref(),
            ),
            snapshot.base.as_deref().unwrap_or("no-base"),
            relative_uri.as_str(),
            delivery_selection_identity(snapshot).as_str(),
            payload_digest.as_str(),
        ],
    )
}

fn delivery_omissions(
    snapshot: &AnalysisSnapshot,
) -> BTreeMap<String, super::diagnostic_budget::DocumentDeliveryOmission> {
    snapshot
        .delivery_selection
        .as_ref()
        .map(|selection| selection.document_omissions())
        .unwrap_or_default()
}

/// Transport payload over the stored selection, including its shared typed
/// limitation. Lookup uses the admitted stored URI, just like membership;
/// request aliases and previous-only URIs cannot invent or lose a marker.
pub(super) fn delivered_diagnostics_for_uri(
    snapshot: &AnalysisSnapshot,
    uri: &Uri,
    _omissions: &BTreeMap<String, super::diagnostic_budget::DocumentDeliveryOmission>,
) -> Vec<Diagnostic> {
    // The selection already served this document's own omission disclosure
    // and applied the serialized bound to that set. Pull adds at most the
    // unlisted-language marker to a non-empty payload plus the empty-scope
    // marker to an empty one; add the former only when it fits, so a
    // pull-only disclosure can never displace a selected finding (which would
    // make the baked omission counts wrong). The empty-scope marker is served
    // only when the payload is otherwise empty, so it cannot push a populated
    // set over the bound.
    let max_bytes = snapshot.delivery_selection.as_ref().map_or(
        super::diagnostic_budget::DEFAULT_MAX_SERIALIZED_BYTES,
        |selection| selection.budget.max_serialized_bytes,
    );
    let mut diagnostics = snapshot.served_diagnostics_for_uri(uri);
    let already_marked = diagnostics.iter().any(|diagnostic| {
        diagnostic.code
            == Some(NumberOrString::String(
                super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE.to_string(),
            ))
    });
    let mut unlisted = Vec::new();
    if !already_marked {
        push_unlisted_language_not_analyzed(snapshot, uri, &mut unlisted);
    }
    let mut used = diagnostics
        .iter()
        .map(super::diagnostic_budget::serialized_diagnostic_bytes)
        .fold(0usize, usize::saturating_add);
    for diagnostic in unlisted {
        let bytes = super::diagnostic_budget::serialized_diagnostic_bytes(&diagnostic);
        if used.saturating_add(bytes) <= max_bytes {
            used = used.saturating_add(bytes);
            diagnostics.push(diagnostic);
        }
    }
    // A document that has a row was in the diff, so it is never marked.
    if diagnostics.is_empty() {
        diagnostics.extend(open_untracked_marker(snapshot, uri));
    }
    push_empty_scope_marker(snapshot, uri, &mut diagnostics);
    super::diagnostic_budget::bound_serialized_diagnostics(diagnostics, max_bytes)
}

/// The passive Information marker served on a document of a snapshot whose
/// analysis scope was empty (#13441). A clean tree publishes no row, so a
/// pull-only or push client otherwise sees silence that reads as an
/// all-clear; the not-all-clear fact lived only in the line-0 hover and the
/// refresh log (#12416). Served at serve time, not stored: there is no
/// changed file to anchor it to, and a stored batch would make a first
/// finding look like a delivery change. It is gated on the same fact as the
/// other empty-scope disclosures (an empty-scope outcome kind and no row of
/// any kind in the snapshot), so a snapshot with findings, gap rows or other
/// markers never carries it, and it disappears with the next real snapshot.
/// No finding identity, repair data or actionability; never a Warning.
fn push_empty_scope_marker(
    snapshot: &AnalysisSnapshot,
    uri: &Uri,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if diagnostics.is_empty()
        && snapshot_serves_empty_scope_marker(snapshot)
        && super::uri::file_uri_relative_to_root(&snapshot.root, uri).is_some()
    {
        diagnostics.extend(empty_scope_marker_payload(snapshot));
    }
}

/// The root-relative, `/`-separated name Git uses for `uri`, or `None` for a
/// document outside `root` or with a name that is not UTF-8.
pub(super) fn git_path_for_uri(root: &Path, uri: &Uri) -> Option<String> {
    let relative = super::uri::file_uri_relative_to_root(root, uri)?;
    let parts = relative
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `uri`'s entry in the snapshot's open untracked documents (#20388).
pub(super) fn open_untracked_path<'a>(
    snapshot: &'a AnalysisSnapshot,
    uri: &Uri,
) -> Option<&'a str> {
    if snapshot.open_untracked_paths.is_empty() {
        return None;
    }
    let path = git_path_for_uri(&snapshot.root, uri)?;
    snapshot.open_untracked_paths.get(&path).map(String::as_str)
}

/// The marker on an open untracked document (#20388): its lines are in no
/// working-tree diff, so an empty list for it is not a clean result. Served
/// like the scope markers and never stored; it follows the snapshot's list.
pub(super) fn open_untracked_marker(snapshot: &AnalysisSnapshot, uri: &Uri) -> Option<Diagnostic> {
    let path = open_untracked_path(snapshot, uri)?;
    Some(Diagnostic {
        range: Range::default(),
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_UNTRACKED_FILE_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "ripr: {} This is a static advisory, not runtime evidence.",
            crate::output::analyzed_revisions::open_untracked_file_message(path)
        ),
        data: Some(serde_json::json!({
            "delivery_eligible": true,
            "kind": "untracked_file",
            "not_analyzed_reason": "untracked_file",
            "path": path,
            "recovery": crate::output::analyzed_revisions::open_untracked_file_recovery(path),
        })),
        ..Default::default()
    })
}

/// The items for a paused document. A document paused only because it has no
/// analyzed saved content says it is untracked when Git reported it so
/// (#20388): saving, the generic route, cannot bring it into the diff. Every
/// other reason keeps its own marker.
pub(super) fn paused_document_diagnostics(
    snapshot: Option<&AnalysisSnapshot>,
    uri: &Uri,
    reason: DocumentStalenessReason,
) -> Vec<Diagnostic> {
    if reason == DocumentStalenessReason::NoAnalyzedSavedContent
        && let Some(marker) = snapshot.and_then(|snapshot| open_untracked_marker(snapshot, uri))
    {
        return vec![marker];
    }
    withdrawn_quarantine_diagnostics(reason)
}

/// The open documents Git reports as untracked, from one bounded read that
/// names only documents an enabled adapter would analyze (#20388). No such
/// document means no Git process. A failed read answers `None`: unknown is
/// not untracked.
pub(super) fn read_open_untracked_paths(
    root: &Path,
    config: &LspAnalysisConfig,
    uris: &[Uri],
) -> Option<std::collections::BTreeSet<String>> {
    let languages = config.repo_config().languages();
    let paths = uris
        .iter()
        .filter_map(|uri| git_path_for_uri(root, uri))
        .filter(|path| {
            let path = Path::new(path);
            crate::analysis::route(path).is_some_and(|language| {
                languages.enabled().contains(&language)
                    && !crate::analysis::is_excluded_from_diff_and_workspace_index(
                        language, path, languages,
                    )
            })
        })
        .collect();
    crate::analysis::committed_source::untracked_among(root, &paths, Some(config.git_timeout)).ok()
}

/// True when the snapshot's outcome is an empty scope (#13441) or incomplete
/// (#13562) and the snapshot holds no row of any kind, the one state in which
/// its documents carry a scope marker. A complete outcome, a snapshot with a
/// finding, gap row or stored marker, and a snapshot with no typed outcome
/// never carry one, so the scope markers and the stored markers cannot stack.
pub(super) fn snapshot_serves_empty_scope_marker(snapshot: &AnalysisSnapshot) -> bool {
    snapshot.diagnostic_count() == 0
        && snapshot.findings.is_empty()
        && snapshot.gap_artifacts.is_empty()
        && snapshot
            .analysis_outcome
            .as_ref()
            .is_some_and(|outcome| outcome.kind.is_empty_scope() || !outcome.kind.is_complete())
}

/// True for a served-not-stored scope marker: the empty-scope marker (#13441),
/// the incomplete-analysis marker (#13562, `data.kind` `incomplete_analysis`)
/// or the open-untracked-file marker (#20388, `data.kind` `untracked_file`).
/// It is never line-local evidence and never part of the committed baseline.
pub(super) fn is_empty_scope_marker(diagnostic: &Diagnostic) -> bool {
    let Some(kind) = diagnostic.data.as_ref().map(|data| &data["kind"]) else {
        return false;
    };
    let expected_code = if kind == "empty_scope" {
        super::diagnostic_catalog::DIAGNOSTIC_EMPTY_SCOPE_CODE
    } else if kind == "incomplete_analysis" {
        super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE
    } else if kind == "untracked_file" {
        super::diagnostic_catalog::DIAGNOSTIC_UNTRACKED_FILE_CODE
    } else {
        return false;
    };
    diagnostic.code == Some(NumberOrString::String(expected_code.to_string()))
}

/// The marker payload a snapshot would serve, or `None`. Comparing payloads
/// (not just presence) lets a committed snapshot whose marker text changed
/// (a different base or empty-scope cause) be re-served.
pub(super) fn empty_scope_marker_payload(snapshot: &AnalysisSnapshot) -> Option<Diagnostic> {
    if !snapshot_serves_empty_scope_marker(snapshot) {
        return None;
    }
    let outcome = snapshot.analysis_outcome.as_ref()?;
    if outcome.kind.is_empty_scope() {
        return Some(empty_scope_diagnostic(snapshot));
    }
    // The incomplete-analysis marker (#13562) shares the governed
    // `ripr-diagnostic-language-not-analyzed` code (the analysis did not cover
    // its scope, so an empty list is not a clean result). The wording reuses the
    // plain labels and producer-owned recovery text the human `check`
    // limitation lines print, so the marker cannot drift from `ripr check`. The
    // scoping decision and wording are owned by
    // `AnalysisOutcome::incomplete_scope_sentence`; this only frames it as the
    // Information marker.
    let sentence = outcome.incomplete_scope_sentence()?;
    let limitations = outcome
        .limitations
        .iter()
        .filter(|limitation| !limitation.kind.is_advisory_disclosure())
        .map(|limitation| limitation.kind.as_str())
        .collect::<Vec<_>>();
    Some(Diagnostic {
        range: Range::default(),
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!("ripr: {sentence} This is a static advisory, not runtime evidence."),
        data: Some(serde_json::json!({
            "delivery_eligible": true,
            "kind": "incomplete_analysis",
            "not_analyzed_reason": "analysis_incomplete",
            "outcome_kind": outcome.kind.as_str(),
            "limitations": limitations,
        })),
        ..Default::default()
    })
}

/// The marker for an empty analysis scope, under its own governed
/// `ripr-diagnostic-empty-scope` code (#17338) with `data.kind` `empty_scope`:
/// the language was analyzed, but the diff held no behavior change, so an
/// empty list is not a clean result.
pub(super) fn empty_scope_diagnostic(snapshot: &AnalysisSnapshot) -> Diagnostic {
    // The not-all-clear fact and recovery route come from the shared wording
    // owner (#12416), so the marker cannot drift from hover and status.
    //
    // `snapshot.base` is the base the run resolved, which is a branch name
    // even when no base was requested. The cause sentence needs the requested
    // base, which the bound input identity records; hover and status read the
    // same requested value from the session configuration (#15951).
    let requested_base = match snapshot.input_identity.as_ref() {
        Some(identity) => identity.requested_base.as_deref(),
        None => snapshot.base.as_deref(),
    };
    let disclosure = super::backend::empty_scope_disclosure(
        snapshot.analysis_outcome.as_ref(),
        requested_base,
        false,
        &snapshot.untracked_routed_paths,
    )
    .unwrap_or_else(|| super::backend::EMPTY_SCOPE_LSP_RETRY_ROUTE.to_string());
    // #20388: untracked files are the unread input, so the route stages them.
    // #16992, #20489: a scope that no base widens gets no base retry.
    let recovery = if snapshot.untracked_routed_paths.is_empty() {
        snapshot
            .analysis_outcome
            .as_ref()
            .and_then(|outcome| {
                super::backend::base_independent_scope_disclosure(outcome, requested_base)
            })
            .map_or(super::backend::EMPTY_SCOPE_LSP_RETRY_ROUTE, |(_, route)| {
                route
            })
    } else {
        super::backend::EMPTY_SCOPE_LSP_UNTRACKED_ROUTE
    };
    // An empty diff is the ordinary state of a clean checkout, and the marker
    // sits on every open file, so it is a Hint: readable on the line, absent
    // from the Problems list. A recovery outside these two routes names input
    // ripr did not read and stays Information.
    let severity = if [
        super::backend::EMPTY_SCOPE_LSP_DELETION_ROUTE,
        super::backend::EMPTY_SCOPE_LSP_RETRY_ROUTE,
    ]
    .contains(&recovery)
    {
        DiagnosticSeverity::HINT
    } else {
        DiagnosticSeverity::INFORMATION
    };
    Diagnostic {
        range: Range::default(),
        severity: Some(severity),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_EMPTY_SCOPE_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!("ripr: {disclosure} This is a static advisory, not runtime evidence."),
        data: Some(serde_json::json!({
            "delivery_eligible": true,
            "kind": "empty_scope",
            "not_analyzed_reason": "empty_scope",
            "recovery": recovery,
        })),
        ..Default::default()
    }
}

/// The producer names at most three changed files per disabled language, so
/// the stored batches mark only those. A document it did not name but whose
/// language the run reports as not analyzed with an incomplete listing
/// (`incomplete_languages`) still must not read as clean (#10715): mark it at
/// serve time, once, like the budget omission above.
fn push_unlisted_language_not_analyzed(
    snapshot: &AnalysisSnapshot,
    uri: &Uri,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let marked = diagnostics.iter().any(|diagnostic| {
        diagnostic.code
            == Some(NumberOrString::String(
                super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE.to_string(),
            ))
    });
    if marked {
        return;
    }
    let Some(relative) = super::uri::file_uri_relative_to_root(&snapshot.root, uri) else {
        return;
    };
    if let Some(language) = snapshot
        .unavailable_adapter
        .not_enabled_language(&relative, snapshot.language_view.as_ref())
    {
        let nested_suffix = snapshot
            .unavailable_adapter
            .nested_python_disclosure(&snapshot.root)
            .map(|disclosure| disclosure.lsp_notice_suffix());
        let suffix = if language == crate::domain::LanguageId::Python {
            nested_suffix.as_deref()
        } else {
            None
        };
        diagnostics.push(language_not_analyzed_diagnostic(
            language,
            &relative.to_string_lossy().replace('\\', "/"),
            &super::config::LspAnalysisConfig::default(),
            suffix,
        ));
    }
}

/// One visible summary of the same budget omission the selection and log
/// retain. This is a delivery limitation, never a source finding or action.
pub(super) fn delivery_omission_diagnostic(
    omission: &super::diagnostic_budget::DocumentDeliveryOmission,
) -> Diagnostic {
    Diagnostic {
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "Displayed diagnostics are a bounded subset: {} of {} current diagnostics were omitted because the list for the editor is full. To read every finding, run `ripr check --format human-full` in a terminal. A smaller diff leaves fewer out.",
            omission.omitted_count, omission.total_count
        ),
        data: Some(serde_json::json!({
            "kind": "delivery_limitation",
            "scope": omission.scope,
            "selected_count": omission.selected_count,
            "omitted_count": omission.omitted_count,
            "total_count": omission.total_count,
            "count_budget": omission.count_budget,
            "byte_budget": omission.byte_budget,
            "snapshot_profile_budget_identity": omission.snapshot_profile_budget_identity,
            "complete_evidence_identity": omission.complete_evidence_identity,
            "retrieval_route": omission.retrieval_route,
        })),
        ..Default::default()
    }
}

/// The recovery for a document outside the selected workspace root: saving
/// or refreshing analyzes only that root, so neither can lift the pause.
pub(super) const OUTSIDE_ANALYZED_ROOT_ROUTE: &str = "ripr analyzes one workspace root per server, so saving or refreshing cannot fix this; open this file's repository in its own editor window or session to analyze it.";

/// One visible summary of a dirty-buffer withdrawal (#7771). This is a
/// delivery limitation, never a source finding or action. Retracted when
/// quarantine lifts because the restored publish re-serves the saved-state
/// set.
pub(super) fn quarantine_withdrawal_diagnostic(reason: DocumentStalenessReason) -> Diagnostic {
    let (recovery_id, recovery) = match reason {
        DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent => {
            ("save_to_restore", "Save the file to restore them.")
        }
        DocumentStalenessReason::InvalidIncrementalChange => (
            "undo_or_revert",
            "Undo the edit or revert the file so ripr receives the full document again.",
        ),
        DocumentStalenessReason::DocumentStoreLimitReached => (
            "close_other_documents_then_reopen",
            "Close other open files, then reopen this file so ripr can track it.",
        ),
        DocumentStalenessReason::NoAnalyzedSavedContent => (
            "save_then_refresh",
            "Save the file if it is new, then run `ripr: Refresh Full Analysis` (`ripr.refresh`) so ripr can restore them.",
        ),
        DocumentStalenessReason::SavedContentNotYetAnalyzed => (
            "await_analysis_or_refresh",
            "They return when ripr analyzes the saved file; run `ripr: Refresh Full Analysis` (`ripr.refresh`) if they do not.",
        ),
        DocumentStalenessReason::DeletedOnDisk => (
            "restore_file",
            "They return when the file exists again; restore it, or close this editor.",
        ),
        DocumentStalenessReason::OutsideAnalyzedRoot => (
            "open_repository_in_own_session",
            OUTSIDE_ANALYZED_ROOT_ROUTE,
        ),
    };
    // Typing, or a save whose analysis is still to come, withdraws the file's
    // rows many times a minute and resolves by itself. As Information each
    // keystroke swapped the Problems entries for this one. The states a user
    // has to repair stay Information.
    let severity = match reason {
        DocumentStalenessReason::InvalidIncrementalChange
        | DocumentStalenessReason::DocumentStoreLimitReached
        | DocumentStalenessReason::NoAnalyzedSavedContent
        | DocumentStalenessReason::OutsideAnalyzedRoot => DiagnosticSeverity::INFORMATION,
        _ => DiagnosticSeverity::HINT,
    };
    Diagnostic {
        severity: Some(severity),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_QUARANTINE_WITHDRAWN_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "ripr diagnostics for this file are paused: {}. {recovery}",
            reason.description()
        ),
        data: Some(serde_json::json!({
            "kind": "delivery_limitation",
            "reason": reason.as_str(),
            "recovery": recovery_id,
        })),
        ..Default::default()
    }
}

pub(super) fn withdrawn_quarantine_diagnostics(reason: DocumentStalenessReason) -> Vec<Diagnostic> {
    vec![quarantine_withdrawal_diagnostic(reason)]
}

/// The recovery route the pre-analysis marker may promise (#7774). Refresh
/// only starts analysis when configuration is valid and the workspace root
/// authority admits analysis, so a blocked state must not advertise
/// save/refresh — a wrong actionable route is worse than none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AnalysisPendingRecovery {
    /// Configuration valid, root admitted: the ordinary cold-start state.
    SaveOrRefresh,
    /// Configuration valid, root admitted, and an analysis attempt is queued
    /// or running (#14447): asking the user to save or refresh to start
    /// analysis would be wrong while one is already under way.
    AnalysisRunning,
    /// Configuration invalid: `refresh_diagnostics` returns before
    /// analysis until the configuration is repaired. `detail` is the recorded
    /// source-free load error, bounded and path-redacted (#21100).
    FixConfiguration { detail: Option<String> },
    /// The root authority blocks analysis; carries the authority's own
    /// recovery route (`refresh` or `use_single_workspace_root_and_restart`).
    RootBlocked(&'static str),
    /// Configuration valid, root admitted, no snapshot, and the latest
    /// attempt failed (for example the root is not inside a Git work tree, or
    /// the repository has no commits). A bare retry fails the same way, so
    /// the marker names the recorded failure (already bounded and
    /// path-redacted by the health owner) instead of the cold-start route.
    AnalysisFailed {
        kind: AnalysisFailureKind,
        detail: String,
        next_step: Option<String>,
    },
}

impl AnalysisPendingRecovery {
    pub(super) fn recovery_id(&self) -> &'static str {
        match self {
            Self::SaveOrRefresh => "save_or_refresh",
            Self::AnalysisRunning => "analysis_running",
            Self::FixConfiguration { .. } => "fix_configuration",
            Self::RootBlocked(route) => route,
            Self::AnalysisFailed { .. } => "fix_failure_then_refresh",
        }
    }

    /// The served payload identity: the recovery id, plus a digest of the
    /// failure detail for a failed attempt, so a different failure re-renders
    /// instead of answering `unchanged` with stale reason text.
    pub(super) fn payload_identity(&self) -> String {
        match self {
            Self::AnalysisFailed {
                kind,
                detail,
                next_step,
            } => format!(
                "{}:{}",
                self.recovery_id(),
                stable_diagnostic_id(
                    "ripr-analysis-failed-marker-v1",
                    [
                        kind.as_str(),
                        detail.as_str(),
                        next_step.as_deref().unwrap_or_default()
                    ]
                )
            ),
            // Another load error is another notice, so it must re-render.
            Self::FixConfiguration {
                detail: Some(detail),
            } => format!(
                "{}:{}",
                self.recovery_id(),
                stable_diagnostic_id("ripr-configuration-failed-marker-v1", [detail.as_str()])
            ),
            _ => self.recovery_id().to_string(),
        }
    }

    fn route_text(&self) -> String {
        let route = match self {
            Self::SaveOrRefresh => {
                "Save a file or run `ripr: Refresh Full Analysis` (`ripr.refresh`) to start analysis."
            }
            Self::AnalysisRunning => "Results replace this marker when it finishes.",
            Self::FixConfiguration {
                detail: Some(detail),
            } => {
                let end = if detail.ends_with(['.', '!', '?', '…']) {
                    ""
                } else {
                    "."
                };
                return format!(
                    "Fix the workspace configuration and save the file. The error is: {detail}{end} `ripr doctor` prints it in full. Analysis is paused until the configuration is valid. If this notice stays after the save, run `ripr: Refresh Full Analysis` (`ripr.refresh`)."
                );
            }
            Self::FixConfiguration { detail: None } => {
                "Fix the workspace configuration, usually `ripr.toml`, and save it; `ripr doctor` names the error. Analysis is paused until the configuration is valid. If this notice stays after the save, run `ripr: Refresh Full Analysis` (`ripr.refresh`)."
            }
            Self::RootBlocked("refresh") => {
                "Run `ripr: Refresh Full Analysis` (`ripr.refresh`) to analyze the workspace."
            }
            Self::RootBlocked(_) => {
                "Select a single workspace root and restart the language server."
            }
            Self::AnalysisFailed {
                detail, next_step, ..
            } => {
                let detail = detail.trim_end();
                let separator = if detail.ends_with(['.', '!', '?']) {
                    " "
                } else {
                    ". "
                };
                // The bounded detail can end before its remedy, so a step the
                // server knows works here replaces "that cause" (#21109).
                // Outside Git the detail already gives the step.
                let next_step = next_step
                    .as_deref()
                    .filter(|_| !detail.contains("Open a folder inside a Git repository"));
                return match next_step {
                    Some(step) => format!(
                        "The last analysis attempt failed: {detail}{separator}{step} Then save a file or run `ripr: Refresh Full Analysis` (`ripr.refresh`) to analyze again."
                    ),
                    None => format!(
                        "The last analysis attempt failed: {detail}{separator}Fix that cause, then save a file or run `ripr: Refresh Full Analysis` (`ripr.refresh`) to analyze again."
                    ),
                };
            }
        };
        route.to_string()
    }
}

/// One visible summary of the pre-analysis state (#7774). Served on both
/// pull paths while `latest_pull_snapshot()` is `None`: before the first
/// analysis commit an empty report is byte-for-byte indistinguishable from
/// "analysis ran and found nothing", which is a completeness claim the
/// server cannot support. This is a delivery limitation, never a source
/// finding or action; the first real snapshot commit retracts it because
/// normal serving resumes automatically. The recovery route is the one the
/// current blocking state actually honors.
pub(super) fn analysis_pending_diagnostic(recovery: AnalysisPendingRecovery) -> Diagnostic {
    analysis_pending_diagnostic_for(recovery, false)
}

/// The withdrawal marker payload for a blocking failure latched after a
/// snapshot committed (#8731): a retained snapshot exists, so tagging the
/// state `no_snapshot` would be a false claim. The marker names the pause
/// and the withdrawal instead, and still refuses the clean-workspace claim.
pub(super) fn analysis_pending_withdrawal_diagnostics(
    recovery: AnalysisPendingRecovery,
) -> Vec<Diagnostic> {
    vec![analysis_pending_diagnostic_for(recovery, true)]
}

fn analysis_pending_diagnostic_for(
    recovery: AnalysisPendingRecovery,
    withdrawn: bool,
) -> Diagnostic {
    let message = if withdrawn && matches!(recovery, AnalysisPendingRecovery::AnalysisFailed { .. })
    {
        // #15312: the retained findings answer an earlier base, so they are
        // withdrawn rather than shown as the answer to the current one.
        format!(
            "ripr could not analyze this workspace with the current settings, so previously \
             reported findings are withdrawn — this is not evidence of a clean workspace. {}",
            recovery.route_text()
        )
    } else if withdrawn {
        format!(
            "ripr analysis is paused and previously reported findings are withdrawn — \
             this is not evidence of a clean workspace. {}",
            recovery.route_text()
        )
    } else if recovery == AnalysisPendingRecovery::AnalysisRunning {
        format!(
            "ripr analysis is in progress, so no findings are reported yet — \
             this is not evidence of a clean workspace. {}",
            recovery.route_text()
        )
    } else if matches!(recovery, AnalysisPendingRecovery::AnalysisFailed { .. }) {
        format!(
            "ripr could not analyze this workspace, so no findings are reported — \
             this is not evidence of a clean workspace. {}",
            recovery.route_text()
        )
    } else {
        format!(
            "ripr has not analyzed this workspace yet, so no findings are reported — \
             this is not evidence of a clean workspace. {}",
            recovery.route_text()
        )
    };
    let mut data = serde_json::json!({
        "kind": "delivery_limitation",
        "state": match (withdrawn, &recovery) {
            (true, AnalysisPendingRecovery::AnalysisFailed { .. }) => "withdrawn_analysis_failure",
            (true, _) => "withdrawn_configuration_failure",
            (false, _) => "no_snapshot",
        },
        "recovery": recovery.recovery_id(),
    });
    if let AnalysisPendingRecovery::AnalysisFailed { kind, .. } = &recovery
        && let Some(object) = data.as_object_mut()
    {
        object.insert(
            "failure_kind".to_string(),
            serde_json::Value::String(kind.as_str().to_string()),
        );
    }
    // #17006: a failed attempt carries its own catalogued code; the pending
    // code stays for the not-yet-analyzed, running and blocked states.
    let code = if matches!(recovery, AnalysisPendingRecovery::AnalysisFailed { .. }) {
        super::diagnostic_catalog::DIAGNOSTIC_ANALYSIS_FAILED_CODE
    } else {
        super::diagnostic_catalog::DIAGNOSTIC_ANALYSIS_PENDING_CODE
    };
    // A first analysis that is already under way needs nothing from the user.
    let severity = if !withdrawn && recovery == AnalysisPendingRecovery::AnalysisRunning {
        DiagnosticSeverity::HINT
    } else {
        DiagnosticSeverity::INFORMATION
    };
    Diagnostic {
        severity: Some(severity),
        code: Some(NumberOrString::String(code.to_string())),
        source: Some("ripr".to_string()),
        message,
        data: Some(data),
        ..Default::default()
    }
}

pub(super) fn analysis_pending_diagnostics(recovery: AnalysisPendingRecovery) -> Vec<Diagnostic> {
    vec![analysis_pending_diagnostic(recovery)]
}

/// The identity fragment the document result IDs bind to. For a committed
/// snapshot this is the stored selection's `snapshot:profile:budget`
/// identity (or the disclosed unavailable fallback); every transport reads
/// the same stored value, so push and pull derive matching identities.
fn delivery_selection_identity(snapshot: &AnalysisSnapshot) -> String {
    match &snapshot.delivery_selection {
        Some(selection) => match &selection.outcome {
            super::diagnostic_budget::DiagnosticDeliveryOutcome::Applied { result, .. } => {
                result.snapshot_profile_budget_identity.clone()
            }
            super::diagnostic_budget::DiagnosticDeliveryOutcome::Unavailable { reason, detail } => {
                // The human detail is unbounded; bind only the stable reason
                // plus a digest so a long serialization error cannot bloat
                // every document result id on this snapshot.
                stable_diagnostic_id(
                    "delivery-unavailable",
                    [reason.as_status_reason(), detail.as_str()],
                )
            }
        },
        None => "delivery-selection:not-committed".to_string(),
    }
}

/// Build the identity of the snapshot's complete (unfiltered) diagnostic
/// evidence. The delivery selection binds to this as its
/// `complete_evidence_identity` so the selected subset always names the
/// complete evidence it was drawn from — and the complete evidence stays
/// retrievable independently of the passive transport.
pub(super) fn complete_diagnostic_evidence_identity(snapshot: &AnalysisSnapshot) -> String {
    let mut parts = vec![
        snapshot.mode.as_str().to_string(),
        snapshot.diagnostic_profile.as_str().to_string(),
        derive_run_status_with_outcome(
            &snapshot.findings,
            &snapshot.gap_artifact_rejections,
            &snapshot.gap_artifacts,
            snapshot.seams_deferred,
            snapshot.partial_scope.is_some(),
            &snapshot.component_outcomes,
            snapshot.analysis_outcome.as_ref(),
        )
        .to_string(),
        snapshot
            .base
            .clone()
            .unwrap_or_else(|| "no-base".to_string()),
    ];
    for (uri, diagnostics) in &snapshot.diagnostics_by_uri {
        parts.push(normalized_document_uri(&snapshot.root, uri));
        parts.push(normalized_diagnostic_payload_digest(
            &snapshot.root,
            diagnostics,
        ));
    }
    stable_diagnostic_id(
        "ripr-complete-diagnostic-evidence-v1",
        parts.iter().map(String::as_str),
    )
}

/// Build a workspace identity from the ordered set of document identities.
/// This is an observability/test identity; the LSP workspace report carries
/// the per-document IDs because that is what clients use for unchanged data.
pub(super) fn workspace_diagnostic_result_id(snapshot: &AnalysisSnapshot) -> String {
    let omissions = delivery_omissions(snapshot);
    let mut parts = vec![
        snapshot.mode.as_str().to_string(),
        snapshot.diagnostic_profile.as_str().to_string(),
        derive_run_status_with_outcome(
            &snapshot.findings,
            &snapshot.gap_artifact_rejections,
            &snapshot.gap_artifacts,
            snapshot.seams_deferred,
            snapshot.partial_scope.is_some(),
            &snapshot.component_outcomes,
            snapshot.analysis_outcome.as_ref(),
        )
        .to_string(),
        snapshot
            .base
            .clone()
            .unwrap_or_else(|| "no-base".to_string()),
    ];
    // #13441: the served empty-scope marker is not a stored document, so its
    // complete normalized diagnostic (message, severity, code and `data`, as
    // document ids fold theirs) joins the workspace identity directly; otherwise a marker, a
    // changed marker and no marker could share one identity.
    if let Some(marker) = empty_scope_marker_payload(snapshot) {
        parts.push("empty-scope-marker".to_string());
        parts.push(normalized_diagnostic_payload_digest(
            &snapshot.root,
            std::slice::from_ref(&marker),
        ));
    }
    // #20388: the untracked markers are served, not stored, too.
    for path in &snapshot.open_untracked_paths {
        parts.push("open-untracked-file".to_string());
        parts.push(path.clone());
    }
    for uri in snapshot.diagnostics_by_uri.keys() {
        parts.push(normalized_document_uri(&snapshot.root, uri));
        parts.push(document_diagnostic_result_id_with_omissions(
            snapshot, uri, &omissions,
        ));
    }
    stable_diagnostic_id(
        "ripr-workspace-diagnostics-v2",
        parts.iter().map(String::as_str),
    )
}

/// Snapshot-scoped identities used by pull diagnostics.
///
/// Computing a document identity serializes and normalizes its complete
/// diagnostic payload. Cache those producer-owned values when a snapshot is
/// committed so repeated pull requests only look up the requested document.
#[derive(Debug)]
pub(super) struct DiagnosticResultIdCache {
    snapshot: Arc<AnalysisSnapshot>,
    document_ids: BTreeMap<Uri, String>,
    delivery_omissions: BTreeMap<String, super::diagnostic_budget::DocumentDeliveryOmission>,
    workspace_id: String,
}

fn bind_diagnostic_result_id(wire: String) -> String {
    crate::domain::DiagnosticResultId::from_producer_id(&wire)
        .map(|id| id.as_str().to_string())
        .unwrap_or(wire)
}

impl DiagnosticResultIdCache {
    pub(super) fn for_snapshot(snapshot: Arc<AnalysisSnapshot>) -> Self {
        // Derived once from the committed selection, never a second budget
        // evaluation. Reuse it across document IDs and workspace pull items.
        let delivery_omissions = delivery_omissions(&snapshot);
        let document_ids = snapshot
            .diagnostics_by_uri
            .keys()
            .map(|uri| {
                let wire = document_diagnostic_result_id_with_omissions(
                    &snapshot,
                    uri,
                    &delivery_omissions,
                );
                (uri.clone(), bind_diagnostic_result_id(wire))
            })
            .collect();
        let workspace_id = bind_diagnostic_result_id(workspace_diagnostic_result_id(&snapshot));
        Self {
            snapshot,
            document_ids,
            delivery_omissions,
            workspace_id,
        }
    }

    pub(super) fn matches_snapshot(&self, snapshot: &Arc<AnalysisSnapshot>) -> bool {
        Arc::ptr_eq(&self.snapshot, snapshot) && !self.workspace_id.is_empty()
    }

    pub(super) fn document_id(&self, snapshot: &AnalysisSnapshot, uri: &Uri) -> String {
        // Exact-key cache lookup; admitted aliases fall back to the same
        // stored-document projection used for payload membership.
        self.document_ids.get(uri).cloned().unwrap_or_else(|| {
            bind_diagnostic_result_id(document_diagnostic_result_id(snapshot, uri))
        })
    }

    pub(super) fn delivered_diagnostics_for_uri(
        &self,
        snapshot: &AnalysisSnapshot,
        uri: &Uri,
    ) -> Vec<Diagnostic> {
        delivered_diagnostics_for_uri(snapshot, uri, &self.delivery_omissions)
    }
}

fn normalized_document_uri(root: &Path, uri: &Uri) -> String {
    path_from_file_uri(uri).map_or_else(
        || uri.as_str().to_string(),
        |path| format!("repo://{}", display_repo_path(root, &path)),
    )
}

fn diagnostic_sort_key(diagnostic: &Diagnostic) -> String {
    let diagnostic_id = diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("diagnostic_id"))
        .and_then(serde_json::Value::as_str)
        .or(match diagnostic.code.as_ref() {
            Some(NumberOrString::String(value)) => Some(value.as_str()),
            _ => None,
        })
        .unwrap_or("");
    let serialized =
        serde_json::to_string(diagnostic).unwrap_or_else(|_| format!("{diagnostic:?}"));
    format!(
        "{diagnostic_id}\0{:010}:{:010}:{:010}:{:010}\0{serialized}",
        diagnostic.range.start.line,
        diagnostic.range.start.character,
        diagnostic.range.end.line,
        diagnostic.range.end.character
    )
}

fn diagnostic_payload_bytes(diagnostics: &[Diagnostic]) -> usize {
    diagnostics
        .iter()
        .map(|diagnostic| {
            serde_json::to_vec(diagnostic)
                .map(|payload| payload.len())
                .unwrap_or_else(|_| format!("{diagnostic:?}").len())
        })
        .sum()
}

fn stable_diagnostic_id<'a>(prefix: &str, parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix.as_bytes());
    hasher.update([0]);
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    let digest = hasher.finalize();
    format!(
        "{prefix}:{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7]
    )
}

pub(super) fn take_all_uris(uris: &mut BTreeSet<Uri>) -> Vec<Uri> {
    let cleared = uris.iter().cloned().collect::<Vec<_>>();
    uris.clear();
    cleared
}

pub fn workspace_diagnostic_batches(root: &Path) -> Result<Vec<DiagnosticBatch>, String> {
    workspace_diagnostic_batches_with_config(root, &LspAnalysisConfig::default())
}

pub(super) fn workspace_diagnostic_batches_with_config(
    root: &Path,
    config: &LspAnalysisConfig,
) -> Result<Vec<DiagnosticBatch>, String> {
    Ok(workspace_diagnostics_with_config(root, config, false)?.batches)
}

/// Run workspace diagnostics.
///
/// When `defer_seam_inventory` is `true` (the default on interactive
/// `did_open`/`did_save` refreshes), the expensive full-repo seam inventory
/// (`inventory_classified_seams_at_with_config`) is skipped and the snapshot
/// carries `seams_deferred = true` with `run_status = "seams_deferred"`.
/// Diff-scoped findings are always produced — they are fast and complete.
///
/// When `defer_seam_inventory` is `false` (the explicit
/// `ripr.refreshDiagnostics` path), the seam inventory runs as before and the
/// snapshot transitions to `full` (or `limited`/`stale`/`cache_limited` per
/// existing rules) with seam diagnostics present.
pub(super) fn workspace_diagnostics_with_config(
    root: &Path,
    config: &LspAnalysisConfig,
    defer_seam_inventory: bool,
) -> Result<WorkspaceDiagnostics, String> {
    workspace_diagnostics_with_config_and_open_rust_paths(
        root,
        config,
        defer_seam_inventory,
        &Default::default(),
    )
}

pub(super) fn workspace_diagnostics_with_config_and_open_rust_paths(
    root: &Path,
    config: &LspAnalysisConfig,
    defer_seam_inventory: bool,
    open_rust_index_paths: &std::collections::BTreeSet<std::path::PathBuf>,
) -> Result<WorkspaceDiagnostics, String> {
    workspace_diagnostics_with_config_and_open_rust_paths_and_progress(
        root,
        config,
        defer_seam_inventory,
        open_rust_index_paths,
        None,
    )
    .map_err(String::from)
}

/// Whether a full (non-deferred) refresh builds the repo-wide spot inventory
/// under `config`: the full diagnostic profile, spot diagnostics enabled and
/// Rust enabled.
fn seam_inventory_enabled(config: &LspAnalysisConfig) -> bool {
    config.diagnostic_profile == LspDiagnosticProfile::Full
        && config.enable_seam_diagnostics
        && config
            .repo_config()
            .languages()
            .enabled()
            .contains(&LanguageId::Rust)
}

/// The typed outcome for a seam inventory that cannot run because its
/// configuration switches are off (#6001). The default `actionable` profile
/// lands here in every default-profile session, so the wire must carry the
/// concrete enable route — a bare `recovery: null` gives an agent consumer
/// no path to the switch, which only `ripr lsp --help` prose names. The
/// message names the actual blocking condition so the recovery string is
/// never a guess about which switch is off, and the route follows the
/// effective source of the blocked value: a session override (editor
/// setting / initialization option) outranks `ripr.toml`, so a repository
/// edit could not lift it (#6853 review).
fn seam_inventory_not_enabled_outcome(config: &LspAnalysisConfig) -> ComponentOutcome {
    let sources = config.session_value_sources();
    let source_of = |key: &str| sources.get(key).and_then(|source| source.as_str());
    let session_controlled =
        |key: &str| matches!(source_of(key), Some("pulled") | Some("initialization"));
    if config.diagnostic_profile != LspDiagnosticProfile::Full {
        let (message, recovery) = if session_controlled("diagnostic_profile") {
            (
                format!(
                    "repo-wide spot diagnostics require the full diagnostic profile (current: {}, \
                     from a session setting)",
                    config.diagnostic_profile.as_str()
                ),
                "set the diagnosticProfile session setting (VS Code setting \
                 ripr.diagnosticProfile) to full, then run \
                 `ripr: Refresh Full Analysis` (`ripr.refresh`)",
            )
        } else {
            (
                format!(
                    "repo-wide spot diagnostics require the full diagnostic profile (current: {})",
                    config.diagnostic_profile.as_str()
                ),
                // #17338: the built-in default is not tied to either layer,
                // so name the editor setting a VS Code user reaches for as
                // well as ripr.toml; an explicit ripr.toml value names only
                // ripr.toml.
                if source_of("diagnostic_profile") == Some("repo") {
                    "set [lsp] diagnostic_profile = \"full\" in ripr.toml, then run `ripr: Refresh Full Analysis` (`ripr.refresh`)"
                } else {
                    "set the diagnostic profile to full (VS Code setting ripr.diagnosticProfile, \
                     or [lsp] diagnostic_profile = \"full\" in ripr.toml), then run `ripr: Refresh Full Analysis` (`ripr.refresh`)"
                },
            )
        };
        ComponentOutcome::unavailable_recoverable(
            AnalysisComponent::SeamInventory,
            "seam_diagnostics_not_enabled",
            message,
            recovery,
        )
    } else if !config.enable_seam_diagnostics {
        let (message, recovery) = if session_controlled("seam_diagnostics") {
            (
                "repo-wide spot diagnostics are disabled by a session setting",
                "set the seamDiagnostics session setting (VS Code setting \
                 ripr.seamDiagnostics) to true, then run \
                 `ripr: Refresh Full Analysis` (`ripr.refresh`)",
            )
        } else {
            (
                "repo-wide spot diagnostics are disabled by configuration",
                "set [lsp] seam_diagnostics = true in ripr.toml, then run `ripr: Refresh Full Analysis` (`ripr.refresh`)",
            )
        };
        ComponentOutcome::unavailable_recoverable(
            AnalysisComponent::SeamInventory,
            "seam_diagnostics_not_enabled",
            message,
            recovery,
        )
    } else {
        ComponentOutcome::unavailable_recoverable(
            AnalysisComponent::SeamInventory,
            "seam_diagnostics_not_enabled",
            "repo-wide spot diagnostics require the rust language to be enabled",
            "enable the rust language in the [languages] configuration, then run `ripr: Refresh Full Analysis` (`ripr.refresh`)",
        )
    }
}

/// Progress-sink-bearing variant of
/// [`workspace_diagnostics_with_config_and_open_rust_paths`]. The LSP
/// work-done bridge (#4811) observes the same producer-owned stage
/// boundaries through this path; the sink is advisory and cannot change
/// the diagnostics result.
pub(super) fn workspace_diagnostics_with_config_and_open_rust_paths_and_progress(
    root: &Path,
    config: &LspAnalysisConfig,
    defer_seam_inventory: bool,
    open_rust_index_paths: &std::collections::BTreeSet<std::path::PathBuf>,
    progress_sink: Option<&dyn crate::app::AnalysisProgressSink>,
) -> Result<WorkspaceDiagnostics, WorkspaceAnalysisFailure> {
    let input = config.check_input(root);
    // #5143: when the spot inventory walk follows the check, `building output`
    // is reported after the walk, not before it.
    let output_stage_hold = progress_sink
        .filter(|_| !defer_seam_inventory && seam_inventory_enabled(config))
        .map(OutputStageHold::new);
    // Saved-workspace authority (#3183): editor refreshes analyze the live
    // tracked working tree, including staged and unstaged bytes that the
    // client has persisted, through the same canonical path as
    // `ripr check --worktree`. Document quarantine remains the independent
    // authority that prevents unsaved buffers from being served as current.
    let (output, origins, consumed_sources, language_view) =
        match check_workspace_worktree_with_sources_open_rust_paths_and_progress(
            input,
            config.repo_config(),
            open_rust_index_paths,
            match &output_stage_hold {
                Some(hold) => Some(hold),
                None => progress_sink,
            },
        ) {
            Ok(pair) => pair,
            Err(err) => {
                return workspace_analysis_error_diagnostics(
                    root,
                    config,
                    defer_seam_inventory,
                    err,
                );
            }
        };
    // #14136: the findings `ripr check` withholds (an owner that carries
    // `#[mutants::skip]`, or a suppression policy) are not projected into the
    // editor either. The id set is the shared `withheld_finding_ids` owner, not
    // an LSP-side matcher; the disclosure count stays on the snapshot.
    let withheld_ids: std::collections::BTreeSet<String> = output
        .withheld_finding_ids()
        .into_iter()
        .map(str::to_string)
        .collect();
    // The disclosure count is the owner opt-out count, which equals the
    // withheld set only while the LSP check input carries no suppression policy
    // (#14610). Withheld findings are removed before the out-of-scope
    // partition below, so the partition cannot reduce the count.
    let owner_opt_out_findings = output.owner_opt_outs.len();
    // Read from the whole run, before the findings are split up, because a gap
    // two findings share is no start (#21064).
    let startable_python_findings =
        crate::app::gap_bound_repair::startable_python_finding_ids(&output, config.repo_config());
    // A withheld finding that carries a static limit still limits the run: the
    // analysis was incomplete for that owner, so the status stays `limited`
    // rather than reading `full` just because the finding is not shown.
    let mut visible_findings = Vec::new();
    let mut withheld_static_limits = Vec::new();
    for finding in output.findings {
        if !withheld_ids.contains(&finding.id) {
            visible_findings.push(finding);
        } else if finding.static_limit_kind.is_some() {
            withheld_static_limits.push(finding);
        }
    }
    let root = output.root;
    let base = output.base;
    let analysis_outcome = output.analysis_outcome;
    // #20388: named by the producer only for an empty analysis scope.
    let untracked_routed_paths = output.untracked_working_tree_source_paths;
    // Harness facts on the snapshot distinguish three states: no
    // registrations (repositories keep byte-identical output), facts
    // established by this run, and limited runs that disclose the run-status
    // limitation instead (#3605).
    let registrations = config.repo_config().analysis().test_harnesses();
    let harness_facts = if !registrations.is_empty() {
        if output.harness_projections.is_empty() {
            // Registrations exist but this run established no facts (Rust
            // disabled, or a partial scope that indexed none of the targets).
            HarnessFactsOnSnapshot::Unknown
        } else {
            HarnessFactsOnSnapshot::Complete(output.harness_projections)
        }
    } else {
        HarnessFactsOnSnapshot::NotRegistered
    };
    let mode = output.mode;
    let partial_scope = output.partial_scope;
    // Scope the LSP projection to production Rust anchors, matching the CLI
    // review surface (`changed_production_files_plus_immediate_callers`).
    // Since #3285 the partition consumes the same producer-owned
    // source-role model as diff seeding — `tests/`, cargo-discoverable
    // `benches/`/`examples/` shapes, declared targets, and the
    // `production_like_targets` opt-in — so an opted-in target keeps its
    // editor projection and the partition suppresses nothing seeding
    // already excluded. The suppressed count stays on the snapshot as the
    // typed safety net against anchor-model divergence (#2130).
    let (findings, out_of_scope_test_file_findings) =
        partition_out_of_scope_test_file_findings(&root, config.repo_config(), visible_findings);

    // Typed component-outcome authority (#1997, RIPR-SPEC-0141): every
    // optional analysis component records one bounded outcome on the
    // snapshot. The shared run status, `ripr/analysisStatus`, workspace
    // status, progress ends, and the deduplicated `window/logMessage`
    // warning all derive from these records, so no degradation is reported
    // only through process stderr. The out-of-scope suppression above is
    // disclosed typed via `out_of_scope_test_file_findings` on the snapshot
    // and workspace status.
    let mut component_outcomes = vec![ComponentOutcome::complete(AnalysisComponent::Diff)];

    // Validate gap artifacts first so we can determine run status before
    // assembling diagnostics. Run status governs severity downgrade/suppression
    // policy: finding WARNINGs become INFORMATION (unless the seam inventory is
    // the only limitation, #17338). Gap-record diagnostics are
    // normally suppressed outside a full run, with one narrow exception for a
    // usable, preview-only ledger: preview languages are intentionally limited,
    // but their producer-backed advisory evidence still belongs in the editor.
    // Stale, cache-limited, incomplete, partial, and degraded runs remain
    // status-only. See RIPR-SPEC-0076 diagnostics policy.
    let gap_artifact_report = validate_workspace_gap_artifact_report(
        &root,
        config.repo_config().languages().enabled(),
        config.repo_config(),
    );
    component_outcomes.push(cache_component_outcome(&gap_artifact_report.rejections));

    // #18061: the canonical delta applies only to the commit it compared. A
    // file left from another branch or an older head is disclosed as stale,
    // not projected onto the current checkout.
    let causal_subject = crate::app::causal_projection::CausalDeltaSubject::checkout_head(&root);
    let causal_projection = match CausalDeltaArtifact::read(&root, causal_subject.as_ref()) {
        Ok(CanonicalDeltaLoad::Loaded(projection)) => {
            component_outcomes.push(ComponentOutcome::complete(
                AnalysisComponent::CausalProjection,
            ));
            Some(projection)
        }
        Ok(CanonicalDeltaLoad::Absent) => None,
        Ok(CanonicalDeltaLoad::NotApplicable(reason)) => {
            component_outcomes.push(ComponentOutcome::failed(
                AnalysisComponent::CausalProjection,
                "causal_projection_stale",
                reason,
                true,
                CANONICAL_DELTA_RECOVERY,
            ));
            None
        }
        Err(error) => {
            component_outcomes.push(ComponentOutcome::failed(
                AnalysisComponent::CausalProjection,
                "causal_projection_unusable",
                format!("causal comparison artifact omitted from projection: {error}"),
                true,
                CANONICAL_DELTA_RECOVERY,
            ));
            None
        }
    };

    // Read, validate, and parse the gap decision ledger once per refresh so
    // the typed component outcome and the diagnostic projection share one
    // interpretation (#1939, #1997). An absent ledger is a normal state and
    // records no outcome.
    let (gap_ledger, gap_ledger_outcome) = load_gap_ledger_records(
        &root,
        config.repo_config().languages().enabled(),
        config.repo_config(),
    );
    if let Some(outcome) = gap_ledger_outcome {
        component_outcomes.push(outcome);
    }

    // Repo seam evidence diagnostics. Enabled by built-in defaults for the
    // saved-workspace editor model; explicit LSP options or repo policy can
    // still disable it for quieter or larger workspaces.
    //
    // Performance: `inventory_classified_seams_at_with_config` walks ALL
    // production Rust files — 336s cold / 31s warm on this repo — so it
    // MUST NOT run on the interactive did_open/did_save path. When
    // `defer_seam_inventory` is true the entire block is skipped and the
    // snapshot is marked `seams_deferred`. The explicit
    // `ripr.refreshDiagnostics` command sets `defer_seam_inventory = false`
    // to compute seams on demand (RIPR-SPEC-0105).
    //
    // Reliability: a seam-walk failure is downgraded to "no seam
    // diagnostics this refresh", not a hard failure. The opt-in
    // feature must not take down baseline Finding diagnostics if
    // some unrelated repo file confuses the walker. Caught by
    // chatgpt-codex on PR #241. The typed component outcome degrades the
    // shared run status to `limited` so the failure is visible on every
    // status surface (#1997).
    //
    // Seam diagnostics severity policy: structural grip-class signals,
    // not gap-record repair packets — the WARNING/INFORMATION mapping
    // is owned by SeverityConfig. When run is not full, seam WARNINGs
    // downgrade to INFORMATION. The exception is documented here.
    let seam_inventory_enabled = seam_inventory_enabled(config);
    let (raw_seams, repair_card_candidate_seams, seam_outcome) = if defer_seam_inventory {
        (
            Vec::new(),
            None,
            ComponentOutcome::deferred(
                AnalysisComponent::SeamInventory,
                "interactive_refresh_deferral",
                "run ripr.refreshDiagnostics for the full spot inventory",
            ),
        )
    } else if !seam_inventory_enabled {
        (Vec::new(), None, seam_inventory_not_enabled_outcome(config))
    } else {
        match inventory_classified_seams_at_with_config(&root, config.repo_config()) {
            // #7179 review: the repair-card sibling join needs the complete
            // raw inventory. A capped run can omit a nested same-kind sibling,
            // so the card projection fails closed (`None`) instead of binding
            // against an incomplete candidate set.
            Ok((seams, limit_info)) => {
                let truncated = limit_info.filter(|limit| limit.is_truncated());
                let repair_card_candidate_seams = truncated.is_none().then(|| seams.clone());
                let outcome = match truncated {
                    Some(limit) => ComponentOutcome::limited(
                        AnalysisComponent::SeamInventory,
                        "seam_inventory_truncated",
                        format!("analyzed {} of {} spots", limit.analyzed, limit.total),
                        true,
                        crate::app::task_first::WIDEN_SEAM_BUDGET,
                    ),
                    None => ComponentOutcome::complete(AnalysisComponent::SeamInventory),
                };
                (seams, repair_card_candidate_seams, outcome)
            }
            Err(err) => (
                Vec::new(),
                None,
                ComponentOutcome::failed(
                    AnalysisComponent::SeamInventory,
                    "seam_inventory_failed",
                    format!("repo-wide spot diagnostics skipped this refresh: {err}"),
                    true,
                    "retry ripr.refreshDiagnostics",
                ),
            ),
        }
    };
    component_outcomes.push(seam_outcome);
    if let Some(hold) = &output_stage_hold {
        hold.release();
    }

    // The shared run status is derived once from the findings, gap-artifact
    // state, scope, deferral, and the typed component outcomes (#1939,
    // #1997). A degraded optional component makes the run `limited` — never
    // a silent `full`.
    let status_findings = run_status_findings(&findings, &withheld_static_limits);
    let run_status = derive_run_status_with_outcome(
        &status_findings,
        &gap_artifact_report.rejections,
        &gap_artifact_report.artifacts,
        defer_seam_inventory,
        partial_scope.is_some(),
        &component_outcomes,
        analysis_outcome.as_ref(),
    );
    let is_full_run = run_status == "full";
    let finding_severity_full = finding_severity_run_is_full(
        &status_findings,
        &gap_artifact_report.rejections,
        &gap_artifact_report.artifacts,
        partial_scope.is_some(),
        &component_outcomes,
        analysis_outcome.as_ref(),
    );

    // The session analyzed the saved worktree (#3183), so the witness
    // command replays that diff source against the workspace root, the same
    // route `ripr.collectContext` ships (#5994).
    let navigation =
        crate::app::finding_navigation_with_worktree(&config.check_input(&root), None, false, true);
    let mut grouped = finding_diagnostics_by_uri_with_profile(
        &root,
        &findings,
        config.repo_config().severity(),
        finding_severity_full,
        FindingDiagnosticProjection::new(
            config.diagnostic_profile,
            &config.position_encoding,
            &origins,
        )
        .with_causal(causal_projection.as_ref())
        .with_analysis_outcome(analysis_outcome.as_ref())
        .with_navigation(Some(&navigation))
        .with_startable_python_findings(&startable_python_findings),
    )?;

    let classified_seams = raw_seams
        .into_iter()
        .filter(|entry| {
            // Drop entries that won't produce a published
            // diagnostic so `is_consistent` keeps counting
            // the snapshot accurately. URI-resolution
            // failures are silent here on purpose: they
            // are operational noise, not analysis errors.
            if diagnostic_severity_for_grip_class_with_config(
                entry.class,
                &config.repo_config().severity_for_file(entry.seam.file()),
            )
            .is_none()
            {
                return false;
            }
            let path = absolute_seam_path(&root, &entry.seam);
            let Ok(uri) = file_uri_for_path(&path) else {
                return false;
            };
            if let Some(mut diagnostic) = diagnostic_for_classified_seam_with_causal(
                &root,
                entry,
                &config.repo_config().severity_for_file(entry.seam.file()),
                causal_projection.as_ref(),
            ) {
                // Policy: limited/stale run downgrades seam WARNINGs to INFORMATION.
                if !is_full_run && diagnostic.severity == Some(DiagnosticSeverity::WARNING) {
                    diagnostic.severity = Some(DiagnosticSeverity::INFORMATION);
                }
                grouped.entry(uri).or_default().push(diagnostic);
                true
            } else {
                false
            }
        })
        .collect();

    // The ledger was already read, validated, and parsed once above; a degraded
    // ledger component means there are no records to project. Preview-only
    // records are the one non-full exception because the preview contract
    // requires visible, bounded advisory evidence rather than a silent zero.
    if should_project_gap_records(
        run_status,
        &status_findings,
        &gap_artifact_report.artifacts,
        &component_outcomes,
        gap_ledger.as_ref().map(|(_, records)| records.as_slice()),
    ) && let Some((ledger_path, records)) = &gap_ledger
    {
        append_gap_record_diagnostics_with_causal(
            &root,
            ledger_path,
            records,
            &mut grouped,
            causal_projection.as_ref(),
        );
    }

    // A changed file of a language whose adapter is not enabled was never
    // analyzed; say so on the file itself rather than leaving an empty list
    // that reads as clean (#10715).
    let unavailable_adapter = super::state::UnavailableAdapterCoverage::from_preview_advisories(
        &output.preview_language_advisories,
    );
    append_unavailable_language_diagnostics(
        &root,
        config,
        &unavailable_adapter,
        language_view.as_ref(),
        &mut grouped,
    );
    append_withheld_preview_diagnostics(
        &root,
        &findings,
        config,
        &origins,
        analysis_outcome.as_ref(),
        &mut grouped,
    );
    append_parse_failed_file_diagnostics(&root, analysis_outcome.as_ref(), &mut grouped);

    let batches = canonicalize_diagnostic_batches(
        grouped
            .into_iter()
            .map(|(uri, diagnostics)| DiagnosticBatch { uri, diagnostics })
            .collect(),
    );
    let diagnostics_by_uri: BTreeMap<Uri, Vec<Diagnostic>> = batches
        .iter()
        .map(|batch| (batch.uri.clone(), batch.diagnostics.clone()))
        .collect();
    let start_here = super::start_here::StartHere::select(&root, &findings, config.repo_config());
    let snapshot = AnalysisSnapshot {
        root,
        rust_consumed_sources: consumed_sources,
        input_identity: None,
        base,
        mode,
        refresh: RefreshMetadata::generated_now(),
        findings,
        analysis_outcome,
        diagnostic_profile: config.diagnostic_profile,
        classified_seams,
        repair_card_candidate_seams,
        gap_artifacts: gap_artifact_report.artifacts,
        gap_artifact_rejections: gap_artifact_report.rejections,
        harness_facts,
        diagnostics_by_uri: diagnostics_by_uri.into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: defer_seam_inventory,
        seam_inventory_on_full_refresh: seam_inventory_enabled,
        partial_scope,
        component_outcomes,
        out_of_scope_test_file_findings,
        owner_opt_out_findings,
        unavailable_adapter,
        untracked_routed_paths,
        // Filled by the refresh, which knows the open documents (#20388).
        open_untracked_paths: Default::default(),
        language_view,
        rust_diagnostic_origins: origins,
        start_here,
    };
    Ok(WorkspaceDiagnostics { snapshot, batches })
}

/// A candidate-actionable gap-class finding that the actionable profile
/// withheld from diagnostics because it carries no producer-backed fix route
/// (#11296 for preview languages, #11798 for every other language). Actionable
/// eligibility is NOT relaxed: this only names what
/// `finding_is_visible_in_profile` withheld. The `*_unknown` classes are
/// disclosed by their own set (#5276), so the sets are disjoint.
pub(super) fn finding_is_withheld_gap(finding: &Finding) -> bool {
    finding.is_candidate_actionable() && is_actionable_gap_class(&finding.class)
}

/// Every preview-language finding the actionable profile withholds from
/// diagnostics (#11296), including gap-class, `*_unknown`, and
/// static-limited preview evidence. An `exposed` finding is not withheld
/// evidence: there is no gap to show, so it never feeds the "not shown in
/// the editor" marker or count (#13636); the status's `resolved_findings`
/// names the gaps that became exposed.
pub(super) fn finding_is_withheld_preview_profile_finding(finding: &Finding) -> bool {
    finding.language_status == Some(LanguageStatus::Preview)
        && finding.is_candidate_actionable()
        && !matches!(finding.class, ExposureClass::Exposed)
        && !finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, finding)
}

/// The raw findings of unpublished canonical groups that are withheld gaps
/// under the actionable profile (#11296, #11798); empty for any other
/// profile. One owner for the editor marker and every disclosure count.
pub(super) fn withheld_gap_findings(
    profile: LspDiagnosticProfile,
    findings: &[Finding],
) -> Vec<&Finding> {
    if profile != LspDiagnosticProfile::Actionable {
        return Vec::new();
    }
    canonical_group_members(findings)
        .into_iter()
        .filter(|(primary, _)| !finding_is_visible_in_profile(profile, primary))
        .flat_map(|(_, members)| members)
        .filter(|finding| finding_is_withheld_gap(finding))
        .collect()
}

/// The preview-language findings the actionable profile withholds (#11296).
pub(super) fn withheld_preview_gap_findings(
    profile: LspDiagnosticProfile,
    findings: &[Finding],
) -> Vec<&Finding> {
    if profile != LspDiagnosticProfile::Actionable {
        return Vec::new();
    }
    canonical_group_members(findings)
        .into_iter()
        .filter(|(primary, _)| !finding_is_visible_in_profile(profile, primary))
        .flat_map(|(_, members)| members)
        .filter(|finding| finding_is_withheld_preview_profile_finding(finding))
        .collect()
}

/// The `*_unknown`-class findings the actionable profile withholds from
/// every diagnostic and gap-listing surface (RIPR-SPEC-0069; the exclusion
/// is locked by #4418 — missing static evidence is neither a diagnostic nor
/// a gap). #5276: they are disclosed, never published, so an agent can tell
/// "analysis complete, nothing to do" apart from "a finding exists but the
/// profile withholds it".
pub(super) fn finding_is_withheld_unknown(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::StaticUnknown
            | ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
    ) && finding.is_candidate_actionable()
}

/// The non-preview `*_unknown` findings of unpublished canonical groups under
/// the actionable profile (#17414). They feed only the passive per-file
/// marker, never a finding diagnostic or a gap listing: without the marker a
/// file whose only changed behavior ripr could not classify reads clean in
/// the editor, although `ripr check` leads with that finding. Preview-language
/// unknowns are already in `withheld_preview_gap_findings`.
pub(super) fn withheld_unknown_marker_findings(
    profile: LspDiagnosticProfile,
    findings: &[Finding],
) -> Vec<&Finding> {
    if profile != LspDiagnosticProfile::Actionable {
        return Vec::new();
    }
    canonical_group_members(findings)
        .into_iter()
        .filter(|(primary, _)| !finding_is_visible_in_profile(profile, primary))
        .flat_map(|(_, members)| members)
        .filter(|finding| {
            finding_is_withheld_unknown(finding)
                && finding.language_status != Some(LanguageStatus::Preview)
        })
        .collect()
}

/// The recovery every withheld-findings marker names (#18817): the profile
/// option as LSP clients spell it, the VS Code setting and the `ripr.toml`
/// key, plus the CLI route.
pub(super) const WITHHELD_FINDINGS_RECOVERY: &str = "to show them, set diagnosticProfile to full \
     (VS Code setting `ripr.diagnosticProfile`, or `[lsp] diagnostic_profile = \"full\"` in \
     ripr.toml) or run `ripr check`";

/// Ends a withheld-findings marker that stands for findings on several lines
/// (#21212): the marker sits on the one to read first.
pub(super) const WITHHELD_LEAD_LINE_NOTE: &str = ". Of these, look at this line first";

/// Most withheld-gap markers one analysis snapshot publishes (files in
/// path order). The budget exempts the marker, so the producer bounds it; the
/// status `withheld_findings` counts still disclose every withheld finding.
pub(super) const MAX_WITHHELD_PREVIEW_MARKERS: usize = 50;

/// One Hint on each file whose gap findings the actionable profile withheld
/// (#11296, #11798), so an empty list never reads as a clean file. It is
/// anchored on the withheld finding `ripr check` would lead with (#21212),
/// not on the topmost line, which is often one ripr could not classify. A preview-language file gets the
/// preview wording; every other file gets the static-gap wording under the
/// same governed code. It carries no finding identity, repair data, or
/// actionability, and the delivery budget exempts it.
fn append_withheld_preview_diagnostics(
    root: &Path,
    findings: &[Finding],
    config: &LspAnalysisConfig,
    origins: &crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
    analysis_outcome: Option<&AnalysisOutcome>,
    grouped: &mut BTreeMap<Uri, Vec<Diagnostic>>,
) {
    let mut by_file = BTreeMap::<PathBuf, Vec<&Finding>>::new();
    for finding in withheld_gap_findings(config.diagnostic_profile, findings) {
        by_file
            .entry(finding.probe.location.file.clone())
            .or_default()
            .push(finding);
    }
    for finding in withheld_preview_gap_findings(config.diagnostic_profile, findings) {
        if finding_is_withheld_gap(finding) {
            continue;
        }
        by_file
            .entry(finding.probe.location.file.clone())
            .or_default()
            .push(finding);
    }
    for finding in withheld_unknown_marker_findings(config.diagnostic_profile, findings) {
        by_file
            .entry(finding.probe.location.file.clone())
            .or_default()
            .push(finding);
    }
    // Full also withholds parse-failed rows: switching profiles is not their
    // recovery. The parse-failure marker owns that file's disclosure (#13374).
    by_file.retain(|file, _| !file_has_parse_failure(root, file, analysis_outcome));
    // One shared bound (#13442): markers are reserved first (one per file, at
    // most the cap), rows only spend what remains, so markers plus rows never
    // exceed `MAX_WITHHELD_PREVIEW_MARKERS`.
    let marked_files = by_file.len().min(MAX_WITHHELD_PREVIEW_MARKERS);
    let mut rows_left = MAX_WITHHELD_PREVIEW_MARKERS - marked_files;
    for (file, mut members) in by_file.into_iter().take(MAX_WITHHELD_PREVIEW_MARKERS) {
        members.sort_by(|a, b| {
            (a.probe.location.line, a.probe.location.column, &a.id).cmp(&(
                b.probe.location.line,
                b.probe.location.column,
                &b.id,
            ))
        });
        let Some(lead) = crate::output::human::lead_finding(&members, root, config.repo_config())
            .or_else(|| members.first().copied())
        else {
            continue;
        };
        let Ok(uri) = file_uri_for_path(&absolute_finding_path(root, lead)) else {
            continue;
        };
        let anchor = diagnostic_for_finding_with_causal(
            root,
            lead,
            config.repo_config().severity(),
            None,
            &config.position_encoding,
            origins,
        );
        let language = lead.language.map(|language| language.as_str());
        let count = members.len();
        // #18817: name the setting each client actually has, in the words
        // the analysis-complete log already uses; `diagnosticProfile: full`
        // read as a VS Code setting that does not exist.
        let recovery = WITHHELD_FINDINGS_RECOVERY;
        let path = display_repo_path(root, &file).to_string();
        let mut marker = if finding_is_withheld_preview_profile_finding(lead) {
            withheld_preview_diagnostic(anchor.range, language, count, recovery, &path)
        } else {
            let mut classes = members
                .iter()
                .map(|finding| finding.class.as_str())
                .collect::<Vec<_>>();
            classes.sort_unstable();
            classes.dedup();
            withheld_static_gap_diagnostic(anchor.range, count, &classes, recovery, &path)
        };
        if members
            .iter()
            .any(|member| member.probe.location.line != lead.probe.location.line)
        {
            marker.message.push_str(WITHHELD_LEAD_LINE_NOTE);
        }
        let marker = marker_with_anchor_line_level(marker, &anchor);
        let marker_range = marker.range;
        let entry = grouped.entry(uri).or_default();
        let marker_index = entry.len();
        entry.push(marker);
        // Name WHICH preview changes lack a visible gap (#13442): one passive
        // row per distinct changed line, bounded per snapshot by the same cap.
        // Findings on one line aggregate into a single row (count + classes).
        let mut by_line = BTreeMap::<usize, Vec<&Finding>>::new();
        for member in members
            .iter()
            .filter(|member| finding_is_withheld_preview_profile_finding(member))
        {
            by_line
                .entry(member.probe.location.line)
                .or_default()
                .push(member);
        }
        for line_members in by_line.into_values() {
            let Some(representative) = line_members.first() else {
                continue;
            };
            let range = diagnostic_for_finding_with_causal(
                root,
                representative,
                config.repo_config().severity(),
                None,
                &config.position_encoding,
                origins,
            )
            .range;
            let row = withheld_preview_row_diagnostic(range, &line_members, &path);
            // One hint per range (#15315): the marker is anchored on one
            // withheld finding, so that line's row would stack a second
            // hint on the same range. Fold the row into the marker instead;
            // it spends no row slot because it adds no diagnostic.
            if range == marker_range
                && let Some(marker) = entry.get_mut(marker_index)
                && fold_withheld_preview_row_into_marker(marker, &row)
            {
                continue;
            }
            if rows_left == 0 {
                break;
            }
            entry.push(row);
            rows_left -= 1;
        }
    }
}

/// Fold the per-line row that shares the file marker's range into the marker
/// (#15315): the marker keeps its file-level count, recovery and
/// `preview_findings_withheld` kind, gains the row's line naming in its text,
/// and records the row's class summary under `data.line`. Still passive: no
/// finding id, repair, witness or actionability data is added. Only a
/// preview marker absorbs a row: any other marker (the static-gap
/// `gap_findings_withheld` disclosure) is left untouched and the call
/// returns `false`, so the caller keeps the row as its own diagnostic.
fn fold_withheld_preview_row_into_marker(marker: &mut Diagnostic, row: &Diagnostic) -> bool {
    let is_preview_marker = marker
        .data
        .as_ref()
        .and_then(|data| data.get("kind"))
        .and_then(serde_json::Value::as_str)
        == Some("preview_findings_withheld");
    if !is_preview_marker {
        return false;
    }
    let row_body = row
        .message
        .split_once(": ")
        .map_or(row.message.as_str(), |(_, body)| body);
    marker.message = format!("{}. This line: {row_body}", marker.message);
    if let (Some(serde_json::Value::Object(marker_data)), Some(row_data)) =
        (marker.data.as_mut(), row.data.as_ref())
    {
        marker_data.insert(
            "line".to_string(),
            serde_json::json!({
                "class": row_data.get("class"),
                "classes": row_data.get("classes"),
                "count": row_data.get("count"),
            }),
        );
    }
    true
}

/// A passive per-line disclosure for one withheld preview finding (#13442).
/// Static vocabulary only; it is deliberately not a gap: no finding id,
/// repair, witness, or `preview_actionability` data, and never Warning.
pub(super) fn withheld_preview_row_diagnostic(
    range: Range,
    line_findings: &[&Finding],
    path: &str,
) -> Diagnostic {
    let Some(finding) = line_findings.first().copied() else {
        return Diagnostic::default();
    };
    let mut classes = line_findings
        .iter()
        .map(|member| member.class.as_str())
        .collect::<Vec<_>>();
    classes.sort_unstable();
    classes.dedup();
    // #19689: the message names each class in plain words (the vocabulary of
    // the Rust withheld marker); `data.class`/`data.classes` keep the tokens.
    let mut phrases = Vec::<&str>::new();
    for member in line_findings {
        let phrase = withheld_preview_wording::class_phrase(&member.class);
        if !phrases.contains(&phrase) {
            phrases.push(phrase);
        }
    }
    let phrase_list = phrases.join(" or ");
    let count = line_findings.len();
    let language = finding.language.map_or("preview-language", |l| l.as_str());
    // Distinct subjects on the line, in finding order, bounded (#13442).
    let mut subjects = Vec::<String>::new();
    for member in line_findings {
        let subject = member.probe.owner.as_ref().map_or_else(
            || {
                let line = member
                    .probe
                    .expression
                    .trim_start()
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim();
                let clipped: String = line.chars().take(60).collect();
                if clipped.is_empty() {
                    "this changed line".to_string()
                } else {
                    format!("`{clipped}`")
                }
            },
            |owner| format!("`{}`", withheld_preview_wording::owner_name(&owner.0)),
        );
        if !subjects.contains(&subject) {
            subjects.push(subject);
        }
    }
    let extra = subjects.len().saturating_sub(3);
    subjects.truncate(3);
    let mut subject = subjects.join(", ");
    if extra > 0 {
        subject.push_str(&format!(", +{extra} more"));
    }
    Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::HINT),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: if count == 1 {
            format!("preview {language}: {phrase_list} for {subject}, not an actionable gap")
        } else {
            format!(
                "preview {language}: {phrase_list} for {subject} ({count} changes on this line), not an actionable gap"
            )
        },
        data: Some(serde_json::json!({
            "kind": "preview_finding_withheld",
            "limitation": "actionable_profile_withheld_preview",
            "language": language,
            "class": finding.class.as_str(),
            "classes": classes,
            "count": count,
            "path": path,
        })),
        ..Default::default()
    }
}

/// #6799: a withheld-findings marker borrows its anchor finding's range, so
/// it also borrows the producer's word on whether that range is line-level.
/// A coarse anchor's 0..120 span must not read as a column-precise marker,
/// and a capped precise anchor keeps its hover end on the marker too.
pub(super) fn marker_with_anchor_line_level(
    mut marker: Diagnostic,
    anchor: &Diagnostic,
) -> Diagnostic {
    let line_level = super::hover::is_line_level_diagnostic(anchor);
    let hover_end = anchor
        .data
        .as_ref()
        .and_then(|data| data.get("hover_end_character"))
        .cloned();
    if let Some(data) = marker
        .data
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        data.insert(
            "line_level".to_string(),
            serde_json::Value::Bool(line_level),
        );
        if let Some(end) = hover_end {
            data.insert("hover_end_character".to_string(), end);
        }
    }
    marker
}

/// The marker for a non-preview file whose gap findings the actionable
/// profile withheld (#11798), e.g. a changed function no test calls. Static
/// vocabulary only: it reports that no static test path was found or that the
/// static evidence is weak, never a runtime outcome.
pub(super) fn withheld_static_gap_diagnostic(
    range: Range,
    count: usize,
    classes: &[&str],
    recovery: &str,
    path: &str,
) -> Diagnostic {
    // #17414: the marker also discloses withheld `*_unknown` findings, which
    // are neither a missing test path nor weak evidence; the wording and the
    // typed kind say which share the file holds.
    let is_unknown = |class: &&str| class.ends_with("_unknown");
    let has_unknown = classes.iter().any(is_unknown);
    let has_gap = classes.iter().any(|class| !is_unknown(class));
    let (subject, kind, limitation) = match (has_gap, has_unknown) {
        (false, true) => (
            "where ripr could not tell from reading the code whether tests would notice the change",
            "unknown_findings_withheld",
            "actionable_profile_withheld_unknown",
        ),
        (true, true) => (
            "with no static test path found, weak static evidence, or unclear static evidence",
            "gap_findings_withheld",
            "actionable_profile_withheld_gap",
        ),
        _ => (
            "with no static test path found or weak static evidence",
            "gap_findings_withheld",
            "actionable_profile_withheld_gap",
        ),
    };
    Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::HINT),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "ripr: {count} changed-behavior finding(s) {subject}, hidden by the actionable \
             profile; {recovery}"
        ),
        // Deliberately no `delivery_eligible`, `finding_id`, repair, witness
        // or `preview_actionability` data: this is a passive limitation.
        data: Some(serde_json::json!({
            "kind": kind,
            "limitation": limitation,
            "classes": classes,
            "withheld_count": count,
            "recovery": recovery,
            "path": path,
        })),
        ..Default::default()
    }
}

pub(super) fn withheld_preview_diagnostic(
    range: Range,
    language: Option<&str>,
    count: usize,
    recovery: &str,
    path: &str,
) -> Diagnostic {
    // Without a language the label is the bare "preview-language", never
    // "preview preview-language".
    let label = language.map_or_else(
        || "preview-language".to_string(),
        |language| format!("preview {language}"),
    );
    Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::HINT),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!("preview: {count} {label} finding(s) not shown in the editor; {recovery}"),
        // Deliberately no `delivery_eligible`, `finding_id`, repair, witness
        // or `preview_actionability` data: this is a passive limitation.
        data: Some(serde_json::json!({
            "kind": "preview_findings_withheld",
            "limitation": "actionable_profile_withheld_preview",
            "language": language.unwrap_or("preview-language"),
            "withheld_count": count,
            "recovery": recovery,
            "path": path,
        })),
        ..Default::default()
    }
}

/// One Information diagnostic on each changed file whose language adapter is
/// not enabled (#10715). The file was not analyzed, so the editor must not
/// end on an empty list that reads as a clean file; the message says so and
/// names the recovery. The typed reason stays in `data`, matching the
/// `language_adapter_unavailable` limitation `check` and MCP report.
fn append_unavailable_language_diagnostics(
    root: &Path,
    config: &super::config::LspAnalysisConfig,
    coverage: &super::state::UnavailableAdapterCoverage,
    view: Option<&LanguageCompletenessView>,
    grouped: &mut BTreeMap<Uri, Vec<Diagnostic>>,
) {
    let nested_suffix = coverage
        .nested_python_disclosure(root)
        .map(|disclosure| disclosure.lsp_notice_suffix());
    for path in &coverage.named_paths {
        let Some(language) = coverage.not_enabled_language(Path::new(path), view) else {
            continue;
        };
        let Ok(uri) = file_uri_for_path(&root.join(path)) else {
            continue;
        };
        let suffix = if language == crate::domain::LanguageId::Python {
            nested_suffix.as_deref()
        } else {
            None
        };
        grouped
            .entry(uri)
            .or_default()
            .push(language_not_analyzed_diagnostic(
                language, path, config, suffix,
            ));
    }
}

/// True when `limitation` is a per-file "could not parse or read this file"
/// failure: a Rust syntax error or nesting refusal, Rust non-UTF-8 source, or
/// a Python syntax error, identified by the producer-owned recovery text. Other
/// per-file `producer_failure`s (an internal classification error, a missing
/// Python identity context) are not parse failures and stay unnamed. The code
/// lens and the file marker both key on this one predicate (#11799).
pub(super) fn limitation_is_file_parse_failure(
    limitation: &crate::analysis_outcome::AnalysisLimitation,
) -> bool {
    use crate::analysis_outcome::{AnalysisLimitationKind, AnalysisStage};
    if limitation.producer_stage != AnalysisStage::LanguageAdapter || limitation.path.is_none() {
        return false;
    }
    let recovery = limitation.recovery.detail.as_str();
    match limitation.kind {
        AnalysisLimitationKind::ProducerFailure => matches!(
            recovery,
            crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY
                | crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY
                | crate::analysis_outcome::RUST_NOT_UTF8_RECOVERY
                | crate::analysis_outcome::PYTHON_PARSE_FAILURE_RECOVERY
                | crate::analysis_outcome::PYTHON_PEP758_EXCEPT_RECOVERY
        ),
        // The TypeScript/JavaScript producer's parse failure (#13371). Other
        // `language_scope_unsupported` limitations (a read refusal, a
        // non-UTF-8 file) carry different recovery text and stay unnamed.
        AnalysisLimitationKind::LanguageScopeUnsupported => {
            recovery == crate::analysis_outcome::TYPESCRIPT_PARSE_FAILURE_RECOVERY
        }
        _ => false,
    }
}

/// The diagnostic, accounting and lens projections share the same file match.
/// The parse-failure meaning remains owned by the producer predicate above.
pub(super) fn file_has_parse_failure(
    root: &Path,
    file: &Path,
    outcome: Option<&AnalysisOutcome>,
) -> bool {
    file_parse_failure_limitation(root, file, outcome).is_some()
}

/// True when the file's parse-failure limitation is the
/// `rust_nesting_budget` decline rather than a syntax error (#13660). A file
/// that also carries a real parse failure is not a nesting decline.
pub(super) fn file_parse_failure_is_nesting_budget(
    root: &Path,
    file: &Path,
    outcome: Option<&AnalysisOutcome>,
) -> bool {
    file_parse_failure_limitation(root, file, outcome).is_some_and(|limitation| {
        limitation.recovery.detail == crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY
    })
}

fn file_parse_failure_limitation<'a>(
    root: &Path,
    file: &Path,
    outcome: Option<&'a AnalysisOutcome>,
) -> Option<&'a crate::analysis_outcome::AnalysisLimitation> {
    let relative = if file.is_absolute() {
        file.strip_prefix(root).ok()?
    } else {
        file
    };
    let path = crate::analysis_outcome::normalize_portable_analysis_path(
        relative.to_string_lossy().as_ref(),
    )
    .ok()?;
    // Prefer a real parse failure over a nesting-budget decline for one path.
    outcome?
        .limitations
        .iter()
        .filter(|limitation| {
            limitation_is_file_parse_failure(limitation)
                && limitation.path.as_deref() == Some(path.as_str())
        })
        .min_by_key(|limitation| {
            limitation.recovery.detail == crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY
        })
}

/// One Information diagnostic on each changed file the language adapter could
/// not parse (#11799). The analysis then read the file lexically, so an empty
/// list for it is not a clean result; say so on the file with the limitation's
/// own next step. A passive disclosure under the governed not-analyzed code:
/// no finding identity, repair data or actionability. At most
/// `MAX_WITHHELD_PREVIEW_MARKERS` files (path order) are marked and the cut is
/// silent: past 50 unparseable files only `ripr/analysisStatus` carries the
/// remaining limitations.
pub(super) fn append_parse_failed_file_diagnostics(
    root: &Path,
    outcome: Option<&AnalysisOutcome>,
    grouped: &mut BTreeMap<Uri, Vec<Diagnostic>>,
) {
    let Some(outcome) = outcome else {
        return;
    };
    let mut by_path = BTreeMap::<&str, (&str, &str)>::new();
    for limitation in &outcome.limitations {
        if !limitation_is_file_parse_failure(limitation) {
            continue;
        }
        if let Some(path) = limitation.path.as_deref() {
            by_path.entry(path).or_insert((
                limitation.kind.as_str(),
                limitation.recovery.detail.as_str(),
            ));
        }
    }
    for (path, (kind, recovery)) in by_path.into_iter().take(MAX_WITHHELD_PREVIEW_MARKERS) {
        let Ok(uri) = file_uri_for_path(&root.join(path)) else {
            continue;
        };
        grouped
            .entry(uri)
            .or_default()
            .push(file_parse_failed_diagnostic(path, kind, recovery));
    }
}

/// The marker for one changed file the language adapter could not parse.
pub(super) fn file_parse_failed_diagnostic(path: &str, kind: &str, recovery: &str) -> Diagnostic {
    Diagnostic {
        range: Range::default(),
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "ripr could not fully parse this file, so findings and related tests for it can \
             be missing; having no findings here does not mean it is clean. Next step: \
             {recovery}"
        ),
        data: Some(serde_json::json!({
            // Producer delivery stamp (#4325 model), as for the adapter-not-enabled marker.
            "delivery_eligible": true,
            "kind": "file_parse_failed",
            "limitation": kind,
            "not_analyzed_reason": "file_parse_failed",
            "recovery": recovery,
            "path": path,
        })),
        ..Default::default()
    }
}

/// The marker for one changed file of a language whose adapter is not enabled.
pub(super) fn language_not_analyzed_diagnostic(
    language: LanguageId,
    path: &str,
    config: &super::config::LspAnalysisConfig,
    nested_python_suffix: Option<&str>,
) -> Diagnostic {
    let recovery = super::backend::language_adapter_not_enabled_recovery(language, Some(config), 1);
    let nested = nested_python_suffix.unwrap_or("");
    let name = language.as_str();
    Diagnostic {
        range: Range::default(),
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "ripr did not analyze this file: the {name} adapter is not enabled, so having no \
             findings here does not mean it is clean. Fix: {recovery}.{nested}"
        ),
        data: Some(serde_json::json!({
            // Producer delivery stamp (#4325 model): the governed code is an
            // identity, not an eligibility authority, so without this the
            // delivery budget profile-filters the marker out of push and pull.
            "delivery_eligible": true,
            "kind": "language_not_analyzed",
            "limitation": "language_adapter_unavailable",
            "not_analyzed_reason": "language_adapter_not_enabled",
            "language": name,
            "recovery": recovery,
            "path": path,
        })),
        ..Default::default()
    }
}

/// Decide whether the validated gap ledger is safe to project into the editor.
///
/// A full run may project any valid ledger. A limited run may project only a
/// preview-only ledger when the limitation itself is preview/static evidence
/// and no other component degraded. This keeps preview diagnostics visible
/// while preserving the fail-closed suppression policy for stale, rejected,
/// incomplete, partial, and operationally degraded runs.
/// Findings the run status is derived from: the projected findings plus any
/// withheld finding that carries a static limit (#14136). Borrowed when
/// nothing was withheld.
fn run_status_findings<'a>(
    projected: &'a [Finding],
    withheld_static_limits: &[Finding],
) -> std::borrow::Cow<'a, [Finding]> {
    if withheld_static_limits.is_empty() {
        return std::borrow::Cow::Borrowed(projected);
    }
    let mut all = projected.to_vec();
    all.extend_from_slice(withheld_static_limits);
    std::borrow::Cow::Owned(all)
}

fn should_project_gap_records(
    run_status: &str,
    findings: &[Finding],
    gap_artifacts: &[super::gap_artifacts::ValidatedGapArtifact],
    component_outcomes: &[ComponentOutcome],
    records: Option<&[GapRecord]>,
) -> bool {
    if run_status == "full" {
        return records.is_some_and(|records| !records.is_empty());
    }
    if run_status != "limited" || component_outcomes.iter().any(ComponentOutcome::is_degraded) {
        return false;
    }
    let Some(records) = records else {
        return false;
    };
    if records.is_empty()
        || !records
            .iter()
            .all(|record| record.language_status == "preview")
    {
        return false;
    }

    let preview_limitation = findings.iter().any(|finding| {
        finding.static_limit_kind.is_some()
            && finding.language_status == Some(LanguageStatus::Preview)
    }) || gap_artifacts
        .iter()
        .any(|artifact| artifact.has_static_limit() && artifact.is_preview());
    let all_static_limitations_are_preview = findings.iter().all(|finding| {
        finding.static_limit_kind.is_none()
            || finding.language_status == Some(LanguageStatus::Preview)
    }) && gap_artifacts
        .iter()
        .all(|artifact| !artifact.has_static_limit() || artifact.is_preview());

    preview_limitation && all_static_limitations_are_preview
}

/// Run workspace diagnostics with a token installed for synchronous analysis
/// checkpoints and an optional producer progress sink for the work-done
/// stage bridge (#4811). The ordinary entry point remains token-free for
/// CLI and test callers that are not owned by an LSP refresh.
pub(super) fn workspace_diagnostics_with_config_and_cancellation(
    root: &Path,
    config: &LspAnalysisConfig,
    defer_seam_inventory: bool,
    cancellation: &AnalysisCancellationToken,
    open_rust_index_paths: &std::collections::BTreeSet<std::path::PathBuf>,
    progress_sink: Option<&dyn crate::app::AnalysisProgressSink>,
) -> Result<WorkspaceDiagnostics, WorkspaceAnalysisFailure> {
    crate::analysis::cancellation::with_token(cancellation, || {
        workspace_diagnostics_with_config_and_open_rust_paths_and_progress(
            root,
            config,
            defer_seam_inventory,
            open_rust_index_paths,
            progress_sink,
        )
    })
}

/// The committed snapshot for a diff-load git invocation timeout (#2303).
///
/// A git invocation that exceeded the configured cooperative deadline means
/// the refresh could not establish what changed, so the snapshot carries
/// ZERO findings — but it is committed (not dropped) so the typed component
/// outcome can disclose the degradation on every status surface: one failed
/// `diff` outcome with kind `git_invocation_timeout`,
/// `findings_trustworthy: false`, and the `ripr.refreshDiagnostics` recovery
/// route. The shared run-status derivation turns the degraded component into
/// `limited` (no new run-status string). Pure so the conversion contract is
/// testable without a hung git.
fn workspace_analysis_error_diagnostics(
    root: &Path,
    config: &LspAnalysisConfig,
    defer_seam_inventory: bool,
    error: CoreError,
) -> Result<WorkspaceDiagnostics, WorkspaceAnalysisFailure> {
    // #2303 / #4859: the current tuple-bearing check reaches this guard
    // before any Display boundary. Context preserves the timeout family.
    if error.is_git_invocation_timeout() {
        return Ok(git_timeout_limited_diagnostics(
            root,
            config,
            defer_seam_inventory,
            error,
        ));
    }
    // #4861: classify the typed diff-scope family before Display; repo scope
    // guards stay on the legacy no-snapshot `Err` path until a sibling slice
    // types them.
    if error.is_diff_scope_oversized() {
        return Ok(oversized_diff_limited_diagnostics(
            root,
            config,
            defer_seam_inventory,
            error.to_string(),
        ));
    }
    // The typed family survives `with_context`; classify before the Display
    // boundary so the wire never depends on message wording (#6740).
    let kind = if error.check_failure_kind() == Some(CheckFailureKind::BaseUnresolvable) {
        AnalysisFailureKind::BaseUnresolvable
    } else {
        AnalysisFailureKind::AnalysisError
    };
    let git_timeout = Some(config.git_timeout);
    let next_step = if kind == AnalysisFailureKind::BaseUnresolvable {
        crate::analysis::editor_next_step_for_unresolved_base(
            root,
            config.base_ref.as_deref(),
            git_timeout,
        )
    } else {
        crate::analysis::editor_next_step_outside_git(root, git_timeout)
    };
    // `ripr lsp` takes its root from `initialize`, so a root remedy names
    // the editor workspace instead of the CLI `--root` flag (#16964).
    let message: String = error.with_context("workspace analysis failed").into();
    Err(WorkspaceAnalysisFailure {
        message: crate::analysis::editor_root_remedies(&message),
        kind,
        next_step,
    })
}

/// A workspace analysis failure carrying the wire failure kind chosen at the
/// typed `CoreError` boundary, so the backend reports it without re-reading
/// the message text (#6740).
#[derive(Debug)]
pub(super) struct WorkspaceAnalysisFailure {
    pub(super) message: String,
    pub(super) kind: AnalysisFailureKind,
    pub(super) next_step: Option<String>,
}

impl WorkspaceAnalysisFailure {
    /// A failure whose cause no Git fact explains, so it names no step.
    pub(super) fn new(kind: AnalysisFailureKind, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind,
            next_step: None,
        }
    }
}

impl std::fmt::Display for WorkspaceAnalysisFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<String> for WorkspaceAnalysisFailure {
    fn from(message: String) -> Self {
        Self::new(AnalysisFailureKind::AnalysisError, message)
    }
}

impl From<WorkspaceAnalysisFailure> for String {
    fn from(failure: WorkspaceAnalysisFailure) -> Self {
        failure.message
    }
}

fn git_timeout_limited_diagnostics(
    root: &Path,
    config: &LspAnalysisConfig,
    defer_seam_inventory: bool,
    error: CoreError,
) -> WorkspaceDiagnostics {
    let kind = error
        .git_invocation_timeout_kind()
        .unwrap_or(crate::git::GIT_INVOCATION_TIMEOUT_PREFIX);
    let message = error.to_string();
    let component_outcomes = vec![ComponentOutcome::failed(
        AnalysisComponent::Diff,
        kind,
        message,
        false,
        "retry ripr.refreshDiagnostics",
    )];
    let snapshot = AnalysisSnapshot {
        root: root.to_path_buf(),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        base: config.base_ref.clone(),
        mode: config.mode.clone(),
        refresh: RefreshMetadata::generated_now(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: config.diagnostic_profile,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        // Limited runs disclose the run-status limitation instead of
        // harness facts; the next full refresh repopulates them (#3605).
        // NotRegistered vs UnavailableLimitedRun stays resolvable here
        // because the config is authoritative for registration presence.
        harness_facts: if config.repo_config().analysis().test_harnesses().is_empty() {
            HarnessFactsOnSnapshot::NotRegistered
        } else {
            HarnessFactsOnSnapshot::UnavailableLimitedRun
        },
        diagnostics_by_uri: BTreeMap::new().into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: defer_seam_inventory,
        seam_inventory_on_full_refresh: seam_inventory_enabled(config),
        partial_scope: None,
        component_outcomes,
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: super::state::UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    };
    WorkspaceDiagnostics {
        snapshot,
        batches: Vec::new(),
    }
}

/// #2299: the fail-closed diff-scope guard (`diff_scope_oversized: …`)
/// becomes a committed limited snapshot instead of a dropped refresh. The
/// snapshot carries ONE workspace-scoped warning diagnostic — the in-editor
/// signal the issue requires — anchored at the workspace root URI with a
/// zero-width start-of-document range, plus one typed failed `diff`
/// outcome with `findings_trustworthy: false`; the shared run-status
/// derivation turns the degraded component into `limited` (no new
/// run-status string). The diagnostic message is the guard error's first
/// line, already bounded and carrying the actual counts and split guidance.
/// The warning is published through the ordinary batch channel: the batches
/// are the authority and `diagnostics_by_uri` is derived from them, so the
/// publication invariant checked by `prepare_refresh_transaction`
/// (`snapshot.diagnostics_by_uri == diagnostics_by_uri_from_batches`) holds
/// by construction (#4325). The producer also stamps the ordinary
/// `delivery_eligible` signal on the warning (the same producer-owned stamp
/// profile-admitted findings carry), because the delivery budget admits only
/// explicit producer signals and fails closed on missing data — without the
/// stamp the warning would be profile-filtered out of both the push
/// publication and the pull report (#4325). Pure so the conversion contract
/// is testable without an oversized diff.
pub(super) fn oversized_diff_limited_diagnostics(
    root: &Path,
    config: &LspAnalysisConfig,
    defer_seam_inventory: bool,
    message: String,
) -> WorkspaceDiagnostics {
    let component_outcomes = vec![ComponentOutcome::failed(
        AnalysisComponent::Diff,
        crate::diff_scope_guard::DIFF_SCOPE_OVERSIZED_KIND,
        message.clone(),
        false,
        "split the diff or raise the guarded budget as the diagnostic message names",
    )];
    let batches = match super::uri::file_uri_for_path(root) {
        Ok(root_uri) => {
            let first_line = message.lines().next().unwrap_or(&message);
            let bounded_message: String = first_line.chars().take(500).collect();
            canonicalize_diagnostic_batches(vec![DiagnosticBatch {
                uri: root_uri,
                diagnostics: vec![Diagnostic {
                    range: tower_lsp_server::ls_types::Range::default(),
                    severity: Some(DiagnosticSeverity::WARNING),
                    code: Some(NumberOrString::String(
                        super::diagnostic_catalog::DIFF_SCOPE_OVERSIZED_CODE.to_string(),
                    )),
                    code_description: None,
                    source: Some("ripr".to_string()),
                    message: bounded_message,
                    related_information: None,
                    tags: None,
                    // Producer authority (RIPR-SPEC-0126), same stamp as
                    // profile-admitted findings: the delivery budget reads
                    // this explicit signal after the gap/seam/preview
                    // authorities and fails closed without it, so the
                    // governed code alone admits nothing.
                    data: Some(serde_json::json!({
                        "delivery_eligible": true,
                    })),
                }],
            }])
        }
        Err(_) => Vec::new(),
    };
    let diagnostics_by_uri: BTreeMap<Uri, Vec<Diagnostic>> = batches
        .iter()
        .map(|batch| (batch.uri.clone(), batch.diagnostics.clone()))
        .collect();
    let snapshot = AnalysisSnapshot {
        root: root.to_path_buf(),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        base: config.base_ref.clone(),
        mode: config.mode.clone(),
        refresh: RefreshMetadata::generated_now(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: config.diagnostic_profile,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        // Limited runs disclose the run-status limitation instead of
        // harness facts; the next full refresh repopulates them (#3605).
        // NotRegistered vs UnavailableLimitedRun stays resolvable here
        // because the config is authoritative for registration presence.
        harness_facts: if config.repo_config().analysis().test_harnesses().is_empty() {
            HarnessFactsOnSnapshot::NotRegistered
        } else {
            HarnessFactsOnSnapshot::UnavailableLimitedRun
        },
        diagnostics_by_uri: diagnostics_by_uri.into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: defer_seam_inventory,
        seam_inventory_on_full_refresh: seam_inventory_enabled(config),
        partial_scope: None,
        component_outcomes,
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: super::state::UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    };
    WorkspaceDiagnostics { snapshot, batches }
}

/// Compute the run status from findings, gap-artifact rejections, and the
/// shared component outcomes.
/// Shared run-status derivation from the raw ingredients. Both
/// `backend::workspace_status_run_status` (for workspace status) and
/// `diagnostics::snapshot_run_status` (for diagnostic severity) call
/// this to avoid drift between the two surfaces (#1939). The typed
/// component outcomes (#1997, RIPR-SPEC-0141) are part of the same single
/// derivation: a degraded optional component (`limited`/`failed`) makes the
/// run `limited` — this is the ONLY run-status aggregation on the LSP path.
///
/// Returns `"full"`, `"stale"`, `"cache_limited"`, `"limited"`,
/// `"limited_partial_scope"`, `"limited_incomplete_input"`, or
/// `"seams_deferred"`. `"seams_deferred"` is
/// returned when `defer_seam_inventory` is `true` and no other limitation
/// applies; it is a member of the `limited` family for seam-downgrade and
/// gap-suppression policy purposes (finding severity: see
/// `finding_severity_run_is_full`). `"limited_partial_scope"` (RIPR-PROP-0019) is returned
/// when the run analyzed a bounded partition of an over-budget diff; the
/// run-level scope limitation dominates per-finding static limitations.
#[cfg(test)]
pub(super) fn derive_run_status(
    findings: &[Finding],
    rejections: &[GapArtifactRejection],
    gap_artifacts: &[super::gap_artifacts::ValidatedGapArtifact],
    defer_seam_inventory: bool,
    has_partial_scope: bool,
    component_outcomes: &[ComponentOutcome],
) -> &'static str {
    derive_run_status_with_outcome(
        findings,
        rejections,
        gap_artifacts,
        defer_seam_inventory,
        has_partial_scope,
        component_outcomes,
        None,
    )
}

/// #17338: whether finding diagnostics keep their configured severity, or
/// downgrade WARNING to INFORMATION under the limited-run policy
/// (RIPR-SPEC-0076).
///
/// Finding diagnostics come from the diff-scoped pass, which is complete
/// whether or not the repo-wide seam inventory ran (RIPR-SPEC-0105), and every
/// seam-inventory outcome records `findings_trustworthy`. So this is the one
/// run-status derivation with the seam-inventory component and its interactive
/// deferral left out: the same finding keeps one severity on open/save and after
/// an explicit refresh. Seam diagnostics, gap-record suppression and the
/// disclosed run status still use the full derivation.
pub(super) fn finding_severity_run_is_full(
    findings: &[Finding],
    rejections: &[GapArtifactRejection],
    gap_artifacts: &[super::gap_artifacts::ValidatedGapArtifact],
    has_partial_scope: bool,
    component_outcomes: &[ComponentOutcome],
    analysis_outcome: Option<&AnalysisOutcome>,
) -> bool {
    let without_seam_inventory = component_outcomes
        .iter()
        .filter(|outcome| outcome.component != AnalysisComponent::SeamInventory)
        .cloned()
        .collect::<Vec<_>>();
    derive_run_status_with_outcome(
        findings,
        rejections,
        gap_artifacts,
        false,
        has_partial_scope,
        &without_seam_inventory,
        analysis_outcome,
    ) == "full"
}

pub(super) fn derive_run_status_with_outcome(
    findings: &[Finding],
    rejections: &[GapArtifactRejection],
    gap_artifacts: &[super::gap_artifacts::ValidatedGapArtifact],
    defer_seam_inventory: bool,
    has_partial_scope: bool,
    component_outcomes: &[ComponentOutcome],
    analysis_outcome: Option<&AnalysisOutcome>,
) -> &'static str {
    if rejections.iter().any(|r| {
        matches!(
            r,
            GapArtifactRejection::StaleArtifact
                | GapArtifactRejection::StaleSubject(_)
                | GapArtifactRejection::StaleCorpus
        )
    }) {
        return "stale";
    }
    if !rejections.is_empty() {
        return "cache_limited";
    }
    if has_partial_scope {
        return crate::analysis::PartialDiffScope::RUN_STATUS;
    }
    if analysis_outcome.is_some_and(|outcome| !outcome.kind.is_complete()) {
        return "limited_incomplete_input";
    }
    // #5316 partial-index reach abstention carries a static limit so
    // canonical gaps are not regenerated, but it must not downgrade an
    // otherwise deferred instant/LSP refresh to run_status `limited`.
    let finding_run_status_limit = |finding: &Finding| {
        finding.static_limit_kind.is_some()
            && !finding
                .evidence
                .iter()
                .any(|line| line.starts_with("partial_index_reach:"))
    };
    let has_static_limit = findings.iter().any(finding_run_status_limit)
        || gap_artifacts.iter().any(|a| a.has_static_limit());
    if has_static_limit {
        return "limited";
    }
    if component_outcomes.iter().any(ComponentOutcome::is_degraded) {
        return "limited";
    }
    if defer_seam_inventory {
        return "seams_deferred";
    }
    "full"
}

/// The cache component outcome mirrors the gap-artifact rejection state one
/// for one (#1997): rejections are a limited cache, not a silent skip.
fn cache_component_outcome(rejections: &[GapArtifactRejection]) -> ComponentOutcome {
    if rejections.is_empty() {
        return ComponentOutcome::complete(AnalysisComponent::Cache);
    }
    let kinds = rejections
        .iter()
        .map(GapArtifactRejection::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("|");
    let stale_subject = rejections.iter().find_map(|r| match r {
        GapArtifactRejection::StaleSubject(path) => Some(path.as_str()),
        _ => None,
    });
    let unverifiable_subject = rejections.iter().find_map(|r| match r {
        GapArtifactRejection::UnverifiableSubject(reason) => Some(*reason),
        _ => None,
    });
    if rejections
        .iter()
        .any(|r| matches!(r, GapArtifactRejection::StaleArtifact))
    {
        ComponentOutcome::limited(
            AnalysisComponent::Cache,
            "stale_artifact",
            format!("gap artifact rejections: {kinds}"),
            true,
            "run ripr check to regenerate gap artifacts",
        )
    } else if let Some(path) = stale_subject {
        // #4544: the artifact describes other file contents (a branch switch,
        // edit, or commit since it was written); its gaps are withheld.
        ComponentOutcome::limited(
            AnalysisComponent::Cache,
            "stale_subject",
            format!(
                "gap artifact rejections: {kinds}; {path} changed since the gap artifacts were written"
            ),
            true,
            SOURCE_SUBJECT_RECOVERY,
        )
    } else if rejections.contains(&GapArtifactRejection::TrackedByGit) {
        ComponentOutcome::limited(
            AnalysisComponent::Cache,
            "tracked_by_git",
            format!("gap artifact rejections: {kinds}"),
            true,
            TRACKED_REPORT_RECOVERY,
        )
    } else if rejections.contains(&GapArtifactRejection::StaleCorpus) {
        ComponentOutcome::limited(
            AnalysisComponent::Cache,
            "stale_corpus",
            format!(
                "gap artifact rejections: {kinds}; the analyzed Rust source/test corpus changed"
            ),
            true,
            SOURCE_SUBJECT_RECOVERY,
        )
    } else if let Some(reason) = unverifiable_subject {
        ComponentOutcome::limited(
            AnalysisComponent::Cache,
            "unverifiable_subject",
            format!(
                "gap artifact rejections: {kinds}; {reason}: the gap artifacts cannot be matched to the current analyzed source inputs"
            ),
            true,
            SOURCE_SUBJECT_RECOVERY,
        )
    } else {
        ComponentOutcome::limited(
            AnalysisComponent::Cache,
            "gap_artifact_rejected",
            format!("gap artifact rejections: {kinds}"),
            true,
            "run ripr check to regenerate gap artifacts",
        )
    }
}

/// Recovery route for a gap artifact whose `source_subject` stamp no longer
/// matches, or cannot be matched to, the workspace files (#4544).
pub(super) const SOURCE_SUBJECT_RECOVERY: &str = "regenerate from fresh analysis in the selected workspace: capture ripr check --format repo-exposure-json as target/ripr/reports/repo-exposure.json, then ripr reports gap-ledger --repo-exposure target/ripr/reports/repo-exposure.json; or cargo xtask lane1-evidence-audit for actionable-gaps.json";

/// Read, validate, and parse the gap decision ledger once per refresh so the
/// typed component outcome and the diagnostic projection share a single
/// interpretation (#1939, #1997). Returns the parsed records when the ledger
/// is usable plus the outcome to record on the snapshot; an absent ledger is
/// a normal state and records no outcome.
/// Recovery route for a ledger whose `source_subject` stamp no longer
/// matches, or cannot be matched to, the workspace files (#4544).
const SOURCE_SUBJECT_LEDGER_RECOVERY: &str = "regenerate from fresh analysis in the selected workspace: capture ripr check --format repo-exposure-json as target/ripr/reports/repo-exposure.json, then ripr reports gap-ledger --repo-exposure target/ripr/reports/repo-exposure.json";

fn load_gap_ledger_records(
    root: &Path,
    enabled_languages: &[LanguageId],
    repo_config: &crate::config::RiprConfig,
) -> (Option<(PathBuf, Vec<GapRecord>)>, Option<ComponentOutcome>) {
    const RECOVERY: &str = "run ripr check to regenerate the gap decision ledger";
    let failed = |kind: &'static str, message: String| {
        (
            None,
            Some(ComponentOutcome::failed(
                AnalysisComponent::GapLedger,
                kind,
                message,
                true,
                RECOVERY,
            )),
        )
    };
    let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    let contents = match read_artifact_capped(&ledger_path) {
        CappedArtifactRead::Contents(contents) => contents,
        // An absent ledger is a normal state and records no outcome.
        CappedArtifactRead::Missing => return (None, None),
        CappedArtifactRead::TrackedByGit => {
            return (
                None,
                Some(ComponentOutcome::failed(
                    AnalysisComponent::GapLedger,
                    "tracked_by_git",
                    "gap diagnostics skipped: the gap decision ledger is not from this checkout"
                        .to_string(),
                    true,
                    TRACKED_REPORT_RECOVERY,
                )),
            );
        }
        CappedArtifactRead::Unusable => {
            return failed(
                "gap_ledger_read_failed",
                "gap diagnostics skipped: ledger read failed or exceeds the artifact size limit"
                    .to_string(),
            );
        }
    };
    let artifact = match serde_json::from_str::<serde_json::Value>(&contents) {
        Ok(artifact) => artifact,
        Err(err) => {
            return failed(
                "gap_ledger_parse_failed",
                format!("gap diagnostics skipped: ledger parse failed: {err}"),
            );
        }
    };
    let context = GapArtifactValidationContext {
        root,
        enabled_languages,
        repo_config,
    };
    match validate_gap_artifact(&artifact, &context) {
        Ok(validated) if validated.kind() == GapArtifactKind::GapDecisionLedger => {}
        Ok(_) => {
            return failed(
                "gap_ledger_wrong_kind",
                "gap diagnostics skipped: artifact is not a gap decision ledger".to_string(),
            );
        }
        Err(GapArtifactRejection::StaleSubject(path)) => {
            return (
                None,
                Some(ComponentOutcome::failed(
                    AnalysisComponent::GapLedger,
                    "stale_subject",
                    format!(
                        "gap diagnostics withheld: {path} changed since the gap decision ledger was written"
                    ),
                    true,
                    SOURCE_SUBJECT_LEDGER_RECOVERY,
                )),
            );
        }
        Err(GapArtifactRejection::StaleCorpus) => {
            return (
                None,
                Some(ComponentOutcome::failed(
                    AnalysisComponent::GapLedger,
                    "stale_corpus",
                    "gap diagnostics withheld: the analyzed Rust source/test corpus changed"
                        .to_string(),
                    true,
                    SOURCE_SUBJECT_LEDGER_RECOVERY,
                )),
            );
        }
        Err(GapArtifactRejection::UnverifiableSubject(reason)) => {
            return (
                None,
                Some(ComponentOutcome::failed(
                    AnalysisComponent::GapLedger,
                    "unverifiable_subject",
                    format!(
                        "gap diagnostics withheld: {reason}: the gap decision ledger cannot be matched to the current analyzed source inputs"
                    ),
                    true,
                    SOURCE_SUBJECT_LEDGER_RECOVERY,
                )),
            );
        }
        Err(rejection) => {
            return failed(
                rejection.as_str(),
                format!(
                    "gap diagnostics skipped: ledger rejected as {}",
                    rejection.as_str()
                ),
            );
        }
    }
    // #4287: typed recovery binds to the workspace root, not the server's
    // process working directory.
    match crate::output::gap_decision_ledger::parse_gap_records_json_for_root(&contents, Some(root))
    {
        Ok(records) => (
            Some((ledger_path, records)),
            Some(ComponentOutcome::complete(AnalysisComponent::GapLedger)),
        ),
        Err(err) => failed(
            "gap_records_parse_failed",
            format!("gap diagnostics skipped: gap record parse failed: {err}"),
        ),
    }
}

/// Test-only re-export of `derive_run_status` so RIPR-SPEC-0105 control 4
/// can verify the limited-policy wiring without going through the full workspace
/// analysis stack. Gated behind `#[cfg(test)]` so it never leaks to production.
#[cfg(test)]
pub(super) fn snapshot_run_status_for_test(
    findings: &[Finding],
    rejections: &[GapArtifactRejection],
    defer_seam_inventory: bool,
) -> &'static str {
    derive_run_status(findings, rejections, &[], defer_seam_inventory, false, &[])
}

#[cfg(test)]
#[test]
fn git_timeout_error_converts_to_a_committed_limited_snapshot() -> Result<(), String> {
    // #2303: the named diff-load timeout commits a limited snapshot with
    // zero findings and one typed failed `diff` outcome — the deliberate
    // replacement for the pre-#2303 no-snapshot path. Pure conversion: no
    // hung git required.
    let config = LspAnalysisConfig::default();
    let error = CoreError::git_invocation_timeout(
        "git -C /workspace [\"diff\", \"--unified=0\", \"origin/main...HEAD\"]",
        30000,
        true,
    );
    let diagnostics =
        workspace_analysis_error_diagnostics(Path::new("/workspace"), &config, false, error)?;

    if !diagnostics.snapshot.findings.is_empty() {
        return Err("a timed-out diff load must commit zero findings".to_string());
    }
    if !diagnostics.batches.is_empty() || !diagnostics.snapshot.diagnostics_by_uri.is_empty() {
        return Err("a timed-out diff load must publish no diagnostics".to_string());
    }
    if diagnostics.snapshot.component_outcomes.len() != 1 {
        return Err(format!(
            "expected exactly one component outcome, got {}",
            diagnostics.snapshot.component_outcomes.len()
        ));
    }
    let Some(outcome) = diagnostics.snapshot.component_outcomes.first() else {
        return Err("expected the failed diff outcome".to_string());
    };
    if outcome.component != AnalysisComponent::Diff {
        return Err(format!(
            "expected the diff component, got {}",
            outcome.component.as_str()
        ));
    }
    if outcome.state.as_str() != "failed" {
        return Err(format!(
            "expected the failed state, got {}",
            outcome.state.as_str()
        ));
    }
    if outcome.kind != Some("git_invocation_timeout") {
        return Err(format!("expected the named kind, got {:?}", outcome.kind));
    }
    if outcome.findings_trustworthy {
        return Err("a timed-out diff load must mark findings untrustworthy".to_string());
    }
    if outcome.recovery != Some("retry ripr.refreshDiagnostics") {
        return Err(format!(
            "expected the recovery route, got {:?}",
            outcome.recovery
        ));
    }
    // The message is normalized and path-redacted at construction, so the
    // committed record carries the named kind and deadline but not the raw
    // workspace path.
    let Some(outcome_message) = outcome.message.as_deref() else {
        return Err("expected the bounded timeout message".to_string());
    };
    if !outcome_message.contains("git_invocation_timeout")
        || !outcome_message.contains("exceeded the 30000ms deadline")
    {
        return Err(format!(
            "expected the named timeout detail, got {outcome_message:?}"
        ));
    }
    if outcome_message.contains("/workspace") {
        return Err(format!(
            "the raw workspace path must be redacted, got {outcome_message:?}"
        ));
    }
    // The shared derivation (the only run-status aggregation) turns the
    // degraded component into `limited` — no new run-status string.
    let run_status = derive_run_status(
        &diagnostics.snapshot.findings,
        &diagnostics.snapshot.gap_artifact_rejections,
        &diagnostics.snapshot.gap_artifacts,
        diagnostics.snapshot.seams_deferred,
        diagnostics.snapshot.partial_scope.is_some(),
        &diagnostics.snapshot.component_outcomes,
    );
    if run_status != "limited" {
        return Err(format!("expected run_status=limited, got {run_status}"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn non_timeout_analysis_errors_are_not_converted() -> Result<(), String> {
    // #2303 / #4859: the conversion guard matches ONLY the typed timeout
    // variant; a lookalike Display prefix, wrapped Message, or ordinary
    // analysis failure keeps the pre-#2303 no-snapshot `Err` path.
    for lookalike in [
        CoreError::message("workspace analysis failed: git diff failed: fatal: ambiguous argument"),
        CoreError::message("agit_invocation_timeout: forged prefix must not match"),
        CoreError::message("analysis_cancelled: Superseded"),
        CoreError::message("git_invocation_timeout: forged").with_context("outer"),
        CoreError::message("git_invocation_timeout: forged prefix must not match"),
        CoreError::message(
            "could not resolve a default base (no origin/main, origin/master, or local main/master found)",
        ),
    ] {
        if workspace_analysis_error_diagnostics(
            Path::new("/workspace"),
            &LspAnalysisConfig::default(),
            false,
            lookalike.clone(),
        )
        .is_ok()
        {
            return Err(format!("non-timeout error matched the guard: {lookalike}"));
        }
    }
    let named = CoreError::git_invocation_timeout("git -C /x [\"diff\"]", 1, true);
    if !named.is_git_invocation_timeout() {
        return Err("the named timeout error must match the guard".to_string());
    }
    let wrapped = named.clone().with_context("workspace analysis failed");
    if !wrapped.is_git_invocation_timeout() {
        return Err("wrapping a typed timeout must not lose the kind".to_string());
    }
    if wrapped
        .to_string()
        .starts_with(crate::core_error::GIT_INVOCATION_TIMEOUT_KIND)
    {
        return Err(
            "wrapped Display must not start with the legacy prefix; prefix matching would miss it"
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn base_unresolvable_failure_kind_comes_from_the_typed_error_not_the_wording() -> Result<(), String>
{
    // #6740: the wire kind is chosen from `CoreError::check_failure_kind`
    // before any Display boundary. Reworded detail and an added context
    // layer keep the kind; a plain message that merely reuses the old
    // default-base phrase stays an ordinary analysis error.
    let classify = |error: CoreError| match workspace_analysis_error_diagnostics(
        Path::new("/workspace"),
        &LspAnalysisConfig::default(),
        false,
        error,
    ) {
        Err(failure) => Ok(failure.kind),
        Ok(_) => Err("a base failure must not commit a snapshot".to_string()),
    };
    for typed in [
        CoreError::base_unresolvable("reworded: no usable base"),
        CoreError::base_unresolvable("reworded: no usable base").with_context("outer"),
    ] {
        if classify(typed)? != AnalysisFailureKind::BaseUnresolvable {
            return Err("a typed base failure must report base_unresolvable".to_string());
        }
    }
    let lookalike = CoreError::message("could not resolve a default base (lookalike)");
    if classify(lookalike)? != AnalysisFailureKind::AnalysisError {
        return Err("a lookalike message must stay analysis_error".to_string());
    }
    let other = CoreError::config_invalid("bad ripr.toml");
    if classify(other)? != AnalysisFailureKind::AnalysisError {
        return Err("a non-base check failure must stay analysis_error".to_string());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn unresolvable_base_ref_refresh_reports_the_base_unresolvable_kind() -> Result<(), String> {
    // #6740: drive the real refresh entry over a real repository whose
    // configured base ref does not exist, and read the kind off the failure.
    let root = crate::lsp::tests::unique_lsp_test_root("base-unresolvable-kind")?;
    let git = |args: &[&str]| crate::lsp::tests::run_lsp_scope_git(root.path(), args);
    git(&["init"])?;
    git(&["config", "user.email", "ripr@example.invalid"])?;
    git(&["config", "user.name", "RIPR Test"])?;
    std::fs::write(
        root.path().join("lib.rs"),
        "pub fn gate() -> bool {\n    true\n}\n",
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    git(&["add", "lib.rs"])?;
    git(&["commit", "-m", "base"])?;
    let config = LspAnalysisConfig {
        base_ref: Some("no-such-ref".to_string()),
        ..LspAnalysisConfig::default()
    };
    let token = crate::analysis::cancellation::AnalysisCancellationToken::new();
    let Err(failure) = workspace_diagnostics_with_config_and_cancellation(
        root.path(),
        &config,
        false,
        &token,
        &Default::default(),
        None,
    ) else {
        return Err("an unresolvable base ref must fail the refresh".to_string());
    };
    if failure.kind != AnalysisFailureKind::BaseUnresolvable {
        return Err(format!(
            "expected base_unresolvable, got {:?}: {failure}",
            failure.kind
        ));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn cancelled_refresh_is_named_by_the_token_not_the_error_text() -> Result<(), String> {
    // #4860: an LSP refresh whose token is aborted before analysis returns an
    // error, and the backend must classify it as cancellation. Drive the
    // real token-owned refresh entry over a real repository, then show the
    // decision comes from the token's observed abort: prefix-matching the
    // returned text is not what makes it a cancellation.
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken};
    let root = crate::lsp::tests::unique_lsp_test_root("cancelled-refresh-token")?;
    let git = |args: &[&str]| crate::lsp::tests::run_lsp_scope_git(root.path(), args);
    git(&["init"])?;
    git(&["config", "user.email", "ripr@example.invalid"])?;
    git(&["config", "user.name", "RIPR Test"])?;
    std::fs::write(
        root.path().join("lib.rs"),
        "pub fn gate() -> bool {\n    true\n}\n",
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    git(&["add", "lib.rs"])?;
    git(&["commit", "-m", "base"])?;
    std::fs::write(
        root.path().join("lib.rs"),
        "pub fn gate() -> bool {\n    false\n}\n",
    )
    .map_err(|error| format!("write change: {error}"))?;
    let config = LspAnalysisConfig {
        base_ref: Some("HEAD".to_string()),
        ..LspAnalysisConfig::default()
    };

    // Control: a live token completes and records no observed abort.
    let live = AnalysisCancellationToken::new();
    workspace_diagnostics_with_config_and_cancellation(
        root.path(),
        &config,
        false,
        &live,
        &Default::default(),
        None,
    )?;
    if live.observed_abort().is_some() {
        return Err("a completed refresh must not record an observed abort".to_string());
    }

    let token = AnalysisCancellationToken::new();
    if !token.cancel(AnalysisAbortKind::DeadlineExceeded) {
        return Err("a fresh token must accept the deadline abort".to_string());
    }
    let Err(error) = workspace_diagnostics_with_config_and_cancellation(
        root.path(),
        &config,
        false,
        &token,
        &Default::default(),
        None,
    ) else {
        return Err("a deadline-aborted refresh must not publish a snapshot".to_string());
    };
    if token.observed_abort() != Some(AnalysisAbortKind::DeadlineExceeded) {
        return Err(format!(
            "the refresh must observe the deadline abort, got {:?} for {error}",
            token.observed_abort()
        ));
    }
    // The refresh wraps the abort ("workspace analysis failed: analysis
    // cancelled: DeadlineExceeded"), so the retired `starts_with` predicate
    // read this real deadline abort as an ordinary analysis failure.
    if error.message != "workspace analysis failed: analysis cancelled: DeadlineExceeded" {
        return Err(format!("public wording must stay unchanged: {error}"));
    }
    if error.message.starts_with("analysis cancelled:") {
        return Err("the fixture no longer discriminates prefix matching".to_string());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn full_refresh_reports_building_output_after_the_spot_inventory() -> Result<(), String> {
    // #5143: the spot inventory walk runs after the shared check returns, so
    // the check's `building_output` must not reach the sink before the walk.
    // The inventory's own unit listener marks where the walk runs.
    use std::sync::{Arc, Mutex};

    struct Trace(Arc<Mutex<Vec<&'static str>>>);
    impl crate::app::AnalysisProgressSink for Trace {
        fn emit(&self, event: crate::app::AnalysisProgressEvent) {
            if let Ok(mut trace) = self.0.lock() {
                trace.push(event.stage.as_str());
            }
        }
    }

    let run = |defer_seam_inventory: bool| -> Result<Vec<&'static str>, String> {
        let root = crate::lsp::tests::unique_lsp_test_root("inventory-stage-order")?;
        let git = |args: &[&str]| crate::lsp::tests::run_lsp_scope_git(root.path(), args);
        git(&["init"])?;
        git(&["config", "user.email", "ripr@example.invalid"])?;
        git(&["config", "user.name", "RIPR Test"])?;
        std::fs::create_dir(root.path().join("src"))
            .map_err(|error| format!("create src: {error}"))?;
        std::fs::write(
            root.path().join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| format!("write manifest: {error}"))?;
        std::fs::write(
            root.path().join("src/lib.rs"),
            "pub fn gate(value: u32) -> bool {\n    value > 10\n}\n",
        )
        .map_err(|error| format!("write fixture: {error}"))?;
        git(&["add", "."])?;
        git(&["commit", "-m", "base"])?;
        let config = LspAnalysisConfig {
            base_ref: Some("HEAD".to_string()),
            diagnostic_profile: LspDiagnosticProfile::Full,
            enable_seam_diagnostics: true,
            ..LspAnalysisConfig::default()
        };

        let trace = Arc::new(Mutex::new(Vec::new()));
        let walk = Arc::clone(&trace);
        let sink = Trace(Arc::clone(&trace));
        crate::analysis::inventory_progress::with_listener(
            Some(Arc::new(move |_, _| {
                if let Ok(mut trace) = walk.lock()
                    && trace.last() != Some(&"spot_inventory")
                {
                    trace.push("spot_inventory");
                }
            })),
            || {
                workspace_diagnostics_with_config_and_open_rust_paths_and_progress(
                    root.path(),
                    &config,
                    defer_seam_inventory,
                    &Default::default(),
                    Some(&sink),
                )
            },
        )
        .map_err(String::from)?;
        trace
            .lock()
            .map(|trace| trace.clone())
            .map_err(|err| format!("trace lock poisoned: {err}"))
    };

    let full = run(false)?;
    let expected = [
        "loading_input",
        "preparing_workspace",
        "analyzing",
        "spot_inventory",
        "building_output",
        "completed",
    ];
    if full != expected {
        return Err(format!("full refresh: expected {expected:?}, got {full:?}"));
    }
    // Control: a deferred refresh walks nothing and keeps the producer order.
    let deferred = run(true)?;
    let expected = [
        "loading_input",
        "preparing_workspace",
        "analyzing",
        "building_output",
        "completed",
    ];
    if deferred != expected {
        return Err(format!(
            "deferred refresh: expected {expected:?}, got {deferred:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn wrapped_timeout_still_converts_to_the_named_kind() -> Result<(), String> {
    // Control 4: structured context around a real timeout must not lose
    // the #2811 kind. Prefix matching on Display would miss this case.
    let config = LspAnalysisConfig::default();
    let error = CoreError::git_invocation_timeout("git -C /workspace [\"diff\"]", 30000, true)
        .with_context("workspace analysis failed");
    let diagnostics =
        workspace_analysis_error_diagnostics(Path::new("/workspace"), &config, false, error)?;
    let Some(outcome) = diagnostics.snapshot.component_outcomes.first() else {
        return Err("expected the failed diff outcome".to_string());
    };
    if outcome.kind != Some("git_invocation_timeout") {
        return Err(format!(
            "wrapped timeout must still project git_invocation_timeout, got {:?}",
            outcome.kind
        ));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn real_git_stderr_timeout_words_do_not_convert_to_a_snapshot() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let args = ["cat-file", "-t", "git_invocation_timeout: forged deadline"];
    let output = crate::git::run_git_output_with_deadline(&root, &args, None)?;
    assert!(
        !output.status.success(),
        "the control must be a nonzero Git exit"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("git_invocation_timeout"),
        "Git stderr must carry the lookalike words"
    );
    let error = match crate::git::run_git(&root, &args) {
        Err(error) => error,
        Ok(_) => return Err("the invalid Git object unexpectedly succeeded".into()),
    };
    assert!(matches!(&error, CoreError::Message(_)));
    let result =
        workspace_analysis_error_diagnostics(&root, &LspAnalysisConfig::default(), false, error);
    assert!(
        result.is_err(),
        "stderr words must not commit a timeout snapshot"
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn oversized_diff_error_converts_to_a_committed_limited_snapshot_with_one_warning()
-> Result<(), String> {
    // #2299: the fail-closed diff-scope guard commits a limited snapshot
    // carrying ONE workspace-scoped warning diagnostic — the in-editor
    // signal — plus the typed failed `diff` outcome. Pure conversion: no
    // oversized diff required.
    let config = LspAnalysisConfig::default();
    let message = "diff_scope_oversized: 2301 changed Rust lines across 42 Rust files exceed \
                   the 2000-line guard (RIPR_MAX_DIFF_CHANGED_RUST_LINES); split the extraction PR"
        .to_string();
    let diagnostics =
        oversized_diff_limited_diagnostics(Path::new("/workspace"), &config, false, message);

    if !diagnostics.snapshot.findings.is_empty() {
        return Err("an oversized diff must commit zero findings".to_string());
    }
    // #4325: the publication invariant checked by
    // `prepare_refresh_transaction` must hold by construction — the snapshot
    // map is exactly what the publish batches derive.
    if diagnostics.snapshot.diagnostics_by_uri
        != super::backend::diagnostics_by_uri_from_batches(&diagnostics.batches)
    {
        return Err(
            "the oversized snapshot must satisfy the publication invariant by construction"
                .to_string(),
        );
    }
    if diagnostics.batches.len() != 1 {
        return Err(format!(
            "expected exactly one publish batch, got {}",
            diagnostics.batches.len()
        ));
    }
    let root_uri = super::uri::file_uri_for_path(Path::new("/workspace"))
        .map_err(|err| format!("root URI construction failed: {err}"))?;
    let batch = &diagnostics.batches[0];
    if batch.uri != root_uri {
        return Err("expected the publish batch anchored at the workspace root URI".to_string());
    }
    if batch.diagnostics.len() != 1 {
        return Err(format!(
            "expected exactly one diagnostic in the publish batch, got {}",
            batch.diagnostics.len()
        ));
    }
    if diagnostics.snapshot.diagnostics_by_uri.len() != 1 {
        return Err(format!(
            "expected exactly one diagnostic URI, got {}",
            diagnostics.snapshot.diagnostics_by_uri.len()
        ));
    }
    let Some(list) = diagnostics.snapshot.diagnostics_by_uri.get(&root_uri) else {
        return Err("expected the warning anchored at the workspace root URI".to_string());
    };
    if list.len() != 1 {
        return Err(format!(
            "expected exactly one warning diagnostic, got {}",
            list.len()
        ));
    }
    let diagnostic = &list[0];
    if diagnostic.severity != Some(DiagnosticSeverity::WARNING) {
        return Err(format!(
            "expected Warning severity, got {:?}",
            diagnostic.severity
        ));
    }
    if diagnostic.code
        != Some(NumberOrString::String(
            super::diagnostic_catalog::DIFF_SCOPE_OVERSIZED_CODE.to_string(),
        ))
    {
        return Err(format!(
            "expected the governed scope code, got {:?}",
            diagnostic.code
        ));
    }
    if !diagnostic.message.contains("diff_scope_oversized")
        || !diagnostic.message.contains("2301 changed Rust lines")
    {
        return Err(format!(
            "expected the guard kind and actual counts, got {:?}",
            diagnostic.message
        ));
    }
    // #4325: the producer stamps the ordinary delivery-eligibility signal so
    // the delivery budget admits the warning; the governed code alone admits
    // nothing (the budget fails closed on missing data).
    if diagnostic
        .data
        .as_ref()
        .and_then(|data| data.get("delivery_eligible"))
        != Some(&serde_json::Value::Bool(true))
    {
        return Err(format!(
            "the scope-guard disclosure must carry the producer delivery signal: {:?}",
            diagnostic.data
        ));
    }
    if diagnostics.snapshot.component_outcomes.len() != 1 {
        return Err(format!(
            "expected exactly one component outcome, got {}",
            diagnostics.snapshot.component_outcomes.len()
        ));
    }
    let Some(outcome) = diagnostics.snapshot.component_outcomes.first() else {
        return Err("expected the failed diff outcome".to_string());
    };
    if outcome.component != AnalysisComponent::Diff {
        return Err(format!(
            "expected the diff component, got {}",
            outcome.component.as_str()
        ));
    }
    if outcome.kind != Some(crate::diff_scope_guard::DIFF_SCOPE_OVERSIZED_KIND) {
        return Err(format!("expected the named kind, got {:?}", outcome.kind));
    }
    if outcome.findings_trustworthy {
        return Err("an oversized diff must mark findings untrustworthy".to_string());
    }
    let run_status = derive_run_status(
        &diagnostics.snapshot.findings,
        &diagnostics.snapshot.gap_artifact_rejections,
        &diagnostics.snapshot.gap_artifacts,
        diagnostics.snapshot.seams_deferred,
        diagnostics.snapshot.partial_scope.is_some(),
        &diagnostics.snapshot.component_outcomes,
    );
    if run_status != "limited" {
        return Err(format!("expected run_status=limited, got {run_status}"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn diff_scope_snapshot_requires_a_typed_guard_including_through_context() -> Result<(), String> {
    // #2299 / #4861: conversion matches ONLY the typed diff-scope family —
    let config = LspAnalysisConfig::default();
    let convert = |error| {
        workspace_analysis_error_diagnostics(Path::new("/workspace"), &config, false, error)
    };
    for lookalike in [
        "repo_scope_oversized: 900 indexed files exceed the repo guard",
        "diff_scope_oversized: 900 indexed Rust files exceed the 800-file guard",
    ] {
        if convert(CoreError::message(lookalike)).is_ok() {
            return Err(format!(
                "ordinary error produced a limited snapshot: {lookalike}"
            ));
        }
    }
    let typed =
        CoreError::from(crate::diff_scope_guard::DiffScopeOversized::rust_indexed_files(900, 800));
    for error in [
        typed.clone(),
        typed.with_context("workspace analysis failed"),
    ] {
        let diagnostics = convert(error)?;
        let limited = diagnostics
            .snapshot
            .component_outcomes
            .iter()
            .any(|outcome| {
                outcome.kind == Some(crate::diff_scope_guard::DIFF_SCOPE_OVERSIZED_KIND)
                    && !outcome.findings_trustworthy
            });
        if !limited || !diagnostics.snapshot.findings.is_empty() {
            return Err("expected an empty snapshot with its typed diff-scope limitation".into());
        }
    }
    Ok(())
}

#[cfg(test)]
fn append_gap_record_diagnostics(
    root: &Path,
    enabled_languages: &[LanguageId],
    grouped: &mut BTreeMap<Uri, Vec<Diagnostic>>,
) {
    let (gap_ledger, _) = load_gap_ledger_records(
        root,
        enabled_languages,
        &crate::config::RiprConfig::default(),
    );
    if let Some((ledger_path, records)) = gap_ledger {
        append_gap_record_diagnostics_with_causal(root, &ledger_path, &records, grouped, None);
    }
}

/// Append gap-record diagnostics from an already loaded, validated, and
/// parsed ledger. The ledger IO/validation lives in
/// [`load_gap_ledger_records`] so this projection is pure and the typed
/// component outcome is the single degradation authority (#1997).
fn append_gap_record_diagnostics_with_causal(
    root: &Path,
    ledger_path: &Path,
    records: &[GapRecord],
    grouped: &mut BTreeMap<Uri, Vec<Diagnostic>>,
    causal_projection: Option<&CausalDeltaArtifact>,
) {
    for record in records {
        let Some((uri, diagnostic)) =
            diagnostic_for_gap_record_with_causal(root, ledger_path, record, causal_projection)
        else {
            continue;
        };
        grouped.entry(uri).or_default().push(diagnostic);
    }
}

#[cfg(test)]
fn diagnostic_for_gap_record(
    root: &Path,
    ledger_path: &Path,
    record: &GapRecord,
) -> Option<(Uri, Diagnostic)> {
    diagnostic_for_gap_record_with_causal(root, ledger_path, record, None)
}

fn diagnostic_for_gap_record_with_causal(
    root: &Path,
    ledger_path: &Path,
    record: &GapRecord,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> Option<(Uri, Diagnostic)> {
    if !projection_eligible(record, "lsp_diagnostic") {
        return None;
    }
    let anchor = record.anchor.as_ref()?;
    let file = anchor.file.as_ref()?.trim();
    if file.is_empty() {
        return None;
    }
    let line = anchor.line?;
    if line == 0 {
        return None;
    }
    let path = absolute_gap_anchor_path(root, Path::new(file));
    let uri = file_uri_for_path(&path).ok()?;
    let line_index = line.saturating_sub(1) as u32;
    // Fail closed: a gap whose kind is not a governed catalog code is not
    // emitted as a diagnostic rather than surfacing an unregistered code.
    let code = super::diagnostic_catalog::gap_code(&record.kind)?;
    let diagnostic = Diagnostic {
        range: crate::lsp::position::line_span_range(line_index),
        severity: Some(gap_record_diagnostic_severity(record)),
        code: Some(NumberOrString::String(code)),
        code_description: None,
        source: Some("ripr".to_string()),
        message: gap_record_diagnostic_message(record),
        related_information: related_information_for_gap(root, record),
        tags: None,
        data: Some(gap_record_diagnostic_data_with_causal(
            root,
            ledger_path,
            record,
            causal_projection,
        )),
    };
    Some((uri, diagnostic))
}

fn absolute_gap_anchor_path(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn display_repo_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(display_path)
        .unwrap_or_else(|_| display_path(path))
}

/// A finding is advisory when it carries a static limit or a preview language
/// status. Advisory findings must never emit WARNING — they lack a complete
/// repair packet by definition. Clamp to INFORMATION instead.
fn finding_is_advisory(finding: &Finding) -> bool {
    finding.static_limit_kind.is_some() || finding.language_status == Some(LanguageStatus::Preview)
}

/// A gap record has a complete repair packet when it is repairable, carries a
/// non-empty verification list whose every display is non-whitespace after
/// trimming, and has a receipt command that is non-whitespace after trimming.
/// WARNING is only appropriate when the packet is complete and actionable.
fn gap_record_has_complete_packet(record: &GapRecord) -> bool {
    record.repairability == "repairable"
        && command_displays_are_complete(&record.verification_commands)
        && record
            .receipt_command
            .as_deref()
            .is_some_and(command_display_is_nonblank)
}

/// A gap record is advisory when it is from a preview language or carries a
/// static limit kind. Advisory gap records must not emit WARNING regardless of
/// repair-packet completeness.
fn gap_record_is_advisory(record: &GapRecord) -> bool {
    record.language_status == "preview" || record.static_limit_kind.is_some()
}

/// Severity policy: WARNING only when the gap record has a complete repair
/// packet AND is not advisory. All other cases → INFORMATION.
///
/// This enforces the hard rule: no WARNING without a complete repair packet.
/// A complete packet requires `repairability == "repairable"`, an all-nonblank
/// `verification_commands` list, and a trim-nonblank `receipt_command`.
/// Advisory records (preview language or static_limit_kind present) are
/// clamped to INFORMATION even when the packet looks complete.
fn gap_record_diagnostic_severity(record: &GapRecord) -> DiagnosticSeverity {
    if gap_record_has_complete_packet(record) && !gap_record_is_advisory(record) {
        DiagnosticSeverity::WARNING
    } else {
        DiagnosticSeverity::INFORMATION
    }
}

fn gap_record_diagnostic_message(record: &GapRecord) -> String {
    // The Problems panel reads plain words: the CamelCase gap kind is spoken
    // as a phrase, and the repair route stays machine-side in the diagnostic
    // `data` payload (#10695).
    let kind = camel_case_words(non_empty(&record.kind).unwrap_or("Unknown"));
    let route = record.repair_route.as_ref();
    let changed = route
        .and_then(|route| route.changed_behavior.as_deref())
        .and_then(non_empty);
    let assertion = route
        .and_then(|route| route.assertion_shape.as_deref())
        .and_then(non_empty);
    let mut message = match changed {
        Some(changed) => format!("{kind}: {changed}."),
        None => format!("{kind}."),
    };
    if let Some(assertion) = assertion {
        message.push_str(&format!(" Suggested check: {assertion}."));
    }
    if changed.is_none() && assertion.is_none() {
        message.push_str(" Hover for details.");
    }
    if record.language_status == "preview" {
        message.push_str(" (Preview language: advisory.)");
    }
    message
}

/// `MissingBoundaryAssertion` -> `Missing boundary assertion`: split a
/// CamelCase identifier into a sentence-case phrase. An acronym run stays
/// together (`HTTPError` -> `HTTP error`), `_` reads as a space, and digits
/// stay attached to their word. Anything that is not a plain identifier (a
/// path, `Type::Variant`, free text) comes back unchanged so it is never
/// mangled.
pub(super) fn camel_case_words(identifier: &str) -> String {
    if identifier.is_empty()
        || !identifier
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_')
    {
        return identifier.to_string();
    }
    let chars = identifier.chars().collect::<Vec<_>>();
    let mut words = String::with_capacity(identifier.len() + 4);
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            if !words.ends_with(' ') && !words.is_empty() {
                words.push(' ');
            }
            continue;
        }
        let prev = index.checked_sub(1).map(|at| chars[at]);
        let next = chars.get(index + 1).copied();
        let starts_word = ch.is_uppercase()
            && prev.is_some_and(|prev| {
                prev != '_'
                    && (prev.is_lowercase()
                        || prev.is_ascii_digit()
                        || (prev.is_uppercase() && next.is_some_and(char::is_lowercase)))
            });
        if starts_word && !words.ends_with(' ') {
            words.push(' ');
        }
        if words.is_empty() {
            words.extend(ch.to_uppercase());
        } else if starts_word && !next.is_some_and(char::is_uppercase) {
            words.extend(ch.to_lowercase());
        } else {
            words.push(ch);
        }
    }
    words
}

/// FIX (round-2 review): a serialization failure must not collapse into an
/// empty collection — that would be indistinguishable from "no typed
/// routes". The payload carries the serialized specs plus an optional
/// named error string; success keeps the error absent.
fn regeneration_specs_payload<S: serde::Serialize>(
    specs: &[S],
) -> (serde_json::Value, Option<String>) {
    match specs
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(values) => (serde_json::Value::Array(values), None),
        Err(error) => (
            serde_json::Value::Array(Vec::new()),
            Some(error.to_string()),
        ),
    }
}

fn gap_record_diagnostic_data_with_causal(
    root: &Path,
    ledger_path: &Path,
    record: &GapRecord,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> serde_json::Value {
    let diagnostic_id = if !record.canonical_gap_id.trim().is_empty() {
        record.canonical_gap_id.clone()
    } else {
        stable_diagnostic_id(
            "gap",
            [
                record.gap_id.as_str(),
                record.kind.as_str(),
                record.language.as_str(),
            ],
        )
    };
    let recorded_specs = record
        .command_specs
        .as_ref()
        .map(|specs| specs.regeneration.as_slice())
        .unwrap_or(&[]);
    let bound_specs = recorded_specs
        .iter()
        .filter_map(|spec| bound_command_spec(root, spec))
        .collect::<Vec<_>>();
    let regeneration_commands = record
        .regeneration_commands
        .iter()
        .filter_map(|command| bound_editor_command(root, command))
        .collect::<Vec<_>>();
    let regeneration_withheld = bound_specs.len() < recorded_specs.len()
        || regeneration_commands.len() < record.regeneration_commands.len();
    let (regeneration_command_specs, regeneration_command_specs_error) =
        regeneration_specs_payload(&bound_specs);
    let mut data = serde_json::json!({
        "schema_version": "0.1",
        "line_level": true,
        "source": "gap_decision_ledger",
        "gap_ledger": display_repo_path(root, ledger_path),
        "diagnostic_id": diagnostic_id,
        "gap_id": record.gap_id,
        "canonical_gap_id": record.canonical_gap_id,
        "gap_kind": record.kind,
        "language": record.language,
        "language_status": record.language_status,
        "scope": record.scope,
        "evidence_class": record.evidence_class,
        "gap_state": record.gap_state,
        "policy_state": record.policy_state,
        "repairability": record.repairability,
        "static_limit_kind": record.static_limit_kind,
        "static_limit_detail": record.static_limit_detail,
        "static_limits": record.static_limits,
        "repair_route": record.repair_route,
        "anchor": record.anchor,
        "evidence_ids": record.evidence_ids,
        // #4001: copied commands name the selected workspace, not `.`.
        "verification_commands": record
            .verification_commands
            .iter()
            .filter_map(|command| bind_portable_command(root, command))
            .collect::<Vec<_>>(),
        "regeneration_commands": regeneration_commands,
        "regeneration_command_specs": regeneration_command_specs,
        "receipt_command": record
            .receipt_command
            .as_deref()
            .and_then(|command| bind_portable_command(root, command)),
        "receipt": record.receipt,
        "authority_boundary": record.authority_boundary,
    });
    if regeneration_withheld {
        // The hover says a command was withheld instead of showing nothing.
        data["regeneration_commands_withheld"] = serde_json::Value::Bool(true);
    }
    if let Some(package_root) = record.typescript_package_root.as_deref()
        && let Some(object) = data.as_object_mut()
    {
        object.insert(
            "typescript_package_root".to_string(),
            serde_json::Value::String(package_root.to_string()),
        );
        if let Some(verify) = record.verification_commands.first()
            && let Some(clipboard) = crate::output::markdown::verify_command_clipboard_for_record(
                root,
                &serde_json::json!({
                    "typescript_package_root": package_root,
                }),
                verify,
            )
        {
            object.insert(
                "verify_command_clipboard".to_string(),
                serde_json::Value::String(clipboard),
            );
        }
    } else if let Some(cwd) = record.verify_cwd.as_deref()
        && let Some(object) = data.as_object_mut()
    {
        // #15500: a nested Python project's verify command is spelled
        // relative to `verify_cwd`; the copy action binds it there or copies
        // nothing, never the bare command run from the root.
        object.insert(
            "verify_cwd".to_string(),
            serde_json::Value::String(cwd.to_string()),
        );
        if let Some(verify) = record.verification_commands.first()
            && let Some(clipboard) = crate::output::markdown::verify_command_clipboard_for_record(
                root,
                &serde_json::json!({ "verify_cwd": cwd }),
                verify,
            )
        {
            object.insert(
                "verify_command_clipboard".to_string(),
                serde_json::Value::String(clipboard),
            );
        }
    }
    if let Some(project) =
        crate::output::python_repair_card::ProjectPytestRoute::from_record(record)
            .and_then(|route| route.bound(root))
    {
        data["project_verify"] = project;
    }
    if let Some(error) = regeneration_command_specs_error
        && let Some(object) = data.as_object_mut()
    {
        object.insert(
            "regeneration_command_specs_error".to_string(),
            serde_json::Value::String(error),
        );
    }
    if let Some(missing_discriminator) = record
        .repair_route
        .as_ref()
        .and_then(|route| route.missing_discriminator.as_deref())
        .and_then(non_empty)
        && let Some(object) = data.as_object_mut()
    {
        object.insert(
            "missing_discriminator".to_string(),
            serde_json::Value::String(missing_discriminator.to_string()),
        );
    }
    if let Some(object) = data.as_object_mut()
        && let Some(anchor) = object.get_mut("anchor")
        && let Some(anchor_object) = anchor.as_object_mut()
        && let Some(file) = anchor_object.get("file").and_then(|value| value.as_str())
    {
        let file = display_repo_path(root, Path::new(file));
        anchor_object.insert("file".to_string(), serde_json::Value::String(file));
    }
    if let Some(projection) = causal_projection
        && let Some(object) = data.as_object_mut()
    {
        projection.insert_comparison_fields(object);
        if let Some(delta) = projection.delta_for(non_empty(&record.canonical_gap_id)) {
            insert_canonical_delta_fields(object, delta);
        }
    }
    data
}

fn non_empty(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Per-class severity for seam diagnostics, owned by `SeverityConfig`:
/// WARNING for gap classes (the agent should act); INFORMATION for static
/// limitations (opaque and the `*_unknown` classes: visible but advisory,
/// #6775). `StronglyGripped`, `Intentional`, and `Suppressed` produce no
/// diagnostic — `diagnostic_for_classified_seam` returns `None` for those.
pub(super) fn diagnostic_severity_for_grip_class(
    class: SeamGripClass,
) -> Option<DiagnosticSeverity> {
    diagnostic_severity_for_grip_class_with_config(class, &SeverityConfig::default())
}

pub(super) fn diagnostic_severity_for_grip_class_with_config(
    class: SeamGripClass,
    config: &SeverityConfig,
) -> Option<DiagnosticSeverity> {
    lsp_severity(config.for_seam(class))
}

/// Build the LSP `Diagnostic` for a single classified seam, or `None`
/// if the class is not surfacable (strongly gripped / intentional /
/// suppressed). Diagnostic codes are prefixed with `ripr-seam-` so
/// editor consumers can filter by code without parsing severity.
///
/// `root` is the workspace bound for related-test URIs. Today seams do
/// not carry a column, so the diagnostic range is still the full seam
/// line (start char 0 to `MAX_DIAGNOSTIC_RANGE_WIDTH`). That way the
/// squiggle always covers the seam origin even for deeply indented
/// expressions — caught by chatgpt-codex on PR #241. When seams gain
/// a stored column, this function can also read the source via `root`
/// to produce a tighter range.
#[cfg(test)]
pub(super) fn diagnostic_for_classified_seam(
    root: &Path,
    entry: &ClassifiedSeam,
) -> Option<Diagnostic> {
    diagnostic_for_classified_seam_with_config(root, entry, &SeverityConfig::default())
}

#[cfg(test)]
pub(super) fn diagnostic_for_classified_seam_with_config(
    root: &Path,
    entry: &ClassifiedSeam,
    config: &SeverityConfig,
) -> Option<Diagnostic> {
    diagnostic_for_classified_seam_with_causal(root, entry, config, None)
}

fn diagnostic_for_classified_seam_with_causal(
    root: &Path,
    entry: &ClassifiedSeam,
    config: &SeverityConfig,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> Option<Diagnostic> {
    let severity = diagnostic_severity_for_grip_class_with_config(
        entry.class,
        &config.resolved_for_path(entry.seam.file()),
    )?;
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    let line = seam.display_line().saturating_sub(1) as u32;
    let range = crate::lsp::position::line_span_range(line);
    let diagnostic_id = stable_diagnostic_id(
        // user-text-exempt: machine id seed hashed into the diagnostic id, never shown
        "seam",
        [
            seam.owner(),
            seam.kind().as_str(),
            seam.expected_sink().as_str(),
            seam.expression(),
        ],
    );
    let mut data = serde_json::json!({
        "schema_version": "0.1",
        "diagnostic_id": diagnostic_id,
        "line_level": true,
        "seam_id": seam.id().as_str(),
        "seam_kind": seam.kind().as_str(),
        "grip_class": entry.class.as_str(),
        "headline_eligible": entry.class.is_headline_eligible(),
        "owner": seam.owner(),
        "expected_sink": seam.expected_sink().as_str(),
        "evidence": {
            "reach": evidence.reach.state.as_str(),
            "activate": evidence.activate.state.as_str(),
            "propagate": evidence.propagate.state.as_str(),
            "observe": evidence.observe.state.as_str(),
            "discriminate": evidence.discriminate.state.as_str(),
        },
    });
    if let Some(projection) = causal_projection
        && let Some(object) = data.as_object_mut()
    {
        projection.insert_comparison_fields(object);
        if let Some(delta) = projection.delta_for(
            crate::analysis::canonical_gap::canonical_gap_identities(std::slice::from_ref(entry))
                .get(entry.seam.id())
                .map(|identity| identity.id.as_str()),
        ) {
            insert_canonical_delta_fields(object, delta);
        }
    }
    Some(Diagnostic {
        range,
        severity: Some(severity),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::seam_code(entry.class),
        )),
        code_description: None,
        source: Some("ripr".to_string()),
        message: lsp_seam_message(entry),
        related_information: related_information_for_seam(root, entry),
        tags: None,
        data: Some(data),
    })
}

/// Plain-English phrase for a seam's grip class, shared by the Problems-panel
/// message and the hover. The class token itself stays in the diagnostic code
/// and `data`.
pub(super) fn seam_class_phrase(class: SeamGripClass) -> &'static str {
    match class {
        SeamGripClass::Opaque => "ripr cannot fully determine how tests exercise this",
        SeamGripClass::Ungripped => "No test path detected for this",
        SeamGripClass::WeaklyGripped => "Tests only loosely check this",
        SeamGripClass::ReachableUnrevealed => {
            "Tests appear to reach this code, but nothing found would notice a change"
        }
        SeamGripClass::ActivationUnknown => {
            "ripr cannot tell whether a test runs this with a changed value"
        }
        SeamGripClass::PropagationUnknown => {
            "ripr cannot tell whether a change here reaches anything a test checks"
        }
        SeamGripClass::ObservationUnknown => {
            "ripr cannot tell whether a test observes the changed result"
        }
        SeamGripClass::DiscriminationUnknown => {
            "ripr cannot tell whether the test's check notices the change"
        }
        // Filtered earlier; included for exhaustiveness.
        SeamGripClass::StronglyGripped => "Tests check this well",
        SeamGripClass::Intentional => "Intentionally lightly tested",
        SeamGripClass::Suppressed => "Suppressed",
    }
}

fn lsp_seam_message(entry: &ClassifiedSeam) -> String {
    let seam = &entry.seam;
    // Plain English for the Problems panel (#10695): no "grip", "seam" or
    // internal kind. The seam kind and grip class stay machine-side in the
    // diagnostic code and `data`.
    let head = seam_class_phrase(entry.class);
    let mut message = format!(
        "{head}: {}",
        seam.expression()
            .lines()
            .next()
            .unwrap_or(seam.expression())
    );
    // #6621: name the unresolved-reach witness in the Problems row, not only
    // in hover evidence.
    if entry.class == SeamGripClass::Opaque
        && entry.evidence.reach.state == crate::domain::StageState::Opaque
        && !entry.evidence.reach.summary.is_empty()
    {
        message.push(' ');
        message.push_str(entry.evidence.reach.summary.as_str());
    }
    message
}

fn absolute_seam_path(root: &Path, seam: &crate::analysis::seams::RepoSeam) -> PathBuf {
    let path = seam.file();
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

#[cfg(test)]
pub(super) fn diagnostic_for_finding(root: &Path, finding: &Finding) -> Diagnostic {
    diagnostic_for_finding_with_config(root, finding, &SeverityConfig::default())
}

#[cfg(test)]
pub(super) fn diagnostic_for_finding_with_config(
    root: &Path,
    finding: &Finding,
    config: &SeverityConfig,
) -> Diagnostic {
    diagnostic_for_finding_with_causal(
        root,
        finding,
        config,
        None,
        &PositionEncodingKind::UTF16,
        &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
    )
}

fn diagnostic_for_finding_with_causal(
    root: &Path,
    finding: &Finding,
    config: &SeverityConfig,
    causal_projection: Option<&CausalDeltaArtifact>,
    position_encoding: &PositionEncodingKind,
    origins: &crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
) -> Diagnostic {
    let file = display_repo_path(root, &finding.probe.location.file);
    let owner = finding
        .probe
        .owner
        .as_ref()
        .map(|owner| owner.0.as_str())
        .unwrap_or("");
    let diagnostic_id = finding
        .canonical_gap
        .as_ref()
        .map(|gap| gap.id.clone())
        .unwrap_or_else(|| {
            stable_diagnostic_id(
                "finding",
                [
                    file.as_str(),
                    finding.probe.family.as_str(),
                    owner,
                    finding.probe.expression.as_str(),
                ],
            )
        });
    let (range, expression_located) =
        diagnostic_range_for_finding(root, finding, position_encoding, origins);
    let line_level = origins
        .for_finding(finding)
        .is_some_and(|origin| {
            origin.kind == crate::analysis::diagnostic_origin::OriginKind::CoarseZeroWidth
        })
        // An empty range has no column to hover, whatever the origin kind.
        || range.start == range.end;
    let hover_end = expression_located
        .then(|| precise_hover_end(&range, line_level, finding, position_encoding))
        .flatten();
    let mut data = serde_json::json!({
        "schema_version": "0.1",
        "diagnostic_id": diagnostic_id,
        "line_level": line_level,
        "finding_id": finding.id.as_str(),
        "probe_id": finding.probe.id.to_string(),
        "classification": finding.class.as_str(),
        "probe_family": finding.probe.family.as_str(),
        "confidence": crate::domain::contract_confidence(finding.confidence),
        "source_range": {
            "file": file,
            "line": finding.probe.location.line,
            "column": finding.probe.location.column,
        },
    });
    if let Some(obj) = data.as_object_mut() {
        if let Some(end) = hover_end {
            obj.insert(
                "hover_end_character".to_string(),
                serde_json::Value::from(end),
            );
        }
        if let Some(language) = &finding.language {
            obj.insert(
                "language".to_string(),
                serde_json::Value::String(language.as_str().to_string()),
            );
        }
        if let Some(gap) = &finding.canonical_gap {
            obj.insert(
                "canonical_gap_id".to_string(),
                serde_json::Value::String(gap.id.clone()),
            );
        }
        if let Some(status) = &finding.language_status {
            obj.insert(
                "language_status".to_string(),
                serde_json::Value::String(status.as_str().to_string()),
            );
        }
        if let Some(owner_kind) = &finding.owner_kind {
            obj.insert(
                "owner_kind".to_string(),
                serde_json::Value::String(owner_kind.as_str().to_string()),
            );
        }
        if let Some(static_limit_kind) = &finding.static_limit_kind {
            obj.insert(
                "static_limit_kind".to_string(),
                serde_json::Value::String(static_limit_kind.as_str().to_string()),
            );
        }
        if let Some(actionability) = preview_actionability_for(finding) {
            obj.insert(
                "preview_actionability".to_string(),
                preview_actionability_json_value(&actionability),
            );
        }
        // RIPR-SPEC-0088: the repair-instructions code action is built from
        // this packet. Present only when the shared validator accepts it.
        if let Some(packet) = crate::output::json::typescript_repair_packet_value(finding) {
            obj.insert("typescript_repair_packet".to_string(), packet);
        }
        if let Some(witness) = DiagnosticWitness::from_finding(finding)
            && let Ok(value) = serde_json::to_value(&witness)
        {
            obj.insert(
                "explain_command".to_string(),
                serde_json::Value::String(witness.explain_command.clone()),
            );
            let mut value = value;
            if let Some(confidence) = witness.confidence.value
                && let Some(slot) = value.pointer_mut("/confidence/value")
            {
                *slot = serde_json::json!(crate::domain::contract_confidence(confidence));
            }
            obj.insert("witness".to_string(), value);
            let mut summary = crate::domain::FixInstructionSummary::from_witness(&witness);
            if let Some(gap) = &finding.canonical_gap
                && let Ok(canonical_item) =
                    crate::domain::CanonicalItemId::from_canonical_gap_id(&gap.id)
            {
                let context = crate::domain::FixInstructionIdentityContext {
                    canonical_item: Some(&canonical_item),
                    workspace_identity: None,
                    repository_head: None,
                    snapshot_currentness: None,
                    witness: Some(&witness),
                };
                summary.attach_identities(&context);
            }
            if let Ok(summary_value) = serde_json::to_value(&summary) {
                obj.insert("fix_instruction".to_string(), summary_value);
            }
        }
        if let Some(projection) = causal_projection {
            projection.insert_comparison_fields(obj);
            if let Some(delta) =
                projection.delta_for(finding.canonical_gap.as_ref().map(|gap| gap.id.as_str()))
            {
                insert_canonical_delta_fields(obj, delta);
            }
        }
    }
    Diagnostic {
        range,
        // The editor shows the same effective level as the human report,
        // GitHub and SARIF: an unconfirmed-reach or base-side `warning` is
        // Information, not a Warning-level test gap (#17756).
        severity: lsp_severity(crate::output::finding_severity::lower_unsupported_warning(
            config.for_exposure_in(&finding.class, &finding.probe.location.file),
            finding,
        ))
        // VS Code sorts the Problems list by severity, then line. Evidence from
        // removed code asks for no change, so it is a Hint: it stays readable
        // in the file without standing above a live finding (#21212).
        .map(|severity| {
            if finding.source_currentness.is_base_side() {
                DiagnosticSeverity::HINT
            } else {
                severity
            }
        }),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::finding_code(&finding.class),
        )),
        code_description: None,
        source: Some("ripr".to_string()),
        message: lsp_message(finding),
        related_information: related_information_for_finding(root, finding),
        tags: None,
        data: Some(data),
    }
}

/// #6799: a precise range is capped at the display width, so an expression
/// longer than the cap keeps its true end for hover only. Without it, the
/// tail of a long expression starting at column 0 would lose its hover once
/// the capped `0..120` range stopped reading as whole-line. The end is the
/// expression's own width from the range start, so text after the
/// expression stays uncovered. `None` when nothing was cut off, for a
/// line-level range, and for a multi-line expression. The caller only asks
/// when the range starts at the expression itself (an exact origin, or the
/// expression found verbatim on the saved line), never for a guessed start.
fn precise_hover_end(
    range: &Range,
    line_level: bool,
    finding: &Finding,
    position_encoding: &PositionEncodingKind,
) -> Option<u32> {
    let expression = finding.probe.expression.as_str();
    if line_level || range.start.line != range.end.line || expression.contains(['\n', '\r']) {
        return None;
    }
    let end = range
        .start
        .character
        .saturating_add(crate::lsp::position::character_width(
            expression,
            position_encoding,
        ));
    (end > range.end.character).then_some(end)
}

fn diagnostic_range_for_finding(
    root: &Path,
    finding: &Finding,
    position_encoding: &PositionEncodingKind,
    origins: &crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
) -> (Range, bool) {
    if let Some(origin) = origins.for_finding(finding) {
        // Numeric-only: a stored record, including coarse refusals, is not
        // replaced by a saved-line search. Absent maps keep the heuristic.
        return (
            crate::lsp::position::range_from_encoded_origin(origin, position_encoding),
            origin.kind == crate::analysis::diagnostic_origin::OriginKind::Exact,
        );
    }
    let analyzer_line = finding.probe.location.line.saturating_sub(1) as u32;
    let column = finding.probe.location.column;
    let (line, saved_line) = match saved_line_for_finding(root, finding) {
        Some((line, text)) => (line, Some(text)),
        None => (analyzer_line, None),
    };
    // The range starts at the expression only when the saved line holds it
    // verbatim; otherwise the start is a guess (#6799 hover end).
    let located = !finding.probe.expression.is_empty()
        && saved_line
            .as_deref()
            .is_some_and(|text| text.contains(finding.probe.expression.as_str()));
    let range = crate::lsp::position::expression_span_range_on_saved_line(
        line,
        column,
        &finding.probe.expression,
        position_encoding,
        saved_line.as_deref(),
    );
    (range, located)
}

/// The saved line an editor shows for a finding, with its editor line index.
fn saved_line_for_finding(root: &Path, finding: &Finding) -> Option<(u32, String)> {
    let path = absolute_finding_path(root, finding);
    // The checkout supplies this file and it is re-read at publication time,
    // after the analysis snapshot. Refuse a non-regular file before `open` so
    // a FIFO cannot block the sidecar; the diagnostic falls back to the
    // analyzer line (#19029, the rule from #15275).
    let contents = crate::bounded_input::read_repository_artifact(path).ok()?;
    let line_index = finding.probe.location.line.saturating_sub(1);
    saved_editor_line(&contents, line_index, &finding.probe.expression)
}

/// Resolve the analyzer's zero-based line to the editor line holding the
/// finding.
///
/// The analyzer numbers lines by `\n`, as git does, so a bare `\r` is not a
/// line break there. Editors end a line at `\n`, `\r\n` or a bare `\r`
/// (#8589). When the analyzer line holds a bare `\r`, it spans several editor
/// lines: locate the expression inside it and return the editor line it falls
/// on, or the analyzer line's first editor line when the expression is empty
/// or absent. Without a bare `\r` both models agree and the line is unchanged.
pub(super) fn saved_editor_line(
    contents: &str,
    analyzer_index: usize,
    expression: &str,
) -> Option<(u32, String)> {
    let mut start = 0usize;
    let mut analyzer_line = None;
    for (index, raw) in contents.split_inclusive('\n').enumerate() {
        if index == analyzer_index {
            analyzer_line = Some((start, raw));
            break;
        }
        start += raw.len();
    }
    let (line_start, raw) = analyzer_line?;
    let text = raw
        .strip_suffix('\n')
        .map_or(raw, |line| line.strip_suffix('\r').unwrap_or(line));
    // A bare `\r` on an earlier analyzer line also shifts this line's editor
    // index, so the shortcut needs the whole prefix and line to be free of one.
    if !has_bare_cr(&contents[..line_start + text.len()]) {
        return Some((analyzer_index as u32, text.to_owned()));
    }
    let offset = if expression.is_empty() {
        0
    } else {
        text.find(expression).unwrap_or(0)
    };
    let (line, editor_text) = editor_line_containing(contents, line_start + offset);
    Some((line, editor_text.to_owned()))
}

fn has_bare_cr(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes
        .iter()
        .enumerate()
        .any(|(index, &byte)| byte == b'\r' && bytes.get(index + 1) != Some(&b'\n'))
}

/// The editor line (terminators `\n`, `\r\n`, bare `\r`) that holds a byte
/// offset, with its text excluding the terminator.
fn editor_line_containing(contents: &str, byte: usize) -> (u32, &str) {
    let bytes = contents.as_bytes();
    let mut line = 0u32;
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let terminator_len = match bytes[index] {
            b'\n' => 1,
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => 2,
            b'\r' => 1,
            _ => 0,
        };
        if terminator_len == 0 {
            index += 1;
            continue;
        }
        if byte <= index {
            return (line, &contents[start..index]);
        }
        line += 1;
        index += terminator_len;
        start = index;
    }
    (line, &contents[start..])
}

fn related_information_for_finding(
    root: &Path,
    finding: &Finding,
) -> Option<Vec<DiagnosticRelatedInformation>> {
    let mut related = fix_site_related_information(root, finding)
        .into_iter()
        .collect::<Vec<_>>();
    let mut examined = examined_test_related_information(root, finding);
    // The test to fix is usually also the first one examined. One row says
    // both: which test to open, and why it does not notice the change. Two
    // tests can share a line, so the name has to match too.
    let fixed_test = DiagnosticWitness::selected_related_test(finding)
        .map(|test| format!("Related test `{}` ", test.name));
    if let Some(site) = related.first_mut()
        && let Some(fixed_test) = fixed_test
        && let Some(index) = examined.iter().position(|(row, _)| {
            row.location == site.location && row.message.starts_with(&fixed_test)
        })
    {
        let (_, reason) = examined.remove(index);
        site.message = format!("{}; {reason}", site.message);
    }
    related.extend(examined.into_iter().map(|(row, _)| row));
    nonempty_related_information(related)
}

/// Editor rows for the first examined tests that miss the change (#5344), so
/// a click opens the test the finding is about and the message says why it
/// does not catch the change. Each row comes with that reason on its own.
const MAX_EXAMINED_TEST_ROWS: usize = 3;

/// Cap matches the seam hover related-test list (`hover.rs` `.take(5)`).
const MAX_SEAM_RELATED_TEST_ROWS: usize = 5;

fn examined_test_related_information(
    root: &Path,
    finding: &Finding,
) -> Vec<(DiagnosticRelatedInformation, String)> {
    let mut seen = Vec::new();
    finding
        .related_tests
        .iter()
        // One row per test: a test with several assertion rows is one place
        // to open.
        .filter(|test| {
            let key = (&test.name, &test.file, test.line);
            let fresh = !seen.contains(&key);
            if fresh {
                seen.push(key);
            }
            fresh
        })
        .filter_map(|test| {
            let why = crate::output::related_test_miss::related_test_miss_reason(
                test,
                &finding.probe.family,
            )?;
            let reason = format!(
                "{}: {why}",
                crate::output::related_test_miss::related_test_miss_label(test)
            );
            related_information_row(
                root,
                &test.file,
                test.line,
                format!("Related test `{}` {reason}", test.name),
            )
            .map(|row| (row, reason))
        })
        .take(MAX_EXAMINED_TEST_ROWS)
        .collect()
}

/// What the editor calls the related test a witness selected.
///
/// When a static limit stops ripr, or the finding is not one to edit, the
/// hover says there is no repair step. The selected test is then only one of
/// the tests that may run the code, and "fix site" sent the reader to edit it.
/// The witness data keeps `fix_site` for tools.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FixSiteRole {
    FixSite,
    RelatedTest,
}

impl FixSiteRole {
    pub(super) fn of(finding: &Finding, witness: &DiagnosticWitness) -> Self {
        let state = crate::domain::FixInstructionSummary::from_witness(witness).state;
        if is_static_limit_instruction(state, finding) {
            Self::RelatedTest
        } else {
            Self::FixSite
        }
    }

    pub(super) fn hover_label(self) -> &'static str {
        match self {
            Self::FixSite => "fix site",
            Self::RelatedTest => "related test",
        }
    }

    fn row_prefix(self) -> &'static str {
        match self {
            Self::FixSite => "Fix site: related test",
            Self::RelatedTest => "Related test",
        }
    }
}

/// Whether the hover's fix instruction reads "this is a limit of static
/// analysis, so ripr offers no repair step".
pub(super) fn is_static_limit_instruction(
    state: crate::domain::FixInstructionState,
    finding: &Finding,
) -> bool {
    state == crate::domain::FixInstructionState::StaticLimitation
        && (finding.static_limit_kind.is_some() || !finding.is_candidate_actionable())
}

fn fix_site_related_information(
    root: &Path,
    finding: &Finding,
) -> Option<DiagnosticRelatedInformation> {
    let witness = DiagnosticWitness::from_finding(finding)?;
    let fix_site = witness.fix_site.as_ref()?;
    let test = DiagnosticWitness::selected_related_test(finding)?;
    let line = fix_site
        .oracle_location
        .as_ref()
        .map_or(fix_site.line, |location| location.line);
    let oracle = fix_site
        .current_oracle
        .as_deref()
        .map_or_else(String::new, |oracle| {
            format!(
                ": {}",
                crate::output::related_test_miss::single_line_evidence_text(
                    oracle.trim_end_matches(';')
                )
            )
        });
    related_information_row(
        root,
        Path::new(&fix_site.file),
        line,
        format!(
            "{} `{}` has {}{}",
            FixSiteRole::of(finding, &witness).row_prefix(),
            fix_site.test_name,
            crate::output::related_test_miss::oracle_projection(
                &test.oracle_strength,
                &test.oracle_kind,
                fix_site.current_oracle.is_some(),
            ),
            oracle
        ),
    )
}

fn related_information_for_seam(
    root: &Path,
    entry: &ClassifiedSeam,
) -> Option<Vec<DiagnosticRelatedInformation>> {
    let mut seen = Vec::new();
    let rows = entry
        .evidence
        .related_tests
        .iter()
        .filter(|grip| {
            let key = (&grip.test_name, &grip.file, grip.line);
            let fresh = !seen.contains(&key);
            if fresh {
                seen.push(key);
            }
            fresh
        })
        .filter_map(|grip| {
            related_information_row(
                root,
                &grip.file,
                grip.line,
                format!(
                    "Related test `{}` has {}",
                    grip.test_name,
                    crate::output::related_test_miss::oracle_projection(
                        &grip.oracle_strength,
                        &grip.oracle_kind,
                        !matches!(grip.oracle_strength, crate::domain::OracleStrength::None),
                    ),
                ),
            )
        })
        .take(MAX_SEAM_RELATED_TEST_ROWS)
        .collect();
    nonempty_related_information(rows)
}

fn related_information_for_gap(
    root: &Path,
    record: &GapRecord,
) -> Option<Vec<DiagnosticRelatedInformation>> {
    let route = record.repair_route.as_ref()?;
    let (related_path, related_name) = route
        .related_test
        .as_deref()
        .and_then(non_empty)
        .map(split_gap_related_test)
        .unwrap_or((None, None));
    let related_path = related_path.filter(|path| workspace_path_is_safe(root, path));
    let target_file = route
        .target_file
        .as_deref()
        .and_then(non_empty)
        .filter(|path| workspace_path_is_safe(root, path));
    let target_line = route
        .target_line
        .and_then(|line| usize::try_from(line).ok())
        .filter(|line| *line > 0)
        .unwrap_or(1);

    let mut rows = Vec::new();
    let mut seen = Vec::new();
    let related_file = related_path.or(target_file);
    if let Some(file) = related_file {
        let line = if target_file == Some(file) {
            target_line
        } else {
            1
        };
        let message = match related_name {
            Some(name) => format!("Related test `{name}`"),
            None => "Repair target".to_string(),
        };
        if let Some(row) = related_information_row(root, Path::new(file), line, message) {
            seen.push(PathBuf::from(file));
            rows.push(row);
        }
    }
    if let Some(file) = target_file
        && !seen.iter().any(|seen| seen.as_path() == Path::new(file))
        && let Some(row) = related_information_row(
            root,
            Path::new(file),
            target_line,
            "Repair target".to_string(),
        )
    {
        rows.push(row);
    }
    nonempty_related_information(rows)
}

/// Split a gap `related_test` into an optional workspace file and a display
/// name. `module::test` is a name, not a path; only a left-hand side that
/// looks like a file is treated as a navigation target.
fn split_gap_related_test(raw: &str) -> (Option<&str>, Option<&str>) {
    if let Some((path, name)) = raw.split_once("::") {
        let path = path.trim();
        let name = name.trim();
        if looks_like_workspace_file(path) {
            return (
                (!path.is_empty()).then_some(path),
                (!name.is_empty()).then_some(name),
            );
        }
    }
    if looks_like_workspace_file(raw) {
        (Some(raw), None)
    } else {
        (None, Some(raw))
    }
}

fn looks_like_workspace_file(path: &str) -> bool {
    let path = Path::new(path);
    path.extension().is_some() || path.components().nth(1).is_some()
}

/// Shared location builder for finding, seam, and gap related-information
/// rows. Paths outside the workspace root are omitted so publication stays
/// inside `workspace_diagnostics_are_root_contained`.
fn related_information_row(
    root: &Path,
    file: &Path,
    line: usize,
    message: String,
) -> Option<DiagnosticRelatedInformation> {
    let path = absolute_join(root, file);
    if !path_is_within_root(root, &path) {
        return None;
    }
    let uri = file_uri_for_path(&path).ok()?;
    Some(DiagnosticRelatedInformation {
        location: Location {
            uri,
            range: crate::lsp::position::line_span_range(line.saturating_sub(1) as u32),
        },
        message,
    })
}

fn nonempty_related_information(
    rows: Vec<DiagnosticRelatedInformation>,
) -> Option<Vec<DiagnosticRelatedInformation>> {
    (!rows.is_empty()).then_some(rows)
}

#[cfg(test)]
pub(super) fn diagnostic_severity_for_class(
    class: &crate::domain::ExposureClass,
) -> DiagnosticSeverity {
    lsp_severity(SeverityConfig::default().for_exposure(class))
        .unwrap_or(DiagnosticSeverity::INFORMATION)
}

fn lsp_severity(severity: ConfigSeverity) -> Option<DiagnosticSeverity> {
    match severity {
        ConfigSeverity::Off => None,
        ConfigSeverity::Info | ConfigSeverity::Note => Some(DiagnosticSeverity::INFORMATION),
        ConfigSeverity::Warning => Some(DiagnosticSeverity::WARNING),
    }
}

/// Where a Problems row without a next step sends the reader. The hover shows
/// the same message without it (#20306).
const HOVER_POINTER: &str = " Hover the highlighted code to inspect the static evidence.";

/// The diagnostic's message as the hover shows it: the reader is there already.
pub(super) fn message_in_hover(message: &str) -> String {
    message.replacen(HOVER_POINTER, "", 1)
}

fn lsp_message(finding: &Finding) -> String {
    let reconciled = reconcile_next_step(finding);
    let base = if reconciled.is_empty() {
        let explanation = match &finding.class {
            crate::domain::ExposureClass::Exposed => {
                "A test appears to observe the changed behavior"
            }
            crate::domain::ExposureClass::WeaklyExposed => {
                "Related tests may not distinguish the changed behavior"
            }
            crate::domain::ExposureClass::ReachableUnrevealed => {
                "A test reaches the change without observing its effect"
            }
            crate::domain::ExposureClass::NoStaticPath => {
                "No static test path to this change was found"
            }
            crate::domain::ExposureClass::InfectionUnknown => {
                "The changed value could not be traced"
            }
            crate::domain::ExposureClass::PropagationUnknown => {
                "The changed effect could not be traced to a test"
            }
            crate::domain::ExposureClass::StaticUnknown => {
                "Static analysis could not classify this change"
            }
        };
        format!("{explanation}.{HOVER_POINTER}")
    } else {
        reconciled
    };
    let witness_message = (finding.language_status.is_none())
        .then(|| DiagnosticWitness::from_finding(finding))
        .flatten()
        .and_then(|witness| {
            let first = witness.missing_discriminators.first()?;
            let missing = first.value.as_str();
            let subject = match witness.expected_sink.as_deref() {
                Some("error_variant") => "Exact error variant",
                Some("return_value") => "Exact return value",
                Some("struct_field") => "Exact field value",
                Some("event_call" | "call_effect") => "Expected call/effect",
                Some("match_arm") => "Expected match-arm result",
                _ => "Exact expected value",
            };
            let fix_site = witness.fix_site.as_ref();
            let detail = match fix_site {
                Some(site) if site.current_oracle.is_some() => {
                    format!(
                        "`{}` only has oracle kind `{}`",
                        site.test_name, site.oracle_kind
                    )
                }
                Some(site) => format!("`{}` has no producer-supplied oracle text", site.test_name),
                None => "the exact fix site is unavailable".to_string(),
            };
            // A guard no test enters is a missing input, not a missing
            // assertion (RIPR-SPEC-0263): the fix is an input that enters it.
            if first
                .reason
                .starts_with(crate::domain::GUARD_UNENTERED_REASON_PREFIX)
            {
                return Some(format!(
                    "No related test input enters `{missing}`; {detail}."
                ));
            }
            Some(format!("{subject} `{missing}` is not observed; {detail}."))
        });
    if finding.recommended_next_step.is_none()
        && let Some(witness_message) = witness_message
    {
        return witness_message;
    }
    // The recommended next step is generic ("add boundary tests ..."); the
    // Problems panel row is the only text many editors show, so name the
    // concrete missing input or value the witness already carries.
    // The check leads (#14465): a Problems row cut to its first words then
    // still shows what to test rather than the generic step.
    let base = match missing_check_suffix(finding, &base) {
        Some(check) => format!("{check} {base}"),
        None => base,
    };
    if finding
        .language_status
        .as_ref()
        .is_some_and(|status| status.as_str() == "preview")
    {
        // The Problems panel row is often the only text shown, so say
        // "preview" once: the producer's own step usually opens with
        // "Python preview:" or "TypeScript preview advisory:" already. The
        // TypeScript producer also serves JavaScript findings, so its prefix
        // is stripped for those too.
        // Hover keeps the full preview boundary (syntax-first, advisory).
        let language = finding
            .language
            .map(|language| language.display_name())
            .unwrap_or("Preview-language");
        let step = [
            format!("{language} preview advisory: "),
            format!("{language} preview: "),
            "TypeScript preview advisory: ".to_string(),
            "TypeScript preview: ".to_string(),
        ]
        .iter()
        .find_map(|prefix| base.strip_prefix(prefix.as_str()))
        .unwrap_or(&base);
        let step = missing_check_first(step);
        let mut message = format!("{language} preview (advisory): {step}");
        if let Some(static_limit_kind) = &finding.static_limit_kind {
            message.push_str(&format!(" Static limit: {}.", static_limit_kind.as_str()));
        }
        return message;
    }
    base
}

/// Moves the check a preview step asks for to its front: `<action> for the
/// missing check `X`; <rest>` reads `missing check `X`: <action>; <rest>`. A
/// Problems row shows about 80 characters, which ended before the check.
///
/// The check quotes source text, which can hold a backtick before any
/// punctuation. Only the producers' own endings close it: the backtick and
/// full stop that end a Python step, whose check may quote the refusal, or the
/// refusal every TypeScript step ends with. A step with neither is left as it
/// is.
fn missing_check_first(step: &str) -> std::borrow::Cow<'_, str> {
    const LINK: &str = " for the missing check `";
    let split = step.split_once(LINK).and_then(|(action, tail)| {
        let end = tail
            .strip_suffix("`.")
            .map(str::len)
            .or_else(|| tail.rfind("`; no actionable repair packet"))?;
        let (check, rest) = (&tail[..end], &tail[end + 1..]);
        (!action.is_empty() && !check.is_empty()).then_some((action, check, rest))
    });
    match split {
        Some((action, check, rest)) => format!("missing check `{check}`: {action}{rest}").into(),
        None => step.into(),
    }
}

/// `Missing check: `age == 18`.` for a finding whose witness names its first
/// missing discriminator and whose message does not already say so. Only
/// ordinary (non-preview) findings carry a witness, so a preview finding's
/// message is unchanged.
fn missing_check_suffix(finding: &Finding, base: &str) -> Option<String> {
    if finding.language_status.is_some() {
        return None;
    }
    let witness = DiagnosticWitness::from_finding(finding)?;
    // A predicate finding's generic step asks for boundary tests, so the
    // boundary input (`n == 0`) is the check it is about even when an
    // error-variant or value check sorts first (#13372).
    let boundary = matches!(finding.probe.family, crate::domain::ProbeFamily::Predicate)
        .then(|| {
            witness
                .missing_discriminators
                .iter()
                .find(|fact| fact.value.contains(" == "))
        })
        .flatten();
    let missing = boundary
        .or_else(|| witness.missing_discriminators.first())?
        .value
        .trim();
    if missing.is_empty()
        || missing.chars().count() > 80
        || missing.contains(['`', '\n'])
        || base.contains(missing)
    {
        return None;
    }
    Some(format!("Missing check: `{missing}`."))
}

fn absolute_finding_path(root: &Path, finding: &Finding) -> PathBuf {
    if finding.probe.location.file.is_absolute() {
        finding.probe.location.file.clone()
    } else {
        root.join(&finding.probe.location.file)
    }
}

/// Split diff-analysis findings into the production scope the LSP publishes
/// and the out-of-scope tail it must not pin as line-local diagnostics.
///
/// The scope predicate is the producer-owned `seeds_diff_probes` rule
/// (#3285) — the exact authority the CLI diff seeding uses, so a changed
/// `xtask/` or `build.rs` finding the CLI reports is not dropped here —
/// not a parallel LSP-only test-path matcher. It is
/// applied only to Rust anchors (`.rs`); other languages keep their own
/// adapter-owned test-file handling. Paths are relativized against the
/// workspace root first so an absolute anchor cannot be misclassified by a
/// root prefix component (e.g. a checkout under a `target/` parent).
fn partition_out_of_scope_test_file_findings(
    root: &Path,
    config: &crate::config::RiprConfig,
    findings: Vec<Finding>,
) -> (Vec<Finding>, usize) {
    // #3285: the partition consumes the producer-owned source-role
    // model — the same authority diff seeding and the seam inventory
    // use — so an opted-in production-like target keeps its editor
    // projection and every role judgment (declared Cargo targets
    // included) agrees across surfaces.
    let mut context = crate::analysis::context_for_files(
        root,
        findings
            .iter()
            .map(|finding| finding.probe.location.file.as_path()),
    );
    context.production_like_targets = config.analysis().production_like_targets().clone();
    // Cargo-validated file-wide harness evidence (#3608): the same
    // validated grant the diff seeding and seam inventory consume, so a
    // misdeclared registration degrades identically in the editor.
    context.harness_targets = crate::analysis::validated_file_wide_harness_targets(
        root,
        config.analysis().test_harnesses(),
    );
    // #4435: the same module-tree evidence the diff loop records for the
    // changed files, computed for the finding anchors.
    let anchors = findings
        .iter()
        .map(|finding| {
            let file = &finding.probe.location.file;
            file.strip_prefix(root).unwrap_or(file).to_path_buf()
        })
        .collect::<Vec<_>>();
    crate::analysis::apply_module_graph_evidence(
        root,
        &mut context,
        anchors.iter().map(|path| path.as_path()),
    );
    let mut scoped = Vec::with_capacity(findings.len());
    let mut out_of_scope = 0usize;
    for finding in findings {
        if finding_anchor_is_out_of_scope_rust_path(root, &context, &finding) {
            out_of_scope += 1;
        } else {
            scoped.push(finding);
        }
    }
    (scoped, out_of_scope)
}

fn finding_anchor_is_out_of_scope_rust_path(
    root: &Path,
    context: &crate::analysis::SourceRoleContext,
    finding: &Finding,
) -> bool {
    let file = &finding.probe.location.file;
    if file.extension().and_then(|ext| ext.to_str()) != Some("rs") {
        return false;
    }
    let relative = if file.is_absolute() {
        file.strip_prefix(root).unwrap_or(file.as_path())
    } else {
        file.as_path()
    };
    !crate::analysis::seeds_diff_probes(relative, context)
}

#[cfg(test)]
fn absolute_related_test_path(root: &Path, test: &RelatedTest) -> PathBuf {
    absolute_join(root, &test.file)
}

mod withheld_preview_wording;

#[cfg(test)]
mod bounded_group_data_tests;
#[cfg(test)]
mod seam_diagnostic_tests;

/// Reject-list tests for the LSP diagnostics severity policy (RIPR-SPEC-0076).
///
/// The hard rule: no WARNING (or higher) may be emitted for a finding or gap
/// record that lacks a complete repair packet. Seam diagnostics are exempt —
/// they carry structural grip-class signals, not repair packets (see comment
/// on `gap_record_diagnostic_severity`).
///
/// These tests are the behavioral proof: each asserts the correct
/// severity or suppression outcome for the named policy condition.
#[cfg(test)]
mod diagnostic_policy_tests;

/// PARITY TEST (#1209): LSP diagnostic surface must route `recommended_next_step`
/// through `reconcile_next_step` — a complete TypeScript repair packet must NOT
/// emit the blocked-state disclosure string, and a blocked packet MUST still
/// emit it.
///
/// `lsp_message` is private, so this test must live inside the diagnostics module
/// where it has direct access.
#[cfg(test)]
mod lsp_next_step_parity_tests;

#[cfg(test)]
mod canonical_group_member_tests;

#[cfg(test)]
mod delivery_tests;

#[cfg(test)]
mod camel_case_words_tests;

#[cfg(test)]
mod editor_root_remedy_tests;

#[cfg(test)]
mod saved_line_tests;
