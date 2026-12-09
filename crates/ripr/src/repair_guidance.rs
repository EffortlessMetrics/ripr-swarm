//! Versioned producer-owned repair-guidance availability contract.
//!
//! This module answers two questions with closed, machine-stable states:
//! is a producer-owned discriminator available, and is a producer-owned
//! concrete assertion available? Renderers must project these typed facts
//! rather than substitute adjacent prose or a template string when the
//! producer did not derive one. (#2830)
//!
//! The module lives at the crate root rather than under `domain/` because
//! [`RepairGuidance::semantic_digest`] serializes through `serde_json`, and
//! `policy/architecture.txt` forbids `serde_json` inside the domain compartment (`crates/ripr-contract/src/domain/**`, `crates/ripr/src/domain/**`).
//! This matches the sibling `#2827` contract in [`crate::analysis_outcome`].
//!
//! This module is internal until #2657 and #2658 connect the packet
//! producers. It defines availability only: no state here produces missing
//! guidance, makes a route actionable, authorizes a source edit, or claims a
//! repair would succeed.

use crate::domain::{MissingDiscriminatorFact, StaticLimitKind};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

pub(crate) const REPAIR_GUIDANCE_SCHEMA_VERSION: &str = "0.1";
pub(crate) const REPAIR_GUIDANCE_CLAIM_BOUNDARY: &str = "Static repair-guidance availability only; no claim that a repair exists, is correct, is authorized, or would pass.";
pub(crate) const MAX_REPAIR_GUIDANCE_TEXT_CHARS: usize = 512;

/// Why a producer-owned guidance fact is not concrete. Every non-concrete
/// state names one of these; silence is not a representable state.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuidanceReason {
    /// The producer did not emit the fact at all. Adjacent prose in the same
    /// record is not a substitute.
    ProducerFactAbsent,
    /// The producer ran but derived no behavioral discriminator for the seam.
    NoBehavioralDiscriminatorDerived,
    /// An observer must exist before any assertion can read the behavior.
    ObserverNotStaticallyVisible,
    /// The route offers navigation to a fix site only.
    RouteIsInspectionOnly,
    /// The route offers a verification command only.
    RouteIsVerificationOnly,
    /// A named static limitation blocked derivation.
    StaticLimitationBlocksDerivation,
    /// The analysis inputs changed after this guidance was produced.
    SnapshotStale,
    /// The discriminating oracle belongs to another language and is not
    /// statically visible from this workspace.
    CrossLanguageOracleUnresolved,
}

impl GuidanceReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ProducerFactAbsent => "producer_fact_absent",
            Self::NoBehavioralDiscriminatorDerived => "no_behavioral_discriminator_derived",
            Self::ObserverNotStaticallyVisible => "observer_not_statically_visible",
            Self::RouteIsInspectionOnly => "route_is_inspection_only",
            Self::RouteIsVerificationOnly => "route_is_verification_only",
            Self::StaticLimitationBlocksDerivation => "static_limitation_blocks_derivation",
            Self::SnapshotStale => "snapshot_stale",
            Self::CrossLanguageOracleUnresolved => "cross_language_oracle_unresolved",
        }
    }
}

/// What a consumer can do about a non-concrete guidance state. This is a
/// bounded inspection or refresh route, never an authorization to edit source
/// or execute a verification command.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuidanceRecovery {
    /// Open the producer-owned fix site and read the current oracle.
    InspectFixSite,
    /// Run the explain route for the full static evidence.
    RunExplain,
    /// Make the behavior observable, then assert on the observation.
    AddObserverThenAssert,
    /// Re-run the analysis against current inputs.
    RefreshAnalysis,
    /// Review the external-language oracle rather than adding a local test.
    ReviewExternalOracle,
    /// No bounded recovery is available from static evidence.
    NoRecoveryAvailable,
}

impl GuidanceRecovery {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InspectFixSite => "inspect_fix_site",
            Self::RunExplain => "run_explain",
            Self::AddObserverThenAssert => "add_observer_then_assert",
            Self::RefreshAnalysis => "refresh_analysis",
            Self::ReviewExternalOracle => "review_external_oracle",
            Self::NoRecoveryAvailable => "no_recovery_available",
        }
    }
}

/// Producer-owned provenance for a concrete discriminator. Every variant names
/// a fact the analysis produced. There is deliberately no variant for adjacent
/// prose, renderer text, prompt text, comments, or neighboring tests: relabeling
/// those as a discriminator is unrepresentable rather than merely discouraged.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DiscriminatorBasis {
    /// A [`MissingDiscriminatorFact`] emitted by probe activation evidence.
    ActivationEvidenceFact,
    /// A `RequiredDiscriminator` emitted by seam classification.
    SeamRequiredDiscriminator,
}

/// Producer-owned provenance for a concrete assertion example.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AssertionBasis {
    /// Derived from the seam's required discriminator.
    SeamRequiredDiscriminator,
    /// Derived from an observed value fact.
    ObservedValueFact,
    /// Derived from a resolved flow-sink fact.
    ResolvedFlowSink,
    /// Drafted from the analyzer's static model of the current behavior at
    /// the pinned boundary input: paste-ready call arguments from the
    /// related tests' own rows, plus a bounded-integer folded expected
    /// value when that model is strong. Static draft only; ripr has not
    /// run or verified anything, and the developer confirms the expected
    /// value before relying on the test.
    DraftedStaticFold,
}

impl AssertionBasis {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::SeamRequiredDiscriminator => "seam_required_discriminator",
            Self::ObservedValueFact => "observed_value_fact",
            Self::ResolvedFlowSink => "resolved_flow_sink",
            Self::DraftedStaticFold => "drafted_static_fold",
        }
    }
}

/// The closed assertion-shape vocabulary. These replace the ad-hoc
/// `&'static str` shape tokens the packet renderer used, so that a shape can
/// only be named when a concrete example exists.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AssertionKind {
    ExactReturnValue,
    ExactErrorVariant,
    FieldEquality,
    SideEffectObserver,
    MatchResult,
    CallExpectation,
}

impl AssertionKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ExactReturnValue => "exact_return_value",
            Self::ExactErrorVariant => "exact_error_variant",
            Self::FieldEquality => "field_equality",
            Self::SideEffectObserver => "side_effect_observer",
            Self::MatchResult => "match_result",
            Self::CallExpectation => "call_expectation",
        }
    }
}

/// The kind of observer a test must establish before it can assert.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ObserverKind {
    SideEffectSink,
    CallSite,
    ExternalLanguageOracle,
}

impl ObserverKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::SideEffectSink => "side_effect_sink",
            Self::CallSite => "call_site",
            Self::ExternalLanguageOracle => "external_language_oracle",
        }
    }
}

/// Availability of a producer-owned discriminator for one changed behavior.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DiscriminatorAvailability {
    Present {
        text: String,
        basis: DiscriminatorBasis,
    },
    NotProduced {
        reason: GuidanceReason,
        recovery: GuidanceRecovery,
    },
    NotApplicable {
        reason: GuidanceReason,
    },
    StaticLimitation {
        kind: StaticLimitKind,
        reason: GuidanceReason,
    },
    Stale {
        reason: GuidanceReason,
        refresh: GuidanceRecovery,
    },
}

/// Availability of producer-owned concrete assertion guidance for one seam.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AssertionGuidance {
    Concrete {
        kind: AssertionKind,
        example: String,
        basis: AssertionBasis,
    },
    RequiresObserverSetup {
        observer_kind: ObserverKind,
        reason: GuidanceReason,
    },
    FixSiteOnly {
        reason: GuidanceReason,
    },
    VerificationOnly {
        reason: GuidanceReason,
    },
    Unresolved {
        reason: GuidanceReason,
        recovery: GuidanceRecovery,
    },
    Stale {
        reason: GuidanceReason,
        refresh: GuidanceRecovery,
    },
}

/// Wire state token for [`DiscriminatorAvailability`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DiscriminatorState {
    Present,
    NotProduced,
    NotApplicable,
    StaticLimitation,
    Stale,
}

impl DiscriminatorState {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::NotProduced => "not_produced",
            Self::NotApplicable => "not_applicable",
            Self::StaticLimitation => "static_limitation",
            Self::Stale => "stale",
        }
    }
}

/// Wire state token for [`AssertionGuidance`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AssertionState {
    Concrete,
    RequiresObserverSetup,
    FixSiteOnly,
    VerificationOnly,
    Unresolved,
    Stale,
}

impl AssertionState {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Concrete => "concrete",
            Self::RequiresObserverSetup => "requires_observer_setup",
            Self::FixSiteOnly => "fix_site_only",
            Self::VerificationOnly => "verification_only",
            Self::Unresolved => "unresolved",
            Self::Stale => "stale",
        }
    }
}

/// Producer facts a gap-ledger repair route can offer.
///
/// `assertion_shape` and `changed_behavior` are carried so that the adapter
/// visibly declines them: they are adjacent prose about the change, not a
/// producer-owned discriminator. See #2657.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GapRouteGuidanceFacts<'a> {
    pub(crate) missing_discriminator: Option<&'a str>,
    pub(crate) assertion_shape: Option<&'a str>,
    pub(crate) changed_behavior: Option<&'a str>,
    pub(crate) static_limit: Option<StaticLimitKind>,
    pub(crate) inspection_only: bool,
    pub(crate) stale: bool,
}

/// Producer facts a classified seam can offer for assertion guidance.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SeamAssertionFacts<'a> {
    /// The example the producer derived, if any. A non-empty renderer string
    /// without a producer basis is not concrete guidance.
    pub(crate) derived_example: Option<&'a str>,
    pub(crate) kind: AssertionKind,
    pub(crate) basis: Option<AssertionBasis>,
    pub(crate) observer_required: Option<ObserverKind>,
    pub(crate) verification_only: bool,
    pub(crate) fix_site_only: bool,
    pub(crate) stale: bool,
}

impl DiscriminatorAvailability {
    pub(crate) fn state(&self) -> DiscriminatorState {
        match self {
            Self::Present { .. } => DiscriminatorState::Present,
            Self::NotProduced { .. } => DiscriminatorState::NotProduced,
            Self::NotApplicable { .. } => DiscriminatorState::NotApplicable,
            Self::StaticLimitation { .. } => DiscriminatorState::StaticLimitation,
            Self::Stale { .. } => DiscriminatorState::Stale,
        }
    }

    pub(crate) fn reason(&self) -> Option<GuidanceReason> {
        match self {
            Self::Present { .. } => None,
            Self::NotProduced { reason, .. }
            | Self::NotApplicable { reason }
            | Self::StaticLimitation { reason, .. }
            | Self::Stale { reason, .. } => Some(*reason),
        }
    }

    pub(crate) fn recovery(&self) -> Option<GuidanceRecovery> {
        match self {
            Self::Present { .. } | Self::NotApplicable { .. } | Self::StaticLimitation { .. } => {
                None
            }
            Self::NotProduced { recovery, .. }
            | Self::Stale {
                refresh: recovery, ..
            } => Some(*recovery),
        }
    }

    pub(crate) fn legacy_text(&self) -> Option<&str> {
        match self {
            Self::Present { text, .. } => Some(text.as_str()),
            Self::NotProduced { .. }
            | Self::NotApplicable { .. }
            | Self::StaticLimitation { .. }
            | Self::Stale { .. } => None,
        }
    }

    /// Project the gap-ledger route facts.
    ///
    /// Precedence is fixed: staleness first (authority rule 3), then a named
    /// static limitation, then the producer fact. `assertion_shape` and
    /// `changed_behavior` never reach the result.
    pub(crate) fn from_gap_route(facts: GapRouteGuidanceFacts<'_>) -> Result<Self, String> {
        // Destructured rather than field-accessed so that declining the two
        // prose fields is an explicit, reviewable step instead of an omission
        // a later edit could quietly undo.
        let GapRouteGuidanceFacts {
            missing_discriminator,
            // Adjacent prose about the change, not a producer discriminator.
            // Authority rule 2 makes relabelling these unrepresentable (#2657).
            assertion_shape: _declined_assertion_shape,
            changed_behavior: _declined_changed_behavior,
            static_limit,
            inspection_only,
            stale,
        } = facts;

        if stale {
            return Ok(Self::Stale {
                reason: GuidanceReason::SnapshotStale,
                refresh: GuidanceRecovery::RefreshAnalysis,
            });
        }
        if let Some(kind) = static_limit {
            return Ok(Self::StaticLimitation {
                kind,
                reason: GuidanceReason::StaticLimitationBlocksDerivation,
            });
        }
        match missing_discriminator {
            Some(text) => Ok(Self::Present {
                text: bounded_guidance_text("discriminator text", text)?,
                basis: DiscriminatorBasis::ActivationEvidenceFact,
            }),
            None if inspection_only => Ok(Self::NotApplicable {
                reason: GuidanceReason::RouteIsInspectionOnly,
            }),
            None => Ok(Self::NotProduced {
                reason: GuidanceReason::ProducerFactAbsent,
                recovery: GuidanceRecovery::InspectFixSite,
            }),
        }
    }

    /// Project the classified-seam producer fact. The gap-ledger route and the
    /// classified seam must agree on the semantic state for equivalent facts.
    pub(crate) fn from_missing_discriminator_fact(
        fact: Option<&MissingDiscriminatorFact>,
        stale: bool,
    ) -> Result<Self, String> {
        if stale {
            return Ok(Self::Stale {
                reason: GuidanceReason::SnapshotStale,
                refresh: GuidanceRecovery::RefreshAnalysis,
            });
        }
        match fact {
            Some(fact) => Ok(Self::Present {
                text: bounded_guidance_text("discriminator text", fact.value.as_str())?,
                basis: DiscriminatorBasis::ActivationEvidenceFact,
            }),
            None => Ok(Self::NotProduced {
                reason: GuidanceReason::ProducerFactAbsent,
                recovery: GuidanceRecovery::InspectFixSite,
            }),
        }
    }

    /// Flatten to the additive wire projection. Both the manual-JSON packet
    /// path and the `serde_json` packet path call this, so neither can encode
    /// absence differently.
    pub(crate) fn view(&self) -> DiscriminatorGuidanceView {
        match self {
            Self::Present { text, basis } => DiscriminatorGuidanceView {
                state: DiscriminatorState::Present,
                text: Some(text.clone()),
                basis: Some(*basis),
                reason: None,
                recovery: None,
                static_limit_kind: None,
            },
            Self::NotProduced { reason, recovery } => DiscriminatorGuidanceView {
                state: DiscriminatorState::NotProduced,
                text: None,
                basis: None,
                reason: Some(*reason),
                recovery: Some(*recovery),
                static_limit_kind: None,
            },
            Self::NotApplicable { reason } => DiscriminatorGuidanceView {
                state: DiscriminatorState::NotApplicable,
                text: None,
                basis: None,
                reason: Some(*reason),
                recovery: None,
                static_limit_kind: None,
            },
            Self::StaticLimitation { kind, reason } => DiscriminatorGuidanceView {
                state: DiscriminatorState::StaticLimitation,
                text: None,
                basis: None,
                reason: Some(*reason),
                recovery: None,
                static_limit_kind: Some(*kind),
            },
            Self::Stale { reason, refresh } => DiscriminatorGuidanceView {
                state: DiscriminatorState::Stale,
                text: None,
                basis: None,
                reason: Some(*reason),
                recovery: Some(*refresh),
                static_limit_kind: None,
            },
        }
    }
}

impl AssertionGuidance {
    /// Project the classified-seam assertion facts.
    ///
    /// A derived example is concrete only when the producer also names the
    /// basis it came from (authority rule 1). An example without a basis is
    /// `Unresolved`, which is what stops a template string from serializing as
    /// paste-ready guidance. See #2658.
    pub(crate) fn from_seam_facts(facts: SeamAssertionFacts<'_>) -> Result<Self, String> {
        if facts.stale {
            return Ok(Self::Stale {
                reason: GuidanceReason::SnapshotStale,
                refresh: GuidanceRecovery::RefreshAnalysis,
            });
        }
        if let Some(observer_kind) = facts.observer_required {
            return Ok(Self::RequiresObserverSetup {
                observer_kind,
                reason: GuidanceReason::ObserverNotStaticallyVisible,
            });
        }
        if facts.verification_only {
            return Ok(Self::VerificationOnly {
                reason: GuidanceReason::RouteIsVerificationOnly,
            });
        }
        if facts.fix_site_only {
            return Ok(Self::FixSiteOnly {
                reason: GuidanceReason::RouteIsInspectionOnly,
            });
        }
        match (facts.derived_example, facts.basis) {
            (Some(example), Some(basis)) => Ok(Self::Concrete {
                kind: facts.kind,
                example: bounded_guidance_text("assertion example", example)?,
                basis,
            }),
            (Some(_), None) => Ok(Self::Unresolved {
                reason: GuidanceReason::ProducerFactAbsent,
                recovery: GuidanceRecovery::InspectFixSite,
            }),
            (None, _) => Ok(Self::Unresolved {
                reason: GuidanceReason::NoBehavioralDiscriminatorDerived,
                recovery: GuidanceRecovery::InspectFixSite,
            }),
        }
    }

    /// Flatten to the additive wire projection. Every non-concrete state
    /// serializes `example` and `kind` as null.
    pub(crate) fn view(&self) -> AssertionGuidanceView {
        match self {
            Self::Concrete {
                kind,
                example,
                basis,
            } => AssertionGuidanceView {
                state: AssertionState::Concrete,
                example: Some(example.clone()),
                kind: Some(*kind),
                basis: Some(*basis),
                observer_kind: None,
                reason: None,
                recovery: None,
            },
            Self::RequiresObserverSetup {
                observer_kind,
                reason,
            } => AssertionGuidanceView {
                state: AssertionState::RequiresObserverSetup,
                example: None,
                kind: None,
                basis: None,
                observer_kind: Some(*observer_kind),
                reason: Some(*reason),
                recovery: None,
            },
            Self::FixSiteOnly { reason } => AssertionGuidanceView {
                state: AssertionState::FixSiteOnly,
                example: None,
                kind: None,
                basis: None,
                observer_kind: None,
                reason: Some(*reason),
                recovery: None,
            },
            Self::VerificationOnly { reason } => AssertionGuidanceView {
                state: AssertionState::VerificationOnly,
                example: None,
                kind: None,
                basis: None,
                observer_kind: None,
                reason: Some(*reason),
                recovery: None,
            },
            Self::Unresolved { reason, recovery } => AssertionGuidanceView {
                state: AssertionState::Unresolved,
                example: None,
                kind: None,
                basis: None,
                observer_kind: None,
                reason: Some(*reason),
                recovery: Some(*recovery),
            },
            Self::Stale { reason, refresh } => AssertionGuidanceView {
                state: AssertionState::Stale,
                example: None,
                kind: None,
                basis: None,
                observer_kind: None,
                reason: Some(*reason),
                recovery: Some(*refresh),
            },
        }
    }
}

/// Additive wire projection of [`DiscriminatorAvailability`].
///
/// `text` is the nullable legacy value field. Its meaning is unchanged: when
/// present it is still the producer discriminator string. What changes is that
/// absence is now stated by `state` plus `reason` instead of by an omitted or
/// substituted value.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DiscriminatorGuidanceView {
    state: DiscriminatorState,
    text: Option<String>,
    basis: Option<DiscriminatorBasis>,
    reason: Option<GuidanceReason>,
    recovery: Option<GuidanceRecovery>,
    static_limit_kind: Option<StaticLimitKind>,
}

/// Additive wire projection of [`AssertionGuidance`].
///
/// `example` is the nullable legacy value field with its original meaning: a
/// concrete, producer-derived assertion. It is null in every non-concrete state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AssertionGuidanceView {
    state: AssertionState,
    example: Option<String>,
    kind: Option<AssertionKind>,
    basis: Option<AssertionBasis>,
    observer_kind: Option<ObserverKind>,
    reason: Option<GuidanceReason>,
    recovery: Option<GuidanceRecovery>,
}

#[derive(Deserialize)]
struct DiscriminatorGuidanceViewWire {
    state: DiscriminatorState,
    text: Option<String>,
    basis: Option<DiscriminatorBasis>,
    reason: Option<GuidanceReason>,
    recovery: Option<GuidanceRecovery>,
    static_limit_kind: Option<StaticLimitKind>,
}

impl<'de> Deserialize<'de> for DiscriminatorGuidanceView {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = DiscriminatorGuidanceViewWire::deserialize(deserializer)?;
        let view = Self {
            state: wire.state,
            text: wire.text,
            basis: wire.basis,
            reason: wire.reason,
            recovery: wire.recovery,
            static_limit_kind: wire.static_limit_kind,
        };
        view.validate().map_err(D::Error::custom)?;
        Ok(view)
    }
}

#[derive(Deserialize)]
struct AssertionGuidanceViewWire {
    state: AssertionState,
    example: Option<String>,
    kind: Option<AssertionKind>,
    basis: Option<AssertionBasis>,
    observer_kind: Option<ObserverKind>,
    reason: Option<GuidanceReason>,
    recovery: Option<GuidanceRecovery>,
}

impl<'de> Deserialize<'de> for AssertionGuidanceView {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = AssertionGuidanceViewWire::deserialize(deserializer)?;
        let view = Self {
            state: wire.state,
            example: wire.example,
            kind: wire.kind,
            basis: wire.basis,
            observer_kind: wire.observer_kind,
            reason: wire.reason,
            recovery: wire.recovery,
        };
        view.validate().map_err(D::Error::custom)?;
        Ok(view)
    }
}

impl DiscriminatorGuidanceView {
    /// Reject any state/field combination a renderer could use to imply
    /// guidance it does not have. This runs on construction from the typed
    /// state and again on deserialization, so a hand-built JSON producer
    /// cannot disagree with the Serde producer.
    fn validate(&self) -> Result<(), String> {
        let concrete = self.text.is_some() || self.basis.is_some();
        match self.state {
            DiscriminatorState::Present => {
                let text = self
                    .text
                    .as_deref()
                    .ok_or("discriminator state present requires text; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it")?;
                check_guidance_text("discriminator text", text)?;
                if self.basis.is_none() {
                    return Err("discriminator state present requires a producer basis; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it".to_string());
                }
                if self.reason.is_some() || self.recovery.is_some() {
                    return Err(
                        "discriminator state present cannot carry a reason or recovery; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it".to_string(),
                    );
                }
            }
            _ if concrete => {
                return Err(format!(
                    "discriminator state {:?} cannot carry text or basis; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                    self.state
                ));
            }
            DiscriminatorState::NotProduced | DiscriminatorState::Stale => {
                if self.reason.is_none() || self.recovery.is_none() {
                    return Err(format!(
                        "discriminator state {:?} requires a reason and recovery; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                        self.state
                    ));
                }
            }
            DiscriminatorState::NotApplicable | DiscriminatorState::StaticLimitation => {
                if self.reason.is_none() {
                    return Err(format!(
                        "discriminator state {:?} requires a reason; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                        self.state
                    ));
                }
                if self.recovery.is_some() {
                    return Err(format!(
                        "discriminator state {:?} cannot carry a recovery; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                        self.state
                    ));
                }
            }
        }
        // Presence alone is not enough: a state paired with someone else's
        // reason or recovery hands the consumer the wrong explanation while
        // still passing contract validation.
        if let Some(reason) = self.reason
            && !allowed_discriminator_reasons(self.state).contains(&reason)
        {
            return Err(format!(
                "discriminator state {:?} cannot carry reason {reason:?}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                self.state
            ));
        }
        if let Some(recovery) = self.recovery
            && !allowed_discriminator_recoveries(self.state).contains(&recovery)
        {
            return Err(format!(
                "discriminator state {:?} cannot carry recovery {recovery:?}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                self.state
            ));
        }
        let expects_limit = self.state == DiscriminatorState::StaticLimitation;
        if expects_limit != self.static_limit_kind.is_some() {
            return Err(
                "static_limit_kind is present exactly when the state is static_limitation"
                    .to_string(),
            );
        }
        Ok(())
    }
}

impl AssertionGuidanceView {
    pub(crate) const fn state(&self) -> AssertionState {
        self.state
    }

    pub(crate) fn example(&self) -> Option<&str> {
        self.example.as_deref()
    }

    pub(crate) const fn kind(&self) -> Option<AssertionKind> {
        self.kind
    }

    pub(crate) const fn basis(&self) -> Option<AssertionBasis> {
        self.basis
    }

    pub(crate) const fn observer_kind(&self) -> Option<ObserverKind> {
        self.observer_kind
    }

    pub(crate) const fn reason(&self) -> Option<GuidanceReason> {
        self.reason
    }

    pub(crate) const fn recovery(&self) -> Option<GuidanceRecovery> {
        self.recovery
    }

    /// Reject any state/field combination that would let a non-concrete state
    /// carry a paste-ready-looking example.
    fn validate(&self) -> Result<(), String> {
        let concrete = self.example.is_some() || self.kind.is_some() || self.basis.is_some();
        match self.state {
            AssertionState::Concrete => {
                let example = self
                    .example
                    .as_deref()
                    .ok_or("assertion state concrete requires an example; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it")?;
                check_guidance_text("assertion example", example)?;
                if self.kind.is_none() || self.basis.is_none() {
                    return Err(
                        "assertion state concrete requires an assertion kind and producer basis; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                            .to_string(),
                    );
                }
                if self.observer_kind.is_some() || self.reason.is_some() || self.recovery.is_some()
                {
                    return Err(
                        "assertion state concrete cannot carry an observer, reason, or recovery; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                            .to_string(),
                    );
                }
            }
            _ if concrete => {
                return Err(format!(
                    "assertion state {:?} cannot carry an example, kind, or basis; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                    self.state
                ));
            }
            AssertionState::RequiresObserverSetup => {
                if self.observer_kind.is_none() || self.reason.is_none() {
                    return Err(
                        "assertion state requires_observer_setup requires an observer kind and reason; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                            .to_string(),
                    );
                }
                if self.recovery.is_some() {
                    return Err(
                        "assertion state requires_observer_setup cannot carry a recovery; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                            .to_string(),
                    );
                }
            }
            AssertionState::FixSiteOnly | AssertionState::VerificationOnly => {
                if self.reason.is_none() {
                    return Err(format!(
                        "assertion state {:?} requires a reason; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                        self.state
                    ));
                }
                if self.recovery.is_some() {
                    return Err(format!(
                        "assertion state {:?} cannot carry a recovery; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                        self.state
                    ));
                }
            }
            AssertionState::Unresolved | AssertionState::Stale => {
                if self.reason.is_none() || self.recovery.is_none() {
                    return Err(format!(
                        "assertion state {:?} requires a reason and recovery; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                        self.state
                    ));
                }
            }
        }
        let expects_observer = self.state == AssertionState::RequiresObserverSetup;
        if expects_observer != self.observer_kind.is_some() {
            return Err(
                "observer_kind is present exactly when the state is requires_observer_setup; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                    .to_string(),
            );
        }
        if let Some(reason) = self.reason
            && !allowed_assertion_reasons(self.state).contains(&reason)
        {
            return Err(format!(
                "assertion state {:?} cannot carry reason {reason:?}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                self.state
            ));
        }
        if let Some(recovery) = self.recovery
            && !allowed_assertion_recoveries(self.state).contains(&recovery)
        {
            return Err(format!(
                "assertion state {:?} cannot carry recovery {recovery:?}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                self.state
            ));
        }
        Ok(())
    }
}

/// The reasons each discriminator state is allowed to carry.
///
/// Closed per state so a stored packet cannot pair, say, `stale` with
/// `producer_fact_absent` and still validate.
fn allowed_discriminator_reasons(state: DiscriminatorState) -> &'static [GuidanceReason] {
    match state {
        DiscriminatorState::Present => &[],
        DiscriminatorState::NotProduced => &[
            GuidanceReason::ProducerFactAbsent,
            GuidanceReason::NoBehavioralDiscriminatorDerived,
        ],
        DiscriminatorState::NotApplicable => &[
            GuidanceReason::RouteIsInspectionOnly,
            GuidanceReason::RouteIsVerificationOnly,
        ],
        DiscriminatorState::StaticLimitation => &[
            GuidanceReason::StaticLimitationBlocksDerivation,
            GuidanceReason::CrossLanguageOracleUnresolved,
        ],
        DiscriminatorState::Stale => &[GuidanceReason::SnapshotStale],
    }
}

/// The recoveries each discriminator state is allowed to carry. A stale
/// snapshot can only be refreshed; it cannot route the reader to a fix site
/// whose evidence is known to be out of date.
fn allowed_discriminator_recoveries(state: DiscriminatorState) -> &'static [GuidanceRecovery] {
    match state {
        DiscriminatorState::Present
        | DiscriminatorState::NotApplicable
        | DiscriminatorState::StaticLimitation => &[],
        DiscriminatorState::NotProduced => &[
            GuidanceRecovery::InspectFixSite,
            GuidanceRecovery::RunExplain,
            GuidanceRecovery::ReviewExternalOracle,
            GuidanceRecovery::NoRecoveryAvailable,
        ],
        DiscriminatorState::Stale => &[
            GuidanceRecovery::RefreshAnalysis,
            GuidanceRecovery::NoRecoveryAvailable,
        ],
    }
}

/// The reasons each assertion state is allowed to carry.
fn allowed_assertion_reasons(state: AssertionState) -> &'static [GuidanceReason] {
    match state {
        AssertionState::Concrete => &[],
        AssertionState::RequiresObserverSetup => &[GuidanceReason::ObserverNotStaticallyVisible],
        AssertionState::FixSiteOnly => &[GuidanceReason::RouteIsInspectionOnly],
        AssertionState::VerificationOnly => &[GuidanceReason::RouteIsVerificationOnly],
        AssertionState::Unresolved => &[
            GuidanceReason::ProducerFactAbsent,
            GuidanceReason::NoBehavioralDiscriminatorDerived,
            GuidanceReason::CrossLanguageOracleUnresolved,
            GuidanceReason::StaticLimitationBlocksDerivation,
        ],
        AssertionState::Stale => &[GuidanceReason::SnapshotStale],
    }
}

/// The recoveries each assertion state is allowed to carry.
fn allowed_assertion_recoveries(state: AssertionState) -> &'static [GuidanceRecovery] {
    match state {
        AssertionState::Concrete
        | AssertionState::RequiresObserverSetup
        | AssertionState::FixSiteOnly
        | AssertionState::VerificationOnly => &[],
        AssertionState::Unresolved => &[
            GuidanceRecovery::InspectFixSite,
            GuidanceRecovery::RunExplain,
            GuidanceRecovery::AddObserverThenAssert,
            GuidanceRecovery::ReviewExternalOracle,
            GuidanceRecovery::NoRecoveryAvailable,
        ],
        AssertionState::Stale => &[
            GuidanceRecovery::RefreshAnalysis,
            GuidanceRecovery::NoRecoveryAvailable,
        ],
    }
}

/// The canonical DTO both packet paths project. It carries the schema version
/// and claim boundary so a consumer never has to infer either from field shape.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct RepairGuidance {
    schema_version: String,
    discriminator: DiscriminatorGuidanceView,
    assertion: AssertionGuidanceView,
    claim_boundary: String,
}

#[derive(Deserialize)]
struct RepairGuidanceWire {
    schema_version: String,
    discriminator: DiscriminatorGuidanceView,
    assertion: AssertionGuidanceView,
    claim_boundary: String,
}

impl<'de> Deserialize<'de> for RepairGuidance {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = RepairGuidanceWire::deserialize(deserializer)?;
        if wire.schema_version != REPAIR_GUIDANCE_SCHEMA_VERSION {
            return Err(D::Error::custom(format!(
                "repair guidance schema_version must be {REPAIR_GUIDANCE_SCHEMA_VERSION}, got {}",
                wire.schema_version
            )));
        }
        if wire.claim_boundary != REPAIR_GUIDANCE_CLAIM_BOUNDARY {
            return Err(D::Error::custom(
                "repair guidance claim_boundary does not match the versioned contract",
            ));
        }
        RepairGuidance::from_views(wire.discriminator, wire.assertion).map_err(D::Error::custom)
    }
}

impl RepairGuidance {
    /// Build from the typed states. `schema_version` and `claim_boundary` are
    /// stamped by the constructor and never taken from a caller.
    pub(crate) fn new(
        discriminator: &DiscriminatorAvailability,
        assertion: &AssertionGuidance,
    ) -> Result<Self, String> {
        Self::from_views(discriminator.view(), assertion.view())
    }

    fn from_views(
        discriminator: DiscriminatorGuidanceView,
        assertion: AssertionGuidanceView,
    ) -> Result<Self, String> {
        discriminator.validate()?;
        assertion.validate()?;
        if discriminator.state == DiscriminatorState::Stale
            && assertion.state == AssertionState::Concrete
        {
            return Err(
                "stale discriminator state cannot accompany concrete assertion guidance; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                    .to_string(),
            );
        }
        Ok(Self {
            schema_version: REPAIR_GUIDANCE_SCHEMA_VERSION.to_string(),
            discriminator,
            assertion,
            claim_boundary: REPAIR_GUIDANCE_CLAIM_BOUNDARY.to_string(),
        })
    }

    /// Stable semantic commitment over the versioned typed guidance. The DTO
    /// carries no path, timestamp, duration, or map, so the digest is portable
    /// across checkout roots and traversal orders.
    pub(crate) fn semantic_digest(&self) -> Result<String, String> {
        let bytes = serde_json::to_vec(self)
            .map_err(|error| format!("serialize repair guidance for digest failed: {error}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"))?;
        let digest = Sha256::digest(bytes);
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in digest {
            write!(&mut hex, "{byte:02x}")
                .map_err(|error| format!("format repair guidance digest failed: {error}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"))?;
        }
        Ok(format!("sha256:{hex}"))
    }
}

/// Validate bounds on a borrowed slice. The `validate` paths only need the
/// verdict, so they must not allocate a `String` they immediately discard.
fn check_guidance_text(field: &str, value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "{field} must not be empty; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
        ));
    }
    let count = trimmed.chars().count();
    if count > MAX_REPAIR_GUIDANCE_TEXT_CHARS {
        return Err(format!(
            "{field} has {count} characters; maximum is {MAX_REPAIR_GUIDANCE_TEXT_CHARS}"
        ));
    }
    Ok(())
}

/// Validate and normalize into the owned form the typed states store.
fn bounded_guidance_text(field: &str, value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    check_guidance_text(field, trimmed)?;
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod kani_proofs;
