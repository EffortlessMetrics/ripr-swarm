//! Deterministic passive diagnostic delivery budgeting.
//!
//! This module is a presentation projection over already-canonical evidence.
//! It does not discover, merge, rank, or otherwise reinterpret findings. The
//! producer supplies eligibility and evidence-owned ordering ranks; this module
//! only applies finite delivery limits and records every omitted identity.
//!
//! Two independent bounds compose here. The selection count decides which
//! eligible diagnostics to show. The serialized-byte bound is a transport
//! guarantee: an item that would push the payload past it is omitted (a lone
//! oversized item included), and the complete per-document emitted list is
//! re-bounded after disclosures are appended, so no exempt or omission item
//! can make the transport output unbounded.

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
    /// The item is selected. An item whose payload alone would exceed the
    /// serialized-byte budget is never selected: transport stays inside the
    /// byte bound even for a single oversized diagnostic.
    Select { inline_detail_omitted: bool },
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
        if byte_overflow {
            // A lone oversized item is omitted too. The serialized-byte limit
            // is a transport bound, not a "first item always goes through"
            // selection hint: a single 5 MiB diagnostic would otherwise
            // escape it. The omission disclosure names it and the full
            // payload stays retrievable through the inspect route.
            return BudgetDecision::Omit {
                reason: OmittedDiagnosticReason::SerializedByteLimit,
                overflow: DiagnosticOverflowReason::SerializedByteLimit,
            };
        }
        BudgetDecision::Select {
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
                inline_detail_omitted,
            } => {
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
    /// The budget could not be built or evaluated. Delivery serves a
    /// bounded subset (per-document item cap plus one in-band unavailable
    /// diagnostic); the reason class names the failure family and the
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
    /// Empty for the unavailable case by design: that outcome carries no
    /// per-document membership, and its disclosure is embedded in-band by
    /// `diagnostics_for_document` so push and pull cannot diverge.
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
    /// serves at most the per-document item cap in input order plus one
    /// in-band unavailable diagnostic (budget-exempt disclosures are served
    /// as in the applied case); a computed selection is applied strictly, so
    /// zero selected means zero served. Membership is checked against the
    /// stored per-document selected set, not a re-evaluated budget.
    ///
    /// The method also owns the whole served set, not only the regular
    /// membership: it appends the document's in-band omission disclosure
    /// (when the budget omitted anything here) and then applies the
    /// serialized-byte transport bound to the complete list, disclosures
    /// included. Push, pull and rollback therefore cannot diverge, double-add
    /// the disclosure, or escape the byte budget through an exempt or
    /// omission item.
    pub(crate) fn diagnostics_for_document(
        &self,
        document: &str,
        diagnostics: &[tower_lsp_server::ls_types::Diagnostic],
    ) -> Vec<tower_lsp_server::ls_types::Diagnostic> {
        let omission = self.document_omissions().remove(document);
        let base = self.unbounded_served_for_document(document, diagnostics);
        if !matches!(self.outcome, DiagnosticDeliveryOutcome::Applied { .. }) {
            // The unavailable fallback already carries a bounded subset and
            // its own disclosure; the byte bound is the final backstop.
            return bound_serialized_diagnostics(base, self.budget.max_serialized_bytes);
        }
        let total_eligible = omission.as_ref().map_or_else(
            || {
                base.iter()
                    .filter(|diagnostic| !is_bounded_delivery_disclosure(diagnostic))
                    .count()
            },
            |omission| omission.total_count,
        );
        // Counts are reconciled against the *served* payload: the byte bound
        // re-measures exact wire bytes (the selection measure intentionally
        // ignores the session-width identity member), so it can drop regular
        // items the budget had selected. The disclosure must name what was
        // actually served, never the pre-clamp selection.
        let mut counts = omission.as_ref().map(|omission| omission.selected_count);
        let mut bounded = Vec::new();
        for _ in 0..4 {
            let mut served = base.clone();
            if let Some(selected) = counts {
                let disclosure = self.omission_with_counts(
                    omission.as_ref(),
                    selected,
                    total_eligible.saturating_sub(selected),
                    total_eligible,
                );
                served.push(super::diagnostics::delivery_omission_diagnostic(
                    &disclosure,
                ));
            }
            bounded = bound_serialized_diagnostics(served, self.budget.max_serialized_bytes);
            let served_regular = bounded
                .iter()
                .filter(|diagnostic| !is_bounded_delivery_disclosure(diagnostic))
                .count();
            let has_disclosure = bounded.last().is_some_and(is_omission_disclosure);
            if served_regular == total_eligible {
                // Everything eligible is served; a stale budget disclosure
                // for this document would contradict the payload.
                if has_disclosure {
                    bounded.retain(|diagnostic| !is_omission_disclosure(diagnostic));
                }
                break;
            }
            if counts == Some(served_regular) && has_disclosure {
                break;
            }
            counts = Some(served_regular);
        }
        bounded
    }

    fn omission_with_counts(
        &self,
        omission: Option<&DocumentDeliveryOmission>,
        selected: usize,
        omitted: usize,
        total: usize,
    ) -> DocumentDeliveryOmission {
        if let Some(omission) = omission {
            let mut rebuilt = omission.clone();
            rebuilt.selected_count = selected;
            rebuilt.omitted_count = omitted;
            rebuilt.total_count = total;
            return rebuilt;
        }
        let (budget_identity, evidence_identity) = match &self.outcome {
            DiagnosticDeliveryOutcome::Applied { result, .. } => (
                result.snapshot_profile_budget_identity.clone(),
                result.complete_evidence_identity.clone(),
            ),
            DiagnosticDeliveryOutcome::Unavailable { .. } => {
                ("unavailable".to_string(), "unavailable".to_string())
            }
        };
        DocumentDeliveryOmission {
            scope: "document",
            selected_count: selected,
            omitted_count: omitted,
            total_count: total,
            count_budget: self.budget.max_items_per_document,
            byte_budget: self.budget.max_serialized_bytes,
            snapshot_profile_budget_identity: budget_identity,
            complete_evidence_identity: evidence_identity,
            retrieval_route: "ripr/listActionableItems".to_string(),
        }
    }

    /// Membership before the transport bound: the budgeted selection plus
    /// every budget-exempt disclosure, or the unavailable budget's bounded
    /// per-document subset plus its in-band disclosure.
    fn unbounded_served_for_document(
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
            let DiagnosticDeliveryOutcome::Unavailable { reason, detail } = &self.outcome else {
                return Vec::new();
            };
            let (disclosures, regular): (Vec<_>, Vec<_>) = diagnostics
                .iter()
                .cloned()
                .partition(is_budget_exempt_disclosure);
            if regular.is_empty() {
                return disclosures;
            }
            let cap = self.budget.max_items_per_document;
            let selected_count = cap.min(regular.len());
            let omitted_count = regular.len() - selected_count;
            let mut served: Vec<_> = regular.into_iter().take(selected_count).collect();
            served.push(diagnostic_budget_unavailable_diagnostic(
                *reason,
                detail,
                selected_count,
                omitted_count,
                selected_count + omitted_count,
                cap,
            ));
            served.extend(disclosures);
            return served;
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

/// One in-band disclosure for an unavailable budget. It reuses the governed
/// budget-omitted code so clients already recognize it as a delivery
/// limitation, never a source finding; it carries no finding identity or
/// actionability.
pub(crate) fn diagnostic_budget_unavailable_diagnostic(
    reason: DiagnosticDeliveryUnavailableReason,
    detail: &str,
    selected_count: usize,
    omitted_count: usize,
    total_count: usize,
    count_budget: usize,
) -> tower_lsp_server::ls_types::Diagnostic {
    tower_lsp_server::ls_types::Diagnostic {
        severity: Some(tower_lsp_server::ls_types::DiagnosticSeverity::INFORMATION),
        code: Some(tower_lsp_server::ls_types::NumberOrString::String(
            super::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE.to_string(),
        )),
        source: Some("ripr".to_string()),
        message: format!(
            "Displayed diagnostics are a bounded subset: the diagnostic delivery budget is unavailable ({detail}); {omitted_count} of {total_count} current diagnostics were omitted. Retrieve current details through ripr/listActionableItems. This document result is incomplete."
        ),
        data: Some(serde_json::json!({
            "kind": "delivery_limitation",
            "delivery_unavailable": true,
            "diagnostic_id": format!("ripr-delivery-unavailable:{}", reason.as_status_reason()),
            "reason": reason.as_status_reason(),
            "selected_count": selected_count,
            "omitted_count": omitted_count,
            "total_count": total_count,
            "count_budget": count_budget,
            "retrieval_route": "ripr/listActionableItems",
        })),
        ..Default::default()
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

/// Codes of RIPR's own bounded delivery disclosures: the preview-withheld
/// marker, the budget omission/unavailable disclosure, and the
/// language-not-analyzed / empty-scope marker. This crate generates each from
/// counts and fixed text (never producer payload), so they stay small — but
/// they are still diagnostics on the wire and count against the serialized
/// transport bound below.
fn is_bounded_delivery_disclosure(diagnostic: &tower_lsp_server::ls_types::Diagnostic) -> bool {
    diagnostic.source.as_deref() == Some("ripr")
        && matches!(
            diagnostic.code.as_ref(),
            Some(tower_lsp_server::ls_types::NumberOrString::String(code))
                if code == super::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE
                    || code == super::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE
                    || code == super::diagnostic_catalog::DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE
        )
}

/// The in-band budget omission/unavailable disclosure, which the selection
/// itself appends (not a producer diagnostic).
fn is_omission_disclosure(diagnostic: &tower_lsp_server::ls_types::Diagnostic) -> bool {
    diagnostic.source.as_deref() == Some("ripr")
        && matches!(
            diagnostic.code.as_ref(),
            Some(tower_lsp_server::ls_types::NumberOrString::String(code))
                if code == super::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE
        )
}

pub(crate) fn serialized_diagnostic_bytes(
    diagnostic: &tower_lsp_server::ls_types::Diagnostic,
) -> usize {
    serde_json::to_vec(diagnostic).map_or(usize::MAX, |bytes| bytes.len())
}

/// Hard serialized-byte bound for one document's served diagnostics.
///
/// Selection keeps every selected diagnostic inside the byte budget and never
/// selects a lone oversized item. This is the transport half of the same
/// contract: the complete emitted list — selected items, budget-exempt
/// disclosures, the in-band omission/unavailable disclosure and any pull-only
/// marker — must fit the same serialized bound. Bounded disclosures are
/// reserved first (they carry the honesty of the result), the regular
/// diagnostics then fill the remainder in producer order, and an item that no
/// longer fits is dropped. It was already counted as omitted by the budget
/// disclosure, so the served list stays consistent with the counts it reports.
///
/// A byte budget too small to carry even one disclosure serves nothing; the
/// log channel still discloses the limitation.
pub(crate) fn bound_serialized_diagnostics(
    served: Vec<tower_lsp_server::ls_types::Diagnostic>,
    max_bytes: usize,
) -> Vec<tower_lsp_server::ls_types::Diagnostic> {
    let (regular, disclosures): (Vec<_>, Vec<_>) = served
        .into_iter()
        .partition(|diagnostic| !is_bounded_delivery_disclosure(diagnostic));
    let disclosure_bytes = disclosures
        .iter()
        .map(serialized_diagnostic_bytes)
        .fold(0usize, usize::saturating_add);
    if disclosure_bytes > max_bytes {
        return Vec::new();
    }
    let mut used = disclosure_bytes;
    let mut kept = Vec::with_capacity(regular.len());
    for diagnostic in regular {
        let bytes = serialized_diagnostic_bytes(&diagnostic);
        if used.saturating_add(bytes) > max_bytes {
            break;
        }
        used = used.saturating_add(bytes);
        kept.push(diagnostic);
    }
    kept.extend(disclosures);
    kept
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
