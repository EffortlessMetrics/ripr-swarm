//! Producer-owned repair-route readiness and repair-packet eligibility.
//!
//! This module decides whether the analyzer facts are sufficient to localize
//! one safe test-only repair. Output projections consume this result; they do
//! not infer test identity, effect sinks, or missing observations themselves.
//!
//! `repair_packet_eligibility` is the single authority for the
//! safe-for-repair-packet flip (`repair_packet_ready`). Consumers must route
//! through it (or its derived `is_safe_for_repair_packet`) instead of
//! hand-conjoining readiness, class, and cross-language predicates; the
//! actionability flip is fail-closed and every ineligible state carries a
//! typed reason.

use super::classify::{
    named_const_integer_from_source, old_named_const_integer_from_removed_lines,
    threshold_move_separating_input,
};
pub(crate) use super::new_test_target::NewTestTargetAdmission;
use super::seam_classification::ClassifiedSeam;
use super::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind};
use super::test_grip_evidence::{RelatedTestGrip, TestGripEvidence, TestTargetEvidence};
use crate::analysis::canonical_gap::canonical_gap_identity;
use crate::analysis::syntax::fn_signature::single_comparison;
use crate::analysis::syntax::parse_clean_source_file;
use crate::analysis_outcome::ChangedLineIndex;
use crate::domain::{OracleKind, OracleStrength, RelationReason, StageState};
use ra_ap_syntax::ast::{self, AstNode, HasName};
use std::sync::Arc;

pub(crate) use super::new_test_target::{
    NewTestKind, NewTestProposalProvenance, NewTestTargetProposal,
};

pub(crate) const REPAIR_ROUTE_AUTHORITY_BOUNDARY: &str =
    "analysis/producer-owned-repair-route-readiness";
const PRODUCER_DISCRIMINATOR_EVIDENCE: &str = "producer-owned missing discriminator fact";
pub(crate) const SAFE_TEST_TARGET_EVIDENCE: &str = "safe test target";
/// #11402: the route's proposed check for a push into a collection the test
/// holds is an exact contents comparison. It is present only for the shape
/// the route can propose and the stub can write: the changed push is
/// followed to a fresh local the test reads back only by a count that pins
/// the single push.
pub(crate) const COLLECTION_CONTENTS_CHECK_EVIDENCE: &str = "collection contents check proposal";

/// Diff-side and hover next-step guidance when a localized side effect is a
/// push into a collection the test holds (#12456). Matches the repair-route
/// contents-check refusal wording shape from #11402.
pub(crate) const COLLECTION_CONTENTS_CHECK_NEXT_STEP: &str =
    "Add an exact check of the full contents the test reads back after the call.";

/// Repository-side: whether a side-effect seam's next step should name a
/// collection contents check instead of a mock expectation. This is exactly
/// the repair route's own `contents_check_proposed` condition (#11402): a
/// side-effect seam pushing into a collection receiver whose propagation stage
/// carries the count-pinned marker, which the propagation rule emits only for
/// the sole-unconditional-push-into-a-`&mut Vec`/`String`-parameter owner
/// shape (`sole_pushed_buffer_at`) with a test that reads the passed local
/// back only by a count that pins the single push. Stage states alone never
/// qualify (#12456).
pub(crate) fn seam_needs_collection_contents_guidance(
    seam: &RepoSeam,
    evidence: &TestGripEvidence,
) -> bool {
    seam.kind() == SeamKind::SideEffect
        && super::classify::direct_collection_mutation_receiver(seam.expression()).is_some()
        && evidence.follows_push_to_counted_local()
}

/// Diff-side: the same decision for a changed side-effect probe. It reads the
/// one owner of the count-pin rule (`test_count_pins_pushed_collection`, which
/// applies the sole-push owner-shape precondition) over the finding's related
/// tests, so a wrong, aliased, conditional or otherwise unfollowed receiver
/// keeps the mock-expectation wording (#12456).
pub(in crate::analysis) fn probe_needs_collection_contents_guidance(
    probe: &crate::domain::Probe,
    owner: Option<&super::rust_index::FunctionSummary>,
    index: &super::rust_index::RustIndex,
    tests: &[&super::rust_index::TestSummary],
    pin_syntax: &super::classify::OwnerPinSyntax,
) -> bool {
    probe.family == crate::domain::ProbeFamily::SideEffect
        && super::classify::direct_collection_mutation_receiver(&probe.expression)
            .zip(owner)
            .is_some_and(|(receiver, owner)| {
                tests.iter().any(|test| {
                    super::classify::test_count_pins_pushed_collection(
                        receiver, owner, index, test, pin_syntax,
                    )
                })
            })
}

/// Plain-language rendering of one readiness-evidence string for human
/// output surfaces only (#10644). A reader cannot act on the internal fact
/// code, so each known discriminator kind maps to the test evidence the
/// route still needs. Machine-readable readiness (card wire data, JSON
/// records) keeps the stable internal strings; consumers of those fields
/// never pass them through this mapping, and an unrecognized string passes
/// through unchanged rather than inventing a taxonomy.
pub(crate) fn humanize_evidence(evidence: &str) -> String {
    const FACT_PREFIX: &str = "producer-owned missing discriminator fact: ";
    // #10691: the internal "observable sink" noun becomes plain words on the
    // human screens; the machine list keeps the stable code.
    if evidence == "observable sink localization" {
        return "a way to follow the changed value to something a test can check".to_string();
    }
    // #11402: the value is followed to a vector the test holds, but no count
    // read pins the single push, so the contents-check start is withheld;
    // name the read that would admit it and the by-hand route meanwhile.
    if evidence == COLLECTION_CONTENTS_CHECK_EVIDENCE {
        return "an exact count the test checks after the call, such as `assert_eq!(v.len(), 1)`, that would fail if nothing were pushed; until then, check the full contents by hand"
            .to_string();
    }
    // #11025: the stage the static chain stopped at, in plain words. The
    // machine list keeps the stable `incomplete evidence stage: <stage>` code;
    // a stage this table does not know passes through unchanged.
    // #12257: an unknown activation stage is a lack of static evidence, not a
    // finding that no suitable test input exists, so it is not rendered as a
    // missing input.
    if evidence == UNCONFIRMED_ACTIVATION_EVIDENCE {
        return "static confirmation that a test input reaches the changed code".to_string();
    }
    if let Some(stage) = evidence.strip_prefix("incomplete evidence stage: ") {
        let phrase = match stage {
            "activation" => Some("a test input that reaches the changed code"),
            "propagation" => {
                Some("a test that follows the changed value through to something it can check")
            }
            "observation" => Some("a test that observes the changed behavior"),
            "discrimination" => {
                Some("a test assertion that would fail if the changed behavior were wrong")
            }
            "opaque" => {
                Some("code ripr cannot see into statically, so a test must check it by hand")
            }
            "unknown" => Some("more static evidence about the changed behavior"),
            _ => None,
        };
        if let Some(phrase) = phrase {
            return phrase.to_string();
        }
    }
    if let Some(kind) = evidence.strip_prefix(FACT_PREFIX) {
        let phrase = match kind {
            "boundary_value" => "a test assertion that pins the changed boundary value exactly",
            "error_variant" => "a test assertion that observes the changed error variant",
            "return_value" => "a test assertion that checks the changed return value",
            "field_value" => "a test assertion that checks the changed field value",
            "effect" => "a test that observes the changed effect",
            "match_arm_taken" => "a test assertion that pins which match arm runs",
            "call_site" => "a test that reaches the changed call",
            _ => "a test assertion that discriminates the changed behavior exactly",
        };
        phrase.to_string()
    } else {
        evidence.to_string()
    }
}

/// The first entry of a route's missing evidence that [`humanize_evidence`]
/// puts in plain words and that reads as a thing the route "still needs"
/// (#19156). Internal codes it passes through unchanged (the safe test
/// target, a blocked proposal) name where a test could go, not what it must
/// check, and the opaque stage and the collection-contents check are whole
/// sentences of their own, so none of those is returned. An unconfirmed
/// activation stage says what ripr could not confirm, not what a test must do
/// (#12257). `None` means the readiness names no check a reader could act on.
///
/// A missing activation stage comes first wherever it sits: a test that calls
/// the owner without reaching the change (every call misses a guard) needs a
/// reaching input before any assertion about those calls can tell the change
/// apart, and the grip-class ceiling appends the stage after the
/// discriminator.
pub(crate) fn first_plain_missing_check(missing_evidence: &[String]) -> Option<String> {
    if let Some(activation) = missing_evidence
        .iter()
        .find(|evidence| evidence.as_str() == "incomplete evidence stage: activation")
    {
        return Some(humanize_evidence(activation));
    }
    missing_evidence.iter().find_map(|evidence| {
        if evidence == COLLECTION_CONTENTS_CHECK_EVIDENCE
            || evidence == "incomplete evidence stage: opaque"
            || evidence == UNCONFIRMED_ACTIVATION_EVIDENCE
        {
            return None;
        }
        let plain = humanize_evidence(evidence);
        (plain != *evidence).then_some(plain)
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepairRouteState {
    Ready,
    AlreadyGripped,
    PolicyExcluded,
    StaticLimitation,
}

/// The producer-owned choice of where a test-only repair may land.
///
/// `Missing` is deliberate: a related-test summary, a path, or a renderer
/// heuristic is not permission to edit that location. Ranking prefers an
/// admitted `Existing` target. A DirectOwnerCall related test that failed
/// target admission stays `Missing` rather than inventing a new test.
/// Advisory observers (`SameModule`, `WeakTokenSubstring`,
/// `ImportPathAffinity`) do not occupy that slot: a producer-owned
/// `Proposed` Integration or InlineUnit remains eligible when no suitable
/// existing target was admitted. `Proposed` is not an existing-test identity.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepairTargetSelection {
    Existing(TestTargetEvidence),
    Proposed(NewTestTargetProposal),
    Missing,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub(crate) struct RepairRouteReadiness {
    pub(crate) state: RepairRouteState,
    pub(crate) seam_id: String,
    pub(crate) canonical_gap_id: Option<String>,
    pub(crate) required_evidence: Vec<String>,
    pub(crate) present_evidence: Vec<String>,
    pub(crate) missing_evidence: Vec<String>,
    pub(crate) target_selection: RepairTargetSelection,
    pub(crate) test_target: Option<TestTargetEvidence>,
    pub(crate) proposed_oracle: Option<OracleKind>,
    pub(crate) current_oracle: Option<OracleKind>,
    pub(crate) authority_boundary: &'static str,
}

impl RepairRouteReadiness {
    pub(crate) fn is_repair_ready(&self) -> bool {
        self.state == RepairRouteState::Ready
            && !matches!(self.target_selection, RepairTargetSelection::Missing)
    }

    /// #12711: whether this route proposes the exact contents check of a
    /// pushed collection (#11402) for a seam of grip `class`: a headline
    /// class, a ready route with a selected target, and the whole-object
    /// comparison together with its present contents-check evidence. The
    /// grip-class ceiling leaves the proposed check and its evidence in place
    /// while it parks a route (already checked, excluded by policy, or a
    /// static limit), so readiness and class are part of the answer. The
    /// repair brief and the suggested test name read this one answer instead
    /// of re-deriving the push shape.
    pub(crate) fn proposes_collection_contents_check(&self, class: SeamGripClass) -> bool {
        class.is_headline_eligible()
            && self.is_repair_ready()
            && self.proposed_oracle == Some(OracleKind::WholeObjectEquality)
            && self
                .present_evidence
                .iter()
                .any(|fact| fact == COLLECTION_CONTENTS_CHECK_EVIDENCE)
    }
}

/// #12711: the name ending for a new test that checks a pushed collection's
/// full contents, shared by the suggested test name and the stub so neither
/// calls that test an observer.
const COLLECTION_CONTENTS_TEST_NAME_SUFFIX: &str = "full_contents";

/// #12711: the one name for a test that checks a pushed collection's full
/// contents, built from the owner function's name. The stub and the suggested
/// test name both call this, so a function name with capitals or repeated
/// underscores cannot give them two different names.
pub(crate) fn collection_contents_test_name(owner_fn: &str) -> String {
    format!(
        "{}_{}",
        crate::analysis::test_stub::snake_case(owner_fn),
        COLLECTION_CONTENTS_TEST_NAME_SUFFIX
    )
}

/// #12711: the plain suggested assertion for a route that proposes the
/// pushed collection's contents check, naming the collection the changed
/// push writes into; `None` for every other route.
pub(crate) fn collection_contents_check_suggestion(
    entry: &ClassifiedSeam,
    readiness: &RepairRouteReadiness,
) -> Option<String> {
    if !readiness.proposes_collection_contents_check(entry.class) {
        return None;
    }
    let receiver =
        crate::analysis::classify::direct_collection_mutation_receiver(entry.seam.expression())?;
    Some(format!(
        "an exact check of the full contents of `{receiver}` after the call, such as `assert_eq!({receiver}, expected_{receiver})`"
    ))
}

/// Typed reason a seam is not eligible for a repair packet. The flip is
/// fail-closed: any state not explicitly mapped to eligible is ineligible,
/// and the first failing gate (in the fixed order below) is the reason.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairPacketIneligibility {
    /// Governance (`Intentional`/`Suppressed`), already-gripped, and
    /// non-headline classes are not targeted-test repair targets.
    ClassNotHeadlineEligible,
    /// A binding/FFI or external-language surface leaves the oracle path
    /// unresolved from Rust static evidence.
    CrossLanguageOracleVisibilityUnresolved,
    /// A binding/FFI or external-language surface leaves the safe repair
    /// test target unresolved.
    CrossLanguageTestTargetUnresolved,
    /// Producer-owned route readiness did not reach `Ready` with a
    /// selected target.
    RouteNotReady,
    /// The seam's evidence names a static limitation `check` reports as a
    /// limitation rather than a gap: an unresolved expected panic (#10703)
    /// or owner-bound field snapshot (#13278), so there is no gap to repair.
    NamedStaticLimitation,
}

impl RepairPacketIneligibility {
    /// The stable machine token for this gate, for structured output that
    /// states why a seam has no automatic repair start (#11977). Human
    /// surfaces word the same gate in sentences of their own.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ClassNotHeadlineEligible => "class_not_headline_eligible",
            Self::CrossLanguageOracleVisibilityUnresolved => {
                "cross_language_oracle_visibility_unresolved"
            }
            Self::CrossLanguageTestTargetUnresolved => "cross_language_test_target_unresolved",
            Self::RouteNotReady => "route_not_ready",
            Self::NamedStaticLimitation => "named_static_limitation",
        }
    }
}

/// Producer-owned repair-packet eligibility: the single authority for the
/// safe-for-repair-packet flip. Computed once from analyzer facts so no
/// output surface hand-conjoins readiness, class, and cross-language
/// predicates.
#[derive(Clone, Debug)]
pub(crate) struct RepairPacketEligibility {
    /// The underlying producer-owned route readiness.
    pub(crate) readiness: RepairRouteReadiness,
    /// First failing gate when the seam is not eligible; `None` only when
    /// every producer fact needed for a safe targeted-test repair packet
    /// is present.
    pub(crate) ineligibility: Option<RepairPacketIneligibility>,
}

impl RepairPacketEligibility {
    /// Fail-closed flip: true only when no ineligibility gate fired.
    pub(crate) fn eligible(&self) -> bool {
        self.ineligibility.is_none()
    }
}

pub(crate) fn repair_packet_eligibility(entry: &ClassifiedSeam) -> RepairPacketEligibility {
    let readiness = repair_route_readiness(entry);
    let oracle_unresolved = cross_language_oracle_visibility_unresolved(entry);
    let target_unresolved = cross_language_test_target_unresolved(entry);
    let ineligibility = if !entry.class.is_headline_eligible() {
        Some(RepairPacketIneligibility::ClassNotHeadlineEligible)
    } else if oracle_unresolved {
        Some(RepairPacketIneligibility::CrossLanguageOracleVisibilityUnresolved)
    } else if target_unresolved {
        Some(RepairPacketIneligibility::CrossLanguageTestTargetUnresolved)
    } else if entry
        .evidence
        .names_static_limit(crate::domain::StaticLimitKind::RustPanicOutcomeUnresolved)
        || entry
            .evidence
            .names_static_limit(crate::domain::StaticLimitKind::RustFrameworkOracleUnresolved)
    {
        Some(RepairPacketIneligibility::NamedStaticLimitation)
    } else if !readiness.is_repair_ready() {
        Some(RepairPacketIneligibility::RouteNotReady)
    } else {
        None
    };
    RepairPacketEligibility {
        readiness,
        ineligibility,
    }
}

pub(crate) fn is_safe_for_repair_packet(entry: &ClassifiedSeam) -> bool {
    repair_packet_eligibility(entry).eligible()
}

/// RIPR-SPEC-0370: a loop-header integer-range iterable probed as
/// `return_value`. It names a `ripr check` gap but has no automatic repair
/// route; repair scope must stay on #11111's "no code to start on" lead.
pub(crate) fn loop_header_range_bound_probe(entry: &ClassifiedSeam) -> bool {
    entry.seam.kind() == SeamKind::ReturnValue
        && crate::analysis::syntax::loop_accumulator::is_loop_header_range_probe_expression(
            entry.seam.expression(),
        )
}

/// Whether the seam appears in the agent packet queue at all. This is the
/// queue-inclusion decision, not the repair flip: queued seams that are not
/// repair-packet eligible render as `inspect_static_limitation` packets.
///
/// Headline-eligible classes are the natural agent targets. `Opaque` is
/// also queued as `inspect_static_limitation`. `Intentional` and
/// `Suppressed` are governance classes; the agent should not be told to
/// repair them.
pub(crate) fn repair_packet_queue_visible(entry: &ClassifiedSeam) -> bool {
    (entry.class.is_headline_eligible() || matches!(entry.class, SeamGripClass::Opaque))
        && !cross_language_oracle_visibility_unresolved(entry)
        && !cross_language_test_target_unresolved(entry)
}

pub(crate) fn repair_route_readiness(entry: &ClassifiedSeam) -> RepairRouteReadiness {
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    let mut readiness = match seam.kind() {
        SeamKind::PredicateBoundary
        | SeamKind::ErrorVariant
        | SeamKind::ReturnValue
        | SeamKind::FieldConstruction
        | SeamKind::MatchArm => value_route_readiness(seam, evidence),
        SeamKind::SideEffect | SeamKind::CallPresence => effect_route_readiness(seam, evidence),
    };
    apply_grip_class_ceiling(entry.class, &mut readiness);
    apply_unknown_activation_stage(entry.class, evidence, &mut readiness);
    readiness.seam_id = seam.id().as_str().to_string();
    readiness.canonical_gap_id = canonical_gap_identity(entry).map(|identity| identity.id);
    readiness.authority_boundary = REPAIR_ROUTE_AUTHORITY_BOUNDARY;
    readiness
}

fn apply_grip_class_ceiling(class: SeamGripClass, readiness: &mut RepairRouteReadiness) {
    match class {
        SeamGripClass::StronglyGripped => {
            readiness.state = RepairRouteState::AlreadyGripped;
            readiness.missing_evidence.clear();
        }
        SeamGripClass::Intentional | SeamGripClass::Suppressed => {
            readiness.state = RepairRouteState::PolicyExcluded;
            readiness.missing_evidence.clear();
        }
        SeamGripClass::ActivationUnknown
        | SeamGripClass::PropagationUnknown
        | SeamGripClass::ObservationUnknown
        | SeamGripClass::DiscriminationUnknown
        | SeamGripClass::Opaque => {
            let missing_stage = incomplete_stage_evidence(class).to_string();
            if !readiness
                .required_evidence
                .iter()
                .any(|evidence| evidence == &missing_stage)
            {
                readiness.required_evidence.push(missing_stage.clone());
            }
            if !readiness
                .missing_evidence
                .iter()
                .any(|evidence| evidence == &missing_stage)
            {
                readiness.missing_evidence.push(missing_stage);
            }
            readiness.state = RepairRouteState::StaticLimitation;
        }
        SeamGripClass::WeaklyGripped
        | SeamGripClass::Ungripped
        | SeamGripClass::ReachableUnrevealed => {}
    }
}

/// Distinct from `incomplete evidence stage: activation`: that item says the
/// chain stopped because no test reaches the code, while an unknown activation
/// stage only says static analysis could not confirm a reaching input (an
/// unresolved operand or hidden input leaves it unknown even when a test does
/// call the changed code). The wording must keep that uncertainty.
pub(crate) const UNCONFIRMED_ACTIVATION_EVIDENCE: &str = "unconfirmed evidence stage: activation";

/// #12257: a seam can be `reachable_unrevealed` while the activation stage
/// still reads unknown. The class-based ceiling no longer carries an
/// activation item for that class, but the missing list must still name the
/// activation need whenever the stage is unknown.
fn apply_unknown_activation_stage(
    class: SeamGripClass,
    evidence: &TestGripEvidence,
    readiness: &mut RepairRouteReadiness,
) {
    // Only `reachable_unrevealed` lost its activation item to the ceiling. A
    // `weakly_gripped` seam with an unknown activation stage keeps the
    // #10622 stub-route wording, so it must not pick this item up.
    if class != SeamGripClass::ReachableUnrevealed || evidence.activate.state != StageState::Unknown
    {
        return;
    }
    // A route the readiness calls ready names nothing missing: its repair card
    // would otherwise list a gap beside `repair_ready=true`.
    if readiness.is_repair_ready() {
        return;
    }
    for list in [
        &mut readiness.required_evidence,
        &mut readiness.missing_evidence,
    ] {
        if !list
            .iter()
            .any(|item| item == UNCONFIRMED_ACTIVATION_EVIDENCE)
        {
            list.push(UNCONFIRMED_ACTIVATION_EVIDENCE.to_string());
        }
    }
}

fn incomplete_stage_evidence(class: SeamGripClass) -> &'static str {
    match class {
        SeamGripClass::ActivationUnknown => "incomplete evidence stage: activation",
        SeamGripClass::PropagationUnknown => "incomplete evidence stage: propagation",
        SeamGripClass::ObservationUnknown => "incomplete evidence stage: observation",
        SeamGripClass::DiscriminationUnknown => "incomplete evidence stage: discrimination",
        SeamGripClass::Opaque => "incomplete evidence stage: opaque",
        _ => "incomplete evidence stage: unknown",
    }
}

/// The missing/required-evidence string for a discriminator kind. The one
/// producer of this format; human refusal text that needs to recognise a kind
/// goes through [`is_boundary_value_discriminator_evidence`] instead of parsing
/// the string itself.
pub(crate) fn producer_discriminator_evidence(kind: &str) -> String {
    format!("{PRODUCER_DISCRIMINATOR_EVIDENCE}: {kind}")
}

/// The `ripr agent stub --kind` spelling for a missing discriminator item
/// whose gap has a working hand-written route, if any.
pub(crate) fn stub_kind_for_missing_evidence(item: &str) -> Option<&'static str> {
    let kind = item
        .strip_prefix(PRODUCER_DISCRIMINATOR_EVIDENCE)?
        .strip_prefix(": ")?;
    match kind {
        "return_value" => Some("return_value"),
        "error_variant" => Some("error_path"),
        "boundary_value" => Some("predicate"),
        "field_value" => Some("field_construction"),
        _ => None,
    }
}

/// Whether a readiness evidence item names the boundary-value discriminator.
pub(crate) fn is_boundary_value_discriminator_evidence(item: &str) -> bool {
    item == producer_discriminator_evidence(
        RequiredDiscriminator::BoundaryValue {
            description: String::new(),
        }
        .as_str(),
    )
}

/// The seam-side twin of `check`'s boundary-observed weak-oracle gate (#10683;
/// `domain::boundary_input_observed_with_weak_oracle` is the finding side): a
/// weakly gripped predicate boundary whose activation is observed, with no
/// missing boundary fact left to name, and whose only credited related oracle
/// is a weak check on a direct, admitted existing Rust test. Returns that test:
/// the remaining work is strengthening its assertion, not writing a new test.
/// Guidance only; repair eligibility is decided by `repair_packet_eligibility`
/// and stays fail-closed (this seam has no discriminator fact, so it is never
/// repair-ready).
/// Predicate boundary whose only missing discriminator names the equality case
/// of a named constant limit (`MAX (equality boundary)`). The stub route
/// still resolves, but a related weak check is the honest next step (#22282).
pub(crate) fn boundary_weak_oracle_related_test(
    entry: &ClassifiedSeam,
    named_constant_equality_boundary_only: bool,
) -> Option<&RelatedTestGrip> {
    let evidence = &entry.evidence;
    let missing_ok = if named_constant_equality_boundary_only {
        only_named_constant_equality_boundary_gaps(&evidence.missing_discriminators)
            && named_constant_limit_boundary_input_observed(entry)
    } else {
        evidence.missing_discriminators.is_empty()
    };
    if entry.seam.kind() != SeamKind::PredicateBoundary
        || entry.class != SeamGripClass::WeaklyGripped
        || evidence.activate.state != StageState::Yes
        || !missing_ok
        // Parity with the finding-side gate: the discriminate stage must
        // itself grade the oracle weak.
        || evidence.discriminate.state != StageState::Weak
        || cross_language_oracle_visibility_unresolved(entry)
        || cross_language_test_target_unresolved(entry)
        // The activation stage aggregates observed boundary values across all
        // related tests, so with several related tests the observer of the
        // boundary input may not be the weakly asserting one. Name a test only
        // when it is the sole related test, so the observer is unambiguous;
        // otherwise withhold the claim (previous guidance applies).
        || evidence.related_tests.len() != 1
        || evidence.related_tests.iter().any(|test| {
            matches!(
                test.oracle_strength,
                OracleStrength::Strong | OracleStrength::Medium
            )
        })
    {
        return None;
    }
    evidence
        .related_tests
        .iter()
        .find(|test| {
            test.relation_reason == RelationReason::DirectOwnerCall
                && test.test_target.is_some()
                && test.oracle_strength == OracleStrength::Weak
        })
        .map(Arc::as_ref)
}

/// Shared weak-oracle pointer for stub routing and `agent stub` refusal (#10683,
/// #22282): strict boundary-observed first, then a const-named limit only when
/// a related test already supplies an input at that limit's boundary.
pub(crate) fn boundary_weak_oracle_related_test_for_routing(
    entry: &ClassifiedSeam,
) -> Option<&RelatedTestGrip> {
    boundary_weak_oracle_related_test(entry, false)
        .or_else(|| boundary_weak_oracle_related_test(entry, true))
}

fn only_named_constant_equality_boundary_gaps(
    missing: &[crate::domain::MissingDiscriminatorFact],
) -> bool {
    !missing.is_empty()
        && missing.iter().all(|fact| {
            fact.value.contains("(equality boundary)")
                || fact.reason.contains("equality-boundary case")
        })
}

/// Whether a related test already calls the owner with an input on the named
/// limit's equality boundary (the new limit or one below it), not merely with
/// some unrelated literal such as `f(100)` on `v >= MAX`.
fn named_constant_limit_boundary_input_observed(entry: &ClassifiedSeam) -> bool {
    let evidence = &entry.evidence;
    let Some(new_limit) = evidence
        .missing_discriminators
        .iter()
        .find_map(|fact| new_limit_from_missing_reason(&fact.reason))
    else {
        return false;
    };
    evidence
        .observed_values
        .iter()
        .filter_map(|fact| fact.value.parse::<i128>().ok())
        .any(|observed| observed == new_limit || observed == new_limit.saturating_sub(1))
}

fn new_limit_from_missing_reason(reason: &str) -> Option<i128> {
    let close = reason.rfind(')')?;
    let open = reason[..close].rfind('(')?;
    let inner = &reason[open + 1..close];
    let (_, value) = inner.rsplit_once(" = ")?;
    value.trim().parse().ok()
}

fn named_constant_boundary_token(value: &str) -> Option<&str> {
    let trimmed = value.strip_suffix(" (equality boundary)")?;
    (!trimmed.is_empty()).then_some(trimmed)
}

pub(crate) fn substitute_named_constant_limit(expression: &str, name: &str, limit: i128) -> String {
    let mut out = String::new();
    let mut rest = expression;
    while let Some(idx) = rest.find(name) {
        let (before, after_name) = rest.split_at(idx);
        let after = &after_name[name.len()..];
        let valid_start = before
            .chars()
            .last()
            .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        let valid_end = after
            .chars()
            .next()
            .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'));
        if valid_start && valid_end {
            out.push_str(before);
            out.push_str(&limit.to_string());
            rest = after;
        } else {
            out.push_str(before);
            out.push_str(name);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// A separating owner input for a weak-oracle route on a changed const limit,
/// when the only missing discriminator is that constant's equality boundary.
pub(crate) fn named_constant_limit_weak_oracle_input(
    entry: &ClassifiedSeam,
    changed: Option<&ChangedLineIndex>,
) -> Option<(String, i128)> {
    if boundary_weak_oracle_related_test(entry, true).is_none() {
        return None;
    }
    let fact = entry.evidence.missing_discriminators.first()?;
    let name = named_constant_boundary_token(&fact.value)?;
    let new = new_limit_from_missing_reason(&fact.reason)?;
    let expression = entry.seam.expression().trim();
    let file = crate::analysis::stable_path_text(entry.seam.file());
    let old = changed
        .and_then(|changed| old_named_const_integer_from_removed_lines(changed, &file, name))?;
    let before = substitute_named_constant_limit(expression, name, old);
    let after = substitute_named_constant_limit(expression, name, new);
    threshold_move_separating_input(&before, &after)
}

fn comparison_limit_const_name(expression: &str) -> Option<String> {
    let condition = expression.trim();
    let condition = condition.strip_prefix("if ").unwrap_or(condition).trim();
    let condition = condition.split('{').next().unwrap_or(condition).trim();
    let comparison = single_comparison(condition)?;
    for operand in [comparison.lhs.as_str(), comparison.rhs.as_str()] {
        let ident = operand.trim();
        if ident
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase() || ch == '_')
            && ident
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            return Some(ident.to_string());
        }
    }
    None
}

pub(crate) fn file_const_plain_integer(source: &str, name: &str) -> Option<i128> {
    named_const_integer_from_source(source, name).or_else(|| {
        let parse = parse_clean_source_file(source)?;
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Const::cast)
            .find(|item| item.name().is_some_and(|id| id.text() == name))
            .and_then(|item| {
                let body = item.body()?.syntax().text().to_string();
                body.trim().replace('_', "").parse().ok()
            })
    })
}

/// Separating owner input for weak-oracle routes on a changed file const
/// comparison limit, including generic boundary-observed cases (#22282).
pub(crate) fn const_comparison_limit_separating_input(
    entry: &ClassifiedSeam,
    changed: Option<&ChangedLineIndex>,
    owner_source: Option<&str>,
) -> Option<(String, i128)> {
    if let Some(pair) = named_constant_limit_weak_oracle_input(entry, changed) {
        return Some(pair);
    }
    if boundary_weak_oracle_related_test(entry, false).is_none() {
        return None;
    }
    let (changed, source) = (changed?, owner_source?);
    let name = comparison_limit_const_name(entry.seam.expression())?;
    let file = crate::analysis::stable_path_text(entry.seam.file());
    let old = old_named_const_integer_from_removed_lines(changed, &file, &name)?;
    let new = file_const_plain_integer(source, &name)?;
    let expression = entry.seam.expression().trim();
    let before = substitute_named_constant_limit(expression, &name, old);
    let after = substitute_named_constant_limit(expression, &name, new);
    threshold_move_separating_input(&before, &after)
}

/// Whether the weak discriminate stage is the owner-value-masked reading
/// (#15071): the assertion does not compare the owner call's own value.
pub(crate) fn owner_value_masked_weak_oracle(entry: &ClassifiedSeam) -> bool {
    entry
        .evidence
        .discriminate
        .summary
        .contains(super::test_grip_evidence::OWNER_VALUE_MASKED_SEAM_NOTE)
}

fn value_route_readiness(seam: &RepoSeam, evidence: &TestGripEvidence) -> RepairRouteReadiness {
    let discriminator_evidence =
        producer_discriminator_evidence(seam.required_discriminator().as_str());
    let mut required = vec![
        discriminator_evidence.clone(),
        SAFE_TEST_TARGET_EVIDENCE.to_string(),
    ];
    let has_discriminator = has_exact_discriminator(seam, evidence);
    let selected_test_target = existing_test_target(evidence, false);
    let admission = evidence.new_test_target.as_ref();
    let target_selection = value_target_selection(
        selected_test_target.as_ref(),
        admission,
        &evidence.related_tests,
    );
    let has_safe_target = !matches!(target_selection, RepairTargetSelection::Missing);
    // Asked only of a route that is ready otherwise: one that already misses
    // something keeps the reason it had.
    let limit_open = has_discriminator
        && has_safe_target
        && returned_comparison_leaves_its_limit_open(seam, evidence);
    let state = if has_discriminator && has_safe_target && !limit_open {
        RepairRouteState::Ready
    } else {
        RepairRouteState::StaticLimitation
    };
    let mut present_evidence = Vec::new();
    if has_discriminator {
        present_evidence.push(discriminator_evidence.clone());
    }
    if has_safe_target {
        present_evidence.push(SAFE_TEST_TARGET_EVIDENCE.to_string());
        if matches!(target_selection, RepairTargetSelection::Proposed(_))
            && let Some(admission) = admission
        {
            present_evidence.push(admission.present_reason().to_string());
        }
    }
    let mut missing_evidence = Vec::new();
    if !has_discriminator {
        missing_evidence.push(discriminator_evidence);
    }
    if !has_safe_target {
        missing_evidence.push(SAFE_TEST_TARGET_EVIDENCE.to_string());
        if let Some(reason) = admission.and_then(NewTestTargetAdmission::missing_reason) {
            missing_evidence.push(reason);
        }
    }
    if limit_open {
        let boundary = producer_discriminator_evidence("boundary_value");
        required.push(boundary.clone());
        missing_evidence.push(boundary);
    }
    RepairRouteReadiness {
        state,
        seam_id: String::new(),
        canonical_gap_id: None,
        required_evidence: required,
        present_evidence,
        missing_evidence,
        target_selection,
        test_target: selected_test_target,
        proposed_oracle: Some(oracle_for_seam(seam.kind())),
        current_oracle: current_oracle(evidence, false, true),
        authority_boundary: REPAIR_ROUTE_AUTHORITY_BOUNDARY,
    }
}

/// #23030: a returned ordering comparison (`s.len() >= 8`) that a test already
/// reaches. Any exact check of the result closes the return-value seam, also
/// one far from the limit that passes before and after the change, so a repair
/// started here can end as improved with the limit unchecked. The predicate
/// seam on the same line owns the limit and its own start. With no test
/// reaching the code, the first test of it stays a repair.
fn returned_comparison_leaves_its_limit_open(seam: &RepoSeam, evidence: &TestGripEvidence) -> bool {
    seam.kind() == SeamKind::ReturnValue
        && evidence.reach.state != StageState::No
        && crate::analysis::classify::returns_ordering_comparison(seam.expression())
}

fn effect_route_readiness(seam: &RepoSeam, evidence: &TestGripEvidence) -> RepairRouteReadiness {
    let mut required_evidence = vec![
        "known production owner/caller".to_string(),
        "exact effect or call target".to_string(),
        "producer-owned test symbol".to_string(),
        "direct owner relationship".to_string(),
        "observable sink localization".to_string(),
    ];
    let mut present_evidence = Vec::new();
    let mut missing_evidence = Vec::new();

    if seam.owner().trim().is_empty() {
        missing_evidence.push("known production owner/caller".to_string());
    } else {
        present_evidence.push("known production owner/caller".to_string());
    }

    let target_is_exact = match (
        seam.kind(),
        seam.required_discriminator(),
        seam.expected_sink(),
    ) {
        (
            SeamKind::CallPresence,
            RequiredDiscriminator::CallSite { target },
            ExpectedSink::SideEffect,
        ) => !target.trim().is_empty(),
        (
            SeamKind::SideEffect,
            RequiredDiscriminator::Effect { sink },
            ExpectedSink::SideEffect,
        ) => !sink.trim().is_empty(),
        _ => false,
    };
    if target_is_exact {
        present_evidence.push("exact effect or call target".to_string());
    } else {
        missing_evidence.push("exact effect or call target".to_string());
    }

    let related = direct_owner_related_test(evidence);
    let target_related = direct_owner_related_test_with_target(evidence);
    let test_target = target_related.and_then(|test| test.test_target.clone());
    if test_target.is_some() {
        present_evidence.push("producer-owned test symbol".to_string());
    } else {
        missing_evidence.push("producer-owned test symbol".to_string());
    }
    if related.is_some() {
        present_evidence.push("direct owner relationship".to_string());
    } else {
        missing_evidence.push("direct owner relationship".to_string());
    }

    let current = target_related.map(|test| test.oracle_kind.clone());
    let current_strength = target_related.map(|test| test.oracle_strength.clone());
    let stages_localize_sink = matches!(
        (
            &evidence.reach.state,
            &evidence.activate.state,
            &evidence.propagate.state
        ),
        (StageState::Yes, StageState::Yes, StageState::Yes)
    );
    if stages_localize_sink {
        present_evidence.push("observable sink localization".to_string());
    } else {
        missing_evidence.push("observable sink localization".to_string());
    }
    // #11402: a push into a plain collection the test holds is checked by
    // comparing that collection's exact contents, not by a mock expectation.
    // The route proposes that check only for a changed pushed value (the
    // side-effect seam) followed to a fresh local the test reads back by a
    // count that pins the single push; every other followed push fails
    // closed, so no start proposes the wrong kind of check.
    let contents_check_needed = stages_localize_sink
        && crate::analysis::classify::direct_collection_mutation_receiver(seam.expression())
            .is_some();
    let contents_check_proposed = contents_check_needed
        && seam.kind() == SeamKind::SideEffect
        && evidence.follows_push_to_counted_local();
    if contents_check_needed {
        required_evidence.push(COLLECTION_CONTENTS_CHECK_EVIDENCE.to_string());
        if contents_check_proposed {
            present_evidence.push(COLLECTION_CONTENTS_CHECK_EVIDENCE.to_string());
        } else {
            missing_evidence.push(COLLECTION_CONTENTS_CHECK_EVIDENCE.to_string());
        }
    }

    let current_mock_is_strong = current.as_ref() == Some(&OracleKind::MockExpectation)
        && current_strength.as_ref() == Some(&OracleStrength::Strong)
        && evidence.observe.state == StageState::Yes
        && evidence.discriminate.state == StageState::Yes;
    let route_is_localized = missing_evidence.is_empty();
    let state = if current_mock_is_strong && route_is_localized {
        RepairRouteState::AlreadyGripped
    } else if route_is_localized {
        RepairRouteState::Ready
    } else {
        RepairRouteState::StaticLimitation
    };

    required_evidence.push("current observation may be absent or weak".to_string());
    if current_mock_is_strong {
        present_evidence.push("strong current MockExpectation".to_string());
    } else {
        present_evidence.push("current observation is absent or weak".to_string());
    }

    RepairRouteReadiness {
        state,
        seam_id: String::new(),
        canonical_gap_id: None,
        required_evidence,
        present_evidence,
        missing_evidence,
        target_selection: test_target
            .clone()
            .map(RepairTargetSelection::Existing)
            .unwrap_or(RepairTargetSelection::Missing),
        test_target,
        // No mock is proposed where the needed check is a contents check;
        // the contents check itself is proposed only where it is present.
        proposed_oracle: if contents_check_needed {
            contents_check_proposed.then_some(OracleKind::WholeObjectEquality)
        } else {
            Some(OracleKind::MockExpectation)
        },
        current_oracle: current,
        authority_boundary: REPAIR_ROUTE_AUTHORITY_BOUNDARY,
    }
}

fn has_exact_discriminator(seam: &RepoSeam, evidence: &TestGripEvidence) -> bool {
    evidence
        .missing_discriminators
        .iter()
        .any(|fact| discriminator_fact_matches(seam.required_discriminator(), &fact.value))
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum DiscriminatorCompatibilityKey {
    Comparison {
        left: String,
        operator: String,
        right: String,
    },
    EqualityBoundary {
        right: String,
    },
    Exact {
        kind: &'static str,
        value: String,
    },
}

fn discriminator_fact_matches(required: &RequiredDiscriminator, fact: &str) -> bool {
    let Some(required_key) = required_discriminator_key(required) else {
        return false;
    };
    let Some(fact_key) = fact_discriminator_key(required, fact) else {
        return false;
    };
    match (required_key, fact_key) {
        (
            DiscriminatorCompatibilityKey::Comparison {
                left: required_left,
                operator: required_operator,
                right: required_right,
            },
            DiscriminatorCompatibilityKey::Comparison {
                left: fact_left,
                operator: fact_operator,
                right: fact_right,
            },
        ) if required_operator == fact_operator => {
            required_left == fact_left && required_right == fact_right
        }
        (
            DiscriminatorCompatibilityKey::Comparison {
                left: required_left,
                right: required_right,
                ..
            },
            DiscriminatorCompatibilityKey::Comparison {
                left: fact_left,
                operator: fact_operator,
                right: fact_right,
            },
        ) => fact_operator == "==" && required_left == fact_left && required_right == fact_right,
        (
            DiscriminatorCompatibilityKey::Comparison { right, .. },
            DiscriminatorCompatibilityKey::EqualityBoundary { right: fact_right },
        ) => right == fact_right,
        (
            DiscriminatorCompatibilityKey::Exact {
                kind: required_kind,
                value: required_value,
            },
            DiscriminatorCompatibilityKey::Exact {
                kind: fact_kind,
                value: fact_value,
            },
        ) => required_kind == fact_kind && required_value == fact_value,
        _ => false,
    }
}

fn required_discriminator_key(
    required: &RequiredDiscriminator,
) -> Option<DiscriminatorCompatibilityKey> {
    match required {
        RequiredDiscriminator::BoundaryValue { description } => {
            let (left, operator, right) = comparison_parts(description)?;
            Some(DiscriminatorCompatibilityKey::Comparison {
                left,
                operator,
                right,
            })
        }
        RequiredDiscriminator::ReturnValue { description } => {
            exact_key("return_value", description)
        }
        RequiredDiscriminator::ErrorVariant { variant } => exact_key("error_variant", variant),
        RequiredDiscriminator::MatchArmTaken { arm } => exact_key("match_arm", arm),
        RequiredDiscriminator::FieldValue { field } => exact_key("field_value", field),
        RequiredDiscriminator::Effect { sink } => exact_key("effect", sink),
        RequiredDiscriminator::CallSite { target } => exact_key("call_site", target),
    }
}

fn fact_discriminator_key(
    required: &RequiredDiscriminator,
    fact: &str,
) -> Option<DiscriminatorCompatibilityKey> {
    match required {
        RequiredDiscriminator::BoundaryValue { .. } => {
            if let Some((left, operator, right)) = comparison_parts(fact) {
                return Some(DiscriminatorCompatibilityKey::Comparison {
                    left,
                    operator,
                    right,
                });
            }
            let trimmed = fact.trim();
            let right = trimmed
                .strip_suffix(" (equality boundary)")
                .or_else(|| trimmed.strip_suffix(" (boundary value)"))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(normalize_discriminator_text)?;
            Some(DiscriminatorCompatibilityKey::EqualityBoundary { right })
        }
        RequiredDiscriminator::ReturnValue { .. } => exact_key("return_value", fact),
        RequiredDiscriminator::ErrorVariant { .. } => exact_key("error_variant", fact),
        RequiredDiscriminator::MatchArmTaken { .. } => exact_key("match_arm", fact),
        RequiredDiscriminator::FieldValue { .. } => exact_key("field_value", fact),
        RequiredDiscriminator::Effect { .. } => exact_key("effect", fact),
        RequiredDiscriminator::CallSite { .. } => exact_key("call_site", fact),
    }
}

fn exact_key(kind: &'static str, value: &str) -> Option<DiscriminatorCompatibilityKey> {
    let value = normalize_discriminator_text(value);
    (!value.is_empty()).then_some(DiscriminatorCompatibilityKey::Exact { kind, value })
}

fn comparison_parts(value: &str) -> Option<(String, String, String)> {
    for operator in [" >= ", " <= ", " == ", " != ", " > ", " < "] {
        if let Some((left, right)) = value.split_once(operator) {
            let left = normalize_discriminator_text(left);
            let right = normalize_discriminator_text(right);
            if !left.is_empty() && !right.is_empty() {
                return Some((left, operator.trim().to_string(), right));
            }
        }
    }
    None
}

fn normalize_discriminator_text(value: &str) -> String {
    // Source identities are case-sensitive, including literal contents.
    // Only surrounding formatting whitespace may be discarded.
    value.trim().to_string()
}

fn direct_owner_related_test(evidence: &TestGripEvidence) -> Option<&RelatedTestGrip> {
    evidence
        .related_tests
        .iter()
        .find(|test| test.relation_reason == crate::domain::RelationReason::DirectOwnerCall)
        .map(Arc::as_ref)
}

fn direct_owner_related_test_with_target(evidence: &TestGripEvidence) -> Option<&RelatedTestGrip> {
    evidence
        .related_tests
        .iter()
        .find(|test| {
            test.relation_reason == crate::domain::RelationReason::DirectOwnerCall
                && test.test_target.is_some()
                && super::test_grip_evidence::related_test_is_example_to_follow(test)
        })
        .map(Arc::as_ref)
}

fn value_target_selection(
    existing: Option<&TestTargetEvidence>,
    admission: Option<&NewTestTargetAdmission>,
    related_tests: &[Arc<RelatedTestGrip>],
) -> RepairTargetSelection {
    if let Some(existing) = existing {
        return RepairTargetSelection::Existing(existing.clone());
    }
    // A DirectOwnerCall observer that failed target admission occupies the
    // existing-test slot. Falling through to Proposed would keep a repair
    // packet after authority refused the test we already found. Advisory
    // relations never supplied a suitable Existing target, so they must not
    // block an independently admitted producer-owned proposal.
    if related_tests.iter().any(|test| {
        test.relation_reason == RelationReason::DirectOwnerCall && test.test_target.is_none()
    }) {
        return RepairTargetSelection::Missing;
    }
    if let Some(proposal) = admission.and_then(|admission| admission.proposal.clone()) {
        if !matches!(
            proposal.kind,
            NewTestKind::Integration | NewTestKind::InlineUnit
        ) || proposal.provenance != NewTestProposalProvenance::ProducerOwned
        {
            return RepairTargetSelection::Missing;
        }
        return RepairTargetSelection::Proposed(proposal);
    }
    RepairTargetSelection::Missing
}

fn existing_test_target(
    evidence: &TestGripEvidence,
    require_direct_owner: bool,
) -> Option<TestTargetEvidence> {
    evidence
        .related_tests
        .iter()
        .find(|test| {
            (!require_direct_owner
                || test.relation_reason == crate::domain::RelationReason::DirectOwnerCall)
                && test.test_target.is_some()
                && super::test_grip_evidence::related_test_is_example_to_follow(test)
        })
        .and_then(|test| test.test_target.clone())
}

fn current_oracle(
    evidence: &TestGripEvidence,
    require_direct_owner: bool,
    require_test_target: bool,
) -> Option<OracleKind> {
    evidence
        .related_tests
        .iter()
        .find(|test| {
            (!require_direct_owner
                || test.relation_reason == crate::domain::RelationReason::DirectOwnerCall)
                && (!require_test_target || test.test_target.is_some())
                && super::test_grip_evidence::related_test_is_example_to_follow(test)
        })
        .map(|test| test.oracle_kind.clone())
}

fn oracle_for_seam(kind: SeamKind) -> OracleKind {
    match kind {
        SeamKind::ErrorVariant => OracleKind::ExactErrorVariant,
        SeamKind::SideEffect | SeamKind::CallPresence => OracleKind::MockExpectation,
        _ => OracleKind::ExactValue,
    }
}

/// Whether a binding/FFI or external-language surface leaves the oracle
/// path unresolved from Rust static evidence. Pure producer fact over the
/// classified seam; moved up from `output::evidence_record` so the
/// repair-packet eligibility authority owns it.
pub(crate) fn cross_language_oracle_visibility_unresolved(entry: &ClassifiedSeam) -> bool {
    if !entry.class.is_headline_eligible() && !matches!(entry.class, SeamGripClass::Opaque) {
        return false;
    }

    if has_external_language_related_test(entry) {
        return true;
    }

    cross_language_surface_hint(entry) && !has_rust_related_test(entry)
}

/// Whether a binding/FFI or external-language surface leaves the safe
/// repair test target unresolved. Pure producer fact over the classified
/// seam; moved up from `output::evidence_record` so the repair-packet
/// eligibility authority owns it.
pub(crate) fn cross_language_test_target_unresolved(entry: &ClassifiedSeam) -> bool {
    if !entry.class.is_headline_eligible() && !matches!(entry.class, SeamGripClass::Opaque) {
        return false;
    }

    (has_external_language_related_test(entry) || cross_language_surface_hint(entry))
        && !has_rust_side_target_context(entry)
}

fn has_rust_related_test(entry: &ClassifiedSeam) -> bool {
    entry
        .evidence
        .related_tests
        .iter()
        .any(|test| related_test_is_rust(test))
}

fn has_rust_side_target_context(entry: &ClassifiedSeam) -> bool {
    entry.evidence.related_tests.iter().any(|test| {
        related_test_is_rust(test)
            && matches!(
                test.relation_reason,
                RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall
            )
    })
}

fn related_test_is_rust(test: &RelatedTestGrip) -> bool {
    test.file
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
}

fn has_external_language_related_test(entry: &ClassifiedSeam) -> bool {
    entry.evidence.related_tests.iter().any(|test| {
        test.file
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(is_external_language_extension)
    })
}

// One shared inventory, not a private list: #4094 routed `.mts`/`.cts` into the
// TypeScript adapter, so a modern related test is cross-language evidence here
// exactly like a `.ts` one. The TS/JS family consumes the routed extension
// authority from `analysis::language::router`, the same owner the router itself
// and the agent packet projection read; the remaining bridge languages keep
// their historical lowercase fold here. See
// `tests::external_language_test_extensions_cover_bridge_language_families` and
// `tests::modern_ts_related_tests_keep_the_repair_packet_fail_closed`.
fn is_external_language_extension(extension: &str) -> bool {
    let extension = extension.to_ascii_lowercase();
    // #4116: the TS/JS family consumes the shared extension authority; the
    // remaining bridge languages keep their historical lowercase fold.
    crate::analysis::is_ts_js_source_extension(&extension)
        || matches!(
            extension.as_str(),
            "py" | "rb" | "java" | "c" | "cc" | "cpp" | "cxx" | "swift" | "kt" | "kts"
        )
}

fn cross_language_surface_hint(entry: &ClassifiedSeam) -> bool {
    // Stable slash separators, identical to `output::path::display_path`;
    // inlined here so `analysis` does not depend on `output`.
    let file = entry
        .seam
        .file()
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let owner = entry.seam.owner().to_ascii_lowercase();
    let expression = entry.seam.expression().to_ascii_lowercase();

    path_has_cross_language_segment(&file)
        || text_has_cross_language_marker(&owner)
        || text_has_cross_language_marker(&expression)
}

fn path_has_cross_language_segment(file: &str) -> bool {
    let normalized = file.replace('\\', "/");
    normalized.split('/').any(|segment| {
        matches!(
            segment,
            "ffi"
                | "binding"
                | "bindings"
                | "napi"
                | "neon"
                | "wasm"
                | "wasm_bindgen"
                | "pyo3"
                | "python"
                | "jni"
                | "uniffi"
                | "cxx"
                | "node"
                | "jsc"
                | "javascriptcore"
        )
    })
}

fn text_has_cross_language_marker(text: &str) -> bool {
    const TOKEN_MARKERS: &[&str] = &[
        "from_js",
        "to_js",
        "jsvalue",
        "js_value",
        "napi",
        "wasm_bindgen",
        "extern_c",
        "no_mangle",
        "export_name",
        "ffi",
        "pyo3",
        "node_api",
        "jni",
        "uniffi",
    ];
    let has_token_marker = text
        .split(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .filter(|token| !token.is_empty())
        .any(|token| {
            TOKEN_MARKERS.iter().any(|marker| {
                token == *marker
                    || token.starts_with(marker)
                        && token.as_bytes().get(marker.len()) == Some(&b'_')
            })
        });

    has_token_marker
        || text.contains("jsc::")
        || text.contains("javascriptcore")
        || text.contains("extern \"c\"")
        || text.contains("cxx::bridge")
        || text.starts_with("python::")
        || text.contains("::python::")
}

/// #12711: a changed push into a `&mut Vec` parameter whose related test
/// reads it back by a pinning count (the route proposes the contents check
/// while the class allows it), with grip `class`, for card-level tests.
#[cfg(test)]
pub(crate) fn marked_push_seam_for_tests(class: SeamGripClass) -> ClassifiedSeam {
    let mut entry = tests::push_seam(SeamKind::SideEffect, true);
    entry.class = class;
    entry
}

#[cfg(test)]
mod tests;
