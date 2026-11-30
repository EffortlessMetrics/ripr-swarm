use super::component_outcome::{AnalysisComponent, ComponentOutcome};
use super::config::LspAnalysisConfig;
use super::gap_artifacts::{
    GapArtifactKind, GapArtifactRejection, GapArtifactValidationContext, bind_portable_command,
    validate_gap_artifact, validate_workspace_gap_artifact_report, workspace_path_is_safe,
};
use super::state::{
    AnalysisFailureKind, AnalysisSnapshot, CommittedDiagnostics, DocumentStalenessReason,
    HarnessFactsOnSnapshot, RefreshMetadata,
};
use super::uri::{
    CappedArtifactRead, absolute_join, display_path, file_uri_for_path, path_from_file_uri,
    path_is_within_root, read_artifact_capped,
};
use crate::agent::command_specs::{command_display_is_nonblank, command_displays_are_complete};
use crate::analysis::ClassifiedSeam;
use crate::analysis::cancellation::AnalysisCancellationToken;
use crate::analysis::inventory_classified_seams_at_with_config;
use crate::analysis::language_outcome::LanguageCompletenessView;
use crate::analysis::seams::SeamGripClass;
use crate::analysis_outcome::AnalysisOutcome;
use crate::app::causal_projection::{
    CANONICAL_DELTA_RECOVERY, CausalDeltaArtifact, insert_canonical_delta_fields,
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
                "related_tests": finding
                    .related_tests
                    .iter()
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
                "evidence": finding.evidence,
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
        }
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
        if !finding_is_visible_in_profile(projection.profile, &primary)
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
                Some("explain_command" | "verification_commands" | "receipt_command")
            ) {
                // The drill-in and gap verify/receipt commands name the
                // checkout (#3948, #4001); equivalent checkouts must still
                // share one cache identity.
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
    omissions: &BTreeMap<String, super::diagnostic_budget::DocumentDeliveryOmission>,
) -> Vec<Diagnostic> {
    let mut diagnostics = snapshot.served_diagnostics_for_uri(uri);
    if let Some((stored_uri, _)) = snapshot.diagnostics_entry_for_uri(uri)
        && let Some(omission) = omissions.get(stored_uri.as_str())
    {
        diagnostics.push(delivery_omission_diagnostic(omission));
    }
    push_unlisted_language_not_analyzed(snapshot, uri, &mut diagnostics);
    push_empty_scope_marker(snapshot, uri, &mut diagnostics);
    diagnostics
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

/// True for a served-not-stored scope marker: the empty-scope marker (#13441)
/// or the incomplete-analysis marker (#13562, `data.kind` `incomplete_analysis`).
/// It is never line-local evidence and never part of the committed baseline.
pub(super) fn is_empty_scope_marker(diagnostic: &Diagnostic) -> bool {
    diagnostic
        .data
        .as_ref()
        .is_some_and(|data| data["kind"] == "empty_scope" || data["kind"] == "incomplete_analysis")
        && diagnostic.code
            == Some(NumberOrString::String(
                super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE.to_string(),
            ))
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

/// The marker for an empty analysis scope. Shares the governed
/// `ripr-diagnostic-language-not-analyzed` code (nothing was analyzed, so an
/// empty list is not a clean result) with `data.kind` `empty_scope`.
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
    )
    .unwrap_or_else(|| super::backend::EMPTY_SCOPE_LSP_RETRY_ROUTE.to_string());
    Diagnostic {
        range: Range::default(),
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!("ripr: {disclosure} This is a static advisory, not runtime evidence."),
        data: Some(serde_json::json!({
            "delivery_eligible": true,
            "kind": "empty_scope",
            "not_analyzed_reason": "empty_scope",
            "recovery": super::backend::EMPTY_SCOPE_LSP_RETRY_ROUTE,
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
        diagnostics.push(language_not_analyzed_diagnostic(
            language,
            &relative.to_string_lossy().replace('\\', "/"),
            &super::config::LspAnalysisConfig::default(),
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
            "Displayed diagnostics are a bounded subset: {} of {} current diagnostics were omitted. Narrow the diff or profile, or retrieve current details through {}. This document result is incomplete.",
            omission.omitted_count, omission.total_count, omission.retrieval_route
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
            "Save the file if it is new, then refresh (`ripr.refresh`) so ripr can restore them.",
        ),
        DocumentStalenessReason::SavedContentNotYetAnalyzed => (
            "await_analysis_or_refresh",
            "They return when ripr analyzes the saved file; run `ripr.refresh` if they do not.",
        ),
        DocumentStalenessReason::OutsideAnalyzedRoot => (
            "open_repository_in_own_session",
            OUTSIDE_ANALYZED_ROOT_ROUTE,
        ),
    };
    Diagnostic {
        severity: Some(DiagnosticSeverity::INFORMATION),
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
    /// analysis until the configuration is repaired.
    FixConfiguration,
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
    },
}

impl AnalysisPendingRecovery {
    pub(super) fn recovery_id(&self) -> &'static str {
        match self {
            Self::SaveOrRefresh => "save_or_refresh",
            Self::AnalysisRunning => "analysis_running",
            Self::FixConfiguration => "fix_configuration",
            Self::RootBlocked(route) => route,
            Self::AnalysisFailed { .. } => "fix_failure_then_refresh",
        }
    }

    /// The served payload identity: the recovery id, plus a digest of the
    /// failure detail for a failed attempt, so a different failure re-renders
    /// instead of answering `unchanged` with stale reason text.
    pub(super) fn payload_identity(&self) -> String {
        match self {
            Self::AnalysisFailed { kind, detail } => format!(
                "{}:{}",
                self.recovery_id(),
                stable_diagnostic_id(
                    "ripr-analysis-failed-marker-v1",
                    [kind.as_str(), detail.as_str()]
                )
            ),
            _ => self.recovery_id().to_string(),
        }
    }

    fn route_text(&self) -> String {
        let route = match self {
            Self::SaveOrRefresh => "Save a file or run `ripr.refresh` to start analysis.",
            Self::AnalysisRunning => "Results replace this marker when it finishes.",
            Self::FixConfiguration => {
                "Fix the workspace configuration and reload it; analysis cannot start until the configuration is valid."
            }
            Self::RootBlocked("refresh") => "Run `ripr.refresh` to analyze the workspace.",
            Self::RootBlocked(_) => {
                "Select a single workspace root and restart the language server."
            }
            Self::AnalysisFailed { detail, .. } => {
                let detail = detail.trim_end();
                let separator = if detail.ends_with(['.', '!', '?']) {
                    " "
                } else {
                    ". "
                };
                return format!(
                    "The last analysis attempt failed: {detail}{separator}Fix that cause, then save a file or run `ripr.refresh` to analyze again."
                );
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
    Diagnostic {
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_ANALYSIS_PENDING_CODE.to_string(),
        )),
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
            super::diagnostic_budget::DiagnosticDeliveryOutcome::Unavailable { detail, .. } => {
                format!("delivery-unavailable:{detail}")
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
    let session_controlled = |key: &str| {
        matches!(
            config
                .session_value_sources()
                .get(key)
                .and_then(|source| source.as_str()),
            Some("pulled") | Some("initialization")
        )
    };
    if config.diagnostic_profile != LspDiagnosticProfile::Full {
        let (message, recovery) = if session_controlled("diagnostic_profile") {
            (
                format!(
                    "repo-wide spot diagnostics require the full diagnostic profile (current: {}, \
                     from a session setting)",
                    config.diagnostic_profile.as_str()
                ),
                "set the diagnosticProfile session setting (VS Code setting \
                 ripr.diagnosticProfile) to full, then run ripr.refresh",
            )
        } else {
            (
                format!(
                    "repo-wide spot diagnostics require the full diagnostic profile (current: {})",
                    config.diagnostic_profile.as_str()
                ),
                "set [lsp] diagnostic_profile = \"full\" in ripr.toml, then run ripr.refresh",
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
                 ripr.seamDiagnostics) to true, then run ripr.refresh",
            )
        } else {
            (
                "repo-wide spot diagnostics are disabled by configuration",
                "set [lsp] seam_diagnostics = true in ripr.toml, then run ripr.refresh",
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
            "enable the rust language in the [languages] configuration, then run ripr.refresh",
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
            progress_sink,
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
    // policy: finding WARNINGs become INFORMATION. Gap-record diagnostics are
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

    let causal_projection = match CausalDeltaArtifact::read(&root) {
        Ok(None) => None,
        Ok(Some(projection)) => {
            component_outcomes.push(ComponentOutcome::complete(
                AnalysisComponent::CausalProjection,
            ));
            Some(projection)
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

    // The session analyzed the saved worktree (#3183), so the witness
    // command replays that diff source against the workspace root, the same
    // route `ripr.collectContext` ships (#5994).
    let navigation =
        crate::app::finding_navigation_with_worktree(&config.check_input(&root), None, false, true);
    let mut grouped = finding_diagnostics_by_uri_with_profile(
        &root,
        &findings,
        config.repo_config().severity(),
        is_full_run,
        FindingDiagnosticProjection::new(
            config.diagnostic_profile,
            &config.position_encoding,
            &origins,
        )
        .with_causal(causal_projection.as_ref())
        .with_analysis_outcome(analysis_outcome.as_ref())
        .with_navigation(Some(&navigation)),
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
        language_view,
        rust_diagnostic_origins: origins,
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

/// Most withheld-gap markers one analysis snapshot publishes (files in
/// path order). The budget exempts the marker, so the producer bounds it; the
/// status `withheld_findings` counts still disclose every withheld finding.
pub(super) const MAX_WITHHELD_PREVIEW_MARKERS: usize = 50;

/// One Hint on each file whose gap findings the actionable profile withheld
/// (#11296, #11798), anchored on the first withheld finding, so an empty
/// list never reads as a clean file. A preview-language file gets the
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
        let Some(first) = members.first() else {
            continue;
        };
        let Ok(uri) = file_uri_for_path(&absolute_finding_path(root, first)) else {
            continue;
        };
        let anchor = diagnostic_for_finding_with_causal(
            root,
            first,
            config.repo_config().severity(),
            None,
            &config.position_encoding,
            origins,
        );
        let language = first.language.map(|language| language.as_str());
        let count = members.len();
        let recovery = "set diagnosticProfile: full or run `ripr check`";
        let path = display_repo_path(root, &file).to_string();
        let marker = if finding_is_withheld_preview_profile_finding(first) {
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
            // One hint per range (#15315): the marker is anchored on the
            // first withheld finding, so that line's row would stack a second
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
            |owner| format!("`{owner}`"),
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
            format!(
                "preview {language}: {} for {subject}, not an actionable gap",
                finding.class.as_str()
            )
        } else {
            format!(
                "preview {language}: {} for {subject} ({count} changes on this line), not an actionable gap",
                classes.join(", ")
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
    Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::HINT),
        code: Some(NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "ripr: {count} changed-behavior finding(s) with no static test path found or weak \
             static evidence not shown under the actionable profile; {recovery}"
        ),
        // Deliberately no `delivery_eligible`, `finding_id`, repair, witness
        // or `preview_actionability` data: this is a passive limitation.
        data: Some(serde_json::json!({
            "kind": "gap_findings_withheld",
            "limitation": "actionable_profile_withheld_gap",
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
    for path in &coverage.named_paths {
        let Some(language) = coverage.not_enabled_language(Path::new(path), view) else {
            continue;
        };
        let Ok(uri) = file_uri_for_path(&root.join(path)) else {
            continue;
        };
        grouped
            .entry(uri)
            .or_default()
            .push(language_not_analyzed_diagnostic(language, path, config));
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
) -> Diagnostic {
    let recovery = super::backend::language_adapter_not_enabled_recovery(language, Some(config), 1);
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
             findings here does not mean it is clean. Fix: {recovery}."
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
    // Oversized-diff and cancellation retain their existing String owners.
    let message = error.to_string();
    if crate::analysis::is_diff_scope_oversized(&message) {
        return Ok(oversized_diff_limited_diagnostics(
            root,
            config,
            defer_seam_inventory,
            message,
        ));
    }
    // The typed family survives `with_context`; classify before the Display
    // boundary so the wire never depends on message wording (#6740).
    let kind = if error.check_failure_kind() == Some(CheckFailureKind::BaseUnresolvable) {
        AnalysisFailureKind::BaseUnresolvable
    } else {
        AnalysisFailureKind::AnalysisError
    };
    Err(WorkspaceAnalysisFailure {
        message: error.with_context("workspace analysis failed").into(),
        kind,
    })
}

/// A workspace analysis failure carrying the wire failure kind chosen at the
/// typed `CoreError` boundary, so the backend reports it without re-reading
/// the message text (#6740).
#[derive(Debug)]
pub(super) struct WorkspaceAnalysisFailure {
    pub(super) message: String,
    pub(super) kind: AnalysisFailureKind,
}

impl std::fmt::Display for WorkspaceAnalysisFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<String> for WorkspaceAnalysisFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            kind: AnalysisFailureKind::AnalysisError,
        }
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
        language_view: None,
        rust_diagnostic_origins: Default::default(),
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
        crate::analysis::DIFF_SCOPE_OVERSIZED_PREFIX,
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
        language_view: None,
        rust_diagnostic_origins: Default::default(),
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
/// applies; it is a member of the `limited` family for severity-downgrade
/// policy purposes. `"limited_partial_scope"` (RIPR-PROP-0019) is returned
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
    let has_static_limit = findings.iter().any(|f| f.static_limit_kind.is_some())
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
    if outcome.kind != Some(crate::analysis::DIFF_SCOPE_OVERSIZED_PREFIX) {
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
fn repo_scope_and_wrapped_guard_errors_do_not_convert() -> Result<(), String> {
    // #2299: the conversion guard matches ONLY the raw, unwrapped
    // `diff_scope_oversized` guard error — the distinct `repo_scope_oversized`
    // guard (#2109), wrapped errors, and forged lookalikes keep the
    // no-snapshot `Err` path.
    for lookalike in [
        "repo_scope_oversized: 900 indexed files exceed the repo guard",
        "workspace analysis failed: diff_scope_oversized: wrapped must not match",
        "adiff_scope_oversized: forged prefix must not match",
        "diff_scope_oversizedness: unrelated failure",
        "diff_scope_oversized_metadata: unrelated failure",
        "diff_scope_oversized",
        "diff_scope_oversized : invalid delimiter",
        "diff_scope_oversized\n: invalid delimiter",
        "diff_scope_oversized\r\n: invalid delimiter",
        " diff_scope_oversized: not raw",
        "\ndiff_scope_oversized: not raw",
        "ripr: diff_scope_oversized: wrapped",
        "git_invocation_timeout: a different guard",
        "review_guidance_oversized: a different guard",
    ] {
        if crate::analysis::is_diff_scope_oversized(lookalike) {
            return Err(format!("non-guard error matched the guard: {lookalike}"));
        }
    }
    for error in [
        "diff_scope_oversized: 900 indexed Rust files exceed the 800-file guard",
        "diff_scope_oversized:	900 indexed files",
        "diff_scope_oversized:\n900 indexed files",
    ] {
        if !crate::analysis::is_diff_scope_oversized(error) {
            return Err(format!(
                "the named guard error must match the guard: {error:?}"
            ));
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
    let (regeneration_command_specs, regeneration_command_specs_error) = regeneration_specs_payload(
        record
            .command_specs
            .as_ref()
            .map(|specs| specs.regeneration.as_slice())
            .unwrap_or(&[]),
    );
    let mut data = serde_json::json!({
        "schema_version": "0.1",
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
        "regeneration_commands": record.regeneration_commands,
        "regeneration_command_specs": regeneration_command_specs,
        "receipt_command": record
            .receipt_command
            .as_deref()
            .and_then(|command| bind_portable_command(root, command)),
        "receipt": record.receipt,
        "authority_boundary": record.authority_boundary,
    });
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
    let mut data = serde_json::json!({
        "schema_version": "0.1",
        "diagnostic_id": diagnostic_id,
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
        range: diagnostic_range_for_finding(root, finding, position_encoding, origins),
        severity: lsp_severity(
            config.for_exposure_in(&finding.class, &finding.probe.location.file),
        ),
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

fn diagnostic_range_for_finding(
    root: &Path,
    finding: &Finding,
    position_encoding: &PositionEncodingKind,
    origins: &crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
) -> Range {
    if let Some(origin) = origins.for_finding(finding) {
        // Numeric-only: a stored record, including coarse refusals, is not
        // replaced by a saved-line search. Absent maps keep the heuristic.
        return crate::lsp::position::range_from_encoded_origin(origin, position_encoding);
    }
    let analyzer_line = finding.probe.location.line.saturating_sub(1) as u32;
    let column = finding.probe.location.column;
    let (line, saved_line) = match saved_line_for_finding(root, finding) {
        Some((line, text)) => (line, Some(text)),
        None => (analyzer_line, None),
    };
    crate::lsp::position::expression_span_range_on_saved_line(
        line,
        column,
        &finding.probe.expression,
        position_encoding,
        saved_line.as_deref(),
    )
}

/// The saved line an editor shows for a finding, with its editor line index.
fn saved_line_for_finding(root: &Path, finding: &Finding) -> Option<(u32, String)> {
    let path = absolute_finding_path(root, finding);
    let contents = std::fs::read_to_string(path).ok()?;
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
    related.extend(examined_test_related_information(root, finding));
    nonempty_related_information(related)
}

/// Editor rows for the first examined tests that miss the change (#5344), so
/// a click opens the test the finding is about and the message says why it
/// does not catch the change.
const MAX_EXAMINED_TEST_ROWS: usize = 3;

/// Cap matches the seam hover related-test list (`hover.rs` `.take(5)`).
const MAX_SEAM_RELATED_TEST_ROWS: usize = 5;

fn examined_test_related_information(
    root: &Path,
    finding: &Finding,
) -> Vec<DiagnosticRelatedInformation> {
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
            related_information_row(
                root,
                &test.file,
                test.line,
                format!(
                    "Related test `{}` {}: {why}",
                    test.name,
                    crate::output::related_test_miss::related_test_miss_label(test)
                ),
            )
        })
        .take(MAX_EXAMINED_TEST_ROWS)
        .collect()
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
        .map_or_else(String::new, |oracle| format!(": {oracle}"));
    related_information_row(
        root,
        Path::new(&fix_site.file),
        line,
        format!(
            "Fix site: related test `{}` has {}{}",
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
        format!("{explanation}. Hover the highlighted code to inspect the static evidence.")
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
        let mut message = format!("{language} preview (advisory): {step}");
        if let Some(static_limit_kind) = &finding.static_limit_kind {
            message.push_str(&format!(" Static limit: {}.", static_limit_kind.as_str()));
        }
        return message;
    }
    base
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

#[cfg(test)]
mod seam_diagnostic_tests {
    use super::*;
    use crate::analysis::seams::{
        ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
    };
    use crate::analysis::test_grip_evidence::{
        RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence, TestTargetEvidence,
    };
    use crate::domain::{Confidence, OracleKind, OracleStrength, StageEvidence, StageState};
    use crate::output::gap_decision_ledger::{GapAnchor, GapRepairRoute, ProjectionEligibility};
    use std::fs;

    fn stage(state: StageState) -> StageEvidence {
        StageEvidence::new(state, Confidence::Medium, "test stage")
    }

    fn classified(class: SeamGripClass) -> ClassifiedSeam {
        let seam = RepoSeam::new(
            "src/pricing.rs",
            "pricing::discounted_total",
            SeamKind::PredicateBoundary,
            42,
            88,
            "amount >= discount_threshold",
            RequiredDiscriminator::BoundaryValue {
                description: "amount >= discount_threshold".to_string(),
            },
            ExpectedSink::ReturnValue,
        );
        let evidence = TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::Weak),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
        };
        ClassifiedSeam {
            seam,
            evidence,
            class,
        }
    }

    fn related_grip(name: &str, file: &str, line: usize) -> std::sync::Arc<RelatedTestGrip> {
        std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: name.to_string(),
            file: PathBuf::from(file),
            line,
            test_target: Some(TestTargetEvidence::fixture(name, Path::new(file), line)),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "exact value assertion".to_string(),
            relation_reason: RelationReason::DirectOwnerCall,
            relation_confidence: RelationConfidence::High,
        })
    }

    #[test]
    fn weakly_gripped_seam_emits_warning_with_stable_code() -> Result<(), String> {
        let entry = classified(SeamGripClass::WeaklyGripped);
        let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| "expected diagnostic for weakly_gripped".to_string())?;
        if diag.severity != Some(DiagnosticSeverity::WARNING) {
            return Err(format!("expected WARNING, got {:?}", diag.severity));
        }
        match &diag.code {
            Some(NumberOrString::String(code)) if code == "ripr-seam-weakly-gripped" => Ok(()),
            other => Err(format!("expected ripr-seam-weakly-gripped, got {other:?}")),
        }
    }

    #[test]
    fn ungripped_and_reachable_unrevealed_emit_warning() -> Result<(), String> {
        for class in [SeamGripClass::Ungripped, SeamGripClass::ReachableUnrevealed] {
            let entry = classified(class);
            let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
                .ok_or_else(|| format!("expected diagnostic for {}", class.as_str()))?;
            if diag.severity != Some(DiagnosticSeverity::WARNING) {
                return Err(format!(
                    "expected WARNING for {}, got {:?}",
                    class.as_str(),
                    diag.severity
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn unknown_classes_emit_information() -> Result<(), String> {
        for class in [
            SeamGripClass::ActivationUnknown,
            SeamGripClass::PropagationUnknown,
            SeamGripClass::ObservationUnknown,
            SeamGripClass::DiscriminationUnknown,
        ] {
            let entry = classified(class);
            let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
                .ok_or_else(|| format!("expected diagnostic for {}", class.as_str()))?;
            if diag.severity != Some(DiagnosticSeverity::INFORMATION) {
                return Err(format!(
                    "expected INFORMATION for {}, got {:?}",
                    class.as_str(),
                    diag.severity
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn opaque_emits_information_severity() -> Result<(), String> {
        let entry = classified(SeamGripClass::Opaque);
        let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| "expected diagnostic for opaque".to_string())?;
        if diag.severity != Some(DiagnosticSeverity::INFORMATION) {
            return Err(format!("expected INFORMATION, got {:?}", diag.severity));
        }
        Ok(())
    }

    #[test]
    fn opaque_seam_message_includes_reach_witness_summary() -> Result<(), String> {
        let mut entry = classified(SeamGripClass::Opaque);
        entry.evidence.reach = StageEvidence::new(
            StageState::Opaque,
            Confidence::Low,
            "Reach unresolved (rust_integration_public_api_path_unresolved): `checks_out` (tests/checkout.rs:1) calls `checkout`".to_string(),
        );
        let message = lsp_seam_message(&entry);
        if !message.contains("`checks_out`") || !message.contains("calls `checkout`") {
            return Err(format!(
                "expected reach witness in Problems message: {message}"
            ));
        }
        Ok(())
    }

    #[test]
    fn configured_seam_severity_can_disable_a_class() -> Result<(), String> {
        let config =
            crate::config::tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
        let entry = classified(SeamGripClass::WeaklyGripped);
        let diagnostic = diagnostic_for_classified_seam_with_config(
            Path::new("/repo"),
            &entry,
            config.severity(),
        );
        if diagnostic.is_some() {
            return Err("configured off severity should suppress seam diagnostic".to_string());
        }
        Ok(())
    }

    #[test]
    fn strongly_gripped_emits_no_diagnostic() {
        let entry = classified(SeamGripClass::StronglyGripped);
        assert!(diagnostic_for_classified_seam(Path::new("/repo"), &entry).is_none());
    }

    #[test]
    fn intentional_and_suppressed_emit_no_diagnostic() {
        for class in [SeamGripClass::Intentional, SeamGripClass::Suppressed] {
            let entry = classified(class);
            assert!(
                diagnostic_for_classified_seam(Path::new("/repo"), &entry).is_none(),
                "{} should produce no diagnostic",
                class.as_str()
            );
        }
    }

    #[test]
    fn diagnostic_data_field_carries_seam_id_and_grip_class() -> Result<(), String> {
        let entry = classified(SeamGripClass::WeaklyGripped);
        let diag = diagnostic_for_classified_seam(Path::new("/repo-a"), &entry)
            .ok_or_else(|| "expected diagnostic".to_string())?;
        let equivalent = diagnostic_for_classified_seam(Path::new("/repo-b"), &entry)
            .ok_or_else(|| "expected equivalent diagnostic".to_string())?;
        let data = diag
            .data
            .as_ref()
            .ok_or_else(|| "missing data".to_string())?;
        let seam_id = data
            .get("seam_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing seam_id".to_string())?;
        if seam_id != entry.seam.id().as_str() {
            return Err(format!("seam_id mismatch: {seam_id}"));
        }
        let grip_class = data
            .get("grip_class")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing grip_class".to_string())?;
        if grip_class != "weakly_gripped" {
            return Err(format!("grip_class mismatch: {grip_class}"));
        }
        assert_eq!(
            data["diagnostic_id"],
            equivalent
                .data
                .as_ref()
                .ok_or_else(|| "missing equivalent data".to_string())?["diagnostic_id"]
        );
        Ok(())
    }

    #[test]
    fn gap_record_diagnostic_carries_shared_repair_payload() -> Result<(), String> {
        let record = gap_record(true);
        let (_, diagnostic) = diagnostic_for_gap_record(
            Path::new("/repo"),
            Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
            &record,
        )
        .ok_or_else(|| "expected gap diagnostic".to_string())?;

        if diagnostic.severity != Some(DiagnosticSeverity::WARNING) {
            return Err(format!(
                "expected warning severity, got {:?}",
                diagnostic.severity
            ));
        }
        match &diagnostic.code {
            Some(NumberOrString::String(code)) if code == "ripr-gap-MissingBoundaryAssertion" => {}
            other => return Err(format!("unexpected diagnostic code: {other:?}")),
        }
        // #10695: plain words in the Problems panel; the CamelCase kind and
        // route stay in the code and `data` payload asserted below.
        if !diagnostic
            .message
            .starts_with("Missing boundary assertion: amount >= threshold.")
            || !diagnostic.message.contains("Suggested check:")
            || diagnostic.message.contains("AddBoundaryAssertion")
            || diagnostic.message.contains("MissingBoundaryAssertion")
            || diagnostic.message.contains("confidence")
        {
            return Err(format!(
                "unexpected gap diagnostic message: {}",
                diagnostic.message
            ));
        }
        let data = diagnostic
            .data
            .as_ref()
            .ok_or_else(|| "missing diagnostic data".to_string())?;
        assert_eq!(data["source"], "gap_decision_ledger");
        assert_eq!(data["gap_id"], "gap:pr:pricing:threshold-boundary");
        assert_eq!(data["gap_kind"], "MissingBoundaryAssertion");
        assert_eq!(data["repair_route"]["route_kind"], "AddBoundaryAssertion");
        assert_eq!(
            data["verification_commands"][0],
            "cargo xtask fixtures boundary_gap"
        );
        let related = diagnostic
            .related_information
            .as_ref()
            .ok_or_else(|| "expected gap related information".to_string())?;
        assert_eq!(related.len(), 1);
        assert_eq!(
            related[0].location.uri.as_str(),
            "file:///repo/tests/pricing.rs"
        );
        assert_eq!(related[0].location.range.start.line, 32);
        assert_eq!(related[0].message, "Related test `discount_threshold`");
        Ok(())
    }

    #[test]
    fn gap_record_diagnostic_omits_unsafe_related_paths() -> Result<(), String> {
        let mut record = gap_record(true);
        if let Some(route) = record.repair_route.as_mut() {
            route.target_file = Some("../outside.rs".to_string());
            route.related_test = Some("../outside.rs::escaped".to_string());
        }
        let (_, diagnostic) = diagnostic_for_gap_record(
            Path::new("/repo"),
            Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
            &record,
        )
        .ok_or_else(|| "expected gap diagnostic".to_string())?;
        if diagnostic.related_information.is_some() {
            return Err(format!(
                "unsafe related paths must not become relatedInformation: {:?}",
                diagnostic.related_information
            ));
        }
        Ok(())
    }

    #[test]
    fn gap_record_diagnostic_treats_module_related_test_as_a_name() -> Result<(), String> {
        let mut record = gap_record(true);
        if let Some(route) = record.repair_route.as_mut() {
            route.related_test = Some("pricing::discount_threshold".to_string());
            route.target_file = Some("tests/pricing.rs".to_string());
            route.target_line = Some(33);
        }
        let (_, diagnostic) = diagnostic_for_gap_record(
            Path::new("/repo"),
            Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
            &record,
        )
        .ok_or_else(|| "expected gap diagnostic".to_string())?;
        let related = diagnostic
            .related_information
            .as_ref()
            .ok_or_else(|| "expected gap related information".to_string())?;
        assert_eq!(related.len(), 1);
        assert_eq!(
            related[0].location.uri.as_str(),
            "file:///repo/tests/pricing.rs"
        );
        assert_eq!(related[0].location.range.start.line, 32);
        assert_eq!(
            related[0].message,
            "Related test `pricing::discount_threshold`"
        );
        Ok(())
    }

    #[test]
    fn gap_record_diagnostic_emits_distinct_target_when_related_test_file_differs()
    -> Result<(), String> {
        let mut record = gap_record(true);
        if let Some(route) = record.repair_route.as_mut() {
            route.related_test = Some("tests/observer.rs::observes".to_string());
            route.target_file = Some("tests/pricing.rs".to_string());
            route.target_line = Some(33);
        }
        let (_, diagnostic) = diagnostic_for_gap_record(
            Path::new("/repo"),
            Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
            &record,
        )
        .ok_or_else(|| "expected gap diagnostic".to_string())?;
        let related = diagnostic
            .related_information
            .as_ref()
            .ok_or_else(|| "expected gap related information".to_string())?;
        assert_eq!(related.len(), 2);
        assert_eq!(
            related[0].location.uri.as_str(),
            "file:///repo/tests/observer.rs"
        );
        assert_eq!(related[0].location.range.start.line, 0);
        assert_eq!(related[0].message, "Related test `observes`");
        assert_eq!(
            related[1].location.uri.as_str(),
            "file:///repo/tests/pricing.rs"
        );
        assert_eq!(related[1].location.range.start.line, 32);
        assert_eq!(related[1].message, "Repair target");
        Ok(())
    }

    #[test]
    fn seam_diagnostic_attaches_related_test_information() -> Result<(), String> {
        let mut entry = classified(SeamGripClass::WeaklyGripped);
        entry.evidence.related_tests = vec![related_grip(
            "below_threshold_has_no_discount",
            "tests/pricing.rs",
            12,
        )];
        let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| "expected seam diagnostic".to_string())?;
        let related = diagnostic
            .related_information
            .as_ref()
            .ok_or_else(|| "expected seam related information".to_string())?;
        assert_eq!(related.len(), 1);
        assert_eq!(
            related[0].location.uri.as_str(),
            "file:///repo/tests/pricing.rs"
        );
        assert_eq!(related[0].location.range.start.line, 11);
        assert_eq!(
            related[0].message,
            "Related test `below_threshold_has_no_discount` has strong exact value oracle"
        );
        Ok(())
    }

    #[test]
    fn seam_diagnostic_oracle_wording_distinguishes_ungraded_assertions() -> Result<(), String> {
        for (kind, strength, expected) in [
            (
                OracleKind::ExactValue,
                OracleStrength::Unknown,
                "exact value oracle, not graded against this probe",
            ),
            (
                OracleKind::Unknown,
                OracleStrength::Unknown,
                "an unclassified oracle, not graded against this probe",
            ),
            (
                OracleKind::ExactValue,
                OracleStrength::Strong,
                "strong exact value oracle",
            ),
        ] {
            let mut entry = classified(SeamGripClass::WeaklyGripped);
            let mut grip = related_grip("observes_price", "tests/pricing.rs", 12);
            let test = std::sync::Arc::make_mut(&mut grip);
            test.oracle_kind = kind;
            test.oracle_strength = strength;
            entry.evidence.related_tests = vec![grip];
            let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
                .ok_or_else(|| "expected seam diagnostic".to_string())?;
            let rows = diagnostic
                .related_information
                .as_ref()
                .ok_or_else(|| "expected related information".to_string())?;
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0].location.uri.as_str(),
                "file:///repo/tests/pricing.rs"
            );
            assert_eq!(rows[0].location.range.start.line, 11);
            assert_eq!(
                rows[0].message,
                format!("Related test `observes_price` has {expected}")
            );
        }
        Ok(())
    }

    #[test]
    fn seam_diagnostic_omits_out_of_root_related_tests_and_keeps_in_root_rows() -> Result<(), String>
    {
        let mut entry = classified(SeamGripClass::WeaklyGripped);
        entry.evidence.related_tests = vec![
            related_grip("escaped", "../outside.rs", 4),
            related_grip("kept", "tests/pricing.rs", 12),
        ];
        let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| "expected seam diagnostic".to_string())?;
        let related = diagnostic
            .related_information
            .as_ref()
            .ok_or_else(|| "expected in-root related information".to_string())?;
        assert_eq!(related.len(), 1);
        assert_eq!(
            related[0].message,
            "Related test `kept` has strong exact value oracle"
        );
        assert_eq!(
            related[0].location.uri.as_str(),
            "file:///repo/tests/pricing.rs"
        );
        Ok(())
    }

    #[test]
    fn seam_diagnostic_caps_related_information_like_hover() -> Result<(), String> {
        let mut entry = classified(SeamGripClass::WeaklyGripped);
        entry.evidence.related_tests = (1..=6)
            .map(|index| related_grip(&format!("case_{index}"), "tests/pricing.rs", index * 10))
            .collect();
        let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| "expected seam diagnostic".to_string())?;
        let related = diagnostic
            .related_information
            .as_ref()
            .ok_or_else(|| "expected seam related information".to_string())?;
        assert_eq!(related.len(), MAX_SEAM_RELATED_TEST_ROWS);
        assert!(
            related
                .iter()
                .all(|row| row.message.contains("Related test `case_")),
            "expected retained rows to keep the finding-family related-test prefix: {related:?}"
        );
        assert!(
            !related.iter().any(|row| row.message.contains("`case_6`")),
            "the sixth related test must stay off the diagnostic: {related:?}"
        );
        Ok(())
    }

    #[test]
    fn gap_record_diagnostic_requires_projection_eligibility_and_anchor() {
        let mut record = gap_record(false);
        assert!(
            diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record)
                .is_none()
        );

        record.projection_eligibility.insert(
            "lsp_diagnostic".to_string(),
            ProjectionEligibility {
                eligible: true,
                reason: "local_file_scope".to_string(),
            },
        );
        record.anchor = None;
        assert!(
            diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record)
                .is_none()
        );
    }

    #[test]
    fn gap_record_diagnostic_fails_closed_for_unregistered_kind() {
        // A registered kind on an eligible, anchored record emits a diagnostic.
        let mut record = gap_record(true);
        assert!(
            diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record)
                .is_some(),
            "a registered gap kind should emit a diagnostic"
        );

        // An unregistered kind (for example from an external ledger) is not a
        // governed catalog code, so the emission site fails closed and does not
        // surface an unknown `ripr-gap-*` code.
        record.kind = "TotallyUnregisteredKind".to_string();
        assert!(
            diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record)
                .is_none(),
            "an unregistered gap kind must not emit a diagnostic"
        );
    }

    #[test]
    fn emitted_named_family_codes_keep_catalog_metadata() -> Result<(), String> {
        use crate::domain::FixInstructionState;
        use crate::lsp::diagnostic_budget::DocumentDeliveryOmission;
        use crate::lsp::diagnostic_catalog::{
            CatalogRecoveryKind, DIAGNOSTIC_ANALYSIS_PENDING_CODE, DIAGNOSTIC_BUDGET_OMITTED_CODE,
            DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE, allow_recovery, metadata_for, resolve,
        };

        let pending = analysis_pending_diagnostic(AnalysisPendingRecovery::SaveOrRefresh);
        let Some(NumberOrString::String(pending_code)) = pending.code.as_ref() else {
            return Err(format!(
                "pending diagnostic must emit a string code, got {:?}",
                pending.code
            ));
        };
        if pending_code != DIAGNOSTIC_ANALYSIS_PENDING_CODE {
            return Err(format!("pending code drifted: {pending_code}"));
        }
        let pending_meta = metadata_for(pending_code)
            .ok_or_else(|| "pending code must resolve to catalog metadata".to_string())?;
        if pending_meta.actionability != FixInstructionState::InspectOnly
            || !pending_meta
                .recovery_kinds
                .contains(&CatalogRecoveryKind::SelectWorkspaceRoot)
        {
            return Err("pending catalog metadata drifted".to_string());
        }
        if pending.data.as_ref().and_then(|data| data.get("recovery"))
            != Some(&serde_json::json!("save_or_refresh"))
        {
            return Err(
                "instance recovery id on the wire stays the honored route, not a catalog rewrite"
                    .to_string(),
            );
        }

        let overflow = delivery_omission_diagnostic(&DocumentDeliveryOmission {
            scope: "document",
            selected_count: 1,
            omitted_count: 2,
            total_count: 3,
            count_budget: 1,
            byte_budget: 1024,
            snapshot_profile_budget_identity: "s:p:b".to_string(),
            complete_evidence_identity: "complete".to_string(),
            retrieval_route: "ripr.retrieveOverflow".to_string(),
        });
        let Some(NumberOrString::String(overflow_code)) = overflow.code.as_ref() else {
            return Err(format!(
                "overflow diagnostic must emit a string code, got {:?}",
                overflow.code
            ));
        };
        if overflow_code != DIAGNOSTIC_BUDGET_OMITTED_CODE {
            return Err(format!("overflow code drifted: {overflow_code}"));
        }
        let overflow_meta = metadata_for(overflow_code)
            .ok_or_else(|| "overflow code must resolve to catalog metadata".to_string())?;
        if !overflow_meta
            .recovery_kinds
            .contains(&CatalogRecoveryKind::RetrieveOverflow)
        {
            return Err("overflow catalog metadata drifted".to_string());
        }

        let unsupported = language_not_analyzed_diagnostic(
            LanguageId::Python,
            "src/lib.py",
            &LspAnalysisConfig::default(),
        );
        let Some(NumberOrString::String(unsupported_code)) = unsupported.code.as_ref() else {
            return Err(format!(
                "unsupported diagnostic must emit a string code, got {:?}",
                unsupported.code
            ));
        };
        if unsupported_code != DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE {
            return Err(format!("unsupported code drifted: {unsupported_code}"));
        }
        let unsupported_entry = resolve(unsupported_code)
            .ok_or_else(|| "unsupported code is catalogued".to_string())?;
        if !unsupported_entry.recovery_kinds.is_empty()
            || allow_recovery(unsupported_entry, CatalogRecoveryKind::RefreshAnalysis).is_some()
        {
            return Err("unsupported recovery must stay typed unavailable".to_string());
        }
        Ok(())
    }

    #[test]
    fn gap_record_diagnostic_names_preview_inspection_route() -> Result<(), String> {
        let mut record = gap_record(true);
        record.repairability = "inspect_only".to_string();
        record.language_status = "preview".to_string();
        record.repair_route = None;

        let (_, diagnostic) =
            diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record)
                .ok_or_else(|| "expected gap diagnostic".to_string())?;

        if diagnostic.severity != Some(DiagnosticSeverity::INFORMATION) {
            return Err(format!(
                "expected information severity, got {:?}",
                diagnostic.severity
            ));
        }
        if !diagnostic.message.contains("Hover for details.")
            || diagnostic.message.contains("code action")
            || diagnostic.message.contains("InspectGap")
            || !diagnostic.message.contains("(Preview language: advisory.)")
        {
            return Err(format!(
                "unexpected preview gap diagnostic message: {}",
                diagnostic.message
            ));
        }
        if diagnostic.related_information.is_some() {
            return Err(format!(
                "a gap without a repair route must not invent relatedInformation: {:?}",
                diagnostic.related_information
            ));
        }
        let hover = crate::lsp::hover::diagnostic_hover_response(&diagnostic);
        let tower_lsp_server::ls_types::HoverContents::Markup(content) = hover.contents else {
            return Err("expected rendered gap hover".to_string());
        };
        assert!(content.value.contains(&record.canonical_gap_id));
        assert!(content.value.contains("inspect_only"));
        assert_eq!(hover.range, Some(diagnostic.range));
        let params = tower_lsp_server::ls_types::CodeActionParams {
            text_document: tower_lsp_server::ls_types::TextDocumentIdentifier {
                uri: "file:///repo/src/pricing.rs"
                    .parse::<Uri>()
                    .map_err(|error| error.to_string())?,
            },
            range: diagnostic.range,
            context: tower_lsp_server::ls_types::CodeActionContext {
                diagnostics: vec![diagnostic],
                only: None,
                trigger_kind: None,
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        for enhanced in [false, true] {
            let mut initialize = tower_lsp_server::ls_types::InitializeParams::default();
            if enhanced {
                initialize.capabilities.experimental = Some(serde_json::json!({
                    "riprEditor": {"version": "0.11.0", "commands": ["ripr.copyContext"]}
                }));
            }
            let profile = crate::lsp::client_features::ClientFeatureProfile::from_initialize_params(
                &initialize,
            );
            assert_eq!(
                profile.supports_client_command("ripr.copyContext"),
                enhanced
            );
            let actions = crate::lsp::actions::code_action_response(&params, None, &profile);
            assert_eq!(
                actions.len(),
                1,
                "route-less gap has only the refresh action"
            );
        }
        Ok(())
    }

    #[test]
    fn append_gap_record_diagnostics_reads_default_ledger() -> Result<(), String> {
        let root = temp_gap_root()?;
        let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
        let contents = gap_ledger_json(&root, vec![gap_record(true)]).to_string();
        fs::write(&ledger_path, contents)
            .map_err(|err| format!("write {} failed: {err}", ledger_path.display()))?;

        let mut grouped = std::collections::BTreeMap::new();
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);

        let diagnostic_count: usize = grouped.values().map(Vec::len).sum();
        if diagnostic_count != 1 {
            return Err(format!(
                "expected one gap diagnostic, got {diagnostic_count}"
            ));
        }
        let uri = grouped
            .keys()
            .next()
            .ok_or_else(|| "missing diagnostic URI".to_string())?
            .as_str()
            .to_string();
        if !uri.ends_with("/src/pricing.rs") {
            return Err(format!("unexpected diagnostic URI: {uri}"));
        }

        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
        Ok(())
    }

    #[test]
    fn append_gap_record_diagnostics_fails_closed_for_invalid_artifacts() -> Result<(), String> {
        let root = temp_gap_root()?;
        let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);

        let mut stale = gap_ledger_json(&root, vec![gap_record(true)]);
        stale["status"] = serde_json::json!("stale");
        fs::write(&ledger_path, stale.to_string())
            .map_err(|err| format!("write stale ledger failed: {err}"))?;
        let mut grouped = std::collections::BTreeMap::new();
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
        assert!(
            grouped.is_empty(),
            "stale gap artifact must not publish diagnostics"
        );

        fs::write(&ledger_path, "{")
            .map_err(|err| format!("write malformed ledger failed: {err}"))?;
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
        assert!(
            grouped.is_empty(),
            "malformed gap artifact must not publish diagnostics"
        );

        let first_action = serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "first_useful_action",
            "root": ".",
            "status": "actionable",
            "selected": {
                "seam_id": "seam:pricing",
                "path": "src/pricing.rs"
            },
            "target": {
                "file": "tests/pricing.rs",
                "related_test": "tests/pricing.rs::handles_threshold"
            },
            "commands": {
                "verify": "ripr agent verify --root . --json",
                "receipt": "ripr agent receipt --root . --json"
            }
        });
        fs::write(&ledger_path, first_action.to_string())
            .map_err(|err| format!("write wrong-kind ledger failed: {err}"))?;
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
        assert!(
            grouped.is_empty(),
            "non-ledger gap artifact must not publish diagnostics"
        );

        let mut wrong_root = gap_ledger_json(&root, vec![gap_record(true)]);
        wrong_root["root"] = serde_json::json!("/other/workspace");
        fs::write(&ledger_path, wrong_root.to_string())
            .map_err(|err| format!("write wrong-root ledger failed: {err}"))?;
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
        assert!(
            grouped.is_empty(),
            "wrong-root gap artifact must not publish diagnostics"
        );

        let mut disabled_record = gap_record(true);
        disabled_record.language = "python".to_string();
        disabled_record.language_status = "preview".to_string();
        let disabled = gap_ledger_json(&root, vec![disabled_record]);
        fs::write(&ledger_path, disabled.to_string())
            .map_err(|err| format!("write disabled-language ledger failed: {err}"))?;
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
        assert!(
            grouped.is_empty(),
            "disabled preview-language gap artifact must not publish diagnostics"
        );

        fs::write(&ledger_path, "{not json")
            .map_err(|err| format!("write malformed ledger failed: {err}"))?;
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
        assert!(
            grouped.is_empty(),
            "malformed gap artifact must not publish diagnostics"
        );

        let first_useful_action = serde_json::json!({
            "schema_version": "0.1",
            "kind": "first_useful_action",
            "root": ".",
            "canonical_gap_id": "gap:rust:first-useful-action",
            "language": "rust",
            "language_status": "stable",
        });
        fs::write(&ledger_path, first_useful_action.to_string())
            .map_err(|err| format!("write non-ledger artifact failed: {err}"))?;
        append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
        assert!(
            grouped.is_empty(),
            "non-ledger gap artifact must not publish ledger diagnostics"
        );

        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
        Ok(())
    }

    /// #4287: the LSP loader binds typed recovery to its workspace root, not
    /// the server's process working directory. The workspace is a temp
    /// directory, so the process working directory (the crate root under
    /// test) differs from it; a regeneration display bound to the workspace
    /// keeps its typed route, while the process-directory and legacy-only
    /// parse paths gain none.
    #[test]
    fn load_gap_ledger_records_binds_typed_routes_to_the_workspace_root() -> Result<(), String> {
        let root = temp_gap_root()?;
        let result = (|| {
            let cwd = std::env::current_dir().map_err(|err| err.to_string())?;
            if crate::agent::loop_commands::bound_root_path(&root)
                == crate::agent::loop_commands::bound_root_path(&cwd)
            {
                return Err("the workspace must differ from the process working directory".into());
            }
            let workspace = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
            let display = crate::agent::loop_commands::check_repo_exposure_command(
                &workspace,
                "instant",
                "target/ripr/reports/repo-exposure.json",
            );
            let mut record = gap_record(true);
            record.regeneration_commands = vec![display.clone()];
            let contents = gap_ledger_json(&root, vec![record]).to_string();
            fs::write(root.join(DEFAULT_GAP_DECISION_LEDGER_OUT), &contents)
                .map_err(|err| format!("write ledger failed: {err}"))?;

            let (records, _) = load_gap_ledger_records(
                &root,
                &[LanguageId::Rust],
                &crate::config::RiprConfig::default(),
            );
            let Some((_, records)) = records else {
                return Err("a usable ledger must return its records".to_string());
            };
            let typed = records[0]
                .command_specs
                .as_ref()
                .map(|specs| specs.regeneration.clone())
                .unwrap_or_default();
            if typed.len() != 1
                || !typed[0].args.windows(2).any(|pair| pair == ["--root", "."])
                || typed[0].expected_writes
                    != vec!["target/ripr/reports/repo-exposure.json".to_string()]
            {
                return Err(format!(
                    "a workspace-bound display must keep its typed route: {display} -> {typed:?}"
                ));
            }

            // The same ledger parsed against the process working directory,
            // and on the legacy-only path, stays legacy-string-only.
            let untyped = |records: Vec<GapRecord>| {
                records[0].regeneration_commands == vec![display.clone()]
                    && records[0]
                        .command_specs
                        .as_ref()
                        .is_none_or(|specs| specs.regeneration.is_empty())
            };
            if !untyped(crate::output::gap_decision_ledger::parse_gap_records_json(
                &contents,
            )?) {
                return Err("the process-directory parse must not bind a foreign root".into());
            }
            if !untyped(
                crate::output::gap_decision_ledger::parse_gap_records_json_for_root(
                    &contents, None,
                )?,
            ) {
                return Err("the legacy-only parse must not recover typed routes".into());
            }
            Ok(())
        })();
        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
        result
    }

    #[test]
    fn load_gap_ledger_records_types_every_failure_mode() -> Result<(), String> {
        // RIPR-SPEC-0141 (#1997): the ledger is read, validated, and parsed
        // once per refresh; every failure mode becomes a typed bounded
        // component outcome instead of hidden stderr, and a usable ledger
        // returns its records with a complete outcome.
        let root = temp_gap_root()?;
        let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);

        // Absent ledger: a normal state that records no outcome.
        let (records, outcome) = load_gap_ledger_records(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        if records.is_some() || outcome.is_some() {
            return Err("an absent ledger must record no outcome".to_string());
        }

        // Usable ledger: parsed records plus a complete outcome.
        fs::write(
            &ledger_path,
            gap_ledger_json(&root, vec![gap_record(true)]).to_string(),
        )
        .map_err(|err| format!("write ledger failed: {err}"))?;
        let (records, outcome) = load_gap_ledger_records(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        let Some((_, records)) = records else {
            return Err("a usable ledger must return its records".to_string());
        };
        if records.len() != 1 {
            return Err(format!("expected one gap record, got {}", records.len()));
        }
        let outcome =
            outcome.ok_or_else(|| "a usable ledger must record an outcome".to_string())?;
        if outcome.component != AnalysisComponent::GapLedger || outcome.state.as_str() != "complete"
        {
            return Err(format!(
                "expected a complete gap_ledger outcome: {outcome:?}"
            ));
        }

        // Malformed JSON: failed outcome with the parse kind, a bounded
        // message, and the recovery route — no records.
        fs::write(&ledger_path, "{not json")
            .map_err(|err| format!("write malformed ledger failed: {err}"))?;
        let (records, outcome) = load_gap_ledger_records(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        let outcome =
            outcome.ok_or_else(|| "a malformed ledger must record an outcome".to_string())?;
        if records.is_some()
            || outcome.state.as_str() != "failed"
            || outcome.kind != Some("gap_ledger_parse_failed")
            || outcome.message.is_none()
            || outcome.recovery.is_none()
            || !outcome.is_degraded()
        {
            return Err(format!("unexpected malformed-ledger outcome: {outcome:?}"));
        }

        // Wrong artifact kind at the ledger path.
        let first_action = serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "first_useful_action",
            "root": ".",
            "status": "actionable",
            "selected": {
                "seam_id": "seam:pricing",
                "path": "src/pricing.rs"
            },
            "target": {
                "file": "tests/pricing.rs",
                "related_test": "tests/pricing.rs::handles_threshold"
            },
            "commands": {
                "verify": "ripr agent verify --root . --json",
                "receipt": "ripr agent receipt --root . --json"
            }
        });
        fs::write(&ledger_path, first_action.to_string())
            .map_err(|err| format!("write wrong-kind ledger failed: {err}"))?;
        let (records, outcome) = load_gap_ledger_records(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        let outcome =
            outcome.ok_or_else(|| "a wrong-kind ledger must record an outcome".to_string())?;
        if records.is_some()
            || outcome.state.as_str() != "failed"
            || outcome.kind != Some("gap_ledger_wrong_kind")
        {
            return Err(format!("unexpected wrong-kind ledger outcome: {outcome:?}"));
        }

        // A stale ledger surfaces the validation rejection code as the kind.
        let mut stale = gap_ledger_json(&root, vec![gap_record(true)]);
        stale["status"] = serde_json::json!("stale");
        fs::write(&ledger_path, stale.to_string())
            .map_err(|err| format!("write stale ledger failed: {err}"))?;
        let (records, outcome) = load_gap_ledger_records(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        let outcome = outcome.ok_or_else(|| "a stale ledger must record an outcome".to_string())?;
        if records.is_some()
            || outcome.state.as_str() != "failed"
            || outcome.kind != Some("stale_artifact")
        {
            return Err(format!("unexpected stale-ledger outcome: {outcome:?}"));
        }

        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
        Ok(())
    }

    #[test]
    fn diagnostic_message_is_plain_words_for_every_class() -> Result<(), String> {
        // #10695: every class reads as plain words, with conservative static
        // wording (an absent detected path is not "no test checks this").
        let expected = [
            (
                SeamGripClass::Opaque,
                "ripr cannot fully determine how tests exercise this",
            ),
            (SeamGripClass::Ungripped, "No test path detected for this"),
            (
                SeamGripClass::WeaklyGripped,
                "Tests only loosely check this",
            ),
            (
                SeamGripClass::ReachableUnrevealed,
                "Tests appear to reach this code, but nothing found would notice a change",
            ),
            (
                SeamGripClass::ActivationUnknown,
                "ripr cannot tell whether a test runs this with a changed value",
            ),
            (
                SeamGripClass::PropagationUnknown,
                "ripr cannot tell whether a change here reaches anything a test checks",
            ),
            (
                SeamGripClass::ObservationUnknown,
                "ripr cannot tell whether a test observes the changed result",
            ),
            (
                SeamGripClass::DiscriminationUnknown,
                "ripr cannot tell whether the test's check notices the change",
            ),
        ];
        for (class, phrase) in expected {
            let message = lsp_seam_message(&classified(class));
            if message != format!("{phrase}: amount >= discount_threshold") {
                return Err(format!("unexpected message for {class:?}: {message}"));
            }
            let lowered = message.to_lowercase();
            if lowered.contains("predicate_boundary")
                || lowered.contains("grip")
                || lowered.contains("seam")
            {
                return Err(format!("jargon in seam message: {message}"));
            }
        }
        let entry = classified(SeamGripClass::WeaklyGripped);
        let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| "expected diagnostic".to_string())?;
        let data = diag.data.as_ref().ok_or("missing diagnostic data")?;
        if data["seam_kind"] != "predicate_boundary" {
            return Err(format!("seam kind left the data payload: {data}"));
        }
        Ok(())
    }

    fn gap_record(lsp_eligible: bool) -> GapRecord {
        let mut projection_eligibility = BTreeMap::new();
        projection_eligibility.insert(
            "lsp_diagnostic".to_string(),
            ProjectionEligibility {
                eligible: lsp_eligible,
                reason: "local_file_scope".to_string(),
            },
        );
        GapRecord {
        source_currentness: Some("candidate_current".to_string()),
            gap_id: "gap:pr:pricing:threshold-boundary".to_string(),
            canonical_gap_id: "gap:rust:pricing:threshold-boundary".to_string(),
            seam_id: None,
            kind: "MissingBoundaryAssertion".to_string(),
            language: "rust".to_string(),
            language_status: "stable".to_string(),
            scope: "pr_local".to_string(),
            evidence_class: "presentation_text".to_string(),
            gap_state: "actionable".to_string(),
            policy_state: "new".to_string(),
            repairability: "repairable".to_string(),
            repair_route: Some(GapRepairRoute {
                route_kind: "AddBoundaryAssertion".to_string(),
                target_file: Some("tests/pricing.rs".to_string()),
                target_line: Some(33),
                related_test: Some("tests/pricing.rs::discount_threshold".to_string()),
                assertion_shape: Some("assert_eq!(price(threshold), expected)".to_string()),
                missing_discriminator: Some("amount == threshold".to_string()),
                changed_behavior: Some("amount >= threshold".to_string()),
                inspection_command: None,
                proposed_target: None,
                stop_conditions: vec!["Stop if the target owner moved.".to_string()],
            }),
            static_limit_kind: None,
            static_limit_detail: None,
            static_limits: Vec::new(),
            anchor: Some(GapAnchor {
                file: Some("src/pricing.rs".to_string()),
                line: Some(42),
                owner: Some("pricing::discounted_total".to_string()),
                dedupe_fingerprint: Some("gap:rust:pricing:threshold-boundary".to_string()),
            }),
            evidence_ids: vec!["evidence:pricing".to_string()],
            projection_eligibility,
            verification_commands: vec!["cargo xtask fixtures boundary_gap".to_string()],
            command_specs: None,
            receipt_command: Some(
                "ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/pricing.json".to_string(),
            ),
            regeneration_commands: Vec::new(),
            receipt: None,
            safe_gate_predicate: None,
            authority_boundary: "advisory".to_string(),
            typescript_package_root: None,
            verify_cwd: None,
        }
    }

    /// A ledger stamped as the producer stamps it (#4544). The fixture files
    /// are absent under every test root, so the stamp records `null` digests
    /// and stays current until a test creates one of them.
    fn gap_ledger_json(root: &Path, records: Vec<GapRecord>) -> serde_json::Value {
        crate::output::gap_source_subject::with_source_subject_for_test(
            root,
            unstamped_gap_ledger_json(records),
        )
    }

    fn unstamped_gap_ledger_json(records: Vec<GapRecord>) -> serde_json::Value {
        serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "gap_decision_ledger",
            "status": "advisory",
            "root": ".",
            "records": records,
        })
    }

    fn write_file(path: &Path, contents: &str) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
        }
        fs::write(path, contents).map_err(|err| format!("write {} failed: {err}", path.display()))
    }

    fn published_gap_diagnostics(root: &Path) -> usize {
        let mut grouped = std::collections::BTreeMap::new();
        append_gap_record_diagnostics(root, &[LanguageId::Rust], &mut grouped);
        grouped.values().map(Vec::len).sum()
    }

    fn ledger_outcome(root: &Path) -> Result<ComponentOutcome, String> {
        load_gap_ledger_records(
            root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        )
        .1
        .ok_or_else(|| "a present ledger must record an outcome".to_string())
    }

    /// #4544: the ledger's `source_subject` stamp gates projection. Unchanged
    /// files publish the gap; an edited anchor file, a deleted related test,
    /// or a ledger without a stamp publishes nothing and discloses a typed
    /// outcome that names the regeneration command.
    #[test]
    fn gap_ledger_source_subject_gates_diagnostic_projection() -> Result<(), String> {
        let root = temp_gap_root()?;
        let result = (|| {
            let anchor = root.join("src/pricing.rs");
            let related_test = root.join("tests/pricing.rs");
            write_file(&anchor, "pub fn discount(amount: u64) -> u64 { amount }\n")?;
            write_file(&related_test, "#[test]\nfn discount_threshold() {}\n")?;
            let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
            let stamped = crate::output::gap_source_subject::with_source_subject_for_test(
                &root,
                unstamped_gap_ledger_json(vec![gap_record(true)]),
            );
            let stamped_paths = stamped["source_subject"]["files"]
                .as_array()
                .map(|files| {
                    files
                        .iter()
                        .map(|file| file["path"].as_str().unwrap_or_default().to_string())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if stamped_paths != ["src/pricing.rs", "tests/pricing.rs"] {
                return Err(format!("unexpected stamped paths: {stamped_paths:?}"));
            }
            write_file(&ledger_path, &stamped.to_string())?;

            // Unchanged files: the gap is still published.
            if published_gap_diagnostics(&root) != 1 {
                return Err("an unchanged workspace must publish the gap".to_string());
            }
            if ledger_outcome(&root)?.state.as_str() != "complete" {
                return Err("an unchanged workspace must keep a complete outcome".to_string());
            }
            let report = validate_workspace_gap_artifact_report(
                &root,
                &[LanguageId::Rust],
                &crate::config::RiprConfig::default(),
            );
            if !report.rejections.is_empty() {
                return Err(format!("unexpected rejections: {:?}", report.rejections));
            }

            // Anchor file edited (a branch switch or edit): withheld as stale.
            write_file(
                &anchor,
                "pub fn discount(amount: u64) -> u64 { amount + 1 }\n",
            )?;
            if published_gap_diagnostics(&root) != 0 {
                return Err("an edited anchor file must withhold the gap".to_string());
            }
            let outcome = ledger_outcome(&root)?;
            if outcome.kind != Some("stale_subject")
                || !outcome.is_degraded()
                || outcome.recovery != Some(SOURCE_SUBJECT_LEDGER_RECOVERY)
                || !SOURCE_SUBJECT_LEDGER_RECOVERY.contains("ripr reports gap-ledger")
            {
                return Err(format!("unexpected stale-subject outcome: {outcome:?}"));
            }
            let report = validate_workspace_gap_artifact_report(
                &root,
                &[LanguageId::Rust],
                &crate::config::RiprConfig::default(),
            );
            if report.rejections
                != vec![GapArtifactRejection::StaleSubject(
                    "src/pricing.rs".to_string(),
                )]
            {
                return Err(format!("unexpected rejections: {:?}", report.rejections));
            }
            if derive_run_status(&[], &report.rejections, &[], false, false, &[]) != "stale" {
                return Err("a stale subject must make the run stale".to_string());
            }
            let cache = cache_component_outcome(&report.rejections);
            if cache.kind != Some("stale_subject")
                || cache.recovery != Some(SOURCE_SUBJECT_RECOVERY)
            {
                return Err(format!("unexpected cache outcome: {cache:?}"));
            }

            // Restoring the stamped bytes makes the ledger current again, so
            // the check is content identity, not a timestamp.
            write_file(&anchor, "pub fn discount(amount: u64) -> u64 { amount }\n")?;
            if published_gap_diagnostics(&root) != 1 {
                return Err("restored stamped content must publish the gap again".to_string());
            }

            // Related test file deleted: withheld as stale.
            fs::remove_file(&related_test)
                .map_err(|err| format!("remove related test failed: {err}"))?;
            if published_gap_diagnostics(&root) != 0 {
                return Err("a deleted related test must withhold the gap".to_string());
            }
            let report = validate_workspace_gap_artifact_report(
                &root,
                &[LanguageId::Rust],
                &crate::config::RiprConfig::default(),
            );
            if report.rejections
                != vec![GapArtifactRejection::StaleSubject(
                    "tests/pricing.rs".to_string(),
                )]
            {
                return Err(format!("unexpected rejections: {:?}", report.rejections));
            }

            // A ledger from an older build carries no stamp: unverifiable.
            write_file(&related_test, "#[test]\nfn discount_threshold() {}\n")?;
            write_file(
                &ledger_path,
                &unstamped_gap_ledger_json(vec![gap_record(true)]).to_string(),
            )?;
            if published_gap_diagnostics(&root) != 0 {
                return Err("an unstamped ledger must not be projected as current".to_string());
            }
            let outcome = ledger_outcome(&root)?;
            if outcome.kind != Some("unverifiable_subject") || !outcome.is_degraded() {
                return Err(format!("unexpected unstamped outcome: {outcome:?}"));
            }
            let report = validate_workspace_gap_artifact_report(
                &root,
                &[LanguageId::Rust],
                &crate::config::RiprConfig::default(),
            );
            if report.rejections
                != vec![GapArtifactRejection::UnverifiableSubject(
                    "source_subject_missing",
                )]
            {
                return Err(format!("unexpected rejections: {:?}", report.rejections));
            }
            if derive_run_status(&[], &report.rejections, &[], false, false, &[]) != "cache_limited"
            {
                return Err("an unverifiable subject must limit the run".to_string());
            }
            if cache_component_outcome(&report.rejections).kind != Some("unverifiable_subject") {
                return Err("the cache outcome must name the unverifiable subject".to_string());
            }
            Ok(())
        })();
        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
        result
    }

    /// #4001 controls 1, 8 and 11: a gap record's portable `--root .`
    /// commands are projected with the selected workspace root, never the
    /// server's working directory, and relocated checkouts keep one
    /// normalized diagnostic identity.
    #[test]
    fn gap_diagnostic_commands_bind_the_selected_root_not_the_server_cwd() -> Result<(), String> {
        let root_a = temp_gap_root()?;
        // A path that needs quoting where `root_a` does not: the projection
        // must still give both the same identity.
        let root_b = temp_gap_root_named("relocated checkout")?;
        let result = (|| {
            let mut record = gap_record(true);
            record.verification_commands = vec!["ripr agent verify --root . --json".to_string()];
            record.receipt_command = Some(
                "ripr agent receipt --root . --json > target/ripr/receipts/gap.json".to_string(),
            );
            let ledger = Path::new("target/ripr/reports/gap-decision-ledger.json");
            let render = |root: &Path| {
                let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
                let data = gap_record_diagnostic_data_with_causal(root, ledger, &record, None);
                (bound, data)
            };
            let (bound_a, data_a) = render(&root_a);
            // Discriminator: the selected root is not the process CWD, so a
            // projection that fell back to `.` or the CWD cannot pass.
            let cwd = crate::agent::loop_commands::bound_root(".");
            if bound_a == cwd {
                return Err(format!("fixture root must differ from the CWD: {bound_a}"));
            }
            let arg_a = crate::agent::loop_commands::shell_arg(&bound_a);
            let expected_verify = format!("ripr agent verify --root {arg_a} --json");
            let expected_receipt = format!(
                "ripr agent receipt --root {arg_a} --json > {}",
                crate::agent::loop_commands::shell_arg(
                    &crate::agent::loop_commands::anchored_redirect_target(
                        &bound_a,
                        "target/ripr/receipts/gap.json",
                    )
                )
            );
            if data_a["verification_commands"] != serde_json::json!([expected_verify])
                || data_a["receipt_command"] != serde_json::json!(expected_receipt)
            {
                return Err(format!("commands did not bind the selected root: {data_a}"));
            }

            // Relocated checkout: a different display, the same identity.
            let (_, data_b) = render(&root_b);
            if data_a["receipt_command"] == data_b["receipt_command"] {
                return Err("relocated checkouts must render distinct roots".to_string());
            }
            let diagnostic = |data: serde_json::Value| Diagnostic {
                range: Range::default(),
                message: "gap".to_string(),
                data: Some(data),
                ..Diagnostic::default()
            };
            let digest_a = normalized_diagnostic_payload_digest(&root_a, &[diagnostic(data_a)]);
            let digest_b = normalized_diagnostic_payload_digest(&root_b, &[diagnostic(data_b)]);
            if digest_a != digest_b {
                return Err("relocated checkouts must share one diagnostic identity".to_string());
            }
            Ok(())
        })();
        fs::remove_dir_all(&root_a)
            .map_err(|err| format!("remove temp root {} failed: {err}", root_a.display()))?;
        fs::remove_dir_all(&root_b)
            .map_err(|err| format!("remove temp root {} failed: {err}", root_b.display()))?;
        result
    }

    #[test]
    fn gap_diagnostic_projects_only_producer_owned_discriminator() -> Result<(), String> {
        let root = temp_gap_root()?;
        let result = (|| {
            let record = gap_record(true);
            let data = gap_record_diagnostic_data_with_causal(
                &root,
                Path::new("target/ripr/reports/gap-decision-ledger.json"),
                &record,
                None,
            );
            if data["missing_discriminator"] != "amount == threshold" {
                return Err(format!(
                    "producer discriminator was not projected at the diagnostic root: {data}"
                ));
            }

            let mut without = record;
            if let Some(route) = without.repair_route.as_mut() {
                route.missing_discriminator = None;
                route.assertion_shape = Some("assert_eq!(price(threshold), expected)".to_string());
                route.changed_behavior = Some("amount >= threshold".to_string());
            }
            let data = gap_record_diagnostic_data_with_causal(
                &root,
                Path::new("target/ripr/reports/gap-decision-ledger.json"),
                &without,
                None,
            );
            if data.get("missing_discriminator").is_some() {
                return Err(format!(
                    "prose-only repair route fabricated a discriminator: {data}"
                ));
            }
            Ok(())
        })();
        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
        result
    }

    /// FIX (round-1 review): a persisted legacy ledger (string-only
    /// regeneration commands) gains typed regeneration specs at parse time,
    /// and the LSP diagnostic payload carries them as
    /// `regeneration_command_specs`.
    #[test]
    fn persisted_legacy_ledger_parse_enriches_diagnostic_payload_specs() -> Result<(), String> {
        let legacy_ledger = serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "gap_decision_ledger",
            "status": "advisory",
            "root": ".",
            "records": [{
                "gap_id": "gap:legacy-regen",
                "canonical_gap_id": "gap:legacy-regen",
                "kind": "MissingValueAssertion",
                "language": "rust",
                "language_status": "stable",
                "scope": "pr_local",
                "evidence_class": "already_observed",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "authority_boundary": "advisory",
                "regeneration_commands": [
                    "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md"
                ]
            }]
        });
        let records =
            crate::output::gap_decision_ledger::parse_gap_records_json(&legacy_ledger.to_string())?;
        let record = records
            .first()
            .ok_or("legacy ledger parse returned no records")?;
        let specs = record
            .command_specs
            .as_ref()
            .ok_or("parsed legacy record did not gain typed command specs")?;
        if specs.regeneration.len() != 1
            || specs.regeneration[0].command_id != "ripr:reports:gap-ledger"
        {
            return Err(format!(
                "parsed legacy record carried unexpected regeneration specs: {:?}",
                specs.regeneration
            ));
        }

        let root = temp_gap_root()?;
        let data = gap_record_diagnostic_data_with_causal(
            &root,
            Path::new("target/ripr/reports/gap-decision-ledger.json"),
            record,
            None,
        );
        fs::remove_dir_all(&root)
            .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
        let payload_specs = data
            .get("regeneration_command_specs")
            .and_then(serde_json::Value::as_array)
            .ok_or("diagnostic payload omitted regeneration_command_specs")?;
        if payload_specs.len() != 1
            || payload_specs[0]
                .get("command_id")
                .and_then(serde_json::Value::as_str)
                != Some("ripr:reports:gap-ledger")
        {
            return Err(format!(
                "diagnostic payload carried unexpected regeneration specs: {data}"
            ));
        }
        if data.get("regeneration_command_specs_error").is_some() {
            return Err(format!(
                "a successful serialization must not carry an error entry: {data}"
            ));
        }
        Ok(())
    }

    /// FIX (round-2 review): a serialization failure must surface as the
    /// named `regeneration_command_specs_error` entry instead of collapsing
    /// into an empty collection that reads as "no typed routes". Real
    /// `CommandSpec` values cannot force `serde_json::to_value` to fail
    /// (all fields are strings, sequences, and integers), so the failure
    /// branch is pinned through the shared payload helper with a poison
    /// serializer input.
    #[test]
    fn regeneration_specs_payload_surfaces_serialization_failures() -> Result<(), String> {
        struct Poison;
        impl serde::Serialize for Poison {
            fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("poisoned spec"))
            }
        }
        let (value, error) = regeneration_specs_payload(&[Poison]);
        if !value.as_array().is_some_and(|entries| entries.is_empty()) {
            return Err(format!(
                "a failed serialization must render no specs: {value}"
            ));
        }
        let error = error.ok_or("a serialization failure was not disclosed")?;
        if !error.contains("poisoned spec") {
            return Err(format!("the error entry lost the failure detail: {error}"));
        }

        let spec = crate::agent::command_specs::report_regeneration_command_spec_from_display(
            "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md", std::path::Path::new(".")
        )
        .ok_or("canonical gap-ledger route was not recoverable")?;
        let (value, error) = regeneration_specs_payload(std::slice::from_ref(&spec));
        if error.is_some() {
            return Err("a serializable spec must not produce an error entry".to_string());
        }
        if value[0]
            .get("command_id")
            .and_then(serde_json::Value::as_str)
            != Some("ripr:reports:gap-ledger")
        {
            return Err(format!("the payload lost the spec: {value}"));
        }
        Ok(())
    }

    fn temp_gap_root() -> Result<PathBuf, String> {
        temp_gap_root_named("ripr-lsp-gap-diagnostics")
    }

    fn temp_gap_root_named(name: &str) -> Result<PathBuf, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| format!("system clock before UNIX_EPOCH: {err}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!("{name}-{}-{stamp}", std::process::id()));
        fs::create_dir_all(root.join("target/ripr/reports"))
            .map_err(|err| format!("create temp root {} failed: {err}", root.display()))?;
        Ok(root)
    }

    #[test]
    fn absolute_related_test_path_joins_repo_root_for_relative_paths() {
        let test = RelatedTest {
            name: "tests::pricing::handles_discount".to_string(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 33,
            oracle: None,
            oracle_kind: crate::domain::OracleKind::ExactValue,
            oracle_strength: crate::domain::OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };

        let path = absolute_related_test_path(Path::new("/repo"), &test);
        assert_eq!(path, Path::new("/repo/tests/pricing.rs"));
    }

    #[test]
    fn absolute_related_test_path_keeps_absolute_paths() {
        let test = RelatedTest {
            name: "tests::pricing::handles_discount".to_string(),
            file: PathBuf::from("/tmp/workspace/tests/pricing.rs"),
            line: 33,
            oracle: None,
            oracle_kind: crate::domain::OracleKind::ExactValue,
            oracle_strength: crate::domain::OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };

        let path = absolute_related_test_path(Path::new("/repo"), &test);
        assert_eq!(path, Path::new("/tmp/workspace/tests/pricing.rs"));
    }

    #[test]
    fn partition_drops_anchors_no_module_tree_reaches() -> Result<(), String> {
        // #4435: the editor partition consults the same module-tree
        // evidence as the diff loop, so an orphan anchor is out of scope
        // and a declared module stays published.
        let root = temp_gap_root()?;
        for (path, text) in [
            (
                "Cargo.toml",
                "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
            ),
            ("src/lib.rs", "pub mod used;\n"),
            ("src/used.rs", ""),
            ("src/unused.rs", ""),
        ] {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            fs::write(&path, text).map_err(|err| err.to_string())?;
        }
        let findings = ["src/used.rs", "src/unused.rs"]
            .into_iter()
            .map(|file| {
                let mut finding = crate::lsp::tests::sample_finding();
                finding.probe.location.file = root.join(file);
                finding
            })
            .collect::<Vec<_>>();

        let (scoped, out_of_scope) = partition_out_of_scope_test_file_findings(
            &root,
            &crate::config::RiprConfig::default(),
            findings,
        );

        assert_eq!(out_of_scope, 1);
        assert_eq!(
            scoped
                .iter()
                .map(|finding| finding.probe.location.file.clone())
                .collect::<Vec<_>>(),
            vec![root.join("src/used.rs")]
        );
        fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }
}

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
mod diagnostic_policy_tests {
    use super::*;
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    use crate::domain::DiscriminatorShape;
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, ExposureClass, LanguageStatus,
        MissingDiscriminatorFact, OracleKind, OracleStrength, Probe, ProbeFamily, ProbeId,
        RelatedTest, RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState,
        StaticLimitKind,
    };
    use crate::output::gap_decision_ledger::{GapAnchor, GapRepairRoute, ProjectionEligibility};

    #[test]
    fn withheld_static_limit_keeps_the_run_limited() -> Result<(), String> {
        let mut limited = policy_finding();
        limited.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
        let withheld = vec![limited];
        let projected: Vec<Finding> = Vec::new();
        let none: Vec<Finding> = Vec::new();
        let borrowed = run_status_findings(&projected, &none);
        let widened = run_status_findings(&projected, &withheld);
        let status = |findings: &[Finding]| {
            derive_run_status_with_outcome(findings, &[], &[], false, false, &[], None)
        };
        if status(&borrowed) != "full" {
            return Err(format!("control run is not full: {}", status(&borrowed)));
        }
        if status(&widened) != "limited" {
            return Err(format!(
                "withheld static limit did not limit the run: {}",
                status(&widened)
            ));
        }
        Ok(())
    }

    fn policy_finding() -> Finding {
        Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:pricing:42:predicate".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:pricing:42:predicate".to_string()),
                location: SourceLocation {
                    file: std::path::PathBuf::from("src/pricing.rs"),
                    line: 42,
                    column: 1,
                },
                owner: None,
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: None,
                after: None,
                expression: "amount >= threshold".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: StageEvidence::new(StageState::Yes, Confidence::High, "reached"),
                infect: StageEvidence::new(StageState::Yes, Confidence::High, "infected"),
                propagate: StageEvidence::new(StageState::Yes, Confidence::Medium, "propagated"),
                reveal: RevealEvidence {
                    observe: StageEvidence::new(StageState::Weak, Confidence::Medium, "observed"),
                    discriminate: StageEvidence::new(
                        StageState::Weak,
                        Confidence::Medium,
                        "weak discriminator",
                    ),
                },
            },
            confidence: 0.75,
            evidence: Vec::new(),
            missing: Vec::new(),
            flow_sinks: Vec::new(),
            activation: ActivationEvidence::default(),
            stop_reasons: Vec::new(),
            related_tests_matched_total: None,
            related_tests: Vec::new(),
            recommended_next_step: None,
            language: None,
            language_status: None,
            owner_kind: None,
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
        }
    }

    fn typed_outcome(kind: AnalysisOutcomeKind) -> Result<AnalysisOutcome, String> {
        let limitations = if kind.is_complete() {
            Vec::new()
        } else {
            vec![
                AnalysisLimitation::new(
                    AnalysisLimitationKind::UnresolvedConflictMarkers,
                    AnalysisStage::DiffParse,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::ResolveConflicts,
                        "resolve conflict markers before retrying analysis",
                    )?,
                )
                .with_path("src/lib.rs")?
                .with_affected_items(1)?,
            ]
        };
        AnalysisOutcome::new(
            kind,
            AnalysisIdentity {
                input_identity: Some("sha256:lsp-fixture".to_string()),
                ..AnalysisIdentity::default()
            },
            AnalysisOutcomeCounts {
                changed_line_count: u64::from(kind.is_complete()),
                candidate_line_count: u64::from(kind.is_complete()),
                ..AnalysisOutcomeCounts::default()
            },
            limitations,
        )
    }

    #[test]
    fn typed_incomplete_outcome_never_projects_as_full() -> Result<(), String> {
        let complete = typed_outcome(AnalysisOutcomeKind::CompleteNoFindings)?;
        let unsupported = typed_outcome(AnalysisOutcomeKind::UnsupportedInput)?;

        assert_eq!(
            derive_run_status_with_outcome(&[], &[], &[], false, false, &[], Some(&complete)),
            "full"
        );
        assert_eq!(
            derive_run_status_with_outcome(&[], &[], &[], false, false, &[], Some(&unsupported)),
            "limited_incomplete_input"
        );
        assert_eq!(
            derive_run_status_with_outcome(
                &[],
                &[GapArtifactRejection::StaleArtifact],
                &[],
                false,
                false,
                &[],
                Some(&unsupported)
            ),
            "stale"
        );
        assert_eq!(
            derive_run_status_with_outcome(&[], &[], &[], false, true, &[], Some(&unsupported)),
            "limited_partial_scope"
        );
        Ok(())
    }

    fn complete_gap_record() -> GapRecord {
        let mut projection_eligibility = BTreeMap::new();
        projection_eligibility.insert(
            "lsp_diagnostic".to_string(),
            ProjectionEligibility {
                eligible: true,
                reason: "local_file_scope".to_string(),
            },
        );
        GapRecord {
            source_currentness: Some("candidate_current".to_string()),
            gap_id: "gap:pr:pricing:policy-test".to_string(),
            canonical_gap_id: "gap:rust:pricing:policy-test".to_string(),
            seam_id: None,
            kind: "MissingBoundaryAssertion".to_string(),
            language: "rust".to_string(),
            language_status: "stable".to_string(),
            scope: "pr_local".to_string(),
            evidence_class: "predicate_boundary".to_string(),
            gap_state: "actionable".to_string(),
            policy_state: "new".to_string(),
            repairability: "repairable".to_string(),
            repair_route: Some(GapRepairRoute {
                route_kind: "AddBoundaryAssertion".to_string(),
                target_file: Some("tests/pricing.rs".to_string()),
                target_line: Some(33),
                related_test: Some("tests/pricing.rs::discount_threshold".to_string()),
                assertion_shape: Some("assert_eq!(price(threshold), expected)".to_string()),
                missing_discriminator: None,
                changed_behavior: Some("amount >= threshold".to_string()),
                inspection_command: None,
                proposed_target: None,
                stop_conditions: Vec::new(),
            }),
            static_limit_kind: None,
            static_limit_detail: None,
            static_limits: Vec::new(),
            anchor: Some(GapAnchor {
                file: Some("src/pricing.rs".to_string()),
                line: Some(42),
                owner: Some("pricing::discounted_total".to_string()),
                dedupe_fingerprint: Some("gap:rust:pricing:policy-test".to_string()),
            }),
            evidence_ids: Vec::new(),
            projection_eligibility,
            verification_commands: vec!["cargo xtask fixtures boundary_gap".to_string()],
            command_specs: None,
            receipt_command: Some(
                "ripr outcome --before before.json --after after.json --out receipt.json"
                    .to_string(),
            ),
            regeneration_commands: Vec::new(),
            receipt: None,
            safe_gate_predicate: None,
            authority_boundary: "advisory".to_string(),
            typescript_package_root: None,
            verify_cwd: None,
        }
    }

    #[test]
    fn actionable_profile_suppresses_non_actionable_findings() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.class = ExposureClass::Exposed;
        let grouped = finding_diagnostics_by_uri_with_profile(
            Path::new("/workspace"),
            &[finding],
            &SeverityConfig::default(),
            true,
            FindingDiagnosticProjection::new(
                LspDiagnosticProfile::Actionable,
                &PositionEncodingKind::UTF16,
                &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
            ),
        )?;
        if !grouped.is_empty() {
            return Err("actionable profile published an exposed finding".to_string());
        }

        let mut unknown = policy_finding();
        unknown.class = ExposureClass::StaticUnknown;
        let grouped = finding_diagnostics_by_uri_with_profile(
            Path::new("/workspace"),
            &[unknown],
            &SeverityConfig::default(),
            true,
            FindingDiagnosticProjection::new(
                LspDiagnosticProfile::Actionable,
                &PositionEncodingKind::UTF16,
                &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
            ),
        )?;
        if !grouped.is_empty() {
            return Err("actionable profile published a static unknown".to_string());
        }
        Ok(())
    }

    #[test]
    fn an_unentered_guard_reads_as_a_missing_input_not_an_assertion() {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.recommended_next_step = None;
        finding.language_status = None;
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "if x > 10".to_string(),
            reason: format!(
                "{} `if x > 10`; observed `x` values: `4`",
                crate::domain::GUARD_UNENTERED_REASON_PREFIX
            ),
            flow_sink: None,
            shape: DiscriminatorShape::GuardDomain,
            drafted_boundary: None,
        }];
        let message = lsp_message(&finding);
        assert!(
            message.starts_with("No related test input enters `if x > 10`;"),
            "{message}"
        );
        assert!(!message.contains("is not observed"), "{message}");
    }

    #[test]
    fn generic_next_step_names_the_missing_check_when_the_witness_has_one() {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.language_status = None;
        finding.recommended_next_step =
            Some("Add boundary tests for the changed threshold.".to_string());
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "age == 18".to_string(),
            reason: "no test uses 18".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        }];
        let message = lsp_message(&finding);
        assert_eq!(
            message,
            "Missing check: `age == 18`. Add boundary tests for the changed threshold."
        );

        // A step that already quotes the value is not repeated.
        finding.recommended_next_step = Some("Test `age == 18` exactly.".to_string());
        assert_eq!(lsp_message(&finding), "Test `age == 18` exactly.");

        // No missing discriminator, no suffix.
        finding.recommended_next_step = Some("Add a test.".to_string());
        finding.activation.missing_discriminators.clear();
        assert_eq!(lsp_message(&finding), "Add a test.");

        let with_value = |finding: &mut Finding, value: String| {
            finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
                value,
                reason: "no test uses it".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }];
            lsp_message(finding)
        };
        // Whitespace-only values add nothing; padding is trimmed.
        assert_eq!(with_value(&mut finding, "   ".to_string()), "Add a test.");
        assert_eq!(
            with_value(&mut finding, " age == 18 ".to_string()),
            "Missing check: `age == 18`. Add a test."
        );
        // The 80-character limit counts characters, not bytes.
        assert_eq!(
            with_value(&mut finding, "x".repeat(81)),
            "Add a test.",
            "81 characters is over the limit"
        );
        assert_eq!(
            with_value(&mut finding, "x".repeat(80)),
            format!("Missing check: `{}`. Add a test.", "x".repeat(80))
        );
        assert_eq!(
            with_value(&mut finding, "é".repeat(40)),
            format!("Missing check: `{}`. Add a test.", "é".repeat(40))
        );
        // Values that would break the Markdown code span are left out.
        assert_eq!(with_value(&mut finding, "a`b".to_string()), "Add a test.");
        assert_eq!(with_value(&mut finding, "a\nb".to_string()), "Add a test.");

        // Preview findings keep their own wording.
        finding.language_status = Some(LanguageStatus::Preview);
        let preview = with_value(&mut finding, "age == 18".to_string());
        assert!(
            !preview.contains("Missing check"),
            "preview findings must not gain the suffix: {preview}"
        );
    }

    #[test]
    fn predicate_boundary_message_names_the_boundary_input_not_a_sibling_check() {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.language_status = None;
        finding.recommended_next_step = Some(
            "Add boundary tests for below, equal, and above the changed threshold.".to_string(),
        );
        assert!(
            matches!(finding.probe.family, ProbeFamily::Predicate),
            "fixture must be a predicate probe"
        );
        let fact =
            |value: &str, shape: crate::domain::DiscriminatorShape| MissingDiscriminatorFact {
                value: value.to_string(),
                reason: "no test uses it".to_string(),
                flow_sink: None,
                shape,
                drafted_boundary: None,
            };
        finding.activation.missing_discriminators = vec![
            fact(
                "PriceError::Negative",
                crate::domain::DiscriminatorShape::Other,
            ),
            fact("n == 0", crate::domain::DiscriminatorShape::Boundary),
        ];
        assert_eq!(
            lsp_message(&finding),
            "Missing check: `n == 0`. \
             Add boundary tests for below, equal, and above the changed threshold."
        );

        // Without a boundary input the first check is still named.
        finding.activation.missing_discriminators = vec![fact(
            "PriceError::Negative",
            crate::domain::DiscriminatorShape::Other,
        )];
        assert!(
            lsp_message(&finding).starts_with("Missing check: `PriceError::Negative`. "),
            "{}",
            lsp_message(&finding)
        );

        // A non-predicate probe keeps its first check even when a later one
        // is spelled as an equality.
        finding.probe.family = ProbeFamily::ErrorPath;
        finding.activation.missing_discriminators = vec![
            fact(
                "PriceError::Negative",
                crate::domain::DiscriminatorShape::Other,
            ),
            fact("n == 0", crate::domain::DiscriminatorShape::Boundary),
        ];
        assert!(
            lsp_message(&finding).starts_with("Missing check: `PriceError::Negative`. "),
            "{}",
            lsp_message(&finding)
        );
    }

    #[test]
    fn witness_with_producer_oracle_names_the_oracle_kind_in_lsp_message() {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.recommended_next_step = None;
        finding.language_status = None;
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "Price::Boundary".to_string(),
            reason: "exact boundary is not observed".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        finding.related_tests.push(RelatedTest {
            name: "checks_boundary".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 12,
            oracle: Some("assert!(result.is_ok())".to_string()),
            oracle_kind: OracleKind::BroadError,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });

        let message = lsp_message(&finding);
        assert!(
            message.contains("`checks_boundary` only has oracle kind `broad_error`"),
            "{message}"
        );
        assert!(
            !message.contains("only has broad_error oracle"),
            "stale wording regressed: {message}"
        );
    }

    #[test]
    fn actionable_profile_keeps_a_producer_backed_fix_route() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "Price::Boundary".to_string(),
            reason: "exact boundary is not observed".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        finding.related_tests.push(RelatedTest {
            name: "checks_boundary".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 12,
            oracle: Some("assert_eq!(price, expected)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });

        let grouped = finding_diagnostics_by_uri_with_profile(
            Path::new("/workspace"),
            &[finding],
            &SeverityConfig::default(),
            true,
            FindingDiagnosticProjection::new(
                LspDiagnosticProfile::Actionable,
                &PositionEncodingKind::UTF16,
                &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
            ),
        )?;
        if grouped.values().flatten().count() != 1 {
            return Err("actionable profile dropped a concrete producer-backed route".to_string());
        }
        let items = crate::lsp::diagnostic_budget::build_budget_items_from_diagnostics(&grouped)
            .map_err(|err| format!("build ordinary finding budget item: {err}"))?;
        if items.len() != 1
            || items[0].eligibility
                != crate::lsp::diagnostic_budget::DiagnosticBudgetEligibility::Actionable
        {
            return Err(format!(
                "profile-admitted ordinary finding was not eligible for delivery: {items:?}"
            ));
        }
        Ok(())
    }

    /// #10714: the actionable profile predicate is one language-neutral rule. A weak
    /// finding is published only when the shared witness names a missing
    /// discriminator and a fix-site test; without a related test it is
    /// route-less and hidden. Rust and Python must get the same disposition
    /// in both shapes, so no language looks more "alive" in the editor.
    #[test]
    fn actionable_profile_predicate_is_language_neutral_for_gap_classes() -> Result<(), String> {
        let weak_test = || RelatedTest {
            name: "checks_boundary".to_string(),
            file: std::path::PathBuf::from("tests/pricing"),
            line: 12,
            oracle: Some("assert discount(2, 10) is not None".to_string()),
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Smoke,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };
        // The three gap classes `hidden_gaps` covers: a class-specific
        // language branch would diverge in exactly one of them.
        for class in [
            ExposureClass::WeaklyExposed,
            ExposureClass::ReachableUnrevealed,
            ExposureClass::NoStaticPath,
        ] {
            let mut dispositions = Vec::new();
            for language in [LanguageId::Rust, LanguageId::Python] {
                for with_fix_site in [false, true] {
                    let mut finding = policy_finding();
                    finding.class = class.clone();
                    finding.language = Some(language);
                    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
                        value: "amount == threshold".to_string(),
                        reason: "exact boundary is not observed".to_string(),
                        flow_sink: None,
                        shape: DiscriminatorShape::Boundary,
                        drafted_boundary: None,
                    }];
                    if with_fix_site {
                        finding.related_tests.push(weak_test());
                    }
                    let visible =
                        finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &finding);
                    if visible != with_fix_site {
                        return Err(format!(
                            "{class:?}/{language:?} (fix site: {with_fix_site}) disposition was visible={visible}"
                        ));
                    }
                    if !finding_is_visible_in_profile(LspDiagnosticProfile::Full, &finding) {
                        return Err(format!(
                            "full profile dropped a {class:?}/{language:?} finding"
                        ));
                    }
                    dispositions.push((with_fix_site, visible));
                }
            }
            if dispositions[..2] != dispositions[2..] {
                return Err(format!("{class:?}: languages diverged: {dispositions:?}"));
            }
        }
        Ok(())
    }

    /// #10714: the predicate is neutral but its fix-site input is not. A
    /// Python finding that declares a suggested test (`suggested_test_file:`
    /// evidence) resolves its fix site only through that declaration, with no
    /// fallback to the best related test (`python_suggested_related_test`);
    /// an unmatched declaration therefore leaves the finding route-less and
    /// hidden, while the same Rust shape falls back to the related test and
    /// is published. This pins current behavior, not a ruling that it is
    /// right.
    #[test]
    fn unmatched_suggested_test_declaration_hides_python_but_not_rust() {
        let visible = |language| {
            let mut finding = policy_finding();
            finding.class = ExposureClass::WeaklyExposed;
            finding.language = Some(language);
            finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
                value: "amount == threshold".to_string(),
                reason: "exact boundary is not observed".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Boundary,
                drafted_boundary: None,
            }];
            finding.evidence = vec![
                "suggested_test_file: tests/other_test".to_string(),
                "suggested_test_name: test_other".to_string(),
            ];
            finding.related_tests.push(RelatedTest {
                name: "checks_boundary".to_string(),
                file: std::path::PathBuf::from("tests/pricing"),
                line: 12,
                oracle: Some("assert discount(2, 10) is not None".to_string()),
                oracle_kind: OracleKind::SmokeOnly,
                oracle_strength: OracleStrength::Smoke,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            });
            finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &finding)
        };
        assert!(
            visible(LanguageId::Rust),
            "Rust falls back to the related test"
        );
        assert!(
            !visible(LanguageId::Python),
            "Python has no fallback past an unmatched declaration"
        );
    }

    #[test]
    fn actionable_profile_excludes_base_side_evidence() {
        // RIPR-SPEC-0152: the actionable profile is an obligation surface;
        // the full profile keeps base-side evidence visible as history.
        // Both findings carry the same witness-enriched shape; only the
        // currentness differs.
        let witness = || {
            let mut finding = policy_finding();
            finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
                value: "Price::Boundary".to_string(),
                reason: "exact boundary is not observed".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }];
            finding.related_tests.push(RelatedTest {
                name: "checks_boundary".to_string(),
                file: std::path::PathBuf::from("tests/pricing.rs"),
                line: 12,
                oracle: Some("assert_eq!(price, expected)".to_string()),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            });
            finding
        };
        let mut deleted = witness();
        deleted.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        assert!(
            !finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &deleted),
            "base-deleted evidence is not an actionable diagnostic"
        );
        assert!(
            finding_is_visible_in_profile(LspDiagnosticProfile::Full, &deleted),
            "the full profile keeps base-side evidence visible"
        );
        let mut current = witness();
        current.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
        assert!(
            finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &current),
            "the candidate-current twin keeps its actionable diagnostic"
        );
    }

    #[test]
    fn profile_admitted_findings_stamp_delivery_eligibility() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.class = ExposureClass::Exposed;
        let grouped = finding_diagnostics_by_uri_with_profile(
            Path::new("/workspace"),
            &[finding],
            &SeverityConfig::default(),
            true,
            FindingDiagnosticProjection::new(
                LspDiagnosticProfile::Full,
                &PositionEncodingKind::UTF16,
                &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
            ),
        )?;
        let diagnostic = grouped
            .values()
            .flatten()
            .next()
            .ok_or_else(|| "full profile dropped an ordinary finding".to_string())?;
        if diagnostic
            .data
            .as_ref()
            .and_then(|data| data.get("delivery_eligible"))
            != Some(&serde_json::Value::Bool(true))
        {
            return Err(format!(
                "profile-admitted finding did not carry delivery eligibility: {:?}",
                diagnostic.data
            ));
        }
        Ok(())
    }

    /// #11296: Python and TypeScript preview findings reach the editor as
    /// INFORMATION diagnostics under the full profile, and the actionable
    /// profile keeps withholding the same finding (no promotion).
    #[test]
    fn preview_findings_publish_as_information_only_under_full_profile() -> Result<(), String> {
        for (language, file) in [
            (crate::domain::LanguageId::Python, "src/click/core.py"),
            (crate::domain::LanguageId::TypeScript, "src/v4/core/util.ts"),
        ] {
            let mut finding = policy_finding();
            finding.class = ExposureClass::WeaklyExposed;
            finding.probe.location.file = std::path::PathBuf::from(file);
            finding.language = Some(language);
            finding.language_status = Some(LanguageStatus::Preview);
            let project = |profile| {
                finding_diagnostics_by_uri_with_profile(
                    Path::new("/workspace"),
                    std::slice::from_ref(&finding),
                    &SeverityConfig::default(),
                    true,
                    FindingDiagnosticProjection::new(
                        profile,
                        &PositionEncodingKind::UTF16,
                        &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
                    ),
                )
            };
            let full = project(LspDiagnosticProfile::Full)?;
            let diagnostic = full
                .values()
                .flatten()
                .next()
                .ok_or_else(|| format!("{file}: full profile dropped the preview finding"))?;
            if diagnostic.severity != Some(DiagnosticSeverity::INFORMATION) {
                return Err(format!(
                    "{file}: preview severity must clamp to INFORMATION: {:?}",
                    diagnostic.severity
                ));
            }
            let actionable = project(LspDiagnosticProfile::Actionable)?;
            if actionable.values().any(|list| !list.is_empty()) {
                return Err(format!(
                    "{file}: actionable profile must keep withholding a preview finding without a fix route"
                ));
            }
        }
        Ok(())
    }

    fn withheld_preview_config(profile: LspDiagnosticProfile) -> LspAnalysisConfig {
        LspAnalysisConfig {
            diagnostic_profile: profile,
            ..LspAnalysisConfig::default()
        }
    }

    fn preview_policy_finding(language: LanguageId, file: &str, line: usize, id: &str) -> Finding {
        let mut finding = policy_finding();
        finding.id = id.to_string();
        finding.class = ExposureClass::WeaklyExposed;
        finding.probe.location.file = std::path::PathBuf::from(file);
        finding.probe.location.line = line;
        finding.language = Some(language);
        finding.language_status = Some(LanguageStatus::Preview);
        finding
    }

    fn withheld_markers(
        profile: LspDiagnosticProfile,
        findings: &[Finding],
    ) -> BTreeMap<Uri, Vec<Diagnostic>> {
        let mut grouped = BTreeMap::new();
        append_withheld_preview_diagnostics(
            Path::new("/workspace"),
            findings,
            &withheld_preview_config(profile),
            &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
            None,
            &mut grouped,
        );
        grouped
    }

    /// #11296: a file whose Python/TypeScript preview findings the actionable
    /// profile withheld carries exactly one passive Hint, anchored on the
    /// first withheld finding, with no repair or actionability data.
    #[test]
    fn withheld_preview_findings_publish_one_passive_hint_per_file() -> Result<(), String> {
        for (language, file, name) in [
            (LanguageId::Python, "src/click/core.py", "python"),
            (LanguageId::TypeScript, "src/v4/core/util.ts", "typescript"),
        ] {
            let late = preview_policy_finding(language, file, 40, "probe:late");
            let first = preview_policy_finding(language, file, 7, "probe:first");
            // Fixture check: the actionable profile really withholds both.
            for finding in [&late, &first] {
                if finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, finding) {
                    return Err(format!("{file}: fixture must be withheld"));
                }
            }
            let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[late, first]);
            let all = grouped
                .values()
                .flatten()
                .filter(|diagnostic| {
                    diagnostic
                        .data
                        .as_ref()
                        .and_then(|data| data.get("kind"))
                        .and_then(|kind| kind.as_str())
                        == Some("preview_findings_withheld")
                })
                .collect::<Vec<_>>();
            let [marker] = all.as_slice() else {
                return Err(format!("{file}: exactly one marker expected: {all:?}"));
            };
            if grouped.len() != 1 {
                return Err(format!("{file}: one file expected: {:?}", grouped.keys()));
            }
            if marker.severity != Some(DiagnosticSeverity::HINT)
                || marker.range.start.line != 6
                || marker.code
                    != Some(NumberOrString::String(
                        super::super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE
                            .to_string(),
                    ))
                || !marker.message.starts_with("preview: 2 preview ")
                || !marker.message.contains(name)
                || !marker.message.contains("diagnosticProfile: full")
                || !marker.message.contains("ripr check")
            {
                return Err(format!("{file}: marker shape wrong: {marker:?}"));
            }
            let data = marker.data.as_ref().ok_or("marker carries data")?;
            for forbidden in [
                "delivery_eligible",
                "finding_id",
                "canonical_gap_id",
                "headline_eligible",
                "preview_actionability",
                "witness",
                "verification_commands",
                "receipt_command",
            ] {
                if data.get(forbidden).is_some() {
                    return Err(format!("{file}: marker must not carry {forbidden}: {data}"));
                }
            }
        }
        Ok(())
    }

    /// #11296 negative controls: the full profile publishes the real
    /// finding diagnostics instead of a duplicate marker, and a non-preview
    /// hidden gap or a non-current finding gets no marker. Preview
    /// `*_unknown` and static-limited findings still get the passive marker.
    #[test]
    fn withheld_preview_marker_stays_silent_for_every_other_case() {
        let preview = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:p");
        assert!(
            withheld_markers(LspDiagnosticProfile::Full, std::slice::from_ref(&preview)).is_empty(),
            "full profile must not duplicate the real diagnostic with a marker"
        );

        let mut unknown = preview.clone();
        unknown.class = ExposureClass::StaticUnknown;
        assert_eq!(
            withheld_markers(LspDiagnosticProfile::Actionable, &[unknown])
                .values()
                .flatten()
                .count(),
            1,
            "*_unknown preview findings must disclose on the pull channel"
        );

        let mut limited = preview.clone();
        limited.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
        assert_eq!(
            withheld_markers(LspDiagnosticProfile::Actionable, &[limited])
                .values()
                .flatten()
                .count(),
            1,
            "static-limited preview findings must disclose on the pull channel"
        );

        // Positive control for the same input, so the silences above are not
        // a vacuous fixture.
        assert_eq!(
            withheld_markers(
                LspDiagnosticProfile::Actionable,
                std::slice::from_ref(&preview)
            )
            .values()
            .flatten()
            .count(),
            1,
            "one file marker with its only line row folded in (#15315)"
        );

        let mut stale = preview;
        stale.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        assert!(
            withheld_markers(LspDiagnosticProfile::Actionable, &[stale]).is_empty(),
            "non-current preview findings stay silent"
        );
    }

    /// #11296: the exempt marker is bounded by the producer, per snapshot, in
    /// path order; the cap neither drops the first files nor hides the
    /// status counts of the files beyond it.
    #[test]
    fn withheld_preview_markers_are_capped_per_snapshot() -> Result<(), String> {
        let total = MAX_WITHHELD_PREVIEW_MARKERS + 5;
        let findings = (0..total)
            .map(|index| {
                preview_policy_finding(
                    LanguageId::Python,
                    &format!("src/m{index:03}.py"),
                    3,
                    &format!("probe:{index:03}"),
                )
            })
            .collect::<Vec<_>>();
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
        if grouped.len() != MAX_WITHHELD_PREVIEW_MARKERS {
            return Err(format!("cap not applied: {} markers", grouped.len()));
        }
        let uris = grouped
            .keys()
            .map(|uri| uri.as_str().to_string())
            .collect::<Vec<_>>();
        if !uris[0].ends_with("src/m000.py") || !uris[uris.len() - 1].ends_with("src/m049.py") {
            return Err(format!(
                "the first files in path order must keep markers: {uris:?}"
            ));
        }
        // The disclosure counts still cover every withheld finding.
        let withheld = withheld_preview_gap_findings(LspDiagnosticProfile::Actionable, &findings);
        if withheld.len() != total {
            return Err(format!("counts must stay uncapped: {}", withheld.len()));
        }
        // Below the cap nothing is dropped.
        let few = withheld_markers(LspDiagnosticProfile::Actionable, &findings[..3]);
        if few.len() != 3 {
            return Err(format!(
                "below the cap every file keeps a marker: {}",
                few.len()
            ));
        }
        Ok(())
    }

    fn row_diagnostics(grouped: &BTreeMap<Uri, Vec<Diagnostic>>) -> Vec<&Diagnostic> {
        grouped
            .values()
            .flatten()
            .filter(|diagnostic| {
                diagnostic
                    .data
                    .as_ref()
                    .and_then(|data| data.get("kind"))
                    .and_then(|kind| kind.as_str())
                    == Some("preview_finding_withheld")
            })
            .collect()
    }

    /// #13442: each withheld Python/TypeScript preview change gets a passive
    /// per-line row naming the changed line, never a gap.
    #[test]
    fn withheld_preview_findings_publish_passive_rows_at_changed_lines() -> Result<(), String> {
        for (language, file) in [
            (LanguageId::Python, "src/click/core.py"),
            (LanguageId::TypeScript, "src/v4/core/util.ts"),
        ] {
            let mut late = preview_policy_finding(language, file, 40, "probe:late");
            late.class = ExposureClass::NoStaticPath;
            let first = preview_policy_finding(language, file, 7, "probe:first");
            let duplicate_line = preview_policy_finding(language, file, 7, "probe:dup");
            let grouped = withheld_markers(
                LspDiagnosticProfile::Actionable,
                &[late, first, duplicate_line],
            );
            let rows = row_diagnostics(&grouped);
            let lines = rows
                .iter()
                .map(|row| row.range.start.line)
                .collect::<Vec<_>>();
            // The anchor line (6) folds into the file marker (#15315); only
            // the later line keeps its own row.
            if lines != vec![39] {
                return Err(format!("{file}: one row per distinct line: {lines:?}"));
            }
            for row in rows {
                if row.severity != Some(DiagnosticSeverity::HINT)
                    || !row.message.starts_with("preview ")
                    || !row.message.ends_with("not an actionable gap")
                    || !row.message.contains("`")
                {
                    return Err(format!("{file}: row shape wrong: {row:?}"));
                }
                let data = row.data.as_ref().ok_or("row must carry data")?;
                for forbidden in [
                    "delivery_eligible",
                    "finding_id",
                    "canonical_gap_id",
                    "headline_eligible",
                    "preview_actionability",
                    "witness",
                    "repair",
                    "verification_commands",
                    "receipt_command",
                    "id",
                ] {
                    if data.get(forbidden).is_some() {
                        return Err(format!("{file}: row must not carry {forbidden}: {data}"));
                    }
                }
            }
            let late_row = row_diagnostics(&grouped)
                .into_iter()
                .find(|row| row.range.start.line == 39)
                .ok_or("late row")?;
            if !late_row.message.contains("no_static_path") {
                return Err(format!("{file}: class must be named: {late_row:?}"));
            }
            let markers = grouped
                .values()
                .flatten()
                .filter(|diagnostic| {
                    diagnostic.data.as_ref().and_then(|data| data.get("kind"))
                        == Some(&serde_json::json!("preview_findings_withheld"))
                })
                .collect::<Vec<_>>();
            let [marker] = markers.as_slice() else {
                return Err(format!("{file}: one file marker expected: {markers:?}"));
            };
            let line = marker
                .data
                .as_ref()
                .and_then(|data| data.get("line"))
                .ok_or("the folded marker must carry the anchor line summary")?;
            if marker.range.start.line != 6
                || !marker.message.starts_with("preview: 3 preview ")
                || !marker.message.contains("This line: weakly_exposed for ")
                || !marker.message.contains("(2 changes on this line)")
                || !marker.message.ends_with("not an actionable gap")
                || line["count"] != 2
            {
                return Err(format!(
                    "{file}: anchor row must fold into the marker: {marker:?}"
                ));
            }
        }
        Ok(())
    }

    /// #15315 negative: only the preview marker absorbs a line row; the
    /// static-gap marker never gains `This line:` text or `data.line`.
    #[test]
    fn withheld_static_gap_marker_never_absorbs_a_line_row() {
        let finding = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:p");
        let row = withheld_preview_row_diagnostic(Range::default(), &[&finding], "a.py");
        let mut gap_marker = withheld_static_gap_diagnostic(
            Range::default(),
            1,
            &["no_static_path"],
            "recover",
            "a.py",
        );
        let before = gap_marker.clone();
        assert!(!fold_withheld_preview_row_into_marker(
            &mut gap_marker,
            &row
        ));
        assert_eq!(gap_marker, before, "a gap marker must stay untouched");
        let mut preview_marker =
            withheld_preview_diagnostic(Range::default(), Some("python"), 1, "recover", "a.py");
        assert!(fold_withheld_preview_row_into_marker(
            &mut preview_marker,
            &row
        ));
        assert!(preview_marker.message.contains("This line: "));
    }

    /// #15315: the file marker is anchored on the first withheld finding, so
    /// the row for that line used to stack a second Hint on the same range.
    /// Every withheld-preview hint in a file must own a distinct range.
    #[test]
    fn withheld_preview_hints_never_share_a_range() -> Result<(), String> {
        for (language, file) in [
            (LanguageId::Python, "src/click/utils.py"),
            (LanguageId::TypeScript, "src/v4/core/util.ts"),
        ] {
            for findings in [
                vec![preview_policy_finding(language, file, 58, "probe:only")],
                vec![
                    preview_policy_finding(language, file, 58, "probe:a"),
                    preview_policy_finding(language, file, 58, "probe:b"),
                    preview_policy_finding(language, file, 90, "probe:c"),
                ],
            ] {
                let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
                if grouped.is_empty() {
                    return Err(format!("{file}: fixture must be withheld"));
                }
                for diagnostics in grouped.values() {
                    let mut ranges = diagnostics
                        .iter()
                        .map(|diagnostic| {
                            (
                                diagnostic.range.start.line,
                                diagnostic.range.start.character,
                                diagnostic.range.end.line,
                                diagnostic.range.end.character,
                            )
                        })
                        .collect::<Vec<_>>();
                    let total = ranges.len();
                    ranges.sort_unstable();
                    ranges.dedup();
                    if ranges.len() != total {
                        return Err(format!(
                            "{file}: one hint per range expected: {diagnostics:?}"
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// #13442: a leading-newline expression still names its first code line.
    #[test]
    fn withheld_preview_row_subject_skips_leading_whitespace() -> Result<(), String> {
        let mut finding = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:ws");
        finding.probe.owner = None;
        finding.probe.expression = "\n   if x > 1:\n    pass".to_string();
        let row = withheld_preview_row_diagnostic(Range::default(), &[&finding], "a.py");
        if !row.message.contains("`if x > 1:`") {
            return Err(format!("subject must be first code line: {row:?}"));
        }
        Ok(())
    }

    /// #13442 negatives: the full profile publishes no rows, a non-preview
    /// withheld gap gets none, and rows respect the snapshot cap.
    #[test]
    fn withheld_preview_rows_stay_silent_and_bounded() -> Result<(), String> {
        let preview = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:p");
        if !row_diagnostics(&withheld_markers(
            LspDiagnosticProfile::Full,
            std::slice::from_ref(&preview),
        ))
        .is_empty()
        {
            return Err("full profile must not duplicate rows".to_string());
        }
        let rust = static_policy_finding("src/a.rs", 3, "probe:r", ExposureClass::NoStaticPath);
        let rust_grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[rust]);
        if rust_grouped.values().flatten().count() != 1
            || !row_diagnostics(&rust_grouped).is_empty()
        {
            return Err("Rust withheld gap keeps its single marker, no rows".to_string());
        }
        let findings = (0..MAX_WITHHELD_PREVIEW_MARKERS + 20)
            .map(|index| {
                preview_policy_finding(
                    LanguageId::TypeScript,
                    "src/many.ts",
                    index + 1,
                    &format!("probe:{index:03}"),
                )
            })
            .collect::<Vec<_>>();
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
        let total = grouped.values().flatten().count();
        if total != MAX_WITHHELD_PREVIEW_MARKERS {
            return Err(format!("single file markers+rows must be capped: {total}"));
        }
        let many_files = (0..MAX_WITHHELD_PREVIEW_MARKERS + 20)
            .map(|index| {
                preview_policy_finding(
                    LanguageId::TypeScript,
                    &format!("src/f{index:03}.ts"),
                    1,
                    &format!("probe:f{index:03}"),
                )
            })
            .collect::<Vec<_>>();
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &many_files);
        let total = grouped.values().flatten().count();
        if total != MAX_WITHHELD_PREVIEW_MARKERS {
            return Err(format!("mixed-file markers+rows must be capped: {total}"));
        }
        let mut mixed = (0..10)
            .map(|index| {
                preview_policy_finding(
                    LanguageId::TypeScript,
                    &format!("src/m{index:03}.ts"),
                    1,
                    &format!("probe:m{index:03}"),
                )
            })
            .collect::<Vec<_>>();
        mixed.extend((0..80).map(|index| {
            preview_policy_finding(
                LanguageId::TypeScript,
                "src/z.ts",
                index + 1,
                &format!("probe:z{index:03}"),
            )
        }));
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &mixed);
        let total = grouped.values().flatten().count();
        if total != MAX_WITHHELD_PREVIEW_MARKERS || grouped.len() != 11 {
            return Err(format!("mixed markers+rows bound: {total}"));
        }
        Ok(())
    }

    fn row_message_for(findings: &[Finding]) -> String {
        let refs = findings.iter().collect::<Vec<_>>();
        withheld_preview_row_diagnostic(Range::default(), &refs, "a.py").message
    }

    /// #13442: more than three distinct subjects on a line name three and
    /// count the rest.
    #[test]
    fn withheld_preview_row_truncates_beyond_three_subjects() -> Result<(), String> {
        let findings = (0..5)
            .map(|index| {
                let mut finding = preview_policy_finding(
                    LanguageId::Python,
                    "a.py",
                    5,
                    &format!("probe:{index}"),
                );
                finding.probe.owner = Some(crate::domain::SymbolId(format!("fn_{index}")));
                finding
            })
            .collect::<Vec<_>>();
        let message = row_message_for(&findings);
        if !message.contains("`fn_0`, `fn_1`, `fn_2`, +2 more")
            || message.contains("fn_3")
            || !message.contains("(5 changes on this line)")
        {
            return Err(format!("truncation wrong: {message}"));
        }
        Ok(())
    }

    /// #13442: an unowned expression is clipped to 60 characters (counted as
    /// chars, so multibyte text never splits) and an empty one falls back.
    #[test]
    fn withheld_preview_row_clips_expression_and_falls_back_when_empty() -> Result<(), String> {
        let mut long = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:long");
        long.probe.owner = None;
        long.probe.expression = "x".repeat(100);
        let message = row_message_for(&[long]);
        if !message.contains(&format!("`{}`", "x".repeat(60))) || message.contains(&"x".repeat(61))
        {
            return Err(format!("60-char clip wrong: {message}"));
        }
        let mut multibyte = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:mb");
        multibyte.probe.owner = None;
        multibyte.probe.expression = "é".repeat(100);
        let message = row_message_for(&[multibyte]);
        if !message.contains(&format!("`{}`", "é".repeat(60))) || message.contains(&"é".repeat(61))
        {
            return Err(format!("multibyte clip wrong: {message}"));
        }
        for blank in ["", "   \n  "] {
            let mut empty = preview_policy_finding(LanguageId::Python, "a.py", 3, "probe:empty");
            empty.probe.owner = None;
            empty.probe.expression = blank.to_string();
            let message = row_message_for(&[empty]);
            if !message.contains("for this changed line,") || message.contains("``") {
                return Err(format!("empty fallback wrong: {message}"));
            }
        }
        Ok(())
    }

    /// #13442: a Rust withheld file reserves a marker slot even though it
    /// gets no rows, so a preview file's rows only spend the remainder.
    #[test]
    fn withheld_preview_rust_file_reserves_a_marker_slot() -> Result<(), String> {
        let mut findings = vec![static_policy_finding(
            "src/a.rs",
            3,
            "probe:r",
            ExposureClass::NoStaticPath,
        )];
        findings.extend((0..80).map(|index| {
            preview_policy_finding(
                LanguageId::Python,
                "src/z.py",
                index + 1,
                &format!("probe:z{index:03}"),
            )
        }));
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
        let total = grouped.values().flatten().count();
        let rows = row_diagnostics(&grouped).len();
        if grouped.len() != 2
            || total != MAX_WITHHELD_PREVIEW_MARKERS
            || rows != MAX_WITHHELD_PREVIEW_MARKERS - 2
        {
            return Err(format!(
                "Rust marker must reserve a slot: files={} total={total} rows={rows}",
                grouped.len()
            ));
        }
        Ok(())
    }

    /// #13442: distinct findings on one line are aggregated, not dropped.
    #[test]
    fn withheld_preview_same_line_findings_aggregate_into_one_row() -> Result<(), String> {
        let mut a = preview_policy_finding(LanguageId::Python, "a.py", 5, "probe:a");
        a.class = ExposureClass::NoStaticPath;
        a.probe.location.column = 2;
        let mut b = preview_policy_finding(LanguageId::Python, "a.py", 5, "probe:b");
        b.class = ExposureClass::WeaklyExposed;
        b.probe.location.column = 20;
        a.probe.owner = Some(crate::domain::SymbolId("alpha_fn".to_string()));
        b.probe.owner = Some(crate::domain::SymbolId("beta_fn".to_string()));
        // An earlier anchor finding keeps the file marker off line 5, so the
        // aggregated line keeps its own row rather than folding (#15315).
        let anchor = preview_policy_finding(LanguageId::Python, "a.py", 2, "probe:anchor");
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[anchor, a, b]);
        let rows = row_diagnostics(&grouped);
        let [row] = rows.as_slice() else {
            return Err(format!("one aggregated row expected: {rows:?}"));
        };
        if !row.message.contains("2 changes on this line")
            || !row.message.contains("no_static_path")
            || !row.message.contains("weakly_exposed")
            || !row.message.contains("`alpha_fn`")
            || !row.message.contains("`beta_fn`")
        {
            return Err(format!("row must name count and classes: {row:?}"));
        }
        Ok(())
    }

    fn static_policy_finding(file: &str, line: usize, id: &str, class: ExposureClass) -> Finding {
        let mut finding = policy_finding();
        finding.id = id.to_string();
        finding.class = class;
        finding.probe.location.file = std::path::PathBuf::from(file);
        finding.probe.location.line = line;
        finding.language = Some(LanguageId::Rust);
        finding.language_status = None;
        finding.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
        finding
    }

    /// #11798: a Rust file whose gap findings the actionable profile
    /// withheld (a changed function no test calls) carries exactly one
    /// passive Hint under the same governed code, in static vocabulary, with
    /// the count and the `full` escape hatch and no finding identity.
    #[test]
    fn withheld_static_gap_findings_publish_one_passive_hint_per_file() -> Result<(), String> {
        let late =
            static_policy_finding("src/lib.rs", 40, "probe:late", ExposureClass::NoStaticPath);
        let first =
            static_policy_finding("src/lib.rs", 7, "probe:first", ExposureClass::WeaklyExposed);
        for finding in [&late, &first] {
            if finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, finding) {
                return Err("fixture must be withheld".to_string());
            }
        }
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &[late, first]);
        let all = grouped.values().flatten().collect::<Vec<_>>();
        let [marker] = all.as_slice() else {
            return Err(format!("exactly one marker expected: {all:?}"));
        };
        if marker.severity != Some(DiagnosticSeverity::HINT)
            || marker.range.start.line != 6
            || marker.code
                != Some(NumberOrString::String(
                    super::super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE.to_string(),
                ))
            || !marker
                .message
                .starts_with("ripr: 2 changed-behavior finding(s)")
            || !marker.message.contains("no static test path found")
            || !marker.message.contains("diagnosticProfile: full")
            || !marker.message.contains("ripr check")
            || marker.message.contains("preview")
        {
            return Err(format!("marker shape wrong: {marker:?}"));
        }
        let data = marker.data.as_ref().ok_or("marker carries data")?;
        if data["classes"] != serde_json::json!(["no_static_path", "weakly_exposed"])
            || data["withheld_count"] != 2
        {
            return Err(format!("marker data wrong: {data}"));
        }
        for forbidden in [
            "delivery_eligible",
            "finding_id",
            "canonical_gap_id",
            "headline_eligible",
            "preview_actionability",
            "witness",
            "verification_commands",
            "receipt_command",
        ] {
            if data.get(forbidden).is_some() {
                return Err(format!("marker must not carry {forbidden}: {data}"));
            }
        }
        Ok(())
    }

    /// #11798 negative controls: the full profile publishes the real
    /// diagnostics (no duplicate marker), a finding that is already published
    /// gets no marker, and neither does an `*_unknown` or non-current one.
    #[test]
    fn withheld_static_gap_marker_stays_silent_for_every_other_case() {
        let withheld =
            static_policy_finding("src/lib.rs", 3, "probe:w", ExposureClass::NoStaticPath);
        assert!(
            withheld_markers(LspDiagnosticProfile::Full, std::slice::from_ref(&withheld))
                .is_empty(),
            "full profile must not duplicate the real diagnostic with a marker"
        );

        let mut published =
            static_policy_finding("src/lib.rs", 9, "probe:p", ExposureClass::WeaklyExposed);
        published.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "Price::Boundary".to_string(),
            reason: "exact boundary is not observed".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        published.related_tests.push(RelatedTest {
            name: "checks_boundary".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 12,
            oracle: Some("assert_eq!(price, expected)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
        assert!(
            finding_is_visible_in_profile(LspDiagnosticProfile::Actionable, &published),
            "fixture must be a published finding"
        );
        assert!(
            withheld_markers(LspDiagnosticProfile::Actionable, &[published]).is_empty(),
            "a finding already published gets no marker"
        );

        let mut unknown = withheld.clone();
        unknown.class = ExposureClass::StaticUnknown;
        assert!(
            withheld_markers(LspDiagnosticProfile::Actionable, &[unknown]).is_empty(),
            "*_unknown findings keep their own disclosure"
        );

        let mut stale = withheld.clone();
        stale.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        assert!(
            withheld_markers(LspDiagnosticProfile::Actionable, &[stale]).is_empty(),
            "a non-current finding is not a live obligation"
        );

        // Positive control for the same input, so the silences above are not
        // a vacuous fixture.
        assert_eq!(
            withheld_markers(LspDiagnosticProfile::Actionable, &[withheld])
                .values()
                .flatten()
                .count(),
            1
        );
    }

    /// #11798: the shared per-snapshot cap bounds the static-gap markers too,
    /// while the disclosure counts stay uncapped.
    #[test]
    fn withheld_static_gap_markers_share_the_snapshot_cap() -> Result<(), String> {
        let total = MAX_WITHHELD_PREVIEW_MARKERS + 5;
        let findings = (0..total)
            .map(|index| {
                static_policy_finding(
                    &format!("src/m{index:03}.rs"),
                    3,
                    &format!("probe:{index:03}"),
                    ExposureClass::NoStaticPath,
                )
            })
            .collect::<Vec<_>>();
        let grouped = withheld_markers(LspDiagnosticProfile::Actionable, &findings);
        if grouped.len() != MAX_WITHHELD_PREVIEW_MARKERS {
            return Err(format!("cap not applied: {} markers", grouped.len()));
        }
        let withheld = withheld_gap_findings(LspDiagnosticProfile::Actionable, &findings);
        if withheld.len() != total {
            return Err(format!("counts must stay uncapped: {}", withheld.len()));
        }
        Ok(())
    }

    /// A finding without a language labels the marker `preview-language`, not
    /// "preview preview-language".
    #[test]
    fn withheld_preview_marker_language_fallback_has_no_doubled_preview() {
        let unlabeled =
            withheld_preview_diagnostic(Range::default(), None, 2, "recover", "src/a.py");
        assert_eq!(
            unlabeled.message,
            "preview: 2 preview-language finding(s) not shown in the editor; recover"
        );
        let labeled =
            withheld_preview_diagnostic(Range::default(), Some("python"), 2, "recover", "src/a.py");
        assert_eq!(
            labeled.message,
            "preview: 2 preview python finding(s) not shown in the editor; recover"
        );
    }

    #[test]
    fn finding_span_width_uses_negotiated_encoding_end_to_end() -> Result<(), String> {
        // "café" is 4 UTF-16 code units, 4 UTF-32 scalars, and 5 UTF-8 bytes.
        let mut finding = policy_finding();
        finding.probe.expression = "café".to_string();
        finding.probe.location.column = 1;

        let width_for = |encoding: &PositionEncodingKind| -> Result<u32, String> {
            let grouped = finding_diagnostics_by_uri_with_profile(
                Path::new("/workspace"),
                std::slice::from_ref(&finding),
                &SeverityConfig::default(),
                true,
                FindingDiagnosticProjection::new(
                    LspDiagnosticProfile::Full,
                    encoding,
                    &crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default(),
                ),
            )?;
            let diagnostic = grouped
                .values()
                .flatten()
                .next()
                .ok_or_else(|| "expected a finding diagnostic".to_string())?;
            Ok(diagnostic.range.end.character - diagnostic.range.start.character)
        };

        if width_for(&PositionEncodingKind::UTF8)? != 5 {
            return Err("UTF-8 client did not receive a byte-width finding span".to_string());
        }
        if width_for(&PositionEncodingKind::UTF16)? != 4 {
            return Err("UTF-16 finding span width regressed".to_string());
        }
        if width_for(&PositionEncodingKind::UTF32)? != 4 {
            return Err("UTF-32 client did not receive a scalar-width finding span".to_string());
        }
        Ok(())
    }

    // Test 1: WeaklyExposed + static_limit_kind=Some → advisory → INFORMATION (never WARNING).
    #[test]
    fn no_warning_for_finding_with_static_limit() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.static_limit_kind = Some(StaticLimitKind::DynamicDispatch);

        if !finding_is_advisory(&finding) {
            return Err("expected finding_is_advisory=true for static_limit_kind".to_string());
        }

        // Simulate the workspace assembly policy: get base severity then clamp if advisory.
        let config = SeverityConfig::default();
        let base_severity = lsp_severity(config.for_exposure(&finding.class));
        // The base for WeaklyExposed is WARNING by default config.
        if base_severity != Some(DiagnosticSeverity::WARNING) {
            return Err(format!(
                "expected base severity to be WARNING (to validate the clamp), got {base_severity:?}"
            ));
        }
        // Policy clamp: advisory → INFORMATION.
        let clamped = if finding_is_advisory(&finding) {
            Some(DiagnosticSeverity::INFORMATION)
        } else {
            base_severity
        };
        if clamped != Some(DiagnosticSeverity::INFORMATION) {
            return Err(format!(
                "expected clamped severity=INFORMATION, got {clamped:?}"
            ));
        }
        Ok(())
    }

    // Test 2: WeaklyExposed + language_status=Preview → advisory → INFORMATION (never WARNING).
    #[test]
    fn no_warning_for_preview_finding() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.class = ExposureClass::WeaklyExposed;
        finding.language_status = Some(LanguageStatus::Preview);

        if !finding_is_advisory(&finding) {
            return Err(
                "expected finding_is_advisory=true for preview language_status".to_string(),
            );
        }

        let config = SeverityConfig::default();
        let base_severity = lsp_severity(config.for_exposure(&finding.class));
        let clamped = if finding_is_advisory(&finding) {
            Some(DiagnosticSeverity::INFORMATION)
        } else {
            base_severity
        };
        if clamped != Some(DiagnosticSeverity::INFORMATION) {
            return Err(format!(
                "expected INFORMATION for preview finding, got {clamped:?}"
            ));
        }
        Ok(())
    }

    // Test 3: complete packet (repairable + verification_commands + receipt_command) → WARNING;
    //         missing verify or receipt → INFORMATION.
    #[test]
    fn warning_only_when_gap_record_has_complete_packet() -> Result<(), String> {
        // Complete packet → WARNING.
        let complete = complete_gap_record();
        let severity = gap_record_diagnostic_severity(&complete);
        if severity != DiagnosticSeverity::WARNING {
            return Err(format!(
                "expected WARNING for complete packet, got {severity:?}"
            ));
        }

        // Missing verification_commands → INFORMATION.
        let mut no_verify = complete.clone();
        no_verify.verification_commands = Vec::new();
        let severity = gap_record_diagnostic_severity(&no_verify);
        if severity != DiagnosticSeverity::INFORMATION {
            return Err(format!(
                "expected INFORMATION when verification_commands empty, got {severity:?}"
            ));
        }

        for invalid_commands in [
            vec![" \t ".to_string()],
            vec!["cargo test".to_string(), "  ".to_string()],
        ] {
            let mut blank_verify = complete.clone();
            blank_verify.verification_commands = invalid_commands;
            let severity = gap_record_diagnostic_severity(&blank_verify);
            if severity != DiagnosticSeverity::INFORMATION {
                return Err(format!(
                    "expected INFORMATION for blank verification display, got {severity:?}"
                ));
            }
        }

        // Missing receipt_command → INFORMATION.
        let mut no_receipt = complete.clone();
        no_receipt.receipt_command = None;
        let severity = gap_record_diagnostic_severity(&no_receipt);
        if severity != DiagnosticSeverity::INFORMATION {
            return Err(format!(
                "expected INFORMATION when receipt_command missing, got {severity:?}"
            ));
        }

        let mut blank_receipt = complete.clone();
        blank_receipt.receipt_command = Some(" \t ".to_string());
        let severity = gap_record_diagnostic_severity(&blank_receipt);
        if severity != DiagnosticSeverity::INFORMATION {
            return Err(format!(
                "expected INFORMATION for blank receipt display, got {severity:?}"
            ));
        }

        // Not repairable → INFORMATION.
        let mut not_repairable = complete.clone();
        not_repairable.repairability = "inspect_only".to_string();
        let severity = gap_record_diagnostic_severity(&not_repairable);
        if severity != DiagnosticSeverity::INFORMATION {
            return Err(format!(
                "expected INFORMATION when not repairable, got {severity:?}"
            ));
        }

        Ok(())
    }

    // Test 4: complete packet but language_status="preview" → advisory → INFORMATION.
    #[test]
    fn no_warning_for_preview_gap_record() -> Result<(), String> {
        let mut record = complete_gap_record();
        record.language_status = "preview".to_string();

        if !gap_record_is_advisory(&record) {
            return Err(
                "expected gap_record_is_advisory=true for language_status=preview".to_string(),
            );
        }
        let severity = gap_record_diagnostic_severity(&record);
        if severity != DiagnosticSeverity::INFORMATION {
            return Err(format!(
                "expected INFORMATION for preview gap record, got {severity:?}"
            ));
        }
        Ok(())
    }

    // Test 5: complete packet but static_limit_kind=Some → advisory → INFORMATION.
    #[test]
    fn no_warning_for_static_limit_gap_record() -> Result<(), String> {
        let mut record = complete_gap_record();
        record.static_limit_kind = Some("dynamic_dispatch".to_string());

        if !gap_record_is_advisory(&record) {
            return Err(
                "expected gap_record_is_advisory=true for static_limit_kind present".to_string(),
            );
        }
        let severity = gap_record_diagnostic_severity(&record);
        if severity != DiagnosticSeverity::INFORMATION {
            return Err(format!(
                "expected INFORMATION for static-limit gap record, got {severity:?}"
            ));
        }
        Ok(())
    }

    // Test 6: snapshot with static_limit finding (run_status != "full") → finding WARNING
    //         would be downgraded to INFORMATION.
    //
    // Asserts: snapshot_run_status returns "limited" when a finding carries
    // static_limit_kind, and the workspace assembly downgrades WARNING→INFORMATION.
    // The assembly logic is: if !is_full_run && severity==WARNING → INFORMATION.
    #[test]
    fn limited_run_downgrades_finding_warnings() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);

        // Confirm run status is "limited" when finding has a static limit.
        let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
        if run_status != "limited" {
            return Err(format!(
                "expected run_status=limited for finding with static_limit_kind, got {run_status}"
            ));
        }

        let is_full_run = run_status == "full";

        // Simulate the workspace assembly downgrade: get base severity, apply
        // limited-run downgrade.
        let config = SeverityConfig::default();
        // Use a non-advisory finding to isolate the limited-run downgrade from
        // the advisory clamp. Remove static_limit_kind for the severity check.
        let mut non_advisory = policy_finding();
        non_advisory.class = ExposureClass::WeaklyExposed;
        let base_severity = lsp_severity(config.for_exposure(&non_advisory.class));
        if base_severity != Some(DiagnosticSeverity::WARNING) {
            return Err(format!(
                "expected base severity WARNING for WeaklyExposed (to prove downgrade), got {base_severity:?}"
            ));
        }
        let final_severity = if !is_full_run && base_severity == Some(DiagnosticSeverity::WARNING) {
            Some(DiagnosticSeverity::INFORMATION)
        } else {
            base_severity
        };
        if final_severity != Some(DiagnosticSeverity::INFORMATION) {
            return Err(format!(
                "expected INFORMATION after limited-run downgrade, got {final_severity:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn limited_preview_run_projects_preview_gap_records() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.language_status = Some(LanguageStatus::Preview);
        finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
        let mut record = complete_gap_record();
        record.language_status = "preview".to_string();
        record.language = "typescript".to_string();

        let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
        if run_status != "limited" {
            return Err(format!(
                "expected preview static limitation to produce limited status, got {run_status}"
            ));
        }
        if !should_project_gap_records(
            run_status,
            &[finding],
            &[],
            &[ComponentOutcome::complete(AnalysisComponent::Diff)],
            Some(std::slice::from_ref(&record)),
        ) {
            return Err(
                "preview gap records should remain visible in a limited preview run".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn limited_stable_run_suppresses_gap_records() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
        let record = complete_gap_record();
        let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
        if should_project_gap_records(
            run_status,
            &[finding],
            &[],
            &[ComponentOutcome::complete(AnalysisComponent::Diff)],
            Some(std::slice::from_ref(&record)),
        ) {
            return Err("stable/static-limited gap records must remain suppressed".to_string());
        }
        Ok(())
    }

    #[test]
    fn degraded_preview_run_suppresses_gap_records() -> Result<(), String> {
        let mut finding = policy_finding();
        finding.language_status = Some(LanguageStatus::Preview);
        finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
        let mut record = complete_gap_record();
        record.language_status = "preview".to_string();
        record.language = "typescript".to_string();
        let run_status = derive_run_status(&[finding.clone()], &[], &[], false, false, &[]);
        let degraded = ComponentOutcome::failed(
            AnalysisComponent::SeamInventory,
            "seam_inventory_failed",
            "test degradation",
            true,
            "retry ripr.refreshDiagnostics",
        );
        if should_project_gap_records(
            run_status,
            &[finding],
            &[],
            &[degraded],
            Some(std::slice::from_ref(&record)),
        ) {
            return Err(
                "operationally degraded preview runs must suppress gap records".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn gap_projection_policy_is_fail_closed_for_missing_or_mixed_preview_evidence()
    -> Result<(), String> {
        let complete = ComponentOutcome::complete(AnalysisComponent::Diff);
        let record = complete_gap_record();
        let preview_record = {
            let mut record = record.clone();
            record.language = "typescript".to_string();
            record.language_status = "preview".to_string();
            record
        };
        let mut preview_finding = policy_finding();
        preview_finding.language_status = Some(LanguageStatus::Preview);
        preview_finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);

        if should_project_gap_records("full", &[], &[], std::slice::from_ref(&complete), None)
            || should_project_gap_records(
                "full",
                &[],
                &[],
                std::slice::from_ref(&complete),
                Some(&[]),
            )
            || !should_project_gap_records(
                "full",
                &[],
                &[],
                std::slice::from_ref(&complete),
                Some(std::slice::from_ref(&record)),
            )
        {
            return Err("full-run projection must require a non-empty ledger".to_string());
        }
        if should_project_gap_records("stale", &[], &[], std::slice::from_ref(&complete), None)
            || should_project_gap_records(
                "limited",
                &[],
                &[],
                std::slice::from_ref(&complete),
                None,
            )
            || should_project_gap_records(
                "limited",
                &[preview_finding.clone()],
                &[],
                std::slice::from_ref(&complete),
                Some(&[]),
            )
            || should_project_gap_records(
                "limited",
                &[preview_finding.clone()],
                &[],
                std::slice::from_ref(&complete),
                Some(std::slice::from_ref(&record)),
            )
            || !should_project_gap_records(
                "limited",
                &[preview_finding.clone()],
                &[],
                std::slice::from_ref(&complete),
                Some(std::slice::from_ref(&preview_record)),
            )
        {
            return Err(
                "limited projection must require preview-only, non-empty records".to_string(),
            );
        }

        let mut stable_finding = policy_finding();
        stable_finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
        if should_project_gap_records(
            "limited",
            &[preview_finding, stable_finding],
            &[],
            &[complete],
            Some(std::slice::from_ref(&preview_record)),
        ) {
            return Err(
                "mixed preview and non-preview limitations must remain suppressed".to_string(),
            );
        }
        Ok(())
    }

    // Test 7: stale/limited snapshot → gap-record diagnostics suppressed entirely.
    //
    // Asserts: snapshot_run_status returns "stale" for a StaleArtifact rejection,
    // and "cache_limited" for other rejections, both of which are not "full".
    // When !is_full_run, the workspace assembly skips gap-record diagnostics.
    #[test]
    fn stale_run_suppresses_gap_record_diagnostics() -> Result<(), String> {
        // StaleArtifact rejection → run_status "stale" → not full → suppress gap records.
        let stale_rejections = vec![GapArtifactRejection::StaleArtifact];
        let run_status = derive_run_status(&[], &stale_rejections, &[], false, false, &[]);
        if run_status != "stale" {
            return Err(format!(
                "expected run_status=stale for StaleArtifact rejection, got {run_status}"
            ));
        }
        if run_status == "full" {
            return Err("stale run must not be treated as full".to_string());
        }

        // cache_limited rejection → also not full → suppress gap records.
        let cache_rejections = vec![GapArtifactRejection::WrongRoot("other-root".to_string())];
        let run_status = derive_run_status(&[], &cache_rejections, &[], false, false, &[]);
        if run_status != "cache_limited" {
            return Err(format!(
                "expected run_status=cache_limited for non-stale rejection, got {run_status}"
            ));
        }
        if run_status == "full" {
            return Err("cache_limited run must not be treated as full".to_string());
        }

        // Confirm the suppression decision: gap records are only emitted when is_full_run.
        // Here we verify the boolean gate directly.
        let would_emit = run_status == "full";
        if would_emit {
            return Err("gap records must not be emitted for non-full run".to_string());
        }
        Ok(())
    }

    // Test 8 (RIPR-PROP-0019, #1999): a `limited_partial_scope` snapshot is a
    // limited-family run status, never "full" — finding WARNINGs downgrade and
    // gap-record diagnostics suppress exactly like the other limited states.
    // Stale/cache_limited rejections still dominate the partial state.
    #[test]
    fn partial_scope_run_status_is_limited_family_and_never_full() -> Result<(), String> {
        let run_status = derive_run_status(&[], &[], &[], false, true, &[]);
        if run_status != "limited_partial_scope" {
            return Err(format!(
                "expected run_status=limited_partial_scope for a partial partition, got {run_status}"
            ));
        }
        if run_status == "full" {
            return Err("partial run must not be treated as full".to_string());
        }

        // A partial scope also dominates per-finding static limitations in the
        // derivation, matching workspace-status precedence.
        let mut finding = policy_finding();
        finding.static_limit_kind =
            Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
        let run_status = derive_run_status(&[finding], &[], &[], false, true, &[]);
        if run_status != "limited_partial_scope" {
            return Err(format!(
                "partial scope must dominate per-finding static limitations, got {run_status}"
            ));
        }

        // Stale and cache_limited rejections still outrank the partial state.
        let stale = derive_run_status(
            &[],
            &[GapArtifactRejection::StaleArtifact],
            &[],
            false,
            true,
            &[],
        );
        if stale != "stale" {
            return Err(format!("stale must dominate partial scope, got {stale}"));
        }
        let cache_limited = derive_run_status(
            &[],
            &[GapArtifactRejection::WrongRoot("other-root".to_string())],
            &[],
            false,
            true,
            &[],
        );
        if cache_limited != "cache_limited" {
            return Err(format!(
                "cache_limited must dominate partial scope, got {cache_limited}"
            ));
        }

        // The suppression decision treats the partial run like the limited family.
        let would_emit_gap_records = run_status == "full";
        if would_emit_gap_records {
            return Err("gap records must not be emitted for a partial run".to_string());
        }
        Ok(())
    }

    #[test]
    fn derive_run_status_marks_degraded_component_run_limited() -> Result<(), String> {
        // RIPR-SPEC-0141 (#1997): a degraded optional component makes the
        // shared run status `limited` — never a silent `full` — while the
        // existing precedence (stale, cache_limited, partial scope, static
        // limits) is unchanged.
        let degraded = vec![ComponentOutcome::failed(
            AnalysisComponent::SeamInventory,
            "seam_inventory_failed",
            "walk failed",
            true,
            "retry ripr.refreshDiagnostics",
        )];
        let run_status = derive_run_status(&[], &[], &[], false, false, &degraded);
        if run_status != "limited" {
            return Err(format!(
                "expected run_status=limited for a degraded component, got {run_status}"
            ));
        }
        // Degradation dominates the interactive deferral disclosure.
        let run_status = derive_run_status(&[], &[], &[], true, false, &degraded);
        if run_status != "limited" {
            return Err(format!(
                "degradation must dominate seams_deferred, got {run_status}"
            ));
        }
        // Stale and cache_limited rejections still outrank component state.
        let stale = derive_run_status(
            &[],
            &[GapArtifactRejection::StaleArtifact],
            &[],
            false,
            false,
            &degraded,
        );
        if stale != "stale" {
            return Err(format!("stale must dominate degradation, got {stale}"));
        }
        // Non-degraded disclosed states never limit the run.
        let disclosed = vec![
            ComponentOutcome::complete(AnalysisComponent::Diff),
            ComponentOutcome::deferred(
                AnalysisComponent::SeamInventory,
                "interactive_refresh_deferral",
                "run ripr.refreshDiagnostics for the full spot inventory",
            ),
            ComponentOutcome::unavailable_recoverable(
                AnalysisComponent::SeamInventory,
                "seam_diagnostics_not_enabled",
                "repo-wide spot diagnostics require the full diagnostic profile (current: actionable)",
                "set [lsp] diagnostic_profile = \"full\" in ripr.toml, then run ripr.refresh",
            ),
        ];
        let run_status = derive_run_status(&[], &[], &[], false, false, &disclosed);
        if run_status != "full" {
            return Err(format!(
                "complete/deferred/unavailable outcomes must keep a full run, got {run_status}"
            ));
        }
        let run_status = derive_run_status(&[], &[], &[], true, false, &disclosed);
        if run_status != "seams_deferred" {
            return Err(format!(
                "deferred seam inventory without degradation must stay seams_deferred, got {run_status}"
            ));
        }
        Ok(())
    }

    /// #13636: the snapshot's promise that a full refresh brings repair
    /// spots back holds only where the full refresh builds the inventory.
    #[test]
    fn seam_inventory_on_full_refresh_follows_the_inventory_gate() {
        assert!(!seam_inventory_enabled(&LspAnalysisConfig::default()));
        let mut full = LspAnalysisConfig {
            diagnostic_profile: LspDiagnosticProfile::Full,
            ..LspAnalysisConfig::default()
        };
        full.repo_config.languages.enabled = vec![LanguageId::Rust];
        assert!(seam_inventory_enabled(&full));
        let mut seams_off = full.clone();
        seams_off.enable_seam_diagnostics = false;
        assert!(!seam_inventory_enabled(&seams_off));
        let mut rust_off = full.clone();
        rust_off.repo_config.languages.enabled = vec![LanguageId::TypeScript];
        assert!(!seam_inventory_enabled(&rust_off));
    }

    #[test]
    fn seam_inventory_status_prose_uses_plain_words() -> Result<(), String> {
        let features = crate::lsp::client_features::ClientFeatureProfile::unsupported();
        let mut rust_off = LspAnalysisConfig {
            diagnostic_profile: LspDiagnosticProfile::Full,
            ..LspAnalysisConfig::default()
        };
        rust_off.repo_config.languages.enabled = vec![LanguageId::TypeScript];
        let configs = [
            LspAnalysisConfig::default(),
            LspAnalysisConfig {
                diagnostic_profile: LspDiagnosticProfile::Full,
                enable_seam_diagnostics: false,
                ..LspAnalysisConfig::default()
            },
            rust_off,
            LspAnalysisConfig {
                session_options: Some(serde_json::json!({ "diagnosticProfile": "actionable" })),
                ..LspAnalysisConfig::default()
            },
        ];
        let mut checked = 0;
        for config in &configs {
            let payload =
                seam_inventory_not_enabled_outcome(config).status_payload(Some("s:g"), &features);
            for field in ["message", "recovery"] {
                let text = payload[field].as_str().unwrap_or_default();
                if text.is_empty() {
                    return Err(format!("status payload lost its {field}: {payload}"));
                }
                let hits = crate::lsp::tests::jargon_words(text);
                if !hits.is_empty() {
                    return Err(format!("jargon {hits:?} in status {field}: {text}"));
                }
                checked += 1;
            }
        }
        // Positive control: the scanner flags prose but not the config key.
        assert_eq!(
            crate::lsp::tests::jargon_words("the seam is a Discriminator"),
            ["seam", "Discriminator"]
        );
        assert!(crate::lsp::tests::jargon_words("set seam_diagnostics = true").is_empty());
        assert_eq!(checked, 8);
        Ok(())
    }

    // Test 9 (#6001): the `seam_diagnostics_not_enabled` outcome must carry
    // the concrete enable route on the wire. The default `actionable` profile
    // makes this the default-session state, and a `recovery: null` gives an
    // agent consumer no path to the switch.
    #[test]
    fn seam_not_enabled_outcome_names_the_enable_route() -> Result<(), String> {
        // Default profile: the recovery names the profile switch and the
        // message names the current profile, so the agent can see it is not
        // "full".
        let outcome = seam_inventory_not_enabled_outcome(&LspAnalysisConfig::default());
        let payload = outcome.status_payload(
            Some("snapshot:1"),
            &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
        );
        if payload["state"].as_str() != Some("unavailable")
            || payload["kind"].as_str() != Some("seam_diagnostics_not_enabled")
        {
            return Err(format!("unexpected seam payload: {payload}"));
        }
        let Some(recovery) = payload["recovery"].as_str() else {
            return Err(format!(
                "seam_diagnostics_not_enabled must carry a recovery route: {payload}"
            ));
        };
        if !recovery.contains("diagnostic_profile = \"full\"") || !recovery.contains("ripr.refresh")
        {
            return Err(format!(
                "default-profile recovery must name the enable route: {recovery}"
            ));
        }
        if payload["message"].as_str()
            != Some(
                "repo-wide spot diagnostics require the full diagnostic profile (current: actionable)",
            )
        {
            return Err(format!(
                "message must name the current profile so the agent sees it is not full: {payload}"
            ));
        }
        if outcome.is_degraded() {
            return Err("a not-enabled seam inventory must stay non-degraded".to_string());
        }

        // Full profile with the flag explicitly off: the recovery names the
        // flag switch instead, not the profile.
        let config = LspAnalysisConfig {
            diagnostic_profile: LspDiagnosticProfile::Full,
            enable_seam_diagnostics: false,
            ..LspAnalysisConfig::default()
        };
        let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
            Some("s:2"),
            &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
        );
        let recovery = payload["recovery"].as_str().unwrap_or_default();
        if !recovery.contains("seam_diagnostics = true") {
            return Err(format!(
                "flag-disabled recovery must name the flag switch: {recovery}"
            ));
        }

        // Full profile, flag on, Rust disabled: the recovery names the
        // language switch. (A change here must keep some recovery string on
        // the wire — every branch of this outcome is recoverable.)
        let mut config = LspAnalysisConfig {
            diagnostic_profile: LspDiagnosticProfile::Full,
            ..LspAnalysisConfig::default()
        };
        config.repo_config.languages.enabled = vec![LanguageId::TypeScript];
        let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
            Some("s:3"),
            &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
        );
        let recovery = payload["recovery"].as_str().unwrap_or_default();
        if !recovery.contains("rust") {
            return Err(format!(
                "rust-disabled recovery must name the language switch: {recovery}"
            ));
        }

        // A session override (editor setting / initialization option) ranks
        // above ripr.toml, so the recovery must name the session route: a
        // repository edit could not lift the override (#6853 review).
        let config = LspAnalysisConfig {
            session_options: Some(serde_json::json!({ "diagnosticProfile": "actionable" })),
            ..LspAnalysisConfig::default()
        };
        let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
            Some("s:4"),
            &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
        );
        let recovery = payload["recovery"].as_str().unwrap_or_default();
        if !recovery.contains("session setting") || !recovery.contains("ripr.diagnosticProfile") {
            return Err(format!(
                "session-override recovery must name the session route: {recovery}"
            ));
        }
        let Some(message) = payload["message"].as_str() else {
            return Err(format!(
                "message must name the blocking condition: {payload}"
            ));
        };
        if !message.contains("session setting") {
            return Err(format!(
                "message must attribute the override to the session layer: {message}"
            ));
        }

        // The flag has the same session layering: a session-disabled
        // seamDiagnostics under the full profile must route to the session
        // setting, not ripr.toml (#6853 review).
        let config = LspAnalysisConfig {
            diagnostic_profile: LspDiagnosticProfile::Full,
            enable_seam_diagnostics: false,
            session_options: Some(serde_json::json!({ "seamDiagnostics": false })),
            ..LspAnalysisConfig::default()
        };
        let payload = seam_inventory_not_enabled_outcome(&config).status_payload(
            Some("s:5"),
            &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
        );
        let recovery = payload["recovery"].as_str().unwrap_or_default();
        if !recovery.contains("session setting") || !recovery.contains("ripr.seamDiagnostics") {
            return Err(format!(
                "session seam override recovery must name the session route: {recovery}"
            ));
        }
        Ok(())
    }
}

/// PARITY TEST (#1209): LSP diagnostic surface must route `recommended_next_step`
/// through `reconcile_next_step` — a complete TypeScript repair packet must NOT
/// emit the blocked-state disclosure string, and a blocked packet MUST still
/// emit it.
///
/// `lsp_message` is private, so this test must live inside the diagnostics module
/// where it has direct access.
#[cfg(test)]
mod lsp_next_step_parity_tests {
    use super::lsp_message;
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
        LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength,
        OwnerKind, Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence,
        SourceLocation, StageEvidence, StageState, SymbolId,
    };
    use std::path::PathBuf;

    fn complete_ts_finding() -> Finding {
        Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_discount.ts:typescript_preview:2396aec1".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_discount.ts:typescript_preview:2396aec1".to_string()),
                location: SourceLocation::new("src/discount.ts", 2, 1),
                owner: Some(SymbolId(
                    "typescript:src/discount.ts::applyDiscount".to_string(),
                )),
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: None,
                after: Some("if (amount >= threshold) {".to_string()),
                expression: "if (amount >= threshold) {".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: StageEvidence::new(StageState::Yes, Confidence::Low, "1 related test"),
                infect: StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    "TypeScript preview adapter does not yet model infection.",
                ),
                propagate: StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    "TypeScript preview adapter does not yet model propagation.",
                ),
                reveal: RevealEvidence {
                    observe: StageEvidence::new(StageState::Weak, Confidence::Low, "weak oracle"),
                    discriminate: StageEvidence::new(
                        StageState::Weak,
                        Confidence::Low,
                        "weak discriminator",
                    ),
                },
            },
            confidence: 0.4,
            evidence: vec![
                "owner: applyDiscount".to_string(),
                "gap_state: unknown".to_string(),
                "actionability_category: incomplete_repair_packet".to_string(),
                "why_not_actionable: TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract".to_string(),
                "repair_route: project canonical TypeScript repair packet fields only after verify, receipt, evidence refs, and edit boundaries are available".to_string(),
                "evidence_needed_to_promote: canonical gap identity, repair kind, target test shape, related observer, verify command, receipt command, raw evidence refs, and edit constraints".to_string(),
                "raw_evidence_ref: leg=rust_seam;file=src/discount.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_discount.ts:typescript_preview:2396aec1;owner=applyDiscount".to_string(),
                "typescript_package_root: .".to_string(),
                "typescript_workspace_root: .".to_string(),
                "typescript_framework_hint: jest".to_string(),
                "typescript_runner_hint: npm".to_string(),
                "typescript_package_confidence: high".to_string(),
                "typescript_verify_command: jest tests/discount.test.ts".to_string(),
                "typescript_oracle_observed: applyDiscount(100, 100)".to_string(),
                "typescript_oracle_expected: 50".to_string(),
                "typescript_oracle_confidence: high".to_string(),
                "typescript_oracle_evidence_ref: tests/discount.test.ts:3".to_string(),
                "missing_discriminator: amount == threshold".to_string(),
                "typescript_boundary_parameters: parameter=amount;index=0;operand=threshold;operand_index=1".to_string(),
            ],
            missing: Vec::new(),
            flow_sinks: Vec::new(),
            activation: ActivationEvidence {
                observed_values: Vec::new(),
                missing_discriminators: vec![MissingDiscriminatorFact {
                    value: "amount == threshold".to_string(),
                    reason: "changed TypeScript equality-boundary at line 2 lacks a concrete preview discriminator".to_string(),
                    flow_sink: None,
                                    shape: DiscriminatorShape::Boundary,
                                    drafted_boundary: None,
}],
            },
            stop_reasons: Vec::new(),
            related_tests_matched_total: None,
            related_tests: vec![RelatedTest {
                name: "applyDiscount applies discount when amount meets threshold".to_string(),
                file: PathBuf::from("tests/discount.test.ts"),
                line: 3,
                oracle_strength: OracleStrength::Weak,
                oracle_kind: OracleKind::RelationalCheck,
                oracle: Some("expect(result).toBeGreaterThan(50)".to_string()),
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            }],
            recommended_next_step: Some(
                "TypeScript preview advisory: add or strengthen a focused assertion for the missing check `amount == threshold`; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available.".to_string(),
            ),
            language: Some(LanguageId::TypeScript),
            language_status: Some(LanguageStatus::Preview),
            owner_kind: Some(OwnerKind::Function),
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
        }
    }

    fn incomplete_ts_finding() -> Finding {
        let mut f = complete_ts_finding();
        f.evidence
            .retain(|l| !l.starts_with("typescript_verify_command:"));
        f.recommended_next_step = Some(
            "TypeScript preview advisory: add or strengthen a focused assertion; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available.".to_string(),
        );
        f
    }

    #[test]
    fn unwitnessed_finding_fallback_explains_class_and_inspection() -> Result<(), String> {
        let mut finding = complete_ts_finding();
        finding.class = crate::domain::ExposureClass::NoStaticPath;
        finding.recommended_next_step = None;
        finding.language = None;
        finding.language_status = None;
        finding.activation.missing_discriminators.clear();
        finding.related_tests.clear();
        let diagnostic = super::diagnostic_for_finding(std::path::Path::new("/repo"), &finding);
        assert_eq!(
            diagnostic.message,
            "No static test path to this change was found. Hover the highlighted code to inspect the static evidence."
        );
        let hover = crate::lsp::hover::finding_hover_response(&finding, &diagnostic);
        let tower_lsp_server::ls_types::HoverContents::Markup(content) = hover.contents else {
            return Err("expected rendered finding hover".to_string());
        };
        assert!(content.value.contains(&finding.id));
        // The hover header leads with the plain class word (#9367); the raw
        // schema token stays on `Diagnostic.code` for the Problems panel.
        assert!(content.value.contains("no path"));
        assert!(!content.value.contains("no_static_path"));
        assert_eq!(hover.range, Some(diagnostic.range));
        let params = tower_lsp_server::ls_types::CodeActionParams {
            text_document: tower_lsp_server::ls_types::TextDocumentIdentifier {
                uri: "file:///repo/src/discount.ts"
                    .parse::<tower_lsp_server::ls_types::Uri>()
                    .map_err(|error| error.to_string())?,
            },
            range: diagnostic.range,
            context: tower_lsp_server::ls_types::CodeActionContext {
                diagnostics: vec![diagnostic],
                only: None,
                trigger_kind: None,
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        };
        let actions = crate::lsp::actions::code_action_response(
            &params,
            None,
            &crate::lsp::client_features::ClientFeatureProfile::unsupported(),
        );
        assert_eq!(
            actions.len(),
            1,
            "standard clients cannot run the copy-context action"
        );
        Ok(())
    }

    /// PARITY: complete packet → LSP diagnostic message must NOT contain the
    /// blocked-state disclosure string (the contradiction that #1209 fixes).
    #[test]
    fn lsp_diagnostic_complete_packet_strips_blocked_tail() {
        let finding = complete_ts_finding();
        let message = lsp_message(&finding);
        assert!(
            message.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
            "LSP diagnostic must contain reconciled next-step for complete packet; got: {message}"
        );
        assert!(
            !message.contains("no actionable repair packet is emitted until"),
            "LSP diagnostic must NOT contain blocked-case tail for complete packet; got: {message}"
        );
    }

    /// #10717: the diagnostic `data` carries the two-decimal contract value
    /// that `ripr check` prints, not the widened `f32` (`0.4000000059604645`),
    /// both for the finding and for its witness.
    #[test]
    fn lsp_diagnostic_data_confidence_uses_contract_precision() -> Result<(), String> {
        for (stored, printed) in [
            (0.4_f32, "0.4"),
            (0.92, "0.92"),
            (0.6, "0.6"),
            (0.75, "0.75"),
        ] {
            let mut finding = complete_ts_finding();
            finding.confidence = stored;
            let diagnostic =
                super::diagnostic_for_finding(std::path::Path::new("/workspace"), &finding);
            let data = diagnostic.data.ok_or("diagnostic must carry data")?;
            let top = serde_json::to_string(&data["confidence"]).map_err(|e| e.to_string())?;
            let witness = serde_json::to_string(&data["witness"]["confidence"]["value"])
                .map_err(|e| e.to_string())?;
            if top != printed || witness != printed {
                return Err(format!(
                    "stored {stored}: data.confidence {top}, witness value {witness}; want {printed}"
                ));
            }
        }
        Ok(())
    }

    /// PARITY: blocked packet → LSP diagnostic message must STILL contain the
    /// blocked-state disclosure (fail-closed: real disclosures must not be silenced).
    #[test]
    fn lsp_diagnostic_blocked_packet_preserves_disclosure() {
        let finding = incomplete_ts_finding();
        let message = lsp_message(&finding);
        assert!(
            message.contains("no actionable repair packet is emitted"),
            "LSP diagnostic must preserve blocked-case disclosure for incomplete packet; got: {message}"
        );
        assert!(
            !message.contains("the repair packet is complete (advisory"),
            "LSP diagnostic must NOT say actionable for blocked packet; got: {message}"
        );
    }
}

#[cfg(test)]
mod canonical_group_member_tests {
    use super::*;
    use crate::domain::DiscriminatorShape;
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, ExposureClass, FindingCanonicalGap,
        MissingDiscriminatorFact, Probe, ProbeFamily, ProbeId, RevealEvidence, RiprEvidence,
        SourceLocation, StageEvidence, StageState,
    };
    use std::collections::BTreeSet;

    fn base_site_finding(id: &str, family: ProbeFamily) -> Finding {
        Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: id.to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId(id.to_string()),
                location: SourceLocation {
                    file: std::path::PathBuf::from("src/lib.rs"),
                    line: 1,
                    column: 4,
                },
                owner: Some(crate::domain::SymbolId("src/lib.rs::can_vote".to_string())),
                family,
                delta: DeltaKind::Control,
                before: None,
                after: None,
                expression: "age >= 18".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: StageEvidence::new(StageState::Yes, Confidence::High, "reached"),
                infect: StageEvidence::new(StageState::Yes, Confidence::High, "infected"),
                propagate: StageEvidence::new(StageState::Yes, Confidence::Medium, "propagated"),
                reveal: RevealEvidence {
                    observe: StageEvidence::new(StageState::Weak, Confidence::Medium, "observed"),
                    discriminate: StageEvidence::new(
                        StageState::Weak,
                        Confidence::Medium,
                        "weak discriminator",
                    ),
                },
            },
            confidence: 0.75,
            evidence: Vec::new(),
            missing: Vec::new(),
            flow_sinks: Vec::new(),
            activation: ActivationEvidence::default(),
            stop_reasons: Vec::new(),
            related_tests_matched_total: None,
            related_tests: Vec::new(),
            recommended_next_step: None,
            language: None,
            language_status: None,
            owner_kind: None,
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
        }
    }

    fn gapped_site_finding(id: &str, family: ProbeFamily, gap_id: &str, missing: &str) -> Finding {
        let mut finding = base_site_finding(id, family.clone());
        finding.id = id.to_string();
        finding.probe.id = ProbeId(id.to_string());
        finding.probe.family = family.clone();
        finding.probe.owner = Some(crate::domain::SymbolId("src/lib.rs::can_vote".to_string()));
        finding.probe.expression = "age >= 18".to_string();
        finding.class = ExposureClass::WeaklyExposed;
        finding.recommended_next_step =
            Some("Add boundary tests for below, equal, and above the changed threshold with exact assertions.".to_string());
        finding.activation.missing_discriminators =
            vec![MissingDiscriminatorFact::equality_spelled(
                missing.to_string(),
                "no test uses the boundary".to_string(),
                None,
            )];
        finding.canonical_gap = Some(FindingCanonicalGap {
            id: gap_id.to_string(),
            language: "rust".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "can_vote".to_string(),
            behavior_kind: match family {
                ProbeFamily::Predicate => "predicate_boundary".to_string(),
                ProbeFamily::ReturnValue => "return_value".to_string(),
                _ => "other".to_string(),
            },
            probe_kind: family.as_str().to_string(),
            normalized_discriminator: missing.to_string(),
        });
        finding
    }

    #[test]
    fn same_site_shared_missing_discriminator_collapses_to_one_group() -> Result<(), String> {
        let predicate = gapped_site_finding(
            "probe:lib:1:predicate",
            ProbeFamily::Predicate,
            "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18",
            "age == 18",
        );
        let return_value = gapped_site_finding(
            "probe:lib:1:return_value",
            ProbeFamily::ReturnValue,
            "gap:rust:src/lib.rs:can_vote:return_value:return_value:age>=18",
            "age == 18",
        );
        let mut return_value = return_value;
        return_value.recommended_next_step = Some(
            "Replace broad assertions with exact equality or a property that constrains the changed returned value.".to_string(),
        );
        let third = gapped_site_finding(
            "probe:lib:1:predicate_alt",
            ProbeFamily::Predicate,
            "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18:alt",
            "age == 18",
        );

        let findings = [predicate, return_value, third];
        let groups = canonical_group_members(&findings);
        if groups.len() != 1 {
            return Err(format!("expected one group, got {}", groups.len()));
        }
        let (primary, members) = &groups[0];
        if members.len() != 3 {
            return Err(format!("expected three raw members, got {}", members.len()));
        }
        if primary.probe.family != ProbeFamily::Predicate {
            return Err("predicate probe should rank as the primary diagnostic".to_string());
        }
        let ids = members
            .iter()
            .map(|finding| finding.id.as_str())
            .collect::<BTreeSet<_>>();
        if ids.len() != 3 {
            return Err("group must retain every finding id".to_string());
        }
        Ok(())
    }

    /// Group order is a function of the groups' stable keys, not of the order
    /// the snapshot lists findings in (#11862 made it follow list order).
    #[test]
    fn group_order_does_not_depend_on_the_order_findings_are_listed() -> Result<(), String> {
        let canonical = gapped_site_finding(
            "probe:lib:9:predicate",
            ProbeFamily::Predicate,
            "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18",
            "age == 18",
        );
        let mut raw = gapped_site_finding(
            "probe:lib:2:predicate",
            ProbeFamily::Predicate,
            "unused",
            "other == 1",
        );
        raw.canonical_gap = None;
        raw.probe.location.line = 2;

        let primaries = |findings: &[Finding]| -> Vec<String> {
            canonical_group_members(findings)
                .into_iter()
                .map(|(primary, _)| primary.id.clone())
                .collect()
        };
        let forward = primaries(&[canonical.clone(), raw.clone()]);
        let reversed = primaries(&[raw, canonical]);
        if forward != reversed {
            return Err(format!(
                "order moved with input: {forward:?} vs {reversed:?}"
            ));
        }
        if forward != ["probe:lib:9:predicate", "probe:lib:2:predicate"] {
            return Err(format!("canonical group must sort before raw: {forward:?}"));
        }
        Ok(())
    }

    #[test]
    fn same_site_different_missing_values_stay_separate() -> Result<(), String> {
        let first = gapped_site_finding(
            "probe:lib:1:predicate",
            ProbeFamily::Predicate,
            "gap:rust:src/lib.rs:can_vote:predicate_boundary:predicate:age==18",
            "age == 18",
        );
        let mut second = gapped_site_finding(
            "probe:lib:1:return_value",
            ProbeFamily::ReturnValue,
            "gap:rust:src/lib.rs:can_vote:return_value:return_value:age>=18",
            "age >= 18",
        );
        second.activation.missing_discriminators = vec![MissingDiscriminatorFact {
            value: "age >= 18".to_string(),
            reason: "missing return pin".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];

        let findings = [first, second];
        let groups = canonical_group_members(&findings);
        if groups.len() != 2 {
            return Err(format!("expected two groups, got {}", groups.len()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;

    fn diagnostic(id: &str, line: u32) -> Diagnostic {
        Diagnostic {
            range: Range {
                start: Position { line, character: 0 },
                end: Position {
                    line,
                    character: 10,
                },
            },
            severity: Some(DiagnosticSeverity::INFORMATION),
            code: Some(NumberOrString::String("ripr-test".to_string())),
            code_description: None,
            source: Some("ripr".to_string()),
            message: format!("diagnostic {id}"),
            related_information: None,
            tags: None,
            data: Some(serde_json::json!({ "diagnostic_id": id })),
        }
    }

    #[test]
    fn canonicalization_sorts_by_stable_diagnostic_id() -> Result<(), String> {
        let uri = "file:///workspace/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse URI failed: {err}"))?;
        let batches = canonicalize_diagnostic_batches(vec![DiagnosticBatch {
            uri: uri.clone(),
            diagnostics: vec![diagnostic("b", 1), diagnostic("a", 2)],
        }]);
        let ids = batches
            .first()
            .ok_or_else(|| "missing batch".to_string())?
            .diagnostics
            .iter()
            .map(|diagnostic| {
                diagnostic
                    .data
                    .as_ref()
                    .and_then(|data| data.get("diagnostic_id"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["a", "b"]);
        Ok(())
    }

    fn snapshot_for_identity(
        root: &str,
        entries: &[(&str, Vec<Diagnostic>)],
    ) -> Result<AnalysisSnapshot, String> {
        let diagnostics_by_uri = entries
            .iter()
            .map(|(uri, diagnostics)| {
                uri.parse::<Uri>()
                    .map(|uri| (uri, diagnostics.clone()))
                    .map_err(|err| format!("parse snapshot URI failed: {err}"))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        Ok(AnalysisSnapshot {
            root: PathBuf::from(root),
            rust_consumed_sources: Default::default(),
            input_identity: None,
            base: Some("origin/main".to_string()),
            mode: crate::app::Mode::Draft,
            refresh: RefreshMetadata::default(),
            findings: Vec::new(),
            analysis_outcome: None,
            diagnostic_profile: LspDiagnosticProfile::Full,
            classified_seams: Vec::new(),
            repair_card_candidate_seams: None,
            gap_artifacts: Vec::new(),
            gap_artifact_rejections: Vec::new(),
            harness_facts: HarnessFactsOnSnapshot::NotRegistered,
            diagnostics_by_uri: diagnostics_by_uri.into(),
            diagnostic_uri_index: None,
            delivery_selection: None,
            seams_deferred: false,
            seam_inventory_on_full_refresh: false,
            partial_scope: None,
            component_outcomes: Vec::new(),
            out_of_scope_test_file_findings: 0,
            owner_opt_out_findings: 0,
            unavailable_adapter: crate::lsp::state::UnavailableAdapterCoverage::default(),
            language_view: None,
            rust_diagnostic_origins: Default::default(),
        })
    }

    #[test]
    fn diagnostic_result_ids_ignore_equivalent_checkout_roots_and_time() -> Result<(), String> {
        let diagnostics = vec![diagnostic("same", 4)];
        let first = snapshot_for_identity(
            "/workspace-a",
            &[("file:///workspace-a/src/lib.rs", diagnostics.clone())],
        )?;
        let second = snapshot_for_identity(
            "/workspace-b",
            &[("file:///workspace-b/src/lib.rs", diagnostics)],
        )?;
        let first_uri = "file:///workspace-a/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse first URI failed: {err}"))?;
        let second_uri = "file:///workspace-b/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse second URI failed: {err}"))?;
        if document_diagnostic_result_id(&first, &first_uri)
            != document_diagnostic_result_id(&second, &second_uri)
        {
            return Err("equivalent roots changed the document result ID".to_string());
        }
        Ok(())
    }

    #[test]
    fn workspace_result_identity_changes_only_for_a_semantic_document_change() -> Result<(), String>
    {
        let first = snapshot_for_identity(
            "/workspace",
            &[
                ("file:///workspace/src/a.rs", vec![diagnostic("a", 1)]),
                ("file:///workspace/src/b.rs", vec![diagnostic("b", 2)]),
            ],
        )?;
        let second = snapshot_for_identity(
            "/workspace",
            &[
                ("file:///workspace/src/a.rs", vec![diagnostic("a", 1)]),
                ("file:///workspace/src/b.rs", vec![diagnostic("b", 3)]),
            ],
        )?;
        let a_uri = "file:///workspace/src/a.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse URI failed: {err}"))?;
        if document_diagnostic_result_id(&first, &a_uri)
            != document_diagnostic_result_id(&second, &a_uri)
        {
            return Err("unaffected document result ID changed".to_string());
        }
        if workspace_diagnostic_result_id(&first) == workspace_diagnostic_result_id(&second) {
            return Err("workspace result ID ignored the changed document".to_string());
        }
        Ok(())
    }

    #[test]
    fn diagnostic_result_ids_ignore_refresh_clock_and_attempt_snapshot_handle() -> Result<(), String>
    {
        let mut first = snapshot_for_identity(
            "/workspace",
            &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
        )?;
        first.refresh.generated_at = std::time::SystemTime::UNIX_EPOCH;
        first.refresh.duration = Some(std::time::Duration::from_millis(1));
        first.refresh.snapshot_id = None;
        let mut second = first.clone();
        second.refresh.generated_at = std::time::SystemTime::now();
        second.refresh.duration = Some(std::time::Duration::from_secs(9));
        second.refresh.snapshot_id = Some("attempt:refresh:9".to_string());
        let uri = "file:///workspace/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse URI failed: {err}"))?;
        if document_diagnostic_result_id(&first, &uri)
            != document_diagnostic_result_id(&second, &uri)
        {
            return Err(
                "refresh clock or attempt snapshot_id entered the document result ID".to_string(),
            );
        }
        if workspace_diagnostic_result_id(&first) != workspace_diagnostic_result_id(&second) {
            return Err(
                "refresh clock or attempt snapshot_id entered the workspace result ID".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn producer_diagnostic_result_ids_satisfy_typed_identity_law() -> Result<(), String> {
        let snapshot = snapshot_for_identity(
            "/workspace",
            &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
        )?;
        let uri = "file:///workspace/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse URI failed: {err}"))?;
        let document = document_diagnostic_result_id(&snapshot, &uri);
        let workspace = workspace_diagnostic_result_id(&snapshot);
        crate::domain::DiagnosticResultId::from_producer_id(&document)
            .map_err(|error| error.to_string())?;
        crate::domain::DiagnosticResultId::from_producer_id(&workspace)
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn diagnostic_result_ids_change_for_message_only_and_profile_changes() -> Result<(), String> {
        let first = snapshot_for_identity(
            "/workspace",
            &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
        )?;
        let mut message_changed = diagnostic("same", 4);
        message_changed.message = "diagnostic same but wording changed".to_string();
        let second = snapshot_for_identity(
            "/workspace",
            &[("file:///workspace/src/lib.rs", vec![message_changed])],
        )?;
        let mut profile_changed = snapshot_for_identity(
            "/workspace",
            &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
        )?;
        profile_changed.diagnostic_profile = LspDiagnosticProfile::Actionable;
        let uri = "file:///workspace/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse URI failed: {err}"))?;
        if document_diagnostic_result_id(&first, &uri)
            == document_diagnostic_result_id(&second, &uri)
        {
            return Err("message-only change must invalidate the document result ID".to_string());
        }
        if document_diagnostic_result_id(&first, &uri)
            == document_diagnostic_result_id(&profile_changed, &uri)
        {
            return Err(
                "diagnostic profile change must invalidate the document result ID".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn canonicalization_removes_exact_duplicate_payloads() -> Result<(), String> {
        let uri = "file:///workspace/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("parse URI failed: {err}"))?;
        let repeated = diagnostic("same", 1);
        let batches = canonicalize_diagnostic_batches(vec![DiagnosticBatch {
            uri,
            diagnostics: vec![repeated.clone(), repeated],
        }]);
        assert_eq!(
            batches
                .first()
                .ok_or_else(|| "missing batch".to_string())?
                .diagnostics
                .len(),
            1
        );
        Ok(())
    }

    #[test]
    fn normalized_payload_digest_ignores_equivalent_checkout_roots() -> Result<(), String> {
        let root_a = PathBuf::from("/tmp/ripr-root-a");
        let root_b = PathBuf::from("/tmp/ripr-root-b");
        let first = path_sensitive_diagnostic(&root_a)?;
        let second = path_sensitive_diagnostic(&root_b)?;

        assert_eq!(
            normalized_diagnostic_payload_digest(&root_a, &[first]),
            normalized_diagnostic_payload_digest(&root_b, &[second])
        );
        Ok(())
    }

    fn path_sensitive_diagnostic(root: &Path) -> Result<Diagnostic, String> {
        let mut diagnostic = diagnostic("root-independent", 1);
        let related_uri = file_uri_for_path(&root.join("tests/lib.rs"))?;
        diagnostic.related_information = Some(vec![DiagnosticRelatedInformation {
            location: Location {
                uri: related_uri,
                range: diagnostic.range,
            },
            message: "related test".to_string(),
        }]);
        diagnostic.data = Some(serde_json::json!({
            "diagnostic_id": "gap:stable",
            "source_range": { "file": root.join("src/lib.rs") },
            "gap_ledger": root.join("target/ripr/reports/gap.json"),
        }));
        Ok(diagnostic)
    }
}

#[cfg(test)]
mod camel_case_words_tests {
    use super::camel_case_words;

    /// #10695: spoken gap/route names keep acronyms and digits intact and
    /// never mangle values that are not plain identifiers.
    #[test]
    fn handles_acronyms_digits_and_non_identifiers() {
        for (input, want) in [
            ("MissingBoundaryAssertion", "Missing boundary assertion"),
            ("AddBoundaryAssertion", "Add boundary assertion"),
            ("HTTPError", "HTTP error"),
            ("ParseJSONBody", "Parse JSON body"),
            ("Add2Assertion", "Add2 assertion"),
            ("missing_value_assertion", "Missing value assertion"),
            ("Unknown", "Unknown"),
            ("PricingError::Boundary", "PricingError::Boundary"),
            ("tests/pricing.rs", "tests/pricing.rs"),
            ("", ""),
        ] {
            assert_eq!(camel_case_words(input), want, "input {input:?}");
        }
    }
}
