//! Deterministic passive diagnostic delivery budgeting.
//!
//! This module is a presentation projection over already-canonical evidence.
//! It does not discover, merge, rank, or otherwise reinterpret findings. The
//! producer supplies eligibility and evidence-owned ordering ranks; this module
//! only applies finite delivery limits and records every omitted identity.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

pub const DIAGNOSTIC_BUDGET_SCHEMA_VERSION: &str = "lsp-diagnostic-budget-v1";
pub const DIAGNOSTIC_BUDGET_SELECTION_VERSION: &str = "evidence-order-v1";
pub const DEFAULT_MAX_ITEMS_PER_DOCUMENT: usize = 50;
pub const DEFAULT_MAX_ITEMS_PER_WORKSPACE_RESPONSE: usize = 500;
pub const DEFAULT_MAX_SERIALIZED_BYTES: usize = 64 * 1024;
/// Bytes the findings of the analyzed change may take on top of
/// [`DEFAULT_MAX_SERIALIZED_BYTES`]. One finding takes 2 to 3 KB, so 64 KiB
/// held about 25 and a change across several packages showed one tenth of what
/// `ripr check` lists. Repository inventory rows keep the 64 KiB.
pub(crate) const MAX_CHANGE_CAUSED_EXTRA_BYTES: usize = 448 * 1024;
pub const DEFAULT_MAX_INLINE_DETAIL_BYTES: usize = 4 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticBudget {
    pub max_items_per_document: usize,
    pub max_items_per_workspace_response: usize,
    pub max_serialized_bytes: usize,
    pub max_inline_detail_bytes: usize,
}

impl Default for DiagnosticBudget {
    fn default() -> Self {
        Self {
            max_items_per_document: DEFAULT_MAX_ITEMS_PER_DOCUMENT,
            max_items_per_workspace_response: DEFAULT_MAX_ITEMS_PER_WORKSPACE_RESPONSE,
            max_serialized_bytes: DEFAULT_MAX_SERIALIZED_BYTES,
            max_inline_detail_bytes: DEFAULT_MAX_INLINE_DETAIL_BYTES,
        }
    }
}

impl DiagnosticBudget {
    pub fn validate(&self) -> Result<(), DiagnosticBudgetError> {
        if self.max_items_per_document == 0 {
            return Err(DiagnosticBudgetError::ZeroLimit("max_items_per_document"));
        }
        if self.max_items_per_workspace_response == 0 {
            return Err(DiagnosticBudgetError::ZeroLimit(
                "max_items_per_workspace_response",
            ));
        }
        if self.max_serialized_bytes == 0 {
            return Err(DiagnosticBudgetError::ZeroLimit("max_serialized_bytes"));
        }
        if self.max_inline_detail_bytes == 0 {
            return Err(DiagnosticBudgetError::ZeroLimit("max_inline_detail_bytes"));
        }
        if self.max_items_per_document > self.max_items_per_workspace_response {
            return Err(DiagnosticBudgetError::ContradictoryLimits(
                "max_items_per_document exceeds max_items_per_workspace_response",
            ));
        }
        Ok(())
    }

    fn identity_fragment(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.max_items_per_document,
            self.max_items_per_workspace_response,
            self.max_serialized_bytes,
            self.max_inline_detail_bytes
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiagnosticBudgetError {
    ZeroLimit(&'static str),
    ContradictoryLimits(&'static str),
}

impl std::fmt::Display for DiagnosticBudgetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroLimit(name) => write!(formatter, "{name} must be greater than zero"),
            Self::ContradictoryLimits(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for DiagnosticBudgetError {}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DiagnosticBudgetEligibility {
    Actionable,
    ProfileFiltered,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DiagnosticSelectionKey {
    /// Lower values mean a more complete producer-owned repair route.
    pub repair_route_rank: u8,
    /// Lower values mean a more directly change-caused producer-owned state.
    pub causal_rank: u8,
    /// Lower values mean stronger supported producer-owned evidence. The LSP
    /// bridge passes a finding's position in the `ripr check` order.
    pub evidence_rank: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticBudgetItem {
    pub canonical_id: String,
    pub document: String,
    /// UTF-8 bytes of the normalized passive diagnostic payload.
    pub payload_bytes: usize,
    /// Bytes of optional witness/detail content that can be retrieved lazily.
    pub inline_detail_bytes: usize,
    pub eligibility: DiagnosticBudgetEligibility,
    pub selection_key: DiagnosticSelectionKey,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DiagnosticOverflowReason {
    DocumentItemLimit,
    WorkspaceItemLimit,
    SerializedByteLimit,
    InlineDetailLimit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedDiagnosticItem {
    pub canonical_id: String,
    pub document: String,
    pub payload_bytes: usize,
    pub inline_detail_omitted: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum OmittedDiagnosticReason {
    ProfileFiltered,
    DocumentItemLimit,
    WorkspaceItemLimit,
    SerializedByteLimit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OmittedDiagnosticItem {
    pub canonical_id: String,
    pub reason: OmittedDiagnosticReason,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticBudgetResult {
    pub schema_version: &'static str,
    pub snapshot_profile_budget_identity: String,
    pub complete_evidence_identity: String,
    pub continuation_or_inspect_route: String,
    pub selection_basis_version: &'static str,
    pub total_canonical_items: usize,
    pub eligible_items: usize,
    pub selected: Vec<SelectedDiagnosticItem>,
    pub omitted: Vec<OmittedDiagnosticItem>,
    pub selected_bytes: usize,
    pub complete_bytes: usize,
    pub overflowed: bool,
    pub overflow_reasons: BTreeSet<DiagnosticOverflowReason>,
}

impl DiagnosticBudgetResult {
    pub fn selected_ids(&self) -> impl Iterator<Item = &str> {
        self.selected.iter().map(|item| item.canonical_id.as_str())
    }

    pub fn omitted_ids(&self) -> impl Iterator<Item = &str> {
        self.omitted.iter().map(|item| item.canonical_id.as_str())
    }
}

/// Per-item outcome of the pure budget rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BudgetDecision {
    /// The item is omitted and `overflow` is recorded.
    Omit {
        reason: OmittedDiagnosticReason,
        overflow: DiagnosticOverflowReason,
    },
    /// The item is selected. `byte_overflow` is set for the lone first item
    /// that alone exceeds the byte budget.
    Select {
        byte_overflow: bool,
        inline_detail_omitted: bool,
    },
}

/// Running totals of the selection walk. Holds only scalars so the budget
/// rule is a pure, formally checkable function (see `kani_proofs`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct BudgetCursor {
    pub(crate) selected_len: usize,
    pub(crate) selected_bytes: usize,
}

impl BudgetCursor {
    /// Decide one eligible item given how many items of its document are
    /// already selected.
    pub(crate) fn decide(
        &self,
        budget: &DiagnosticBudget,
        document_count: usize,
        payload_bytes: usize,
        inline_detail_bytes: usize,
    ) -> BudgetDecision {
        if document_count >= budget.max_items_per_document {
            return BudgetDecision::Omit {
                reason: OmittedDiagnosticReason::DocumentItemLimit,
                overflow: DiagnosticOverflowReason::DocumentItemLimit,
            };
        }
        if self.selected_len >= budget.max_items_per_workspace_response {
            return BudgetDecision::Omit {
                reason: OmittedDiagnosticReason::WorkspaceItemLimit,
                overflow: DiagnosticOverflowReason::WorkspaceItemLimit,
            };
        }
        // Overflow of the machine sum is above every admitted byte limit,
        // including usize::MAX. Saturation would hide that refusal boundary.
        let byte_overflow = self
            .selected_bytes
            .checked_add(payload_bytes)
            .is_none_or(|total| total > budget.max_serialized_bytes);
        if byte_overflow && self.selected_len != 0 {
            return BudgetDecision::Omit {
                reason: OmittedDiagnosticReason::SerializedByteLimit,
                overflow: DiagnosticOverflowReason::SerializedByteLimit,
            };
        }
        BudgetDecision::Select {
            byte_overflow,
            inline_detail_omitted: inline_detail_bytes > budget.max_inline_detail_bytes,
        }
    }

    pub(crate) fn commit(&mut self, payload_bytes: usize) {
        self.selected_len = self.selected_len.saturating_add(1);
        self.selected_bytes = self.selected_bytes.saturating_add(payload_bytes);
    }
}

fn snapshot_budget_identity(snapshot_profile_identity: &str, budget: &DiagnosticBudget) -> String {
    format!(
        "{DIAGNOSTIC_BUDGET_SCHEMA_VERSION}:{snapshot_profile_identity}:{}",
        budget.identity_fragment()
    )
}

pub fn evaluate_diagnostic_budget(
    items: impl IntoIterator<Item = DiagnosticBudgetItem>,
    budget: &DiagnosticBudget,
    snapshot_profile_identity: &str,
    complete_evidence_identity: &str,
) -> Result<DiagnosticBudgetResult, DiagnosticBudgetError> {
    budget.validate()?;

    let mut items = items.into_iter().collect::<Vec<_>>();
    items.sort_by(|left, right| {
        left.selection_key
            .cmp(&right.selection_key)
            .then_with(|| left.canonical_id.cmp(&right.canonical_id))
            .then_with(|| left.document.cmp(&right.document))
    });

    let total_canonical_items = items.len();
    let eligible_items = items
        .iter()
        .filter(|item| item.eligibility == DiagnosticBudgetEligibility::Actionable)
        .count();
    let complete_bytes = items
        .iter()
        .filter(|item| item.eligibility == DiagnosticBudgetEligibility::Actionable)
        .map(|item| item.payload_bytes)
        .fold(0usize, usize::saturating_add);
    let mut selected = Vec::new();
    let mut omitted = Vec::new();
    let mut overflow_reasons = BTreeSet::new();
    let mut selected_per_document = std::collections::BTreeMap::<String, usize>::new();
    let mut cursor = BudgetCursor::default();

    for item in items {
        if item.eligibility == DiagnosticBudgetEligibility::ProfileFiltered {
            omitted.push(OmittedDiagnosticItem {
                canonical_id: item.canonical_id,
                reason: OmittedDiagnosticReason::ProfileFiltered,
            });
            continue;
        }

        let document_count = selected_per_document
            .get(&item.document)
            .copied()
            .unwrap_or(0);
        let decision = cursor.decide(
            budget,
            document_count,
            item.payload_bytes,
            item.inline_detail_bytes,
        );
        match decision {
            BudgetDecision::Omit { reason, overflow } => {
                overflow_reasons.insert(overflow);
                omitted.push(OmittedDiagnosticItem {
                    canonical_id: item.canonical_id,
                    reason,
                });
                continue;
            }
            BudgetDecision::Select {
                byte_overflow,
                inline_detail_omitted,
            } => {
                if byte_overflow {
                    overflow_reasons.insert(DiagnosticOverflowReason::SerializedByteLimit);
                }
                if inline_detail_omitted {
                    overflow_reasons.insert(DiagnosticOverflowReason::InlineDetailLimit);
                }
                cursor.commit(item.payload_bytes);
                *selected_per_document
                    .entry(item.document.clone())
                    .or_insert(0) += 1;
                selected.push(SelectedDiagnosticItem {
                    canonical_id: item.canonical_id,
                    document: item.document,
                    payload_bytes: item.payload_bytes,
                    inline_detail_omitted,
                });
            }
        }
    }

    let budget_identity = snapshot_budget_identity(snapshot_profile_identity, budget);
    let overflowed = !overflow_reasons.is_empty()
        || omitted
            .iter()
            .any(|item| item.reason != OmittedDiagnosticReason::ProfileFiltered);
    Ok(DiagnosticBudgetResult {
        schema_version: DIAGNOSTIC_BUDGET_SCHEMA_VERSION,
        snapshot_profile_budget_identity: budget_identity,
        complete_evidence_identity: complete_evidence_identity.to_string(),
        continuation_or_inspect_route: "ripr/listActionableItems".to_string(),
        selection_basis_version: DIAGNOSTIC_BUDGET_SELECTION_VERSION,
        total_canonical_items,
        eligible_items,
        selected,
        omitted,
        selected_bytes: cursor.selected_bytes,
        complete_bytes,
        overflowed,
        overflow_reasons,
    })
}

/// Outcome of computing the one delivery selection for a snapshot. The full
/// [`DiagnosticBudgetResult`] is retained so the omission evidence the budget
/// already computes is disclosed rather than dropped (#1969).
#[derive(Clone, Debug)]
pub(crate) enum DiagnosticDeliveryOutcome {
    Applied {
        result: Box<DiagnosticBudgetResult>,
        /// Canonical identity to publishing document, recovered from the
        /// budget items so per-document omitted counts can be disclosed
        /// without changing the shared budget result shape.
        document_by_canonical_id: BTreeMap<String, String>,
        /// Publishing document to ordered canonical identities, in the same
        /// order the budget builder walked the documents, so the delivery
        /// filter does not re-serialize every diagnostic.
        ids_by_document: BTreeMap<String, Vec<String>>,
        /// Publishing document to the selected canonical identities it
        /// serves. This is the exact per-document membership every transport
        /// must agree on (#1973).
        selected_ids_by_document: BTreeMap<String, Vec<String>>,
    },
    /// The budget could not be built or evaluated. Delivery falls back to
    /// unfiltered serving; the reason class names the failure family and the
    /// detail carries the human-readable cause. Consumers match on the class,
    /// never on the detail string.
    Unavailable {
        reason: DiagnosticDeliveryUnavailableReason,
        detail: String,
    },
}

/// The failure family of an unavailable delivery selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DiagnosticDeliveryUnavailableReason {
    /// Serializing diagnostics into budget items failed.
    ItemSerialization,
    /// The budget evaluation itself rejected its inputs.
    Evaluation,
}

impl DiagnosticDeliveryUnavailableReason {
    pub(crate) fn as_status_reason(self) -> &'static str {
        match self {
            Self::ItemSerialization => "serialization_failure",
            Self::Evaluation => "evaluation_failure",
        }
    }
}

/// The one immutable diagnostic delivery selection shared by push publication
/// and both pull handlers (#1973).
///
/// This is computed once per snapshot (at refresh-transaction prepare time,
/// before any publication) and stored on the committed snapshot. Neither
/// transport may rerun ranking or re-evaluate the budget with a different
/// result: push and pull for the same snapshot, profile, and budget read this
/// stored outcome and therefore agree on selected items, per-document
/// membership, omitted identities and reasons, overflow state, and the
/// retrieval route.
#[derive(Clone, Debug)]
pub(crate) struct DiagnosticDeliverySelection {
    pub(crate) budget: DiagnosticBudget,
    pub(crate) outcome: DiagnosticDeliveryOutcome,
}

/// Delivery-only omission for one document. Counts exclude profile-filtered
/// evidence; those items were never eligible for this diagnostic profile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DocumentDeliveryOmission {
    pub(crate) scope: &'static str,
    pub(crate) selected_count: usize,
    pub(crate) omitted_count: usize,
    pub(crate) total_count: usize,
    pub(crate) count_budget: usize,
    pub(crate) byte_budget: usize,
    pub(crate) snapshot_profile_budget_identity: String,
    pub(crate) complete_evidence_identity: String,
    pub(crate) retrieval_route: String,
}

impl DiagnosticDeliverySelection {
    /// Project the evaluator's exact omission membership, without inferring
    /// missing items from the size of a rendered or published diagnostic list.
    pub(crate) fn document_omissions(&self) -> BTreeMap<String, DocumentDeliveryOmission> {
        let DiagnosticDeliveryOutcome::Applied {
            result,
            document_by_canonical_id,
            ..
        } = &self.outcome
        else {
            return BTreeMap::new();
        };
        let mut by_document = BTreeMap::new();
        for item in &result.omitted {
            if item.reason == OmittedDiagnosticReason::ProfileFiltered {
                continue;
            }
            let Some(document) = document_by_canonical_id.get(&item.canonical_id) else {
                continue;
            };
            let entry =
                by_document
                    .entry(document.clone())
                    .or_insert_with(|| DocumentDeliveryOmission {
                        scope: "document",
                        selected_count: 0,
                        omitted_count: 0,
                        total_count: 0,
                        count_budget: self.budget.max_items_per_document,
                        byte_budget: self.budget.max_serialized_bytes,
                        snapshot_profile_budget_identity: result
                            .snapshot_profile_budget_identity
                            .clone(),
                        complete_evidence_identity: result.complete_evidence_identity.clone(),
                        retrieval_route: result.continuation_or_inspect_route.clone(),
                    });
            entry.omitted_count += 1;
            if item.reason != OmittedDiagnosticReason::DocumentItemLimit {
                entry.scope = "workspace";
                entry.count_budget = self.budget.max_items_per_workspace_response;
            }
        }
        for item in &result.selected {
            if let Some(entry) = by_document.get_mut(&item.document) {
                entry.selected_count += 1;
            }
        }
        for entry in by_document.values_mut() {
            entry.total_count = entry.selected_count + entry.omitted_count;
        }
        by_document
    }

    /// [`Self::evaluate_for_findings`] with a given budget and no order.
    #[cfg(test)]
    pub(crate) fn evaluate(
        diagnostics_by_uri: &BTreeMap<
            tower_lsp_server::ls_types::Uri,
            Vec<tower_lsp_server::ls_types::Diagnostic>,
        >,
        budget: &DiagnosticBudget,
        snapshot_profile_identity: &str,
        complete_evidence_identity: &str,
    ) -> Self {
        let outcome = Self::evaluate_outcome(
            build_budget_items_from_diagnostics(diagnostics_by_uri),
            budget,
            snapshot_profile_identity,
            complete_evidence_identity,
        );
        Self {
            budget: budget.clone(),
            outcome,
        }
    }

    /// Compute the delivery selection for one snapshot's complete diagnostics.
    ///
    /// `snapshot_profile_identity` binds the selection to the snapshot input
    /// and diagnostic profile; `complete_evidence_identity` binds it to the
    /// complete (unfiltered) evidence so a budget/profile/input change
    /// produces a new selection identity without renumbering canonical
    /// evidence. Computation failure is recorded as
    /// [`DiagnosticDeliveryOutcome::Unavailable`] rather than propagated:
    /// delivery then falls back to unfiltered serving with a disclosed
    /// partial state.
    ///
    /// `findings` gives the order in which the diagnostics are selected, the
    /// one `ripr check` renders. The findings of the change enlarge the byte
    /// limit by their own size, up to [`MAX_CHANGE_CAUSED_EXTRA_BYTES`].
    pub(crate) fn evaluate_for_findings(
        diagnostics_by_uri: &BTreeMap<
            tower_lsp_server::ls_types::Uri,
            Vec<tower_lsp_server::ls_types::Diagnostic>,
        >,
        findings: &[crate::domain::Finding],
        snapshot_profile_identity: &str,
        complete_evidence_identity: &str,
    ) -> Self {
        let items = build_ranked_budget_items(diagnostics_by_uri, &finding_ranks(findings));
        let change_caused_bytes = items
            .iter()
            .flatten()
            .filter(|item| {
                item.eligibility == DiagnosticBudgetEligibility::Actionable
                    && item.selection_key.causal_rank == CHANGE_CAUSED_CAUSAL_RANK
            })
            .map(|item| item.payload_bytes)
            .fold(0usize, usize::saturating_add);
        let budget = DiagnosticBudget {
            max_serialized_bytes: DEFAULT_MAX_SERIALIZED_BYTES
                + change_caused_bytes.min(MAX_CHANGE_CAUSED_EXTRA_BYTES),
            ..DiagnosticBudget::default()
        };
        let mut outcome = Self::evaluate_outcome(
            items,
            &budget,
            snapshot_profile_identity,
            complete_evidence_identity,
        );
        // The result id of every document carries this identity. It names the
        // rule, not the bytes of this snapshot: else one changed message would
        // send every other document again. A document whose selection changes
        // gets a new id from its own content.
        if let DiagnosticDeliveryOutcome::Applied { result, .. } = &mut outcome {
            let rule = DiagnosticBudget {
                max_serialized_bytes: DEFAULT_MAX_SERIALIZED_BYTES + MAX_CHANGE_CAUSED_EXTRA_BYTES,
                ..DiagnosticBudget::default()
            };
            result.snapshot_profile_budget_identity =
                snapshot_budget_identity(snapshot_profile_identity, &rule);
        }
        Self { budget, outcome }
    }

    fn evaluate_outcome(
        items: Result<Vec<DiagnosticBudgetItem>, serde_json::Error>,
        budget: &DiagnosticBudget,
        snapshot_profile_identity: &str,
        complete_evidence_identity: &str,
    ) -> DiagnosticDeliveryOutcome {
        let items = match items {
            Ok(items) => items,
            Err(error) => {
                return DiagnosticDeliveryOutcome::Unavailable {
                    reason: DiagnosticDeliveryUnavailableReason::ItemSerialization,
                    detail: format!("budget item serialization failed: {error}"),
                };
            }
        };
        let document_by_canonical_id = items
            .iter()
            .map(|item| (item.canonical_id.clone(), item.document.clone()))
            .collect();
        let mut ids_by_document: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for item in &items {
            ids_by_document
                .entry(item.document.clone())
                .or_default()
                .push(item.canonical_id.clone());
        }
        match evaluate_diagnostic_budget(
            items,
            budget,
            snapshot_profile_identity,
            complete_evidence_identity,
        ) {
            Ok(result) => {
                let mut selected_ids_by_document: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for item in &result.selected {
                    selected_ids_by_document
                        .entry(item.document.clone())
                        .or_default()
                        .push(item.canonical_id.clone());
                }
                DiagnosticDeliveryOutcome::Applied {
                    result: Box::new(result),
                    document_by_canonical_id,
                    ids_by_document,
                    selected_ids_by_document,
                }
            }
            Err(error) => DiagnosticDeliveryOutcome::Unavailable {
                reason: DiagnosticDeliveryUnavailableReason::Evaluation,
                detail: format!("budget evaluation failed: {error}"),
            },
        }
    }

    /// The diagnostics one document serves under this selection. This is the
    /// single membership authority for both transports: an unavailable budget
    /// serves the document unfiltered (named by the fallback disclosure); a
    /// computed selection is applied strictly, so zero selected means zero
    /// served. Membership is checked against the stored per-document
    /// selected set, not a re-evaluated budget.
    pub(crate) fn diagnostics_for_document(
        &self,
        document: &str,
        diagnostics: &[tower_lsp_server::ls_types::Diagnostic],
    ) -> Vec<tower_lsp_server::ls_types::Diagnostic> {
        let DiagnosticDeliveryOutcome::Applied {
            ids_by_document,
            selected_ids_by_document,
            ..
        } = &self.outcome
        else {
            return diagnostics.to_vec();
        };
        // Budget-exempt disclosures (#11296) are served as-is, after the
        // budgeted diagnostics, whatever the selection did.
        let (disclosures, diagnostics): (Vec<_>, Vec<_>) = diagnostics
            .iter()
            .cloned()
            .partition(is_budget_exempt_disclosure);
        let diagnostics = diagnostics.as_slice();
        let selected_for_document = selected_ids_by_document
            .get(document)
            .map(|ids| ids.iter().map(String::as_str).collect::<BTreeSet<_>>())
            .unwrap_or_default();
        // Ids were computed by the budget builder in this exact order; reuse
        // them instead of serializing every diagnostic again.
        let mut served: Vec<tower_lsp_server::ls_types::Diagnostic> = if let Some(ordered_ids) =
            ids_by_document.get(document)
            && ordered_ids.len() == diagnostics.len()
        {
            diagnostics
                .iter()
                .zip(ordered_ids.iter())
                .filter(|(_, id)| selected_for_document.contains(id.as_str()))
                .map(|(diagnostic, _)| diagnostic.clone())
                .collect()
        } else {
            diagnostics
                .iter()
                .filter(|diagnostic| {
                    let payload = serde_json::to_vec(diagnostic).unwrap_or_default();
                    let id = diagnostic_canonical_id(diagnostic, document, &payload);
                    selected_for_document.contains(id.as_str())
                })
                .cloned()
                .collect()
        };
        served.extend(disclosures);
        served
    }
}

/// The preview-withheld disclosure marker (#11296) is exempt from the
/// delivery budget: one bounded Hint per file that carries no finding
/// identity, repair data or actionability, so it must neither occupy a
/// budget slot nor be dropped by one. Identity is the governed code plus the
/// ripr source; a lookalike code or foreign source is budgeted normally.
fn is_budget_exempt_disclosure(diagnostic: &tower_lsp_server::ls_types::Diagnostic) -> bool {
    diagnostic.source.as_deref() == Some("ripr")
        && matches!(
            diagnostic.code.as_ref(),
            Some(tower_lsp_server::ls_types::NumberOrString::String(code))
                if code == super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE
        )
}

/// Position of every finding in the order `ripr check` renders, by finding id,
/// so a list cut by the budget keeps the findings `ripr check` puts first.
fn finding_ranks(findings: &[crate::domain::Finding]) -> BTreeMap<&str, u32> {
    crate::output::json::findings_priority::priority_order(findings)
        .into_iter()
        .zip(0u32..)
        .filter_map(|(index, rank)| {
            findings
                .get(index)
                .map(|finding| (finding.id.as_str(), rank))
        })
        .collect()
}

/// [`build_ranked_budget_items`] without a producer order.
pub fn build_budget_items_from_diagnostics(
    diagnostics_by_uri: &BTreeMap<
        tower_lsp_server::ls_types::Uri,
        Vec<tower_lsp_server::ls_types::Diagnostic>,
    >,
) -> Result<Vec<DiagnosticBudgetItem>, serde_json::Error> {
    build_ranked_budget_items(diagnostics_by_uri, &BTreeMap::new())
}

/// Build [`DiagnosticBudgetItem`]s from a snapshot's diagnostics.
///
/// This is the integration bridge between the LSP diagnostics (tower-lsp
/// `Diagnostic` values keyed by URI) and the budget evaluator. Each
/// diagnostic is measured for payload bytes (serialized JSON size). Its
/// selection key holds the causal rank and, for a finding, the position in
/// `finding_ranks`; the repair-route rank is not produced yet.
///
/// The `canonical_id` is extracted from the diagnostic's producer-owned
/// `data` field. The location/hash fallback is retained for legacy diagnostics
/// that predate the explicit identity fields, but it is deterministic and is
/// never used as an actionability signal.
fn build_ranked_budget_items(
    diagnostics_by_uri: &BTreeMap<
        tower_lsp_server::ls_types::Uri,
        Vec<tower_lsp_server::ls_types::Diagnostic>,
    >,
    finding_ranks: &BTreeMap<&str, u32>,
) -> Result<Vec<DiagnosticBudgetItem>, serde_json::Error> {
    let mut items = Vec::new();
    for (uri, diagnostics) in diagnostics_by_uri {
        let document = uri.as_str().to_string();
        for diagnostic in diagnostics {
            // The preview-withheld marker (#11296) is a bounded per-document
            // disclosure, never budget input: it neither consumes a slot nor
            // crowds out an eligible diagnostic.
            if is_budget_exempt_disclosure(diagnostic) {
                continue;
            }
            let payload = serde_json::to_vec(diagnostic)?;
            let payload_bytes = payload
                .len()
                .saturating_sub(session_evidence_identity_bytes(diagnostic)?);
            let canonical_id = diagnostic_canonical_id(diagnostic, &document, &payload);
            items.push(DiagnosticBudgetItem {
                canonical_id,
                document: document.clone(),
                payload_bytes,
                inline_detail_bytes: 0,
                eligibility: if diagnostic_is_actionable(diagnostic) {
                    DiagnosticBudgetEligibility::Actionable
                } else {
                    DiagnosticBudgetEligibility::ProfileFiltered
                },
                selection_key: DiagnosticSelectionKey {
                    repair_route_rank: 128,
                    causal_rank: diagnostic_causal_rank(diagnostic),
                    evidence_rank: diagnostic_evidence_rank(diagnostic, finding_ranks),
                },
            });
        }
    }
    Ok(items)
}

/// Causal rank of a finding the analyzed change produced.
const CHANGE_CAUSED_CAUSAL_RANK: u8 = 0;
/// Causal rank of everything else: repository seam inventory rows and gap
/// ledger rows, which exist whether or not the change touched them.
const INVENTORY_CAUSAL_RANK: u8 = 128;

/// Producer-owned causal rank for the delivery order.
///
/// A diff finding carries the `finding_id` of a probe on a changed line and
/// no `seam_id`. It is the answer to the question the user asked, so it is
/// selected before the repository-wide seam inventory. With one rank for
/// every diagnostic the order fell through to the canonical id, where a seam's
/// hex id sorts before `probe:`: on a repository with more seam rows than the
/// byte limit holds, a full refresh delivered inventory rows and omitted the
/// finding on the line just changed, while the interactive refresh of the
/// same workspace, which defers the inventory, delivered it.
fn diagnostic_causal_rank(diagnostic: &tower_lsp_server::ls_types::Diagnostic) -> u8 {
    let Some(data) = diagnostic.data.as_ref() else {
        return INVENTORY_CAUSAL_RANK;
    };
    let names = |key: &str| data.get(key).and_then(|value| value.as_str()).is_some();
    let from_gap_ledger =
        data.get("source").and_then(|value| value.as_str()) == Some("gap_decision_ledger");
    if names("finding_id") && !names("seam_id") && !from_gap_ledger {
        CHANGE_CAUSED_CAUSAL_RANK
    } else {
        INVENTORY_CAUSAL_RANK
    }
}

/// Evidence rank of a diagnostic: the best position in `finding_ranks` among
/// the findings it stands for. A row that groups several findings names one in
/// `finding_id` and all of them in `raw_findings`.
fn diagnostic_evidence_rank(
    diagnostic: &tower_lsp_server::ls_types::Diagnostic,
    finding_ranks: &BTreeMap<&str, u32>,
) -> u32 {
    let Some(data) = diagnostic.data.as_ref() else {
        return u32::MAX;
    };
    let grouped = data
        .get("raw_findings")
        .and_then(|value| value.as_array())
        .into_iter()
        .flatten();
    std::iter::once(data)
        .chain(grouped)
        .filter_map(|row| row.get("finding_id")?.as_str())
        .filter_map(|id| finding_ranks.get(id).copied())
        .min()
        .unwrap_or(u32::MAX)
}

/// Serialized bytes the session-scoped `data.evidence_identity` member adds
/// to one diagnostic.
///
/// That member names the refresh attempt that produced the snapshot
/// (`snapshot:<generation>`), so its width grows with the age of the server
/// session: `snapshot:9` becomes `snapshot:10` on the next refresh. It is not
/// evidence. Counting it would let the same workspace state deliver a
/// different diagnostic set from a long-lived session than from a fresh one,
/// because one extra byte per diagnostic moves the serialized-byte cutoff. The
/// budget therefore measures the payload without it.
///
/// The member is only ever inserted next to an existing `seam_id`, so removing
/// it removes exactly one separating comma as well.
fn session_evidence_identity_bytes(
    diagnostic: &tower_lsp_server::ls_types::Diagnostic,
) -> Result<usize, serde_json::Error> {
    const KEY: &str = "evidence_identity";
    let Some(data) = diagnostic.data.as_ref().and_then(|data| data.as_object()) else {
        return Ok(0);
    };
    let Some(identity) = data.get(KEY) else {
        return Ok(0);
    };
    let key_bytes = serde_json::to_vec(KEY)?.len();
    let value_bytes = serde_json::to_vec(identity)?.len();
    let separator_bytes = usize::from(data.len() > 1);
    // key, colon, value, and the comma that separated it from a sibling.
    Ok(key_bytes + 1 + value_bytes + separator_bytes)
}

pub(crate) fn diagnostic_canonical_id(
    diagnostic: &tower_lsp_server::ls_types::Diagnostic,
    document: &str,
    payload: &[u8],
) -> String {
    if let Some(data) = &diagnostic.data
        && let Some(obj) = data.as_object()
    {
        // The listed id must resolve through the continuation routes
        // (#6848): `ripr.collectContext` matches `finding_id` against the
        // snapshot's producer finding ids and `seam_id` against classified
        // seams, so those producer identities lead and one finding carries
        // one id across check/explain/LSP (#5996). The projection-local
        // `diagnostic_id` (`finding:<hash>` for findings without a canonical
        // gap) is not a collectContext namespace and stays a legacy fallback
        // only. Gap-ledger diagnostics keep their ledger-canonical identity
        // via `diagnostic_id`; the ledger route matches both gap and
        // canonical gap ids. Producer-less disclosures (the diff-scope
        // guard) carry no producer identity and keep the deterministic
        // `location:` fallback; their content has no collectContext
        // continuation (the workspace-status limitation surface names it).
        for key in [
            "finding_id",
            "seam_id",
            "diagnostic_id",
            "canonical_gap_id",
            "gap_id",
        ] {
            if let Some(id) = obj
                .get(key)
                .and_then(|value| value.as_str())
                .filter(|value| !value.trim().is_empty())
            {
                return id.to_string();
            }
        }
    }
    let line = diagnostic.range.start.line;
    let character = diagnostic.range.start.character;
    let payload_hash = Sha256::digest(payload);
    format!("location:{document}:{line}:{character}:{payload_hash:x}")
}

fn diagnostic_is_actionable(diagnostic: &tower_lsp_server::ls_types::Diagnostic) -> bool {
    let Some(data) = diagnostic.data.as_ref() else {
        return false;
    };

    // Gap diagnostics are emitted only after the producer has validated the
    // LSP projection route. The budget still needs the producer's semantic
    // actionability predicate, rather than treating identity as eligibility.
    if data.get("source").and_then(|value| value.as_str()) == Some("gap_decision_ledger") {
        return data
            .get("gap_state")
            .and_then(|value| value.as_str())
            .is_some_and(crate::domain::EvidenceState::is_actionable_word)
            && data.get("repairability").and_then(|value| value.as_str()) == Some("repairable");
    }

    // Classified seams publish their producer-owned headline decision. These
    // signals are already settled before this delivery projection runs.
    if let Some(eligible) = data
        .get("headline_eligible")
        .and_then(|value| value.as_bool())
    {
        return eligible;
    }
    // Producer authority for ordinary findings (#6847): `delivery_eligible`
    // is stamped after profile admission and is the delivery decision. A
    // preview finding's `preview_actionability.repair_packet_ready` is the
    // shared packet validator's verdict on the repair-packet surface (code
    // actions), not a delivery authority — consulting it first let an
    // incomplete packet shadow the stamp and withhold every
    // TypeScript/JavaScript/Perl preview diagnostic in both profiles while
    // the producer had already admitted them. It remains only as the
    // fail-closed fallback for preview-family payloads that reach this
    // projection without the producer stamp.
    data.get("delivery_eligible")
        .and_then(|value| value.as_bool())
        .or_else(|| {
            data.get("preview_actionability")
                .and_then(|value| value.get("repair_packet_ready"))
                .and_then(|value| value.as_bool())
        })
        .unwrap_or(false)
}

#[cfg(kani)]
mod kani_proofs;

#[cfg(test)]
mod budget_composition_tests;

#[cfg(test)]
mod tests;
