//! Typed base/head attribution for canonical static evidence.
//!
//! This module owns identity-safe comparison vocabulary and fixture-backed
//! comparison rules. It does not decide whether an attribution blocks a gate
//! or how any consumer renders it.

use super::OracleStrength;

/// How one canonical gap's evidence changed between the base and head
/// snapshots.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeltaAttribution {
    /// The gap is absent at base and present at head.
    IntroducedByChange,
    /// The same item's oracle strength dropped at head.
    WeakenedByChange,
    /// A gap that was resolved or already observed at base is actionable again
    /// at head.
    ReintroducedByChange,
    /// The gap is absent at head, became resolved or already observed, or its
    /// oracle strength rose.
    ResolvedByChange,
    /// The evidence is unchanged and the item is in a changed file. Whether
    /// the diff touches the item itself is not checked.
    ChangedSurfaceExisting,
    /// An existing gap next to the changed surface, not caused by the change.
    AdjacentPreexisting,
    /// An existing gap with unchanged evidence outside the changed files.
    BaselineExisting,
    /// The comparison could not establish a cause, for example because a
    /// snapshot is unavailable, the identity is ambiguous, or the gap state is
    /// unknown.
    ComparisonUnknown,
}

impl DeltaAttribution {
    /// The stable snake_case label used in output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IntroducedByChange => "introduced_by_change",
            Self::WeakenedByChange => "weakened_by_change",
            Self::ReintroducedByChange => "reintroduced_by_change",
            Self::ResolvedByChange => "resolved_by_change",
            Self::ChangedSurfaceExisting => "changed_surface_existing",
            Self::AdjacentPreexisting => "adjacent_preexisting",
            Self::BaselineExisting => "baseline_existing",
            Self::ComparisonUnknown => "comparison_unknown",
        }
    }
}

/// One reason behind a [`DeltaAttribution`]. A delta can carry several.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionBasis {
    /// Base and head name the same canonical owner.
    SameCanonicalOwner,
    /// Base and head name the same behavior identity.
    SameBehaviorIdentity,
    /// Base and head name the same discriminator.
    SameDiscriminator,
    /// Head's oracle strength ranks below base's.
    OracleStrengthDecreased,
    /// Head's oracle strength ranks above base's.
    OracleStrengthIncreased,
    /// The gap state differs between base and head.
    GapStateChanged,
    /// Gap state and oracle strength are unchanged, counting `resolved` and
    /// `already_observed` as the same state.
    UnchangedEvidence,
    /// The item is absent from a complete base snapshot.
    BaseItemAbsent,
    /// The item is absent from a complete head snapshot.
    HeadItemAbsent,
    /// The base snapshot is unavailable.
    BaseSnapshotUnavailable,
    /// The head snapshot is unavailable.
    HeadSnapshotUnavailable,
    /// Base and head identities do not match, neither side has the item, or
    /// a head item has no single base item to match.
    IdentityAmbiguous,
    /// The item was matched across a rename or move.
    RenameOrMoveMapped,
    /// The item is next to the changed surface rather than on it.
    AdjacentSurface,
    /// The item was assigned to the baseline because its evidence is
    /// unchanged and it is outside the changed files. No receipt is looked up.
    BaselineReceipt,
}

impl AttributionBasis {
    /// The stable snake_case label used in output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameCanonicalOwner => "same_canonical_owner",
            Self::SameBehaviorIdentity => "same_behavior_identity",
            Self::SameDiscriminator => "same_discriminator",
            Self::OracleStrengthDecreased => "oracle_strength_decreased",
            Self::OracleStrengthIncreased => "oracle_strength_increased",
            Self::GapStateChanged => "gap_state_changed",
            Self::UnchangedEvidence => "unchanged_evidence",
            Self::BaseItemAbsent => "base_item_absent",
            Self::HeadItemAbsent => "head_item_absent",
            Self::BaseSnapshotUnavailable => "base_snapshot_unavailable",
            Self::HeadSnapshotUnavailable => "head_snapshot_unavailable",
            Self::IdentityAmbiguous => "identity_ambiguous",
            Self::RenameOrMoveMapped => "rename_or_move_mapped",
            Self::AdjacentSurface => "adjacent_surface",
            Self::BaselineReceipt => "baseline_receipt",
        }
    }
}

/// Closed evidence-state vocabulary used by the causal comparison model.
///
/// Unknown is intentionally explicit: opaque or unsupported producer state
/// must remain non-causal rather than being coerced into an actionable state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapState {
    /// A gap a test could act on.
    Actionable,
    /// A test already observes the behavior.
    AlreadyObserved,
    /// The gap no longer applies.
    Resolved,
    /// The producer state was opaque, unsupported or unrecognized.
    Unknown,
}

impl GapState {
    /// The stable snake_case label used in output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Actionable => "actionable",
            Self::AlreadyObserved => "already_observed",
            Self::Resolved => "resolved",
            Self::Unknown => "unknown",
        }
    }
}

impl From<&str> for GapState {
    fn from(value: &str) -> Self {
        match value {
            "actionable" => Self::Actionable,
            "already_observed" => Self::AlreadyObserved,
            "resolved" => Self::Resolved,
            _ => Self::Unknown,
        }
    }
}

/// How much to trust a [`CanonicalDelta`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonConfidence {
    /// Decided by the fixture-backed comparison rules in this module.
    FixtureBacked,
    /// High confidence.
    High,
    /// Medium confidence.
    Medium,
    /// Low confidence.
    Low,
    /// No causal comparison could be made.
    Unknown,
}

impl ComparisonConfidence {
    /// The stable snake_case label used in output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FixtureBacked => "fixture_backed",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Unknown => "unknown",
        }
    }
}

/// The evidence for one canonical item on one side of the comparison.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CanonicalEvidenceState {
    /// The canonical owner of the changed behavior.
    pub canonical_owner: String,
    /// The behavior identity within that owner.
    pub behavior_identity: String,
    /// The discriminator identity for that behavior.
    pub discriminator_identity: String,
    /// The gap state on this side.
    pub gap_state: GapState,
    /// The oracle strength on this side.
    pub oracle_strength: OracleStrength,
}

impl CanonicalEvidenceState {
    /// Build a state. `gap_state` accepts a [`GapState`] or its label; an
    /// unrecognized label becomes [`GapState::Unknown`].
    pub fn new(
        canonical_owner: impl Into<String>,
        behavior_identity: impl Into<String>,
        discriminator_identity: impl Into<String>,
        gap_state: impl Into<GapState>,
        oracle_strength: OracleStrength,
    ) -> Self {
        Self {
            canonical_owner: canonical_owner.into(),
            behavior_identity: behavior_identity.into(),
            discriminator_identity: discriminator_identity.into(),
            gap_state: gap_state.into(),
            oracle_strength,
        }
    }

    fn same_identity(&self, other: &Self) -> bool {
        self.canonical_owner == other.canonical_owner
            && self.behavior_identity == other.behavior_identity
            && self.discriminator_identity == other.discriminator_identity
    }
}

/// The comparison result for one canonical gap.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CanonicalDelta {
    /// The canonical gap this delta describes.
    pub canonical_gap_id: String,
    /// How the change affected the gap.
    pub delta_attribution: DeltaAttribution,
    /// The base-side evidence, if the item was present.
    pub base_state: Option<CanonicalEvidenceState>,
    /// The head-side evidence, if the item was present.
    pub head_state: Option<CanonicalEvidenceState>,
    /// Why the attribution was chosen.
    pub attribution_basis: Vec<AttributionBasis>,
    /// How much to trust the attribution.
    pub comparison_confidence: ComparisonConfidence,
}

/// Counts of items seen and matched across the comparison.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ComparisonCoverage {
    /// Items in the base snapshot.
    pub base_items: usize,
    /// Items in the head snapshot.
    pub head_items: usize,
    /// Items matched between base and head.
    pub matched_items: usize,
    /// Items whose identity could not be matched unambiguously.
    pub ambiguous_items: usize,
    /// Items whose comparison stayed unknown. A producer may also add one for
    /// each unavailable snapshot.
    pub unknown_items: usize,
}

impl ComparisonCoverage {
    /// Whether the comparison has no ambiguous or unknown items.
    pub fn is_complete(&self) -> bool {
        self.ambiguous_items == 0 && self.unknown_items == 0
    }
}

/// Compare one fixture-backed canonical item without using line proximity.
///
/// `base_available` and `head_available` distinguish an absent item in a
/// complete snapshot from an unavailable snapshot. An unavailable base or
/// head is always `comparison_unknown`, even when the other side has a record.
/// A present unknown gap state also remains unknown: oracle rank or item
/// presence cannot establish a causal transition from unsupported evidence.
pub fn compare_fixture_delta(
    canonical_gap_id: impl Into<String>,
    base_available: bool,
    head_available: bool,
    base_state: Option<CanonicalEvidenceState>,
    head_state: Option<CanonicalEvidenceState>,
) -> CanonicalDelta {
    let canonical_gap_id = canonical_gap_id.into();
    if !base_available || !head_available {
        return CanonicalDelta {
            canonical_gap_id,
            delta_attribution: DeltaAttribution::ComparisonUnknown,
            base_state,
            head_state,
            attribution_basis: match (base_available, head_available) {
                (false, false) => vec![
                    AttributionBasis::BaseSnapshotUnavailable,
                    AttributionBasis::HeadSnapshotUnavailable,
                ],
                (false, true) => vec![AttributionBasis::BaseSnapshotUnavailable],
                (true, false) => vec![AttributionBasis::HeadSnapshotUnavailable],
                (true, true) => Vec::new(),
            },
            comparison_confidence: ComparisonConfidence::Unknown,
        };
    }

    let unknown_gap = base_state
        .as_ref()
        .is_some_and(|state| state.gap_state == GapState::Unknown)
        || head_state
            .as_ref()
            .is_some_and(|state| state.gap_state == GapState::Unknown);

    match (base_state.as_ref(), head_state.as_ref()) {
        (None, Some(_)) => CanonicalDelta {
            canonical_gap_id,
            delta_attribution: if unknown_gap {
                DeltaAttribution::ComparisonUnknown
            } else {
                DeltaAttribution::IntroducedByChange
            },
            base_state,
            head_state,
            attribution_basis: vec![AttributionBasis::BaseItemAbsent],
            comparison_confidence: if unknown_gap {
                ComparisonConfidence::Unknown
            } else {
                ComparisonConfidence::FixtureBacked
            },
        },
        (Some(_), None) => CanonicalDelta {
            canonical_gap_id,
            delta_attribution: if unknown_gap {
                DeltaAttribution::ComparisonUnknown
            } else {
                DeltaAttribution::ResolvedByChange
            },
            base_state,
            head_state,
            attribution_basis: vec![AttributionBasis::HeadItemAbsent],
            comparison_confidence: if unknown_gap {
                ComparisonConfidence::Unknown
            } else {
                ComparisonConfidence::FixtureBacked
            },
        },
        (Some(base), Some(head)) if !base.same_identity(head) => CanonicalDelta {
            canonical_gap_id,
            delta_attribution: DeltaAttribution::ComparisonUnknown,
            base_state,
            head_state,
            attribution_basis: vec![AttributionBasis::IdentityAmbiguous],
            comparison_confidence: ComparisonConfidence::Unknown,
        },
        (Some(base), Some(head)) => {
            let mut attribution_basis = vec![
                AttributionBasis::SameCanonicalOwner,
                AttributionBasis::SameBehaviorIdentity,
                AttributionBasis::SameDiscriminator,
            ];
            let (delta_attribution, comparison_confidence) = if unknown_gap {
                if base.gap_state != head.gap_state {
                    attribution_basis.push(AttributionBasis::GapStateChanged);
                }
                (
                    DeltaAttribution::ComparisonUnknown,
                    ComparisonConfidence::Unknown,
                )
            } else if is_reintroduced(base, head) {
                attribution_basis.push(AttributionBasis::GapStateChanged);
                (
                    DeltaAttribution::ReintroducedByChange,
                    ComparisonConfidence::FixtureBacked,
                )
            } else if is_resolved_state(head.gap_state) && !is_resolved_state(base.gap_state) {
                attribution_basis.push(AttributionBasis::GapStateChanged);
                (
                    DeltaAttribution::ResolvedByChange,
                    ComparisonConfidence::FixtureBacked,
                )
            } else if head.oracle_strength.rank() < base.oracle_strength.rank() {
                attribution_basis.push(AttributionBasis::OracleStrengthDecreased);
                (
                    DeltaAttribution::WeakenedByChange,
                    ComparisonConfidence::FixtureBacked,
                )
            } else if head.oracle_strength.rank() > base.oracle_strength.rank() {
                attribution_basis.push(AttributionBasis::OracleStrengthIncreased);
                (
                    DeltaAttribution::ResolvedByChange,
                    ComparisonConfidence::FixtureBacked,
                )
            } else if (base.gap_state == head.gap_state
                || (is_resolved_state(base.gap_state) && is_resolved_state(head.gap_state)))
                && base.oracle_strength == head.oracle_strength
            {
                attribution_basis.push(AttributionBasis::UnchangedEvidence);
                (
                    DeltaAttribution::ChangedSurfaceExisting,
                    ComparisonConfidence::FixtureBacked,
                )
            } else {
                attribution_basis.push(AttributionBasis::GapStateChanged);
                (
                    DeltaAttribution::ComparisonUnknown,
                    ComparisonConfidence::Low,
                )
            };
            CanonicalDelta {
                canonical_gap_id,
                delta_attribution,
                base_state,
                head_state,
                attribution_basis,
                comparison_confidence,
            }
        }
        (None, None) => CanonicalDelta {
            canonical_gap_id,
            delta_attribution: DeltaAttribution::ComparisonUnknown,
            base_state,
            head_state,
            attribution_basis: vec![AttributionBasis::IdentityAmbiguous],
            comparison_confidence: ComparisonConfidence::Unknown,
        },
    }
}

fn is_reintroduced(base: &CanonicalEvidenceState, head: &CanonicalEvidenceState) -> bool {
    is_resolved_state(base.gap_state) && head.gap_state == GapState::Actionable
}

fn is_resolved_state(gap_state: GapState) -> bool {
    matches!(gap_state, GapState::Resolved | GapState::AlreadyObserved)
}

#[cfg(kani)]
#[path = "causal_delta_kani.rs"]
mod kani_proofs;

#[cfg(test)]
mod tests;
