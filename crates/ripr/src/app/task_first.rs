//! Task-first repair selection services (#6305).
//!
//! The `ripr repair` / `ripr continue` façade decides here; the CLI adapter
//! only parses arguments and renders the outcome. Item discovery reuses the
//! classified-seam inventory and the repair-packet eligibility flip, the
//! start/stop decision goes through the shared #6304 selector, and attempt
//! selection reuses the attempt inventory. Nothing here mints lifecycle,
//! currentness, cage, or receipt facts: the attempt authority keeps those.

mod unparsed_change;

use std::path::Path;

use crate::agent::artifact::current_git_head;
use crate::agent::command_specs::repair_start_command_spec;
use crate::agent::loop_commands::{bound_root, root_path_display, shell_arg};
use crate::analysis::canonical_gap::{
    canonical_gap_identity, probe_id_names_seam, producer_gap_id_names_seam,
};
use crate::analysis::repair_route::{
    RepairPacketIneligibility, humanize_evidence, loop_header_range_bound_probe,
    repair_packet_eligibility,
};
use crate::analysis::test_stub::{
    SAME_BOUNDARY_OUTPUT_GUIDANCE, TestStubRefusal, rust_test_stub_for_selected_classified_seam,
};
use crate::app::agent_brief::AgentBriefPolicy;
use crate::app::agent_status::{AgentAttemptStatusReport, build_agent_attempt_status};
use crate::app::repair_attempt::{
    RepairAttemptId, RepairAttemptInventoryEntry, RepairAttemptManifest, RepairAttemptState,
    find_manifest_artifact_by_role, inventory_repair_attempts_from,
    load_repair_attempt_manifest_from,
};
use crate::app::repair_card::command_effect_label;
use crate::config::load_for_root;
use crate::domain::{
    CanonicalNextActionV1, CommandRole, CommandSpec, NextActionClass, NextActionCurrentness,
    NextActionDiffSource, NextActionInput, NextActionProducer, NextActionStop,
    current_command_platform, select_canonical_next_action,
};

/// What `ripr repair` without an item resolved to: the single seam to
/// start, the canonical action naming what to do instead, or the honest
/// no-eligible-seam outcome. The last case is producer-owned prose rather
/// than a canonical action: with no suitable subject the selector's
/// anti-invention law leaves nothing to bind.
pub(crate) enum RepairStartDecision {
    Start {
        seam_id: String,
    },
    /// The canonical action, plus one plain description per listed candidate
    /// (file:line, the changed code and what a test must check) when the
    /// action is a selection, so the stop never shows bare ids (#10978) or two
    /// candidates that read the same (#11111).
    Action(Box<CanonicalNextActionV1>, Vec<RepairCandidateNote>),
    NoEligible {
        total_seams: usize,
        /// What the outcome says about the change itself, so the closing
        /// next step agrees with `ripr check`.
        change: NoEligibleChange,
        /// Distinct ineligibility reasons rendered in the bounded list.
        reasons: Vec<String>,
        /// The total count of distinct ineligibility reasons across the
        /// visible seams (#8728). Greater than `reasons.len()` when the
        /// bounded list was truncated; the renderer discloses the
        /// remainder instead of presenting three as the whole story.
        reasons_total: usize,
    },
}

/// What a no-eligible outcome says about the change a bare `ripr check` would
/// read, so the closing next step agrees with check instead of one generic
/// route (#11111 burn-down).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NoEligibleChange {
    /// Every spot on the changed lines is already checked by existing tests:
    /// check reports nothing to repair.
    AlreadyChecked,
    /// The changed Rust lines touch no code a repair can start on.
    NoRepairableCode,
    /// The changed Rust lines are in a file with a syntax error, so no spot in
    /// it could be read and no test can run yet (#23085).
    Unparsed,
    /// A spot on the changed lines is still open but cannot start a repair;
    /// each reason says what it needs, so the next step is to write that test
    /// by hand (#12861).
    OpenOnChange,
    /// No diff was read, so nothing can be said about the change.
    Other,
}

/// Producer-owned facts for one repair-start decision. [`decide_repair_start`]
/// takes these directly so the decision law is unit-testable without a
/// checkout; [`resolve_repair_start`] gathers them from the live authorities.
pub(crate) struct RepairStartFacts<'a> {
    /// The caller-bound root display; the selector copies it verbatim.
    pub(crate) root_display: &'a str,
    /// Eligible seam IDs in inventory order.
    pub(crate) eligible_ids: &'a [String],
    /// Visible seams overall, eligible or not.
    pub(crate) total_seams: usize,
    /// Distinct ineligibility reasons across the visible seams, bounded by
    /// the gatherer. Empty when every visible seam is eligible.
    pub(crate) ineligible_reasons: &'a [String],
    /// The total count of distinct ineligibility reasons across the
    /// visible seams, tracked alongside the bounded list so a truncated
    /// list can disclose its remainder (#8728).
    pub(crate) ineligible_reasons_total: usize,
    /// The current HEAD, when it could be read.
    pub(crate) head: Option<&'a str>,
    /// One plain description per eligible seam, aligned with `eligible_ids`
    /// (empty when the gatherer has none): where the change is and what it is.
    pub(crate) candidate_notes: &'a [RepairCandidateNote],
    /// The before-phase command for the single candidate, if any. Ignored
    /// unless exactly one seam is eligible.
    pub(crate) start_spec: Option<&'a CommandSpec>,
    /// What a no-eligible outcome says about the change.
    pub(crate) change: NoEligibleChange,
}

/// Decide whether `ripr repair` without an item may start. Exactly one
/// eligible seam with a fresh HEAD offers the start command; several yield
/// a bounded selection through the shared selector, which owns the class
/// in both cases; zero yields the honest producer-owned outcome below.
pub(crate) fn decide_repair_start(
    facts: &RepairStartFacts<'_>,
) -> Result<RepairStartDecision, String> {
    if facts.eligible_ids.is_empty() {
        return Ok(RepairStartDecision::NoEligible {
            total_seams: facts.total_seams,
            change: facts.change,
            reasons: facts.ineligible_reasons.to_vec(),
            reasons_total: facts.ineligible_reasons_total,
        });
    }
    let single = facts.eligible_ids.len() == 1;
    let (item_id, candidates, offered) = if single {
        (facts.eligible_ids[0].clone(), Vec::new(), facts.start_spec)
    } else {
        (String::new(), facts.eligible_ids.to_vec(), None)
    };
    let detail_route = format!("ripr pilot --root {}", shell_arg(facts.root_display));
    let restart_route = format!("ripr repair --root {}", shell_arg(facts.root_display));
    let transition_from = if single {
        "one_eligible_seam"
    } else {
        "several_eligible_seams"
    };
    let head = facts.head.map(str::to_string);
    let item_candidate_labels = if single {
        Vec::new()
    } else {
        facts
            .candidate_notes
            .iter()
            .map(|note| format!("{} `{}`", note.location, note.code))
            .collect()
    };
    let action = select_canonical_next_action(&NextActionInput {
        producer: NextActionProducer::RepairStart,
        root: facts.root_display.to_string(),
        // The inventory walks the live tree, so the decision's evidence
        // source is the working tree at the observed HEAD.
        diff_source: NextActionDiffSource::WorkingTree { head: head.clone() },
        item_id,
        check_item: None,
        card_item: None,
        item_candidates: candidates,
        item_candidate_labels,
        attempts: Vec::new(),
        // The evidence was just gathered at this HEAD: expected and observed
        // bind together, like the card's snapshot. An unreadable HEAD stays
        // unbound and the executable tail refuses honestly.
        currentness: NextActionCurrentness {
            head_expected: head.clone(),
            head_observed: head,
            config_expected: None,
            config_observed: None,
        },
        offered_command: offered,
        // The eligibility flip admitted the single candidate; the before
        // driver adjudicates finally at run time.
        route_admitted: true,
        route_refusal: None,
        missing_input: None,
        platform: current_command_platform(),
        limitation: None,
        limitation_route: None,
        detail_route,
        transition_from: transition_from.to_string(),
        transition_to: offered.map(|_| command_effect_label(CommandRole::RepairStart).to_string()),
        restart_route,
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: None,
        pilot_delegation: None,
        alternatives: Vec::new(),
        limitations: Vec::new(),
    })?;
    if action.action_class() == NextActionClass::RunCommand {
        let seam_id = action
            .subject()
            .item
            .clone()
            .ok_or_else(|| "repair-start decision bound no subject; this is a ripr bug, report it with the command you ran".to_string())?;
        return Ok(RepairStartDecision::Start { seam_id });
    }
    // Describe exactly the candidates the stop lists, in the stop's order; its
    // own total and remainder disclosure covers the rest.
    let stop_ids: &[String] = match action.stop() {
        Some(NextActionStop::SelectItem { candidates, .. }) => candidates,
        _ => &[],
    };
    let described = notes_for_stop_ids(stop_ids, facts.eligible_ids, facts.candidate_notes);
    Ok(RepairStartDecision::Action(Box::new(action), described))
}

/// The description of each id the stop lists, looked up by id in the eligible
/// inventory (`notes` is aligned with `eligible_ids`) and kept in the stop's
/// order, so a description can never belong to a different candidate than the
/// id beside it. An id with no description is skipped.
fn notes_for_stop_ids<T: Clone>(
    stop_ids: &[String],
    eligible_ids: &[String],
    notes: &[T],
) -> Vec<T> {
    stop_ids
        .iter()
        .filter_map(|id| {
            let position = eligible_ids.iter().position(|eligible| eligible == id)?;
            notes.get(position).cloned()
        })
        .collect()
}

/// What kind of refusal the repair gate gave, so a caller never explains an
/// already-gripped seam with advice meant for a weak one (#8766).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RefusalKind {
    /// The seam's existing tests already check it on current static evidence.
    AlreadyGripped,
    /// The repair route is not ready for an automated start; the remaining
    /// work is strengthening the related test by hand.
    RouteNotReady,
    /// Any other refusal (policy omission, cross-language limits, a class
    /// that is not a headline target, no editable test target, ...): the
    /// reason is stated as is, with no claim about what to do by hand.
    Other,
    /// The gate could not decide.
    Unverified,
}

/// The workspace a refusal is worded for: where its sources live and whether
/// an emitted next command names it with `--root`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RefusalRoot<'a> {
    source: Option<&'a Path>,
    name_in_commands: bool,
}

impl<'a> RefusalRoot<'a> {
    /// The CLI: read sources under `root` and name it in next commands.
    pub(crate) fn named(root: &'a Path) -> Self {
        Self {
            source: Some(root),
            name_in_commands: true,
        }
    }

    /// The MCP server: read sources under `root`, but next commands already
    /// run relative to it, so no `--root` is worded into them.
    pub(crate) fn implicit(root: Option<&'a Path>) -> Self {
        Self {
            source: root,
            name_in_commands: false,
        }
    }

    fn command_root(self) -> Option<&'a Path> {
        self.source.filter(|_| self.name_in_commands)
    }
}

/// The one repair-admission gate, shared by the auto selector and the
/// explicit-subject resolver: a seam may start only when the producer-owned
/// packet flip is eligible and the brief policy does not omit its class.
/// Returns the refusal kind and the reason naming why the seam may not start
/// (the eligibility label, or the policy omission when the flip is eligible),
/// with the eligibility reason taking precedence over the omission.
fn repair_refusal(
    entry: &crate::analysis::ClassifiedSeam,
    policy: AgentBriefPolicy<'_>,
    root: RefusalRoot<'_>,
) -> Option<(RefusalKind, String)> {
    let eligibility = repair_packet_eligibility(entry);
    if !eligibility.eligible() {
        return eligibility.ineligibility.map(|reason| {
            let label = ineligibility_label(reason);
            // #8766: an already-gripped seam has nothing left to repair;
            // say so instead of the bare "not a headline repair target".
            if reason == RepairPacketIneligibility::ClassNotHeadlineEligible
                && entry.class == crate::analysis::seams::SeamGripClass::StronglyGripped
            {
                (RefusalKind::AlreadyGripped, GRIPPED_SPOT_REASON.to_string())
            } else if reason == RepairPacketIneligibility::ClassNotHeadlineEligible
                && let Some(guidance) = opaque_reach_guidance(entry)
            {
                (RefusalKind::Other, guidance)
            } else if reason == RepairPacketIneligibility::RouteNotReady {
                // Name the evidence the route still needs, not just the gate
                // verdict: "repair route not ready" alone sends the reader
                // hunting for what to strengthen (#9604). The agent
                // card's readiness line names the same evidence; this one words
                // the two test-link codes plainly (#20589).
                // #10683: when a related test already reaches the boundary and
                // only its assertion is weak, reuse `check`'s wording and point
                // at that test: no internal evidence jargon, no new test.
                if let [only] = eligibility.readiness.missing_evidence.as_slice()
                    && is_boundary_value_discriminator(only)
                    && let Some(guidance) = weak_oracle_guidance(entry)
                {
                    return (RefusalKind::RouteNotReady, format!("{label}: {guidance}"));
                }
                // #10644: the refusal reads on a human surface, so name each
                // missing fact in plain words; the machine readiness strings
                // behind it stay internal.
                let label = route_not_ready_reason(
                    entry,
                    label,
                    &eligibility.readiness.missing_evidence,
                    root,
                );
                (RefusalKind::RouteNotReady, label)
            } else if reason == RepairPacketIneligibility::ClassNotHeadlineEligible
                && entry.class == crate::analysis::seams::SeamGripClass::Opaque
            {
                // An opaque seam: name what ripr could not establish instead
                // of "this kind of finding". The `*_unknown` classes are
                // headline classes, so they never reach this branch.
                (RefusalKind::Other, OPAQUE_SPOT_REASON.to_string())
            } else {
                (RefusalKind::Other, label.to_string())
            }
        });
    }
    if let Some(reason) = policy.omission_reason_for_class(entry.class, Some(entry.seam.file())) {
        return Some((RefusalKind::Other, reason));
    }
    // #14084: the before phase selects its seam through the agent brief, which
    // withholds a gap-class seam whose evidence is unknown or opaque at a
    // stage. The route readiness above does not read every stage, so without
    // this the picker and `ripr check` offered a start the before phase then
    // refused. The brief's own predicate decides; this only words it.
    if super::agent_brief::agent_brief_withholds(entry, policy) {
        return Some((RefusalKind::Other, evidence_limited_reason(entry)));
    }
    proposal_start_refusal(entry, &eligibility.readiness)
}

/// The refusal for a gap-class seam the agent brief withholds because one of
/// its evidence stages is unknown or opaque (#14084). It names the first such
/// stage in plain words; wording only, the brief owns the decision.
fn evidence_limited_reason(entry: &crate::analysis::ClassifiedSeam) -> String {
    use crate::domain::StageState;
    let evidence = &entry.evidence;
    let unclear = [
        (&evidence.reach, "whether a test runs this code"),
        (
            &evidence.activate,
            "which test input makes this change take effect",
        ),
        (
            &evidence.propagate,
            "whether the changed value reaches a result a test can check",
        ),
        (&evidence.observe, "whether a test reads the changed result"),
        (
            &evidence.discriminate,
            "whether an existing assertion would notice the change",
        ),
    ]
    .into_iter()
    .find(|(stage, _)| matches!(stage.state, StageState::Unknown | StageState::Opaque))
    .map_or("what a test would have to check here", |(_, what)| what);
    format!(
        "ripr does not start an automatic repair here because it cannot tell from reading the code {unclear}; write the test by hand"
    )
}

/// #12867 / #13203 A0: the start publishes an attempt and then renders the
/// handoff card, which cannot name the workspace without an admitted test
/// target or a producer-owned proposal that carries the identity. A start whose
/// card cannot be produced leaves an attempt with nothing to act on, so the
/// gate refuses it up front, through the card's own identity rule.
///
/// A proposal is startable only when the attempt can enforce an edit cage on
/// it: the packet's recommended test must be the proposal's own file (a new
/// test surface, or the one governed inline module). Otherwise the packet is
/// inspection-only and the start would publish an attempt whose before phase
/// fails on the cage policy.
pub(super) fn proposal_start_refusal(
    entry: &crate::analysis::ClassifiedSeam,
    readiness: &crate::analysis::repair_route::RepairRouteReadiness,
) -> Option<(RefusalKind, String)> {
    let no_target = || {
        Some((
            RefusalKind::RouteNotReady,
            NO_TEST_TARGET_REASON.to_string(),
        ))
    };
    if super::repair_card_handoff::workspace_identity_for(entry, readiness).is_err() {
        return no_target();
    }
    if let crate::analysis::repair_route::RepairTargetSelection::Proposed(proposal) =
        &readiness.target_selection
        && (!crate::output::agent_seam_packets::recommended_test_is_repair_edit_target(entry)
            || !crate::output::agent_seam_packets::recommended_test_is_the_proposed_file(
                entry,
                &proposal.file,
            ))
    {
        return no_target();
    }
    None
}

/// Why a seam that is otherwise ready does not start: ripr found no existing
/// test to extend and no complete new-test proposal it can safely begin from
/// (#12867, #13203 A0). `check_repair_route` compares against this same
/// constant to stay silent for a static-limited finding, so change the text
/// in one place only.
pub(super) const NO_TEST_TARGET_REASON: &str = "ripr found no existing test to extend for this code and no complete new-test proposal it can safely start from, so it does not start an automatic repair here; write the test by hand";

/// The refusal for an opaque seam with no candidate test to name: ripr could
/// not see how any test reaches or observes the changed code, so it cannot say
/// what a test should check. `opaque_reach_guidance` opens with the same words
/// when it can name a candidate, so both opaque refusals read as one sentence.
const OPAQUE_SPOT_REASON: &str = "ripr does not start an automatic repair here because it could not establish how any test reaches or observes this code, so it cannot say what a test should check; write the test by hand";

/// What to do by hand when the class is opaque because ripr cannot confirm
/// that any test reaches the changed code: name the candidate test it found,
/// so the refusal is a next step and not a bare "no automatic repair". Wording
/// only; the class and the eligibility flip are unchanged.
fn opaque_reach_guidance(entry: &crate::analysis::ClassifiedSeam) -> Option<String> {
    use crate::domain::StageState;
    if entry.class != crate::analysis::seams::SeamGripClass::Opaque
        || !matches!(
            entry.evidence.reach.state,
            StageState::Opaque | StageState::Weak
        )
    {
        return None;
    }
    let summary = entry.evidence.reach.summary.as_str();
    // Only the transitive-reach sentence ("`t` (f:l) calls `x`, which may lead
    // to `o` through a call path ripr does not fully trace; no gap is
    // reported") reads as a candidate once its trailer is cut; macro and
    // trait-dispatch summaries fall back to a related test instead of leaking
    // their own wording.
    let transitive = summary
        .strip_prefix("Reach unresolved (")
        .and_then(|rest| rest.split_once("): "))
        .map(|(_, rest)| rest.split_once("; no gap").map_or(rest, |(head, _)| head))
        .filter(|rest| rest.starts_with('`') && rest.contains(", which may lead to `"));
    let candidate = if let Some(rest) = transitive {
        format!("ripr found {rest}")
    } else if let Some(test) =
        crate::analysis::test_grip_evidence::related_test_to_follow(&entry.evidence)
    {
        format!(
            "a related test is `{}` ({}:{}), but ripr cannot show that it runs this code",
            test.test_name,
            printed_path(&test.file),
            test.line
        )
    } else {
        // No related test to name (#11466): trait-dispatch and macro summaries
        // still say why the path is unresolved and which test mentions the
        // type, so quote that detail, cut before ripr's own "no gap" tail.
        let detail = summary
            .strip_prefix("Reach unresolved (")
            .and_then(|rest| rest.split_once("): "))
            .map(|(_, rest)| rest)?;
        let detail = ["; no gap", ". ripr does not", "; ripr does not"]
            .iter()
            .filter_map(|tail| detail.find(tail))
            .min()
            .map_or(detail, |end| &detail[..end]);
        format!("ripr found that {detail}")
    };
    Some(format!(
        "ripr does not start an automatic repair here because it could not establish which test runs this code: {candidate}. Check by hand that a test runs the changed code and asserts on its result, and add a test only if none does"
    ))
}

/// The missing evidence of a refusal in plain words (#20589). The shared
/// humanizer passes two test-link codes through because pilot reads "unchanged"
/// as "nothing to name", so this list words them itself. Both come from one
/// missing link, a test that calls the code directly, so together they are one
/// entry. Alone, the symbol code means a test calls the code but ripr admitted
/// no repair target in it, so the entry must not say that no such test is known.
fn refusal_evidence(missing_evidence: &[String]) -> Vec<String> {
    const TEST_SYMBOL: &str = "producer-owned test symbol";
    const DIRECT_CALL: &str = "direct owner relationship";
    let no_direct_call = missing_evidence.iter().any(|item| item == DIRECT_CALL);
    missing_evidence
        .iter()
        .filter(|item| !(no_direct_call && *item == TEST_SYMBOL))
        .map(|item| match item.as_str() {
            DIRECT_CALL => "a test that calls this code directly".to_string(),
            TEST_SYMBOL => {
                "an existing test of this code that ripr can build the repair on".to_string()
            }
            other => humanize_evidence(other),
        })
        .collect()
}

/// The route-not-ready refusal wording: the plain-language missing evidence
/// plus any concrete manual route (predicate or return-value stub).
fn route_not_ready_reason(
    entry: &crate::analysis::ClassifiedSeam,
    label: &str,
    missing_evidence: &[String],
    root: RefusalRoot<'_>,
) -> String {
    let missing = refusal_evidence(missing_evidence).join("; ");
    let mut label = if missing.is_empty() {
        label.to_string()
    } else {
        format!("{label} (missing evidence: {missing})")
    };
    // An unconfirmed activation stage is named above, but it says what ripr
    // could not confirm, not what a test must add. It takes no part in the
    // choice of a manual route below, which answers the other items (#12257).
    let actionable = missing_evidence
        .iter()
        .filter(|item| {
            item.as_str() != crate::analysis::repair_route::UNCONFIRMED_ACTIVATION_EVIDENCE
        })
        .cloned()
        .collect::<Vec<_>>();
    let missing_evidence = actionable.as_slice();
    // A file with no test module blocks the producer's own new-test proposal,
    // but `ripr agent stub` adds one, so the target facts do not keep the
    // manual routes below from applying: only the discriminator fact does.
    let routable = stub_routable_missing_evidence(entry, missing_evidence);
    let stub_adds_home = routable.is_some();
    // The note names a fact only the no-module blocker establishes (#15279).
    let adds_module = stub_adds_home
        && entry
            .evidence
            .new_test_target
            .as_ref()
            .is_some_and(|admission| {
                admission.blocker
                    == Some(crate::analysis::new_test_target::NewTestProposalBlocker::NoTestModule)
            });
    let missing_evidence = routable.as_deref().unwrap_or(missing_evidence);
    // The skeleton's call to the owner is the missing test input when no test
    // calls the owner at all, so that gap does not keep the stub route back.
    let without_owner_gap = owner_call_gap_covered_by_stub(entry, missing_evidence);
    // Nothing else missing once the module blocker or the owner-call gap is
    // routed means only the test home or the call is absent, and the stub
    // supplies it (#11466, #11895).
    let stub_supplies_rest = stub_adds_home || without_owner_gap.is_some();
    let missing_evidence = without_owner_gap.as_deref().unwrap_or(missing_evidence);
    // #10622: a Rust predicate boundary whose only missing fact
    // is the boundary discriminator has a concrete manual route —
    // the predicate stub writes a fill-in skeleton for the changed
    // comparison, prefilling the boundary input when it derives
    // (a bare parameter against a literal; compound operands
    // still leave todo!() values). Name the route instead of
    // leaving the reader at the jargon dead end; when anything
    // else is also missing the stub alone would not ready the
    // route, so the bare label stays. The seam inventory this
    // gate reads is Rust-only, so the kind check is also the
    // language check.
    // No missing fact left once the module blocker or the owner-call gap is
    // routed means the seam already has its boundary input (#11466, #11895):
    // only the test home or the call is absent, and the stub supplies it, so
    // the predicate route applies there too.
    let boundary_route = match missing_evidence {
        [missing] => {
            missing.starts_with("producer-owned missing discriminator fact: boundary_value")
        }
        [] => stub_supplies_rest,
        _ => false,
    };
    if boundary_route && entry.seam.kind() == crate::analysis::seams::SeamKind::PredicateBoundary {
        // The stub command refuses some owners: name the stub's own refusal
        // instead of offering a command that would refuse (#11111 burn-down).
        if let Some(refusal) = stub_refusal(entry, root) {
            let why = refusal.reason();
            if refusal == TestStubRefusal::SameBoundaryOutput {
                label.push_str(&format!(": {why}. {SAME_BOUNDARY_OUTPUT_GUIDANCE}"));
                return label;
            }
            label.push_str(&format!(
                ": write the boundary test by hand; ripr cannot write a fill-in skeleton here because {why}"
            ));
            return label;
        }
        let selector = super::test_stub::stub_selector_args(root.source, &entry.seam, "predicate");
        let root_flag = root.command_root().map_or_else(String::new, |root| {
            format!(
                " --root {}",
                shell_arg(&bound_root(&root.to_string_lossy()))
            )
        });
        let module_note = if adds_module {
            NO_TEST_MODULE_STUB_NOTE
        } else {
            ""
        };
        label.push_str(&format!(
            ": write the boundary test by hand, or run `ripr agent stub{root_flag} {selector}` for a fill-in skeleton{module_note}, then rerun `ripr repair`"
        ));
    }
    // #10701: a changed return value or error with no test ripr can
    // safely strengthen has a working manual route too.
    // Once the module blocker is routed and nothing else is missing (#11466),
    // only the test home is absent and the stub adds it, so the seam kind
    // alone picks the stub kind.
    let manual_stub_kind = match missing_evidence {
        [missing] => crate::analysis::repair_route::stub_kind_for_missing_evidence(missing),
        [] if stub_supplies_rest => match entry.seam.kind() {
            crate::analysis::seams::SeamKind::ReturnValue => Some("return_value"),
            crate::analysis::seams::SeamKind::ErrorVariant => Some("error_path"),
            _ => None,
        },
        _ => None,
    };
    if let Some(kind) = manual_stub_kind
        && matches!(
            (entry.seam.kind(), kind),
            (
                crate::analysis::seams::SeamKind::ReturnValue,
                "return_value"
            ) | (crate::analysis::seams::SeamKind::ErrorVariant, "error_path")
                | (
                    crate::analysis::seams::SeamKind::FieldConstruction,
                    "field_construction"
                )
        )
    {
        // The stub command refuses some owners (async, generic, ...): name
        // the stub's own refusal reason instead of offering a command that
        // would refuse (#11111 burn-down).
        if let Some(refusal) = stub_refusal(entry, root) {
            let why = refusal.reason();
            label.push_str(&format!(
                ": write the test by hand; ripr cannot write a fill-in skeleton here because {why}"
            ));
            return label;
        }
        let selector = super::test_stub::stub_selector_args(root.source, &entry.seam, kind);
        let root_flag = root.command_root().map_or_else(String::new, |root| {
            format!(
                " --root {}",
                shell_arg(&bound_root(&root.to_string_lossy()))
            )
        });
        let module_note = if adds_module {
            NO_TEST_MODULE_STUB_NOTE
        } else {
            ""
        };
        label.push_str(&format!(
            ": write the test by hand, or run `ripr agent stub{root_flag} {selector}` for a fill-in skeleton{module_note}, then rerun `ripr repair`"
        ));
    }
    // A named stub route already answers "no test calls this"; a second
    // suffix would read as competing advice.
    if !label.contains("ripr agent stub")
        && let Some(guidance) =
            owner_call_absent_guidance(entry, root).or_else(|| reaching_test_guidance(entry, root))
    {
        label.push_str(&format!(": {guidance}"));
    }
    label
}

/// A test already reaches the changed code but ripr cannot follow the changed
/// value to an assertion on it (`*_unknown` class past activation): name that
/// test so the reader knows where to strengthen, instead of listing missing
/// evidence alone (#11466). An activation-unknown seam is named too, but only
/// through a direct owner call: it reaches the owner, yet ripr cannot show its
/// input reaches the changed branch (#11895). Refusal text only; class and
/// eligibility are untouched.
fn reaching_test_guidance(
    entry: &crate::analysis::ClassifiedSeam,
    root: RefusalRoot<'_>,
) -> Option<String> {
    use crate::analysis::seams::SeamGripClass;
    use crate::domain::RelationReason;
    // Activation unknown with a test that calls the owner directly: the test
    // reaches the function but ripr cannot show its input reaches the changed
    // branch (#11466 follow-up). Only a direct owner call counts there, since
    // activation is exactly what a weaker relation fails to establish.
    if entry.class == SeamGripClass::ActivationUnknown {
        let test = crate::analysis::test_grip_evidence::related_test_to_follow(&entry.evidence)
            .filter(|test| test.relation_reason == RelationReason::DirectOwnerCall)?;
        let file = root
            .source
            .and_then(|root| test.file.strip_prefix(root).ok())
            .unwrap_or(&test.file);
        return Some(format!(
            "`{}` ({}:{}) calls this code, but ripr cannot show that its input reaches the changed branch. Check by hand that it does and asserts on the result there, and add a test input only if the existing one does not",
            test.test_name,
            printed_path(file),
            test.line
        ));
    }
    if !matches!(
        entry.class,
        SeamGripClass::PropagationUnknown
            | SeamGripClass::ObservationUnknown
            | SeamGripClass::DiscriminationUnknown
    ) {
        return None;
    }
    // Same pick as `RepairStartRefusal::related_test` (a direct owner call
    // first), so one refusal never names two different tests.
    let test = crate::analysis::test_grip_evidence::related_test_to_follow(&entry.evidence)?;
    if !matches!(
        test.relation_reason,
        RelationReason::DirectOwnerCall
            | RelationReason::HelperOwnerCall
            | RelationReason::ReExportChainFollowed
    ) {
        return None;
    }
    let file = root
        .source
        .and_then(|root| test.file.strip_prefix(root).ok())
        .unwrap_or(&test.file);
    Some(format!(
        "`{}` ({}:{}) calls this code, but ripr cannot follow the changed value to an assertion on it. Check by hand that it exercises the changed branch and asserts on its result, and add the assertion there",
        test.test_name,
        printed_path(file),
        test.line
    ))
}

/// Why `ripr agent stub` would refuse this seam, read through the stub's own
/// owner, or `None` when it would write one or the source cannot be read
/// (the existing route text then stands).
fn stub_refusal(
    entry: &crate::analysis::ClassifiedSeam,
    root: RefusalRoot<'_>,
) -> Option<TestStubRefusal> {
    let root = root.source?;
    let source = std::fs::read_to_string(root.join(entry.seam.file())).ok()?;
    crate::analysis::test_stub::rust_test_stub_for_classified_seam(root, entry, &source, None).err()
}

/// The most common refusal on real crates: no test calls the changed owner
/// directly (a private or internal owner reached through a public call), so
/// activation is unknown. Name the closest related test so the reader has a
/// place to look; ripr cannot show that test runs the code, so the wording
/// stays a by-hand check. Refusal text only; eligibility is unchanged.
fn owner_call_absent_guidance(
    entry: &crate::analysis::ClassifiedSeam,
    root: RefusalRoot<'_>,
) -> Option<String> {
    if entry.class != crate::analysis::seams::SeamGripClass::ActivationUnknown
        || !entry
            .evidence
            .activate
            .summary
            .starts_with("No direct owner call observed")
    {
        return None;
    }
    // Same pick as `RepairStartRefusal::related_test` (no direct owner call
    // exists here, so that is the first followable related test), so one
    // refusal never names two different tests.
    let test = crate::analysis::test_grip_evidence::related_test_to_follow(&entry.evidence)?;
    let file = root
        .source
        .and_then(|root| test.file.strip_prefix(root).ok())
        .unwrap_or(&test.file);
    Some(format!(
        "ripr observed no direct test call of this code; the closest related test is `{}` ({}:{}). If it runs the changed code through a public call, add the assertion there, otherwise write a new test",
        test.test_name,
        printed_path(file),
        test.line
    ))
}

/// The `activation` stage fact ("a test input that reaches the changed
/// code") is what a stub skeleton supplies when no related test calls the
/// owner directly: its first line is that call. Drops it from the list so the
/// manual stub route is named; `None` when it does not apply. Route text only:
/// the readiness list and the eligibility flip are untouched.
fn owner_call_gap_covered_by_stub(
    entry: &crate::analysis::ClassifiedSeam,
    missing_evidence: &[String],
) -> Option<Vec<String>> {
    const ACTIVATION: &str = "incomplete evidence stage: activation";
    if entry
        .evidence
        .related_tests
        .iter()
        .any(|test| test.relation_reason == crate::domain::RelationReason::DirectOwnerCall)
    {
        return None;
    }
    let kept = missing_evidence
        .iter()
        .filter(|item| item.as_str() != ACTIVATION)
        .cloned()
        .collect::<Vec<_>>();
    (kept.len() < missing_evidence.len()).then_some(kept)
}

const NO_TEST_MODULE_STUB_NOTE: &str =
    " (the file has no test module yet; for an owner at the top of the file the stub adds one)";

/// The missing evidence left once the only target blocker is "the owner file
/// has no governed inline test module": `agent stub` places a new inline
/// module there, so the safe-target items no longer stand between the reader
/// and the stub route. `None` when that is not the blocker, so every other
/// target refusal keeps the bare label.
fn stub_routable_missing_evidence(
    entry: &crate::analysis::ClassifiedSeam,
    missing_evidence: &[String],
) -> Option<Vec<String>> {
    use crate::analysis::new_test_target::NewTestProposalBlocker;
    let admission = entry.evidence.new_test_target.as_ref()?;
    // #15279: a package with no `tests/` layout is the same dead end from the
    // other side. The proposal looked for an integration file because the
    // owner file has no inline module, and the stub adds that module.
    if !matches!(
        admission.blocker,
        Some(
            NewTestProposalBlocker::NoTestModule | NewTestProposalBlocker::MissingIntegrationLayout
        )
    ) {
        return None;
    }
    let blocked = admission.missing_reason()?;
    let kept = missing_evidence
        .iter()
        .filter(|item| {
            item.as_str() != crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE
                && **item != blocked
        })
        .cloned()
        .collect::<Vec<_>>();
    (kept.len() < missing_evidence.len()).then_some(kept)
}

/// Whether a readiness missing-evidence item is the boundary-value
/// discriminator the producer could not find. Recognised through the
/// producer's own format (`analysis/repair_route.rs`), not by parsing text here.
pub(super) fn is_boundary_value_discriminator(item: &str) -> bool {
    crate::analysis::repair_route::is_boundary_value_discriminator_evidence(item)
}

/// Weak-oracle wording for a related test whose assertion does not compare the
/// owner call's own value (#15071): the value is replaced, aliased, projected
/// or discarded before the comparison, so rewriting the same assertion form
/// would not change what ripr can see.
const OWNER_VALUE_MASKED_WEAK_ORACLE_STEP: &str = "A related test already reaches the boundary input, but its assertion does not compare the owner call's own value (the value is replaced, aliased or reduced before the comparison), so ripr grades it as a weak check; assert the call result before anything replaces it, or assert a fresh call to the owner directly, so the old and changed behavior differ.";

/// `check`'s boundary-observed weak-oracle wording (the one domain constant)
/// followed by the existing related test, when the seam is in that case
/// (#10683). Shared by the repair refusal and `agent stub`.
pub(crate) fn weak_oracle_guidance(entry: &crate::analysis::ClassifiedSeam) -> Option<String> {
    let test = crate::analysis::repair_route::boundary_observed_weak_oracle_test(entry)?;
    // #15071: when the discriminate stage is weak because the owner's value
    // is replaced, aliased or reduced before the comparison, the generic
    // "write an exact-value assertion" advice repeats an assertion the test
    // may already have. Name the actual gap through the same owner.
    let step = if crate::analysis::repair_route::owner_value_masked_weak_oracle(entry) {
        OWNER_VALUE_MASKED_WEAK_ORACLE_STEP
    } else {
        crate::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP
    };
    Some(format!(
        "{} Related test: {}:{} {}",
        step,
        printed_path(&test.file),
        test.line,
        test.test_name
    ))
}

/// Plain-language rendering of one route missing-evidence string for human
/// screens (#10644). The readiness list behind it keeps the stable internal
/// codes for machine consumers; this translation is render-boundary only.
pub(super) fn humanize_route_evidence(evidence: &str) -> String {
    humanize_evidence(evidence)
}

fn ineligibility_label(reason: RepairPacketIneligibility) -> &'static str {
    // Sentence-style labels: these render directly in "none is ready for an
    // automatic repair (...)" lists and refusal notes, so an internal-enum spelling reads as a
    // bug to the user (#9604).
    match reason {
        RepairPacketIneligibility::ClassNotHeadlineEligible => {
            "ripr does not start an automatic repair for this kind of finding"
        }
        RepairPacketIneligibility::CrossLanguageOracleVisibilityUnresolved => {
            "ripr cannot resolve which external-language observer would notice this gap"
        }
        RepairPacketIneligibility::CrossLanguageTestTargetUnresolved => {
            "ripr cannot resolve a safe external-language test target for this gap"
        }
        RepairPacketIneligibility::RouteNotReady => "repair route not ready",
        // #10703: the same limitation `ripr check` names for this seam.
        RepairPacketIneligibility::NamedStaticLimitation => {
            "ripr does not report a gap here: a `#[should_panic]` test passes only if something panics, and ripr cannot tell whether the changed code causes that panic (`ripr check` reports the same limitation). Check by hand that the test's input reaches the changed check; add a test only if it does not"
        }
    }
}

/// Bound the displayed no-eligible reason list while keeping an honest
/// distinct-reason total. The list renders at most `MAX_LISTED_REASONS`
/// entries so the message stays bounded; the total keeps tracking every
/// distinct reason across the whole inventory so the renderer can disclose
/// the remainder instead of presenting the bound as the whole story (#8728).
/// The distinctness set is intentionally separate from the displayed list:
/// once the list fills, a repeated omitted reason must not inflate the
/// count of distinct omitted reasons (a review finding on the first #8728
/// pass: A, B, C, D, D reads as "two more" although only D is omitted).
const MAX_LISTED_REASONS: usize = 3;

fn collect_no_eligible_reasons<'a>(
    refusal_reasons: impl Iterator<Item = &'a str>,
) -> (Vec<String>, usize) {
    let mut reasons: Vec<String> = Vec::new();
    let mut distinct: Vec<String> = Vec::new();
    for reason in refusal_reasons {
        if distinct.iter().any(|seen| seen == reason) {
            continue;
        }
        distinct.push(reason.to_string());
        if reasons.len() < MAX_LISTED_REASONS {
            reasons.push(reason.to_string());
        }
    }
    (reasons, distinct.len())
}

/// How many spots in untouched files a scoped repair start left unexamined.
fn unexamined_phrase(count: usize, in_summary: bool) -> String {
    // The summary row already opens with "outside your changed lines,".
    let place = if in_summary {
        ""
    } else {
        " outside your changed lines,"
    };
    let (noun, files, verb) = if count == 1 {
        ("spot", "a file", "was")
    } else {
        ("spots", "files", "were")
    };
    if in_summary {
        format!("{count} other {noun} in {files} your change does not touch {verb} not examined")
    } else {
        format!(
            "{count} other {noun}{place} in {files} your change does not touch, {verb} not examined"
        )
    }
}

/// Spots outside the changed lines, by state, for the compact summary row a
/// capped refusal shows after the changed spots (#15615).
#[derive(Clone, Copy, Default)]
struct OutsideCounts {
    repairable: usize,
    blocked: usize,
    noticed: usize,
    /// Spots in files the change does not touch, never classified (#17045).
    unexamined: usize,
}

impl OutsideCounts {
    /// One row for every outside count, or `None` when there is none.
    fn summary(self) -> Option<String> {
        let plural = |count: usize, one: &'static str, many: &'static str| {
            if count == 1 { one } else { many }
        };
        let mut parts = Vec::new();
        if self.repairable > 0 {
            parts.push(format!(
                "{} repairable {} not offered",
                self.repairable,
                plural(self.repairable, "spot is", "spots are")
            ));
        }
        if self.blocked > 0 {
            parts.push(format!("{} cannot start a repair", self.blocked));
        }
        if self.noticed > 0 {
            parts.push(format!(
                "{} {} already noticed by existing tests",
                self.noticed,
                plural(self.noticed, "is", "are")
            ));
        }
        if self.unexamined > 0 {
            parts.push(unexamined_phrase(self.unexamined, true));
        }
        let list = match parts.as_slice() {
            [] => return None,
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        let hint = if self.repairable > 0 {
            " (to repair an outside spot anyway, pass its id: `ripr repair <seam-id>`)"
        } else {
            ""
        };
        let pilot = if self.unexamined > 0 {
            " (`ripr pilot` explores the whole repository)"
        } else {
            ""
        };
        Some(format!(
            "outside your changed lines, {list}; they are not listed, since that says nothing about your change{hint}{pilot}"
        ))
    }
}

/// Order and bound the no-eligible reasons (#15615). Framing notes come
/// first, then the spots on the change, then the spots outside it. When the
/// rows overflow the cap while both changed and outside rows are present,
/// the outside rows collapse into one summary row that keeps its place after
/// the changed rows, so a changed spot is never the row the cap hides behind
/// outside counts. Changed rows past the cap count toward the remainder.
fn order_no_eligible_reasons(
    lead: &[String],
    changed: &[String],
    outside_rows: &[String],
    outside: OutsideCounts,
) -> (Vec<String>, usize) {
    let all = || lead.iter().chain(changed).chain(outside_rows);
    let (listed, total) = collect_no_eligible_reasons(all().map(String::as_str));
    if listed.len() == total || changed.is_empty() || outside_rows.is_empty() {
        return (listed, total);
    }
    let Some(summary) = outside.summary() else {
        return (listed, total);
    };
    let (framed, _) = collect_no_eligible_reasons(lead.iter().chain(changed).map(String::as_str));
    let changed_slots = MAX_LISTED_REASONS.saturating_sub(1);
    let head = framed.len().min(changed_slots);
    collect_no_eligible_reasons(
        framed[..head]
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(summary.as_str()))
            .chain(lead.iter().chain(changed).map(String::as_str)),
    )
}

/// How to widen the seam budget, named once so every truncation refusal gives
/// the same actionable recovery. The cap is an environment variable, not a flag.
pub(crate) const WIDEN_SEAM_BUDGET: &str = "rerun with a wider gap budget (set RIPR_REPO_EXPOSURE_SEAM_LIMIT to a larger count, or 0 to remove the cap)";

/// The recovery for a cut of the seams one change or one named item holds
/// (#23758): the scope itself is past the limit, so narrowing it helps as
/// much as widening the budget does.
pub(crate) const NARROW_OR_WIDEN_SEAM_BUDGET: &str = "narrow the change (a nearer `--base`, or fewer changed files), or rerun with a wider gap budget (set RIPR_REPO_EXPOSURE_SEAM_LIMIT to a larger count, or 0 to remove the cap)";

/// The refusal for a repair start whose changed files' own seams the limit
/// cut.
fn scoped_cut_refusal(info: Option<&crate::analysis::SeamLimitInfo>) -> String {
    let (analyzed, total) = info.map_or((0, 0), |info| (info.analyzed, info.total));
    format!(
        "repair start refused: the change's seam inventory is truncated ({analyzed} of {total} seams in the files it names); next step: {NARROW_OR_WIDEN_SEAM_BUDGET}"
    )
}

/// The refusal for an explicit item whose own files' seams the limit cut.
/// Only the budget is named: a nearer base cannot shrink a file, and a named
/// item takes no `--base`, so the change a `probe:` id reads cannot be
/// narrowed from this command either.
fn item_scope_cut_refusal(
    info: Option<&crate::analysis::SeamLimitInfo>,
    scope_is_the_change: bool,
) -> String {
    let (analyzed, total) = info.map_or((0, 0), |info| (info.analyzed, info.total));
    if scope_is_the_change {
        format!(
            "repair item refused: the change's seam inventory is truncated ({analyzed} of {total} seams in the files it names); next step: {WIDEN_SEAM_BUDGET}"
        )
    } else {
        format!(
            "repair item refused: the seam inventory is truncated in the item's own file ({analyzed} of {total} seams); next step: {WIDEN_SEAM_BUDGET}"
        )
    }
}

/// The refusal for a repair start in a repository the seam limit cuts
/// (#23777). Selection judges the limit on the change or the item's file
/// (#23758), but the attempt still builds its packet and both snapshots from
/// the capped whole-repository inventory: a seam past the cap cannot start,
/// and the after phase refuses a cut snapshot even for a seam inside it. So
/// the start is refused here, before anything is written, instead of after
/// the caller's edit. `Ok(None)` when no limit applies, the repository is
/// within it, or the seam cannot be located. The locator's discovery is
/// stricter than the before phase's (an unreadable path fails it), so a
/// locator error other than a cancelled run is no refusal either: the before
/// phase then answers as it did before this check existed.
pub(crate) fn capped_attempt_refusal(root: &Path, seam_id: &str) -> Result<Option<String>, String> {
    let Some((limit, _)) = crate::analysis::repo_exposure_seam_limit()? else {
        return Ok(None);
    };
    let config = load_for_root(root)?;
    let cut = match crate::analysis::locate_seam_file_at_with_config(root, &config, seam_id) {
        Ok(location) => location.is_some_and(|location| location.inventory_truncated),
        Err(error) if crate::analysis::cancellation::current_abort_kind().is_some() => {
            return Err(error);
        }
        Err(_) => false,
    };
    Ok(cut.then(|| {
        format!(
            "repair start refused: a repair attempt reads the whole repository's seam inventory, which is truncated at the seam limit ({limit} seams), so the attempt for `{seam_id}` could not be verified; next step: {WIDEN_SEAM_BUDGET}, and keep it set for the `ripr continue` that verifies the attempt"
        )
    }))
}

/// A scoped inventory for one explicit repair item, and the live diff it
/// read to scope a `probe:` id (kept so the caller does not load it twice).
struct ItemScopedInventory {
    classified: Vec<crate::analysis::ClassifiedSeam>,
    /// A `probe:` id may come from a check of another diff, so a miss in
    /// this scope still reads the whole repository. A `gap:rust:` id is bound
    /// to its file, so a miss there is final.
    miss_reads_whole_repository: bool,
}

/// The inventory an explicit repair item resolves against when the item
/// names where its seam is (#23758). Only those files are classified and the
/// seam limit is judged on them, so a repository past the limit does not
/// refuse an item whose own files are within it.
///
/// * A Rust producer gap id (`gap:rust:{file}:...`) is minted from its seam's
///   own file, so every seam it can name sits in a file whose stable path the
///   id starts with.
/// * An exact seam id is found by the uncapped seam locator, and the scope is
///   the file that declares it.
/// * A `probe:` id names a seam on the change `ripr check` reads, so the
///   scope is that change's files and the files of its const readers, as for
///   a repair start (#17045). `change` is that diff, loaded once.
///
/// `None` when the item names no production file that way; the caller then
/// reads the whole repository.
fn item_scoped_inventory(
    root: &Path,
    config: &crate::config::RiprConfig,
    item: &str,
    change: Option<&RepairChange>,
) -> Result<Option<ItemScopedInventory>, String> {
    let keep_files: Option<std::collections::BTreeSet<String>> = change
        .filter(|change| changed_rust_production_lines(&change.files).is_some())
        .map(|change| {
            let const_readers = crate::analysis::changed_const_reader_return_lines(
                root,
                &change.files,
                config.analysis().test_harnesses(),
            );
            change
                .files
                .iter()
                .map(|file| normalized_relative_path(&file.path))
                .chain(
                    const_readers
                        .iter()
                        .map(|(file, _, _)| normalized_relative_path(file)),
                )
                .collect()
        });
    let named = item.strip_prefix("gap:rust:");
    // An exact seam id names no file, so the uncapped locator finds its file
    // (cached file facts, no evidence), as `agent stub --seam-id` does.
    // The scoped discovery is stricter than the whole-repository route's (an
    // unreadable path fails it), so its failure takes that route, whose
    // refusal text is unchanged, as a bare start's does. A cancelled or
    // expired run stops here.
    let whole_repository_on_failure = |error: String| {
        if crate::analysis::cancellation::current_abort_kind().is_some() {
            Err(error)
        } else {
            Ok(())
        }
    };
    let seam_file = if super::selector::is_seam_id_selector(item) {
        match crate::analysis::locate_seam_file_at_with_config(root, config, item) {
            Ok(location) => location.map(|location| normalized_relative_path(&location.file)),
            Err(error) => {
                whole_repository_on_failure(error)?;
                return Ok(None);
            }
        }
    } else {
        None
    };
    if named.is_none() && seam_file.is_none() && keep_files.is_none() {
        return Ok(None);
    }
    let scoped = crate::analysis::inventory_repair_scoped_seams_report(
        root,
        config,
        crate::analysis::RepositorySeamTotal::NotNeeded,
        &|file| match (named, &seam_file, &keep_files) {
            (Some(named), _, _) => named
                .strip_prefix(crate::analysis::stable_path_text(file).as_str())
                .is_some_and(|rest| rest.starts_with(':')),
            (None, Some(seam_file), _) => *seam_file == normalized_relative_path(file),
            (None, None, Some(keep_files)) => keep_files.contains(&normalized_relative_path(file)),
            (None, None, None) => false,
        },
    );
    let scoped = match scoped {
        Ok(scoped) => scoped,
        Err(error) => {
            whole_repository_on_failure(error)?;
            return Ok(None);
        }
    };
    let scope_is_the_change = named.is_none() && seam_file.is_none();
    if scoped.limit_info.is_some() {
        return Err(item_scope_cut_refusal(
            scoped.limit_info.as_ref(),
            scope_is_the_change,
        ));
    }
    scoped.require_complete_evidence("seam inventory")?;
    if scoped.classified.is_empty() {
        return Ok(None);
    }
    Ok(Some(ItemScopedInventory {
        classified: scoped.classified,
        miss_reads_whole_repository: scope_is_the_change,
    }))
}

/// Discover the bounded repair inventory and choose its final prefix before
/// classifying seams. The whole-repository routes of the CLI and the agent
/// status gate share this completeness gate.
pub(crate) fn inventory_for_repair(
    root: &Path,
    config: &crate::config::RiprConfig,
) -> Result<
    (
        Vec<crate::analysis::ClassifiedSeam>,
        Option<crate::analysis::SeamLimitInfo>,
    ),
    String,
> {
    let report = crate::analysis::inventory_repair_seams_report(
        root,
        config,
        crate::analysis::REPAIR_SEAM_CEILING,
    )?;
    report.require_complete_evidence("seam inventory")?;
    Ok((report.classified, report.limit_info))
}

/// The seam inventory a repair start selects from (#17045): a diff that
/// changes Rust production lines scopes it to the changed files and the files
/// of their const readers; any other start classifies the whole repository.
fn repair_start_inventory(
    root: &Path,
    config: &crate::config::RiprConfig,
    diff: Option<&[crate::analysis::ChangedFile]>,
    const_readers: &[(std::path::PathBuf, usize, String)],
) -> Result<
    (
        Vec<crate::analysis::ClassifiedSeam>,
        Option<crate::analysis::SeamLimitInfo>,
        usize,
    ),
    String,
> {
    Ok(
        match diff.filter(|files| changed_rust_production_lines(files).is_some()) {
            Some(files) => {
                // The changed files, and the file of each const reader (a reader
                // sits in its declaring file today; keeping the whole file keeps
                // the seams beside it, which the twin and sibling rules read).
                let keep_files: std::collections::BTreeSet<String> = files
                    .iter()
                    .map(|file| normalized_relative_path(&file.path))
                    .chain(
                        const_readers
                            .iter()
                            .map(|(file, _, _)| normalized_relative_path(file)),
                    )
                    .collect();
                let scoped = crate::analysis::inventory_repair_scoped_seams_report(
                    root,
                    config,
                    crate::analysis::RepositorySeamTotal::Counted,
                    &|file| keep_files.contains(&normalized_relative_path(file)),
                );
                match scoped {
                    // #23758: the limit is judged on the change's own seams.
                    Ok(scoped) if scoped.limit_info.is_some() => {
                        return Err(scoped_cut_refusal(scoped.limit_info.as_ref()));
                    }
                    Ok(scoped) => {
                        scoped.require_complete_evidence("seam inventory")?;
                        (scoped.classified, scoped.limit_info, scoped.total_seams)
                    }
                    // A cancelled or expired run stops here rather than paying
                    // for a second, whole-repository pass.
                    Err(error) if crate::analysis::cancellation::current_abort_kind().is_some() => {
                        return Err(error);
                    }
                    // A scoped discovery that fails (an unreadable path) takes the
                    // whole-repository route, so its refusal text is unchanged.
                    Err(_) => whole_repair_inventory(root, config)?,
                }
            }
            None => whole_repair_inventory(root, config)?,
        },
    )
}

/// The whole-repository inventory with its seam count, for a repair start that
/// is not scoped to a change.
fn whole_repair_inventory(
    root: &Path,
    config: &crate::config::RiprConfig,
) -> Result<
    (
        Vec<crate::analysis::ClassifiedSeam>,
        Option<crate::analysis::SeamLimitInfo>,
        usize,
    ),
    String,
> {
    let (classified, limit_info) = inventory_for_repair(root, config)?;
    let total = classified.len();
    Ok((classified, limit_info, total))
}

/// Gather the live authorities and decide one repair start. A truncated seam
/// inventory fails closed: selecting from a partial list could hide
/// candidates and silently pick first.
///
/// `base` is an explicit `--base`; `None` infers the diff base exactly as a
/// bare `ripr check` does (#11246).
pub(crate) fn resolve_repair_start(
    root: &Path,
    base: Option<&str>,
) -> Result<ResolvedRepairStart, String> {
    resolve_repair_start_with_progress(root, base, None)
}

/// [`resolve_repair_start`] reporting its seam inventory through `progress`
/// (#15616). With no readable change the selector classifies the whole
/// repository, which takes minutes on a large workspace; the inventory runs
/// under the shared repo-scope progress stages `ripr pilot` uses, so the
/// caller can show it is working instead of staying silent.
pub(crate) fn resolve_repair_start_with_progress(
    root: &Path,
    base: Option<&str>,
    progress: Option<&dyn super::AnalysisProgressSink>,
) -> Result<ResolvedRepairStart, String> {
    // Selection asks each candidate's stub route about the same cache base,
    // often once per seam (#21874). The tracked answer cannot change within
    // this selection, so every worker shares one scoped Git probe.
    crate::analysis::seam_cache::with_one_answer_per_cache_base(|| {
        resolve_repair_start_with_progress_uncached(root, base, progress)
    })
}

fn resolve_repair_start_with_progress_uncached(
    root: &Path,
    base: Option<&str>,
    progress: Option<&dyn super::AnalysisProgressSink>,
) -> Result<ResolvedRepairStart, String> {
    let config = load_for_root(root)?;
    // #17045: read the change first. A diff that changes Rust production
    // lines scopes the inventory to the seams the change can touch, so the
    // cost follows the diff; any other start classifies the whole repository.
    let loaded = live_check_diff(root, base, None);
    let (diff, mut prior_check) =
        loaded.map_or((None, None), |change| (Some(change.files), change.check));
    // #11400: a changed `const` stands for the returned expressions of its
    // readers, by the probe rule `ripr check` uses, so those seams are the
    // change too.
    let const_readers = diff.as_ref().map_or_else(Vec::new, |files| {
        crate::analysis::changed_const_reader_return_lines(
            root,
            files,
            config.analysis().test_harnesses(),
        )
    });
    let (classified, limit_info, total_seams) = super::progress::repo_inventory_with_progress(
        progress,
        || repair_start_inventory(root, &config, diff.as_deref(), &const_readers),
        Ok,
    )?;
    if let Some(info) = &limit_info
        && info.is_truncated()
    {
        return Err(format!(
            "repair start refused: the seam inventory is truncated ({} of {} seams); next step: {WIDEN_SEAM_BUDGET}",
            info.analyzed, info.total
        ));
    }
    // Spots in files the change does not touch, never classified (#17045).
    let unexamined = total_seams - classified.len();
    // The before-phase packet producer refuses policy-omitted seams
    // (#4332), so the auto selector must apply the same omission: a
    // severity-off seam is never a start candidate, and the omission is
    // reported among the no-eligible reasons. The policy only fires for
    // classes this selector already excludes, or for configured-off
    // classes, so no eligible seam is lost.
    let policy = AgentBriefPolicy::from_config(&config);
    let bound = bound_root(&root.to_string_lossy());
    // Each eligible seam id with its plain description, kept as pairs so a
    // narrowing can never leave the two out of step.
    let mut candidates: Vec<(String, RepairCandidateNote)> = Vec::new();
    // #11111: the gate judges whole seams, not the change. When the diff a
    // bare `ripr check` would read is available, a seam the diff does not
    // touch says nothing about the change: an already-gripped one is counted,
    // not listed as if it were the verdict, and an eligible one is not offered
    // as the change's repair start (check offers none for a line with no
    // seam, so repair must not start somewhere else). A diff that changes no
    // Rust production line leaves the whole-repository selection unscoped.
    let seam_touches_change =
        |entry: &crate::analysis::ClassifiedSeam, files: &[crate::analysis::ChangedFile]| {
            seam_touches_change(entry, files) || seam_reads_changed_const(entry, &const_readers)
        };
    let scope = diff.as_ref().and_then(|files| {
        if classified
            .iter()
            .any(|entry| seam_touches_change(entry, files))
        {
            Some(ChangeScope::TouchesSeams(files))
        } else {
            changed_rust_production_lines(files).map(ChangeScope::TouchesNoSeam)
        }
    });
    let off_change = |entry: &crate::analysis::ClassifiedSeam| match &scope {
        Some(ChangeScope::TouchesSeams(files)) => !seam_touches_change(entry, files),
        Some(ChangeScope::TouchesNoSeam(_)) => true,
        None => false,
    };
    // The shared gate runs once per seam; the wrapper match and the loop below
    // both read these results.
    let refusals: Vec<_> = classified
        .iter()
        .map(|entry| {
            (
                entry,
                repair_refusal(entry, policy, RefusalRoot::named(root)),
            )
        })
        .collect();
    let gripped_siblings: Vec<&crate::analysis::ClassifiedSeam> = refusals
        .iter()
        .filter(|(_, refusal)| matches!(refusal, Some((RefusalKind::AlreadyGripped, _))))
        .map(|(entry, _)| *entry)
        .collect();
    // #11401: the seam producer cannot follow a call into another workspace
    // crate, but `ripr check` can. A changed seam that check reads as noticed
    // is not an open gap here either, so the two commands cannot disagree.
    let manifest_dirs: std::cell::OnceCell<Vec<String>> = std::cell::OnceCell::new();
    // One default check run serves both the noticed-by-check screen above and
    // the recommended-start narrowing below.
    // With no Rust seams the next reader is the language-guidance diff, which
    // selects its live source again before consulting this result.
    let zero_seam_check = if total_seams == 0 {
        prior_check.take()
    } else {
        None
    };
    let check_run = std::cell::LazyCell::new(|| {
        super::diff_source::check_for_loaded_change(root, base, &config, prior_check).ok()
    });
    let refusals = notice_what_check_notices(
        refusals,
        &classified,
        |entry| matches!(scope, Some(ChangeScope::TouchesSeams(_))) && !off_change(entry),
        |entry| {
            let dirs = manifest_dirs
                .get_or_init(|| crate::analysis::seam_cache::workspace_manifest_dir_prefixes(root));
            call_may_cross_a_crate(root, entry, dirs)
        },
        || check_run.as_ref().map(|output| output.findings.clone()),
    );
    // #15278: the reverse of the screen above. The seam inventory reads a
    // whole seam as already gripped from tests anywhere in the repository, but
    // `ripr check` judges the changed line; when it reads that line as anything
    // but exposed, "the existing tests already check it" contradicts it.
    let refusals = reopen_gripped_that_check_reads_open(
        refusals,
        &classified,
        |entry| matches!(scope, Some(ChangeScope::TouchesSeams(_))) && !off_change(entry),
        || check_run.as_ref().map(|output| output.findings.clone()),
    );
    // A wrapper of a variant that was just reopened is not the same behavior
    // as a gripped one any more (#15278).
    let gripped_siblings: Vec<&crate::analysis::ClassifiedSeam> = gripped_siblings
        .into_iter()
        .filter(|sibling| {
            refusals.iter().any(|(entry, refusal)| {
                entry.seam.id() == sibling.seam.id()
                    && matches!(refusal, Some((RefusalKind::AlreadyGripped, _)))
            })
        })
        .collect();
    // For each gripped refusal: whether the spot is outside the change, and why.
    let mut gripped_reasons: Vec<(bool, String)> = Vec::new();
    let mut eligible_off_change = 0usize;
    let mut blocked_off_change = 0usize;
    let mut open_on_change = 0usize;
    // Distinct refusal reasons in first-seen order, each with the first seam
    // that has it and how many seams share it.
    let mut blocked_groups: Vec<(String, String, usize, bool)> = Vec::new();
    for (entry, refusal) in &refusals {
        let off = off_change(entry);
        match refusal {
            None if off => eligible_off_change += 1,
            None => {
                candidates.push((
                    entry.seam.id().as_str().to_string(),
                    describe_candidate(entry, &bound),
                ));
            }
            // An already-gripped reason names its own spot, so it is never
            // read as the verdict on a different changed line.
            Some((RefusalKind::AlreadyGripped, reason)) => {
                gripped_reasons.push((off, format!("{}: {reason}", seam_label(entry))));
            }
            // A `return Err(V)` wrapper of an error variant that is already
            // gripped is the same behavior, not an open check of its own. It
            // is classified before any off-change blocked counting.
            Some(_) if wraps_gripped_error_variant(entry, &gripped_siblings) => {
                gripped_reasons.push((
                    off,
                    format!("{}: {GRIPPED_WRAPPER_REASON}", seam_label(entry)),
                ));
            }
            // A seam the diff does not touch says nothing about the change
            // (#11111 group 4): its "not ready" or "no gap here" reason is
            // counted, not listed beside the verdict on the changed seam.
            Some(_) if off => blocked_off_change += 1,
            // Name the shared gate's own reason among the no-eligible
            // reasons so the limitation is diagnosable, with the seam it
            // is about, so two reasons about two seams never read as two
            // verdicts on one change.
            Some((_, reason)) => {
                open_on_change += 1;
                // Seams in the same state group even when their by-hand hints
                // differ (a stub command here, the stub's own refusal there):
                // the hint is the first member's, the state is the key.
                match blocked_groups
                    .iter_mut()
                    .find(|group| reason_state(&group.0) == reason_state(reason))
                {
                    Some(group) => {
                        group.2 += 1;
                        // A member whose hint differs from the shown one
                        // (stub command vs the stub's own refusal) is flagged.
                        if reason_hint(&group.0) != reason_hint(reason) {
                            group.3 = true;
                        }
                    }
                    None => blocked_groups.push((reason.clone(), seam_label(entry), 1, false)),
                }
            }
        }
    }
    let gripped_on_change = gripped_reasons.iter().filter(|(off, _)| !off).count();
    // #15615: rows are kept in three groups so the capped list shows the
    // changed spots before the counts of spots outside the change.
    let mut lead_reasons: Vec<String> = Vec::new();
    let mut changed_reasons: Vec<String> = Vec::new();
    let mut changed_caveats: Vec<String> = Vec::new();
    let mut outside_reasons: Vec<String> = Vec::new();
    let mut outside = OutsideCounts::default();
    // The gripped rows on the change, kept for the verdict after check's
    // closure below when it closes every candidate as noticed.
    let gripped_on_change_reasons: Vec<String> = gripped_reasons
        .iter()
        .filter(|(off, _)| !off)
        .map(|(_, reason)| reason.clone())
        .collect();
    // A changed candidate is still open until check's closure decides it, so
    // only a change with none takes the already-checked shortcut; otherwise a
    // candidate check cannot judge would end on "nothing to do" (#16216).
    let all_changed_checked = matches!(scope, Some(ChangeScope::TouchesSeams(_)))
        && gripped_on_change > 0
        && open_on_change == 0
        && candidates.is_empty();
    let loop_range_only_on_change = matches!(scope, Some(ChangeScope::TouchesSeams(_)))
        && classified
            .iter()
            .filter(|entry| !off_change(entry))
            .all(loop_header_range_bound_probe)
        && classified.iter().any(|entry| !off_change(entry));
    let unparsed_files = match (&scope, diff.as_deref()) {
        (Some(ChangeScope::TouchesNoSeam(_)), Some(files)) => {
            unparsed_change::unparsed_changed_files(root, files)
        }
        _ => Vec::new(),
    };
    let mut change = if all_changed_checked {
        NoEligibleChange::AlreadyChecked
    } else if !unparsed_files.is_empty() {
        NoEligibleChange::Unparsed
    } else if matches!(scope, Some(ChangeScope::TouchesNoSeam(_))) || loop_range_only_on_change {
        NoEligibleChange::NoRepairableCode
    } else if matches!(scope, Some(ChangeScope::TouchesSeams(_))) && open_on_change > 0 {
        NoEligibleChange::OpenOnChange
    } else {
        NoEligibleChange::Other
    };
    if all_changed_checked {
        // Every spot on the changed lines is already gripped: say only that.
        // A missing-evidence or test-layout demand about code the change
        // never touched would contradict `ripr check`'s "nothing to repair".
        changed_reasons.extend(
            gripped_reasons
                .into_iter()
                .filter(|(off, _)| !off)
                .map(|(_, reason)| reason),
        );
    } else {
        if !loop_range_only_on_change {
            for (reason, label, count, hints_differ) in blocked_groups {
                let mut text = format!("{label}: {reason}");
                if count > 1 {
                    text.push_str(&format!(" (and {} other gaps in the same state", count - 1));
                    if hints_differ {
                        text.push_str("; the next step may differ for them, see `ripr check`");
                    }
                    text.push(')');
                }
                changed_reasons.push(text);
            }
        }
        let mut gripped_off_change = 0usize;
        let mut gripped_other_check = 0usize;
        for (off, reason) in gripped_reasons {
            if scope.is_none() {
                // Without the diff, the reason names its own spot only.
                changed_reasons.push(reason);
            } else if off {
                gripped_off_change += 1;
            } else {
                // The change still has an open finding: a gripped spot on the
                // same lines is a different check, never the verdict on it.
                gripped_other_check += 1;
            }
        }
        outside = OutsideCounts {
            repairable: eligible_off_change,
            blocked: blocked_off_change,
            noticed: gripped_off_change,
            unexamined,
        };
        // Listed first: it is the one count that covers most of the repository.
        if unexamined > 0 {
            outside_reasons.push(format!(
                "{} (`ripr pilot` explores the whole repository)",
                unexamined_phrase(unexamined, false)
            ));
        }
        if eligible_off_change > 0 {
            let (noun, verb) = if eligible_off_change == 1 {
                ("spot", "is")
            } else {
                ("spots", "are")
            };
            let lead = match &scope {
                _ if !unparsed_files.is_empty() => String::new(),
                Some(ChangeScope::TouchesNoSeam(lines)) => format!(
                    "your changed lines ({lines}) touch no code ripr can start a repair on, the same as `ripr check`; "
                ),
                _ => String::new(),
            };
            outside_reasons.push(
                format!(
                    "{lead}{eligible_off_change} repairable {noun} outside your changed lines {verb} not offered, since repairing {} would not address your change (to repair one anyway, pass its id: `ripr repair <seam-id>`)",
                    if eligible_off_change == 1 { "it" } else { "them" }
                ),
            );
        }
        if blocked_off_change > 0 {
            let noun = if blocked_off_change == 1 {
                "spot outside your changed lines cannot start a repair either and is"
            } else {
                "spots outside your changed lines cannot start a repair either and are"
            };
            outside_reasons.push(format!(
                "{blocked_off_change} {noun} not listed, since that says nothing about your change"
            ));
        }
        if gripped_off_change > 0 {
            let noun = if gripped_off_change == 1 {
                "spot outside your changed lines is"
            } else {
                "spots outside your changed lines are"
            };
            outside_reasons.push(format!(
                "{gripped_off_change} {noun} already noticed by existing tests and not listed, since that says nothing about your change"
            ));
        }
        if gripped_other_check > 0 {
            let noun = if gripped_other_check == 1 {
                "part of your changed lines is"
            } else {
                "parts of your changed lines are"
            };
            changed_caveats.push(format!(
                "{gripped_other_check} other {noun} already noticed by existing tests, but that is a different check than the one still open, so it does not mean the open one is covered"
            ));
        }
        // A change on lines with no repairable code says so first, even when
        // no repairable spot elsewhere carries that lead (#11111 burn-down).
        if !unparsed_files.is_empty() {
            let (verb, them) = if unparsed_files.len() == 1 {
                ("does", "it")
            } else {
                ("do", "them")
            };
            lead_reasons.insert(
                0,
                format!(
                    "{} {verb} not parse, so ripr cannot read your changes in {them}",
                    unparsed_files.join(", ")
                ),
            );
        } else if (eligible_off_change == 0 || loop_range_only_on_change)
            && let Some(lines) = scope.as_ref().and_then(|scope| match scope {
                ChangeScope::TouchesNoSeam(lines) => Some(lines.clone()),
                ChangeScope::TouchesSeams(files) if loop_range_only_on_change => {
                    changed_rust_production_lines(files)
                }
                _ => None,
            })
        {
            lead_reasons.insert(
                0,
                format!(
                    "your changed lines ({lines}) touch no code ripr can start a repair on, the same as `ripr check`"
                ),
            );
        }
    }
    // #11246: inference only narrows. When no changed line could be read, the
    // spots above are not scoped to the change, and the text says so first
    // (the reason list is capped, so it is placed where it survives).
    let narrowed = matches!(scope, Some(ChangeScope::TouchesSeams(_)));
    // #16113: a run that classified no seam lists no spot, so its note names
    // the search instead of "the spots below".
    let subject = if total_seams == 0 {
        unscoped_subject::REFUSAL_SEARCH
    } else {
        unscoped_subject::REFUSAL_SPOTS
    };
    if let Some(note) = (!narrowed)
        .then(|| unscoped_diff_note(diff.as_deref(), base, subject))
        .flatten()
    {
        lead_reasons.insert(0, note);
    }
    // #12831: eligible seams on the change. `ripr check` is the authority on
    // the change, so its single recommended start wins; failing that, a seam
    // whose check finding is already noticed, or which check cannot judge
    // (and so offers no start for), is no start here either (#12849). Only a
    // seam among the eligible ones is taken; no first or newest pick. A lone
    // eligible seam is held to the same rule (#14872): starting it while
    // check reads its finding as noticed would contradict check.
    if !candidates.is_empty()
        && matches!(scope, Some(ChangeScope::TouchesSeams(_)))
        && let Some(output) = check_run.as_ref()
    {
        if let Some(chosen) = check_recommended_start(root, &config, output, &candidates) {
            candidates.retain(|(id, _)| *id == chosen);
        } else {
            let before = candidates.len();
            let mut left_open = false;
            let mut kept = Vec::new();
            // Rows check leaves open: check's top gap first, then report
            // order; the lone-survivor row (below) trails them.
            let mut open_rows: Vec<(usize, String)> = Vec::new();
            let check_top = crate::output::human::selected_triage_finding(output, &config);
            for (id, note) in std::mem::take(&mut candidates) {
                let closed = classified
                    .iter()
                    .find(|entry| entry.seam.id().as_str() == id)
                    .and_then(|entry| {
                        let gap_id = repair_packet_eligibility(entry).readiness.canonical_gap_id;
                        super::repair_card_handoff::finding_for_seam(
                            &output.findings,
                            entry,
                            gap_id.as_deref(),
                            &classified,
                        )
                        .map(|finding| (entry, finding))
                    })
                    .and_then(|(entry, finding)| {
                        if finding.class == crate::domain::ExposureClass::Exposed {
                            Some((
                                None,
                                format!("{}: {CHECK_NOTICED_REASON}", seam_label(entry)),
                            ))
                        } else if super::gap_bound_repair::finding_is_static_limited(finding)
                            && !super::repair_card_handoff::workspace_reads_uncalled_value(
                                finding, entry,
                            )
                        {
                            // #15926: check's top gap (the finding its human
                            // triage selects), when it is a changed candidate
                            // check closes, leads the open rows so the cap
                            // does not hide it; the rest follow report order.
                            let rank = if check_top.is_some_and(|top| std::ptr::eq(top, finding)) {
                                0
                            } else {
                                output
                                    .findings
                                    .iter()
                                    .position(|candidate| std::ptr::eq(candidate, finding))
                                    .map_or(usize::MAX - 1, |position| position + 1)
                            };
                            Some((
                                Some(rank),
                                format!("{}: {}", seam_label(entry), check_limited_reason(finding)),
                            ))
                        } else {
                            None
                        }
                    });
                match closed {
                    Some((Some(rank), reason)) => {
                        left_open = true;
                        open_rows.push((rank, reason));
                    }
                    Some((None, reason)) => changed_reasons.push(reason),
                    None => kept.push((id, note)),
                }
            }
            // Check recommended none of the rest. A lone survivor of a
            // narrowing would otherwise read as the only choice and start on
            // its own; it is offered by id instead.
            if kept.len() == 1 && kept.len() < before {
                let (_, note) = kept.remove(0);
                left_open = true;
                open_rows.push((
                    usize::MAX,
                    format!(
                        "the code at {} `{}`: `ripr check` recommends no repair start for this change; to repair it anyway, run `{}`",
                        note.location, note.code, note.command
                    ),
                ));
            }
            // #15926: what check leaves open on the change leads the changed
            // rows (check's top gap first), ahead of the repair-only states.
            open_rows.sort_by_key(|(rank, _)| *rank);
            changed_reasons.splice(0..0, open_rows.into_iter().map(|(_, reason)| reason));
            candidates = kept;
            change = change_after_closure(change, !candidates.is_empty(), left_open, before > 0);
        }
    }
    if loop_range_only_on_change {
        change = NoEligibleChange::NoRepairableCode;
    }
    if change == NoEligibleChange::AlreadyChecked && !all_changed_checked && gripped_on_change > 0 {
        // Check's closure found every changed candidate already noticed, so
        // this is the already-checked shape after all: name the gripped spots
        // themselves (not "a different check than the one still open") and
        // leave out the spots outside the change, as the shortcut does.
        changed_caveats = gripped_on_change_reasons;
        outside_reasons.clear();
        outside = OutsideCounts::default();
    }
    changed_reasons.append(&mut changed_caveats);
    let (reasons, reasons_total) =
        order_no_eligible_reasons(&lead_reasons, &changed_reasons, &outside_reasons, outside);
    let (eligible_ids, candidate_notes): (Vec<String>, Vec<RepairCandidateNote>) =
        candidates.into_iter().unzip();
    let head = current_git_head(root).ok();
    let spec = if eligible_ids.len() == 1 {
        Some(repair_start_command_spec(&bound, &eligible_ids[0]))
    } else {
        None
    };
    let decision = decide_repair_start(&RepairStartFacts {
        root_display: &bound,
        eligible_ids: &eligible_ids,
        total_seams,
        ineligible_reasons: &reasons,
        ineligible_reasons_total: reasons_total,
        head: head.as_deref(),
        candidate_notes: &candidate_notes,
        start_spec: spec.as_ref(),
        change,
    })?;
    // #13701: a menu or a single start chosen with no readable change is not
    // narrowed to it either, so it carries the same note the refusal leads
    // with. `ripr repair` prints the refusal's copy from its reasons;
    // `ripr continue`, which leaves the reasons out, prints this one.
    let subject = match &decision {
        RepairStartDecision::Start { .. } => Some(unscoped_subject::STARTED_SPOT),
        RepairStartDecision::Action(..) => Some(unscoped_subject::OFFERED_CHOICES),
        RepairStartDecision::NoEligible { .. } => Some(unscoped_subject::COUNTED_SPOTS),
    };
    let unscoped_note = subject
        .filter(|_| !narrowed)
        .and_then(|subject| unscoped_diff_note(diff.as_deref(), base, subject));
    Ok(ResolvedRepairStart {
        zero_seam_check,
        decision,
        unscoped_note,
    })
}

/// A resolved bare `ripr repair`: the decision, and whether the selection
/// behind a start or a menu was narrowed to the change (#13701).
pub(crate) struct ResolvedRepairStart {
    pub(crate) zero_seam_check: Option<super::diff_source::DefaultBranchCheck>,
    pub(crate) decision: RepairStartDecision,
    /// The unscoped note (#11246) when the outcome was reached with no
    /// readable change, so it is not narrowed to the change; `None` when the
    /// diff was read (the selection is then scoped by it). A no-eligible
    /// outcome also leads its reasons with the note, so only a caller that
    /// leaves those out (`ripr continue`) prints this copy.
    pub(crate) unscoped_note: Option<String>,
}

/// The rerun that narrows an unscoped bare `ripr repair` to the change
/// (#13701): the same root with an explicit `--base`, whose ref the reader
/// names, so it is a template, never a runnable step.
pub(crate) fn unscoped_base_command(root_display: &str) -> String {
    format!(
        "ripr repair --root {} --base <ref>",
        shell_arg(root_display)
    )
}

/// The outcome after check's closure dropped candidates (#12861). Only a spot
/// check cannot judge, or a survivor check did not recommend, leaves something
/// to write by hand; when every candidate was dropped as already noticed there
/// is nothing to do. Outcomes other than `Other` are already decided.
fn change_after_closure(
    change: NoEligibleChange,
    candidates_left: bool,
    left_open: bool,
    dropped_any: bool,
) -> NoEligibleChange {
    match change {
        NoEligibleChange::Other if candidates_left || left_open => NoEligibleChange::OpenOnChange,
        NoEligibleChange::Other if dropped_any => NoEligibleChange::AlreadyChecked,
        other => other,
    }
}

/// The part of a not-ready reason that names its state: everything before the
/// by-hand hint (#12959), so seams missing the same evidence group together.
fn reason_state(reason: &str) -> &str {
    reason
        .split_once(": write the test by hand")
        .map_or(reason, |(state, _)| state)
}

/// The by-hand hint of a not-ready reason, or `None` when it has none.
fn reason_hint(reason: &str) -> Option<&str> {
    reason
        .split_once(": write the test by hand")
        .map(|(_, hint)| hint)
}

#[cfg(test)]
mod reason_group_tests;

/// The seam of the one repair start the default `ripr check` prints for the
/// change, when it is among the eligible `candidates` and holds no inline
/// test target in an uncommitted production file. `None` when check names no
/// start or another seam (fail-closed: the caller keeps its selection prompt).
/// A dirty production premise (#13636) does not withhold the pick: the before
/// phase refuses that start itself and names the commit to make.
fn check_recommended_start(
    root: &Path,
    config: &crate::config::RiprConfig,
    output: &super::CheckOutput,
    candidates: &[(String, RepairCandidateNote)],
) -> Option<String> {
    let mut seam_index = None;
    let mut route = check_repair_route(root, config, output, &mut seam_index);
    if let Some(displaced) = displaced_repair_route(root, config, output, &route, &mut seam_index) {
        route = crate::app::CheckRepairRoute::Route(displaced);
    }
    recommended_seam(route, candidates)
}

fn recommended_seam(
    route: crate::app::CheckRepairRoute,
    candidates: &[(String, RepairCandidateNote)],
) -> Option<String> {
    match route {
        crate::app::CheckRepairRoute::Route(route)
            if route.uncommitted_target.is_none()
                && candidates.iter().any(|(id, _)| *id == route.seam_id) =>
        {
            Some(route.seam_id)
        }
        _ => None,
    }
}

/// Why a changed spot has no repair start when `ripr check` cannot judge it
/// (#12849): check offers none for a static-limited finding.
const CHECK_UNKNOWN_REASON: &str = "`ripr check` cannot tell from reading the code whether tests would notice this and offers no repair start for it, so inspect it by hand before adding a test";

/// Why a changed spot check reads as `no_static_path` is no start (#15926):
/// check does tell here, no test reaches the code, so the unknown sentence
/// ("cannot tell ... inspect it by hand") would misdescribe it.
/// The reason for a no-path finding whose owner nothing in the workspace calls
/// (#15926). Check can offer a start for it, so the reason does not say it
/// offers none.
const CHECK_UNREFERENCED_REASON: &str = "`ripr check` finds no test that reaches this changed code, and nothing in the workspace calls it: write a new test that calls it (`ripr check` prints the repair start when it can offer one)";
const CHECK_NO_PATH_REASON: &str = "`ripr check` finds no test that reaches this changed code and offers no repair start for it, so write a new test for it by hand (`ripr check` shows the detail, and a stub command when it can draft one)";

/// The check-limited reason for a finding check offers no start for: the
/// no-path sentence for `no_static_path`, the unknown sentence otherwise.
fn check_limited_reason(finding: &crate::domain::Finding) -> &'static str {
    if finding.is_unreferenced_no_static_path() {
        CHECK_UNREFERENCED_REASON
    } else if finding.class == crate::domain::ExposureClass::NoStaticPath
        && finding.static_limit_kind.is_none()
    {
        CHECK_NO_PATH_REASON
    } else {
        CHECK_UNKNOWN_REASON
    }
}

/// Why a changed spot needs no repair when `ripr check` already reads it as
/// noticed by a test (#11401). It speaks to the changed code itself, unlike
/// [`GRIPPED_SPOT_REASON`].
const CHECK_NOTICED_REASON: &str = "`ripr check` reads this changed code as already noticed by a test, so there is no gap to repair here";

/// Why a changed spot is not called checked when `ripr check` could not run
/// to confirm it (#15278): nothing is claimed about check's reading.
const CHECK_UNAVAILABLE_REASON: &str = "ripr could not run `ripr check` to confirm that existing tests notice this changed code, so it is not read as checked; inspect it by hand";

/// Turn the refusal of each changed seam that `ripr check` reads as noticed
/// into an already-gripped one. Check is the authority for a changed line, and
/// the seam inventory is a separate producer that follows fewer calls (it does
/// not trace into another workspace crate), so it can leave such a seam
/// startable or "not ready" beside a test check already counts.
///
/// Only ever closes a start: a seam is never made startable, and a check that
/// cannot run or reads nothing keeps every refusal as the seam producer made
/// it. The finding binds to its seam through the shared location join
/// ([`finding_names_seam_by_location`]), never by a gap id of its own.
///
/// The check analysis is expensive on a large repository, so it runs at most
/// once per call and only when it could change the answer: some open seam on
/// the changed lines passes `could_close` (see [`call_may_cross_a_crate`]).
/// `run_check` returns the findings of the default check, or `None` when it
/// cannot run.
fn notice_what_check_notices<'a>(
    mut refusals: Vec<(
        &'a crate::analysis::ClassifiedSeam,
        Option<(RefusalKind, String)>,
    )>,
    classified: &[crate::analysis::ClassifiedSeam],
    on_change: impl Fn(&crate::analysis::ClassifiedSeam) -> bool,
    could_close: impl Fn(&crate::analysis::ClassifiedSeam) -> bool,
    run_check: impl FnOnce() -> Option<Vec<crate::domain::Finding>>,
) -> Vec<(
    &'a crate::analysis::ClassifiedSeam,
    Option<(RefusalKind, String)>,
)> {
    let open: Vec<usize> = refusals
        .iter()
        .enumerate()
        .filter(|(_, (entry, refusal))| {
            on_change(entry)
                && !matches!(refusal, Some((RefusalKind::AlreadyGripped, _)))
                && could_close(entry)
        })
        .map(|(position, _)| position)
        .collect();
    if open.is_empty() {
        return refusals;
    }
    let Some(findings) = run_check() else {
        return refusals;
    };
    let noticed: Vec<&crate::domain::Finding> = findings
        .iter()
        .filter(|finding| finding.class == crate::domain::ExposureClass::Exposed)
        .collect();
    for position in open {
        let entry = refusals[position].0;
        if noticed.iter().any(|finding| {
            super::repair_card_handoff::finding_names_seam_by_location(finding, entry, classified)
        }) {
            refusals[position].1 = Some((
                RefusalKind::AlreadyGripped,
                CHECK_NOTICED_REASON.to_string(),
            ));
        }
    }
    refusals
}

/// Why a changed spot whose whole seam the inventory reads as gripped is still
/// open: `ripr check` does not read the changed line as noticed (#15278).
fn check_reads_open_reason(finding: &crate::domain::Finding) -> String {
    if super::gap_bound_repair::finding_reads_unreached_or_limited(finding) {
        check_limited_reason(finding).to_string()
    } else {
        // #18028: only a reach ripr established may be called "reached". A weak
        // or reachable class whose reach stage is unconfirmed or callee-only
        // keeps the class label (the reason's machine-visible prefix) but
        // claims no reaching test.
        let reading = if crate::output::human::finding_reach_claim_is_unsupported(finding) {
            "ripr could not confirm that a test reaches it, so it cannot tell whether tests notice it"
        } else {
            "tests reach it but do not clearly notice it"
        };
        format!(
            "`ripr check` reads this changed code as {} ({reading}), and the existing tests that grip the spot elsewhere do not close that: write or strengthen the test by hand",
            finding.class.plain_label()
        )
    }
}

/// The reverse of [`notice_what_check_notices`]: turn the already-gripped
/// refusal of each changed seam that `ripr check` reads as anything but exposed
/// into a not-ready one, so bare repair never says "existing tests already
/// check it, and `ripr check` reports the same" while check reports a gap or a
/// limit on the changed line (#15278).
///
/// Only ever opens a refusal: a seam is never made startable. The finding binds
/// to its seam through the shared location join
/// ([`finding_names_seam_by_location`]). Check runs at most once, and only when
/// a changed seam is read as gripped. `run_check` returns the findings of the
/// default check, or `None` when it cannot run; then no check claim is
/// possible, so the changed gripped seams are opened too (fail-closed) with a
/// reason that makes no claim about check.
fn reopen_gripped_that_check_reads_open<'a>(
    mut refusals: Vec<(
        &'a crate::analysis::ClassifiedSeam,
        Option<(RefusalKind, String)>,
    )>,
    classified: &[crate::analysis::ClassifiedSeam],
    on_change: impl Fn(&crate::analysis::ClassifiedSeam) -> bool,
    run_check: impl FnOnce() -> Option<Vec<crate::domain::Finding>>,
) -> Vec<(
    &'a crate::analysis::ClassifiedSeam,
    Option<(RefusalKind, String)>,
)> {
    let gripped: Vec<usize> = refusals
        .iter()
        .enumerate()
        .filter(|(_, (entry, refusal))| {
            on_change(entry) && matches!(refusal, Some((RefusalKind::AlreadyGripped, _)))
        })
        .map(|(position, _)| position)
        .collect();
    if gripped.is_empty() {
        return refusals;
    }
    let Some(findings) = run_check() else {
        for position in gripped {
            refusals[position].1 = Some((
                RefusalKind::Unverified,
                CHECK_UNAVAILABLE_REASON.to_string(),
            ));
        }
        return refusals;
    };
    for position in gripped {
        let entry = refusals[position].0;
        // A gap check names leads over a static limit on the same seam, the
        // way check itself leads with the gap (#14266), so the reason does
        // not depend on the order of check's findings.
        if let Some(refusal) = check_reading_from_findings(&findings, entry, classified).refusal() {
            refusals[position].1 = Some(refusal);
        }
    }
    refusals
}

/// A cheap, fail-closed pre-test for [`notice_what_check_notices`]: whether
/// check could read this seam as noticed through a call from another crate,
/// the one thing the seam producer cannot follow. True only when the workspace
/// holds a package manifest besides the owner's own (`manifest_dirs`, from
/// the path-only workspace scan) and the owner is a `pub fn` declared in a
/// library source file of its package (the library root or one of its
/// modules, inline or in a file), the shapes another crate can name as
/// `<crate>::<fn>` or `<crate>::<module>::<fn>`. Whether the module path is
/// really public is check's decision, not this pre-test's. A source that
/// cannot be read answers true.
fn call_may_cross_a_crate(
    root: &Path,
    entry: &crate::analysis::ClassifiedSeam,
    manifest_dirs: &[String],
) -> bool {
    let file = entry.seam.file();
    // The manifest prefixes are workspace-relative; a seam file may be
    // spelled absolute under the root.
    let relative = file.strip_prefix(root).unwrap_or(file);
    let components: Vec<_> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    // The package directory is everything above the last `src` directory; the
    // library target is any file there but `main.rs` and `src/bin/`.
    let Some(src_at) = components
        .iter()
        .take(components.len().saturating_sub(1))
        .rposition(|part| part == "src")
    else {
        return false;
    };
    let below_src = &components[src_at + 1..];
    if below_src.first().is_some_and(|first| first == "bin") || below_src == ["main.rs".to_string()]
    {
        return false;
    }
    let owner_dir = components[..src_at]
        .iter()
        .filter(|part| part.as_str() != "." && part.as_str() != "/")
        .cloned()
        .collect::<Vec<_>>()
        .join("/");
    let owner_prefix = if owner_dir.is_empty() {
        String::new()
    } else {
        format!("{owner_dir}/")
    };
    if !manifest_dirs.iter().any(|dir| *dir != owner_prefix) {
        return false;
    }
    let name = entry
        .seam
        .owner()
        .rsplit("::")
        .next()
        .unwrap_or_default()
        .to_string();
    let path = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    let Ok(source) = std::fs::read_to_string(path) else {
        return true;
    };
    source
        .lines()
        .any(|line| declares_public_fn(line.trim_start(), &name))
}

/// Whether `line` opens `pub [const] [async] [unsafe] [extern "abi"] fn <name>`.
fn declares_public_fn(line: &str, name: &str) -> bool {
    let Some(mut rest) = line
        .strip_prefix("pub")
        .filter(|rest| rest.starts_with(char::is_whitespace))
    else {
        return false;
    };
    loop {
        rest = rest.trim_start();
        if let Some(after) = ["const", "async", "unsafe"].iter().find_map(|word| {
            rest.strip_prefix(word)
                .filter(|tail| tail.starts_with(char::is_whitespace))
        }) {
            rest = after;
        } else if let Some(after) = rest.strip_prefix("extern") {
            let after = after.trim_start();
            rest = match after
                .strip_prefix('"')
                .and_then(|quoted| quoted.split_once('"'))
            {
                Some((_, tail)) => tail,
                None => after,
            };
        } else {
            break;
        }
    }
    rest.strip_prefix("fn")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix(name))
        .is_some_and(|tail| tail.starts_with(['(', '<']))
}

/// Why an already-gripped spot needs no repair, naming its limits.
const GRIPPED_SPOT_REASON: &str = "existing tests already check it, so there is no gap to repair at this spot; this speaks only to this spot, not to what you changed (`ripr check` judges your changed lines)";

/// Why a wrapper that restates a gripped error variant needs no repair. It
/// is inferred from the same-line match, so it does not claim the engine
/// classified the wrapper itself as gripped.
const GRIPPED_WRAPPER_REASON: &str = "this line restates behavior the existing tests already check (its error value), so it adds no separate gap to repair; this speaks only to this spot, not to what you changed (`ripr check` judges your changed lines)";

/// The facts the wrapper match compares for one seam.
struct SeamKey<'a> {
    kind: crate::analysis::seams::SeamKind,
    file: &'a Path,
    line: usize,
    expression: &'a str,
}

fn seam_key(entry: &crate::analysis::ClassifiedSeam) -> SeamKey<'_> {
    SeamKey {
        kind: entry.seam.kind(),
        file: entry.seam.file(),
        line: entry.seam.display_line(),
        expression: entry.seam.expression(),
    }
}

/// Whether `entry` is the return-value seam of `return <expression>;` where
/// `<expression>` is an error-variant seam in `gripped` on the same line: the
/// wrapper restates that gripped behavior, so it adds no open check. Same file,
/// same line and an exact expression match; nothing looser.
fn wraps_gripped_error_variant(
    entry: &crate::analysis::ClassifiedSeam,
    gripped: &[&crate::analysis::ClassifiedSeam],
) -> bool {
    let entry = seam_key(entry);
    gripped
        .iter()
        .any(|other| restates_error_variant(&entry, &seam_key(other)))
}

fn restates_error_variant(entry: &SeamKey<'_>, other: &SeamKey<'_>) -> bool {
    use crate::analysis::seams::SeamKind;
    let normalize = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    entry.kind == SeamKind::ReturnValue
        && other.kind == SeamKind::ErrorVariant
        && other.file == entry.file
        && other.line == entry.line
        && normalize(entry.expression) == format!("return {}", normalize(other.expression))
}

/// How the diff a bare `ripr check` reads relates to the seam inventory.
enum ChangeScope<'a> {
    /// The diff touches at least one seam: only those seams are the change.
    TouchesSeams(&'a [crate::analysis::ChangedFile]),
    /// The diff changes Rust production lines, none inside a seam; the
    /// string names up to three of them for the refusal.
    TouchesNoSeam(String),
}

/// `src/lib.rs:1, src/lib.rs:12` for the Rust production lines (outside any
/// `tests/` directory) a diff changes, or `None` when it changes none.
fn changed_rust_production_lines(files: &[crate::analysis::ChangedFile]) -> Option<String> {
    const LISTED: usize = 3;
    let mut lines: Vec<String> = Vec::new();
    for file in files {
        let path = normalized_relative_path(&file.path);
        let is_production = path.ends_with(".rs")
            && !path
                .split('/')
                .any(|component| component == "tests" || component == "benches");
        if !is_production {
            continue;
        }
        for line in file.added_lines.iter().chain(file.removed_lines.iter()) {
            let label = format!("{path}:{}", line.new_side_line);
            if !lines.contains(&label) {
                lines.push(label);
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    let more = lines.len().saturating_sub(LISTED);
    lines.truncate(LISTED);
    let mut text = lines.join(", ");
    if more > 0 {
        text.push_str(&format!(", and {more} more"));
    }
    Some(text)
}

/// Whether `files` (a parsed diff) adds, or deletes next to, a line inside
/// the seam's span (its display line when no span was recorded).
fn seam_touches_change(
    entry: &crate::analysis::ClassifiedSeam,
    files: &[crate::analysis::ChangedFile],
) -> bool {
    let seam_file = normalized_relative_path(entry.seam.file());
    let (start, end) = entry.seam.span().map_or(
        (entry.seam.display_line(), entry.seam.display_line()),
        |span| (span.start_line, span.end_line),
    );
    files
        .iter()
        .filter(|file| normalized_relative_path(&file.path) == seam_file)
        .any(|file| {
            file.added_lines
                .iter()
                .chain(file.removed_lines.iter())
                .any(|line| (start..=end).contains(&line.new_side_line))
        })
}

/// Whether the added or the removed lines `files` holds for the seam's file
/// contain the seam's own code, on the seam or off it (#20497). Whitespace is
/// ignored, so code split over several changed lines still matches.
fn change_holds_seam_text(
    entry: &crate::analysis::ClassifiedSeam,
    files: &[crate::analysis::ChangedFile],
) -> bool {
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    let seam_file = normalized_relative_path(entry.seam.file());
    let seam_text = squeeze(entry.seam.expression());
    files
        .iter()
        .filter(|file| normalized_relative_path(&file.path) == seam_file)
        .flat_map(|file| [&file.added_lines, &file.removed_lines])
        .any(|lines| {
            lines
                .iter()
                .map(|line| squeeze(&line.text))
                .collect::<String>()
                .contains(&seam_text)
        })
}

/// #11400: whether `entry` is the return-value seam on a line, with the same
/// returned expression, that the changed constant reaches
/// (`changed_const_reader_return_lines`).
fn seam_reads_changed_const(
    entry: &crate::analysis::ClassifiedSeam,
    const_readers: &[(std::path::PathBuf, usize, String)],
) -> bool {
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    entry.seam.kind() == crate::analysis::seams::SeamKind::ReturnValue && {
        let seam_file = normalized_relative_path(entry.seam.file());
        let seam_text = squeeze(entry.seam.expression());
        const_readers.iter().any(|(file, line, expression)| {
            normalized_relative_path(file) == seam_file
                && entry.seam.display_line() == *line
                && squeeze(expression) == seam_text
        })
    }
}

/// A path as a refusal or selection line prints it: the stable spelling, kept
/// on one line. Matching uses [`normalized_relative_path`], never this.
fn printed_path(path: &Path) -> String {
    crate::output::path::prose_path_text(&crate::analysis::stable_path_text(path))
}

fn normalized_relative_path(path: &Path) -> String {
    let text = crate::analysis::stable_path_text(path);
    text.strip_prefix("./").unwrap_or(&text).to_string()
}

/// `the code at src/lib.rs:6 `acc``: where a refused seam is and its own code, so a
/// whole-seam reason is never read as the verdict on another line.
fn seam_label(entry: &crate::analysis::ClassifiedSeam) -> String {
    let file = printed_path(entry.seam.file());
    format!(
        "the code at {file}:{} `{}`",
        entry.seam.display_line(),
        collapsed_code(entry.seam.expression())
    )
}

/// The crate's existing out-of-line `#[cfg(test)] mod name;` file (for example
/// `src/tests.rs`), when the crate root next to `seam_file`'s `src/` directory
/// declares exactly one and that file exists. `None` when it cannot be found
/// cheaply and unambiguously, so the caller falls back to generic wording.
fn crate_out_of_line_test_module_file(root: &Path, seam_file: &Path) -> Option<String> {
    let src_dir = seam_file
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "src"))?;
    // The seam's own module tree: `src/main.rs` (and modules only it
    // declares) belong to the binary, and a `src/bin/` target is its own
    // crate, so only a seam under the library tree may name the library's
    // test module. Anything else falls back to generic wording.
    let relative = seam_file.strip_prefix(src_dir).ok()?;
    if relative.starts_with("bin") || relative == Path::new("main.rs") {
        return None;
    }
    let crate_root = src_dir.join("lib.rs");
    if !root.join(&crate_root).is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(root.join(&crate_root)).ok()?;
    let source = crate::analysis::rust_source_text(raw.as_bytes()).text;
    let mut files = crate::analysis::governed_cfg_test_modules(&source)?
        .into_iter()
        .filter(|module| {
            !module.is_inline && module.parent_modules.is_empty() && module.enabled_in_test_build
        })
        .filter_map(|module| {
            [
                src_dir.join(format!("{}.rs", module.name)),
                src_dir.join(&module.name).join("mod.rs"),
            ]
            .into_iter()
            .find(|candidate| root.join(candidate).is_file())
        });
    let only = files.next()?;
    files.next().is_none().then(|| printed_path(&only))
}

/// The two-sentence refusal for a seam whose repair has no test file ripr can
/// edit (#10978): where the change is, why ripr cannot pick a place for the
/// test, and what to do next, with the stub command pre-filled. `source` is
/// the seam's file text, used to name inline test modules and check whether
/// the proposed predicate input can distinguish the change.
pub(crate) fn no_test_route_refusal(
    root: &Path,
    seam_id: &str,
    seam: Option<&crate::analysis::ClassifiedSeam>,
    source: Option<&str>,
) -> String {
    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let Some(entry) = seam else {
        return format!(
            "ripr did not start a repair for `{seam_id}`: it found no test file it can safely edit, and no gap with that id exists in the current code. Run `ripr check` to list the current findings, then write the test by hand or run `ripr agent stub --root {root_arg} --at FILE:LINE --kind KIND` with the location and kind it prints."
        );
    };
    let file = printed_path(entry.seam.file());
    let line = entry.seam.display_line();
    let inline: Vec<String> = source
        .and_then(crate::analysis::governed_cfg_test_modules)
        .map(|modules| {
            modules
                .into_iter()
                .filter(|module| module.is_inline)
                .map(|module| module.name)
                .collect()
        })
        .unwrap_or_default();
    let is_production_rust = file.ends_with(".rs") && !crate::analysis::is_test_surface_path(&file);
    // #15279: a file in `tests/` links the library from outside, so it cannot
    // name a private owner. Only a crate-root `pub fn` of a library root can
    // take the `tests/` advice; every other owner needs a test inside the crate.
    let in_crate_only = is_production_rust
        && !source.is_some_and(|text| {
            crate::analysis::new_test_target::seam_owner_importable_by_integration_tests(
                root,
                entry.seam.file(),
                text,
                line,
            )
        });
    let (why, place) = match inline.as_slice() {
        [] if in_crate_only && is_production_rust => (
            format!(
                "`{file}` has no `#[cfg(test)]` test module and ripr cannot confirm that a file in `tests/` can import its owner"
            ),
            match crate_out_of_line_test_module_file(root, entry.seam.file()) {
                Some(module_file) => format!(
                    "the crate's existing test module in `{module_file}` (or a new `#[cfg(test)]` module inside the crate)"
                ),
                None => format!(
                    "a `#[cfg(test)]` module inside the crate, for example a new `mod tests` in `{file}`"
                ),
            },
        ),
        [] => (
            format!(
                "it found no test in `tests/` that it can safely add to and `{file}` has no `#[cfg(test)]` test module"
            ),
            "a file in `tests/`".to_string(),
        ),
        [only] if is_production_rust => (
            format!(
                "it could not confirm that `mod {only}` in `{file}` is a safe place to add the test"
            ),
            format!("`mod {only}` in `{file}`"),
        ),
        names if is_production_rust => {
            let listed = names
                .iter()
                .map(|name| format!("`mod {name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            (
                format!(
                    "`{file}` has {} test modules ({listed}) and ripr cannot tell which one to edit",
                    names.len()
                ),
                if in_crate_only {
                    "one of those modules".to_string()
                } else {
                    "one of those modules or in a file in `tests/`".to_string()
                },
            )
        }
        _ => (
            "it found no test file it can safely edit".to_string(),
            "a file in `tests/`".to_string(),
        ),
    };
    if entry.seam.kind() == crate::analysis::seams::SeamKind::PredicateBoundary
        && weak_oracle_guidance(entry).is_none()
        && source.is_some_and(|text| {
            matches!(
                rust_test_stub_for_selected_classified_seam(root, entry, text, None),
                Err(TestStubRefusal::SameBoundaryOutput)
            )
        })
    {
        let refusal = TestStubRefusal::SameBoundaryOutput.reason();
        return format!(
            "ripr did not start a repair for the change at `{file}:{line}`: {why}. A starter test would not help because {refusal}. {SAME_BOUNDARY_OUTPUT_GUIDANCE}"
        );
    }
    let family = crate::analysis::probe_family_for_seam_kind(entry.seam.kind());
    let selector = super::test_stub::stub_selector_args(Some(root), &entry.seam, family);
    let stub = format!("ripr agent stub --root {root_arg} {selector}");
    // #19156: a crate whose `tests/` file already calls the owner was told
    // ripr found no test there. When a test calls the owner and the route
    // readiness names a check ripr still needs, that check is why no edit
    // target was selected: say it, and start from the calling test.
    let needed = crate::analysis::repair_route::first_plain_missing_check(
        &crate::analysis::repair_route::repair_packet_eligibility(entry)
            .readiness
            .missing_evidence,
    );
    // Only beside a test that calls the owner: with none, the layout reason
    // above is the true first obstacle and stays.
    let (why, place) = match needed.zip(calling_test_place(root, entry)) {
        Some((needed, beside)) => (
            format!("it cannot shape the test yet: it still needs {needed}"),
            beside,
        ),
        None => (why, format!("in {place}")),
    };
    // The stub command is pre-filled unless the stub generator is known to
    // refuse this seam's shape. Without the source the answer is unknown and
    // the command stays, as before. So does it for a class the classified
    // lookup does not call a gap: the printed `--at ... --kind` form reads
    // the file's shape and does not ask the class; it is withheld when that
    // shape would send `--at` to another line's seam (#11978).
    let stub_refuses = source.is_some_and(|text| {
        crate::analysis::test_stub::rust_test_stub_for_classified_seam(root, entry, text, None)
            .is_err_and(|refusal| {
                refusal.reason() != crate::analysis::test_stub::TestStubRefusal::NotAGap.reason()
            })
    });
    if stub_refuses || super::test_stub::stub_selector_is_off_target(root, &entry.seam, family) {
        format!(
            "ripr did not start a repair for the change at `{file}:{line}`: {why}. Write the test by hand {place}; no repair attempt was started."
        )
    } else {
        format!(
            "ripr did not start a repair for the change at `{file}:{line}`: {why}. Write the test by hand {place}, or run `{stub}` to preview a starter test; no repair attempt was started."
        )
    }
}

/// Where to write the test by hand when a related test already calls the
/// seam's owner: that test, by name and location (#19156). The same pick as
/// [`reaching_test_guidance`], a direct owner call only, so the place named
/// is one that runs this code.
fn calling_test_place(root: &Path, entry: &crate::analysis::ClassifiedSeam) -> Option<String> {
    let test = crate::analysis::test_grip_evidence::related_test_to_follow(&entry.evidence)
        .filter(|test| test.relation_reason == crate::domain::RelationReason::DirectOwnerCall)?;
    let file = test.file.strip_prefix(root).unwrap_or(&test.file);
    Some(format!(
        "beside `{}` ({}:{}), which already calls this code",
        test.test_name,
        printed_path(file),
        test.line
    ))
}

/// Whether an edit-cage policy rejection means the packet names no editable
/// test target (the case [`no_test_route_refusal`] explains), as opposed to a
/// malformed packet or an invalid edit surface, which keep their own
/// diagnostics. Pinned to the producer's wording by unit tests.
pub(crate) fn is_missing_edit_target_error(error: &str) -> bool {
    error.contains("has no selected edit target")
        || error.contains("is missing allowed edit target")
        || (error.contains("selected edit target `") && error.contains("is not a test surface"))
}

/// Longest changed-code excerpt shown beside a candidate.
const CANDIDATE_CODE_CHARS: usize = 70;

/// A seam's own expression collapsed to one line and bounded.
fn collapsed_code(expression: &str) -> String {
    let collapsed = expression.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > CANDIDATE_CODE_CHARS {
        let cut: String = collapsed.chars().take(CANDIDATE_CODE_CHARS).collect();
        format!("{cut}...")
    } else {
        collapsed
    }
}

/// One selectable repair candidate in plain words (#10978, #11111): where the
/// change is, the changed code, what a test must check, and the exact command
/// that starts it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RepairCandidateNote {
    /// `file:line` of the change.
    pub(crate) location: String,
    /// The changed code, collapsed to one bounded line.
    pub(crate) code: String,
    /// What a test must check to notice this change, from the seam's kind.
    pub(crate) test_need: &'static str,
    /// The exact command that starts this candidate.
    pub(crate) command: String,
    /// The change's 1-based start column, when the parser gave a span. Shown
    /// only to tell apart choices that would otherwise read the same.
    pub(crate) column: Option<usize>,
}

/// The plain-language choice `ripr repair` prints when several changes could
/// start a repair (#11111). When every listed candidate is the same changed
/// code, the header names that change once and each choice is told apart by
/// what a test must check; otherwise each choice also names its location.
/// `total` is the selection's full count of choices (one change can offer
/// several); candidates beyond the listed ones are disclosed with the route
/// that lists them all. Each command is followed by its PowerShell spelling
/// when PowerShell needs a different one (a root with an apostrophe), so a
/// PowerShell reader is not left with silent Bash. The closing line points
/// at the command `ripr check` printed, which applies to the finding check
/// selected; this selector has no diff base, so it does not guess which
/// candidate that was.
pub(crate) fn render_repair_choice(
    candidates: &[RepairCandidateNote],
    total: usize,
    root_display: &str,
) -> String {
    let mut out = String::new();
    let same_change = candidates.len() > 1
        && total == candidates.len()
        && candidates.split_first().is_some_and(|(first, rest)| {
            rest.iter()
                .all(|other| other.location == first.location && other.code == first.code)
        });
    match candidates.first() {
        Some(first) if same_change => {
            out.push_str(&format!(
                "ripr can start a repair for the change at {} `{}` in {} ways; each asks a test to check something different. Pick one and run its command:\n",
                first.location,
                first.code,
                candidates.len()
            ));
            for (index, candidate) in candidates.iter().enumerate() {
                out.push_str(&format!(
                    "  {}. {}{}\n",
                    index + 1,
                    candidate.test_need,
                    column_suffix(candidates, candidate)
                ));
                push_candidate_command(&mut out, &candidate.command);
            }
        }
        _ => {
            out.push_str(&format!(
                "ripr can start {total} different repairs. Pick one and run its command:\n"
            ));
            for (index, candidate) in candidates.iter().enumerate() {
                out.push_str(&format!(
                    "  {}. {}  `{}`: {}{}\n",
                    index + 1,
                    candidate.location,
                    candidate.code,
                    candidate.test_need,
                    column_suffix(candidates, candidate)
                ));
                push_candidate_command(&mut out, &candidate.command);
            }
            if total > candidates.len() {
                out.push_str(&format!(
                    "  ({} more not shown; `ripr pilot --root {}` lists them all)\n",
                    total - candidates.len(),
                    shell_arg(root_display)
                ));
            }
        }
    }
    out.push_str(
        "If `ripr check` printed a `ripr repair` command for this change, run that one: it is the choice check recommends.\n",
    );
    out
}

/// The same selection as [`render_repair_choice`], as the typed `choices`
/// of the `cli_refusal` document (#14980): each listed candidate's start
/// command (composed from its seam id and the bound root) with the words
/// that tell it apart, and the selection's full count.
pub(crate) fn repair_choice_items(
    candidates: &[RepairCandidateNote],
    total: usize,
) -> crate::output::refusal::RefusalChoices {
    crate::output::refusal::RefusalChoices {
        total: total.max(candidates.len()),
        items: candidates
            .iter()
            .map(|candidate| {
                crate::output::refusal::RefusalChoice::new(
                    format!(
                        "{} `{}`: {}{}",
                        candidate.location,
                        candidate.code,
                        candidate.test_need,
                        column_suffix(candidates, candidate)
                    ),
                    candidate.command.clone(),
                )
            })
            .collect(),
    }
}

/// One candidate's start command, then its PowerShell spelling only when
/// PowerShell needs a different one (or has none), from the shared translator.
fn push_candidate_command(out: &mut String, command: &str) {
    out.push_str(&format!("     {command}\n"));
    if let Some(form) = crate::output::markdown::powershell_text_variant(command) {
        out.push_str(&format!("     (PowerShell) {form}\n"));
    }
}

/// ` (column N)` when another listed choice has the same location, code and
/// test need, so the two would otherwise read the same; empty otherwise.
fn column_suffix(candidates: &[RepairCandidateNote], candidate: &RepairCandidateNote) -> String {
    let twins = candidates
        .iter()
        .filter(|other| {
            other.location == candidate.location
                && other.code == candidate.code
                && other.test_need == candidate.test_need
        })
        .count();
    match candidate.column {
        Some(column) if twins > 1 => format!(" (column {column})"),
        _ => String::new(),
    }
}

/// Describe a selectable seam: where the change is and the changed code (the
/// seam's own expression collapsed to one line and bounded), what a test must
/// check for it, and the exact command that picks it.
fn describe_candidate(
    entry: &crate::analysis::ClassifiedSeam,
    bound_root_display: &str,
) -> RepairCandidateNote {
    let file = printed_path(entry.seam.file());
    let code = collapsed_code(entry.seam.expression());
    RepairCandidateNote {
        location: format!("{file}:{}", entry.seam.display_line()),
        code,
        test_need: entry.seam.kind().plain_test_need(),
        command: format!(
            "ripr repair {} --root {}",
            entry.seam.id().as_str(),
            shell_arg(bound_root_display)
        ),
        column: entry.seam.span().map(|span| span.start_column),
    }
}

/// What an explicit `ripr repair` item resolved to: the seam to start,
/// or the deliberate message naming why no seam was selected.
pub(crate) enum RepairSubject {
    Seam(String),
    /// The deliberate no-selection message with its typed reason code.
    Decision(RepairRefusalCode, String),
}

/// The structured outcome of resolving one explicit repair item, before
/// either repair surface renders its refusal (#8166 residual). `ripr repair`
/// and `ripr agent repair` share this resolution — an exact seam ID, a
/// canonical gap ID, a `probe:`/`repo-probe:` finding ID, or a `file:line`
/// location naming exactly one seam — and each renders the refusal in its
/// own command's terms.
pub(crate) enum RepairSubjectOutcome {
    /// Exactly one seam, admitted by the shared repair gate.
    Seam(String),
    /// Exactly one seam, refused by the shared repair gate. `kind` is the
    /// gate's own refusal kind, so a projection can name an already-gripped
    /// seam without parsing the reason prose.
    Ineligible {
        seam_id: String,
        reason: String,
        kind: RefusalKind,
    },
    /// Several seams name the item: the seam IDs to choose from, and a
    /// parallel description of each (kind, expression, owner) so the reader
    /// can tell the candidates apart (#11466).
    Ambiguous {
        seam_ids: Vec<String>,
        descriptions: Vec<String>,
    },
    /// No current seam names the item (stale or unmapped).
    Unknown,
}

/// Resolve an explicit `ripr repair` item to its seam, rendering the
/// structured [`resolve_repair_subject_outcome`] in this command's terms:
/// an exact seam ID, or a canonical gap ID, `probe:` finding ID, or
/// `file:line` location naming exactly one seam. An ineligible subject is a
/// deliberate no-selection decision naming the reason, never a start.
/// Anything else is a deliberate no-selection message, never an implicit
/// pick.
pub(crate) fn resolve_repair_subject(root: &Path, item: &str) -> Result<RepairSubject, String> {
    Ok(match resolve_repair_subject_outcome(root, item)? {
        RepairSubjectOutcome::Seam(seam_id) => RepairSubject::Seam(seam_id),
        RepairSubjectOutcome::Ineligible {
            seam_id, reason, ..
        } => RepairSubject::Decision(
            RepairRefusalCode::SeamNotRepairEligible,
            ineligible_repair_item(root, item, &seam_id, &reason),
        ),
        RepairSubjectOutcome::Ambiguous { descriptions, .. } => {
            let listed: Vec<&str> = descriptions.iter().map(String::as_str).collect();
            RepairSubject::Decision(
                RepairRefusalCode::ItemNamesSeveralSeams,
                ambiguous_gap_item(root, item, &listed),
            )
        }
        RepairSubjectOutcome::Unknown => RepairSubject::Decision(
            RepairRefusalCode::ItemNamesNoSeam,
            unknown_repair_item(root, item),
        ),
    })
}

/// Resolve an explicit repair item to its structured outcome: an exact seam
/// ID, or a cross-namespace selector naming exactly one seam (#8166
/// residual). The cross-namespace selectors are the canonical gap IDs
/// (seam-derived `gap:<hash>` and the Rust producer `gap:rust:...` `ripr
/// check` prints), the `probe:`/`repo-probe:` finding ID `ripr check`
/// prints (re-minted from the seam by [`probe_id_names_seam`]), and a
/// `file:line` location. Every selector joins on seam identity — file,
/// owner, kind, and the seam's own expression — never on a substring or a
/// nearby line alone. The resolved seam must pass the same repair-admission
/// gate as the auto selector ([`repair_refusal`]); zero mappings are
/// `Unknown` (stale), several are `Ambiguous`, and neither starts an attempt.
pub(crate) fn resolve_repair_subject_outcome(
    root: &Path,
    item: &str,
) -> Result<RepairSubjectOutcome, String> {
    let config = load_for_root(root)?;
    // #18062: a `probe:` id names the seam on the change; the diff a bare
    // check reads is loaded once, for the scope here and the reading below.
    let mut preloaded = item
        .starts_with("probe:")
        .then(|| live_check_diff(root, None, None));
    let resolve_in = |classified: &[crate::analysis::ClassifiedSeam]| {
        resolve_repair_subject_in(
            classified,
            AgentBriefPolicy::from_config(&config),
            item,
            RefusalRoot::named(root),
        )
    };
    let scoped = item_scoped_inventory(
        root,
        &config,
        item,
        preloaded.as_ref().and_then(Option::as_ref),
    )?
    .map(|scoped| {
        let outcome = resolve_in(&scoped.classified);
        (scoped, outcome)
    })
    .filter(|(scoped, outcome)| {
        !(scoped.miss_reads_whole_repository && matches!(outcome, RepairSubjectOutcome::Unknown))
    });
    let (classified, outcome) = match scoped {
        Some((scoped, outcome)) => (scoped.classified, outcome),
        None => {
            let (classified, limit_info) = inventory_for_repair(root, &config)?;
            if let Some(info) = &limit_info
                && info.is_truncated()
            {
                return Err(format!(
                    "repair item refused: the seam inventory is truncated ({} of {} seams); next step: {WIDEN_SEAM_BUDGET}",
                    info.analyzed, info.total
                ));
            }
            let outcome = resolve_in(&classified);
            (classified, outcome)
        }
    };
    // #18062: a `probe:` id `ripr check` printed names the seam on the
    // change; read the same diff a bare check reads to pick it. A match whose
    // code no line of that diff holds keeps its reading: the id then comes
    // from a check of another diff (`--base`), which this command cannot see.
    let may_name_the_change = |change: &RepairChange| match &outcome {
        RepairSubjectOutcome::Seam(seam_id) | RepairSubjectOutcome::Ineligible { seam_id, .. } => {
            classified
                .iter()
                .find(|entry| entry.seam.id().as_str() == seam_id)
                .is_some_and(|entry| change_holds_seam_text(entry, &change.files))
        }
        _ => true,
    };
    // On a clean default branch this load runs a whole check, so the reading
    // below reuses it instead of loading again (#16146).
    let loaded = (item.starts_with("probe:") && !matches!(outcome, RepairSubjectOutcome::Unknown))
        .then(|| preloaded.take().flatten());
    let outcome = match &loaded {
        Some(change) => {
            match change.as_ref().filter(|change| may_name_the_change(change)) {
                Some(change) => {
                    // #11400: check also prints the returned expression a
                    // changed `const` reaches, on a line the diff leaves alone.
                    let const_readers = crate::analysis::changed_const_reader_return_lines(
                        root,
                        &change.files,
                        config.analysis().test_harnesses(),
                    );
                    narrow_probe_id_to_change(
                        outcome,
                        item,
                        &classified,
                        AgentBriefPolicy::from_config(&config),
                        RefusalRoot::named(root),
                        |entry| {
                            seam_touches_change(entry, &change.files)
                                || seam_reads_changed_const(entry, &const_readers)
                        },
                    )
                }
                None => outcome,
            }
        }
        None => outcome,
    };
    // #15278: the inventory reads the whole seam as already gripped, but the
    // item may sit on changed lines `ripr check` reads as a gap or a limit
    // (the item is often check's own finding id). "Existing tests already
    // check it" then contradicts check, so the refusal carries check's
    // reading, the same as a bare `ripr repair` does.
    if let RepairSubjectOutcome::Ineligible {
        seam_id,
        kind: RefusalKind::AlreadyGripped,
        ..
    } = &outcome
        && let Some(entry) = classified
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id)
        && let Some(change) = loaded.unwrap_or_else(|| live_check_diff(root, None, None))
        && let Some((kind, reason)) =
            check_reading_of_gripped_seam(root, None, &config, entry, &classified, change).refusal()
    {
        return Ok(RepairSubjectOutcome::Ineligible {
            seam_id: seam_id.clone(),
            reason,
            kind,
        });
    }
    Ok(outcome)
}

/// What `ripr check` reads on the changed lines of one seam the inventory
/// reads as already gripped (#15278).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CheckReadingOfGrippedSeam {
    /// The live diff does not touch the seam (or no diff is readable), or
    /// check reads nothing open on it: the inventory's reading stands.
    Stands,
    /// Check reads the changed code of this seam as a gap or a limit.
    Open {
        /// Check's class for the changed code.
        class: crate::domain::ExposureClass,
        /// Why the spot is not ready, in the bare repair's words.
        reason: String,
    },
    /// The seam is on the change, but check could not run, so no claim about
    /// check is possible.
    Unavailable,
}

impl CheckReadingOfGrippedSeam {
    /// The refusal that replaces "existing tests already check it", if any.
    /// Only ever opens a refusal: it never makes a seam startable.
    fn refusal(&self) -> Option<(RefusalKind, String)> {
        match self {
            Self::Stands => None,
            Self::Open { reason, .. } => Some((RefusalKind::RouteNotReady, reason.clone())),
            Self::Unavailable => Some((
                RefusalKind::Unverified,
                CHECK_UNAVAILABLE_REASON.to_string(),
            )),
        }
    }
}

/// The changed files [`check_reading_of_gripped_seam`] scopes to, for a
/// caller that tests overlap before it classifies a seam (#16082), and
/// whether any of them is `file` (root-relative). `None` when no diff is
/// readable; the reading then stands.
pub(crate) fn live_check_diff_files_touching(
    root: &Path,
    base: Option<&str>,
    file: &Path,
) -> Option<RepairChange> {
    let change = live_check_diff(root, base, None)?;
    let file = normalized_relative_path(file);
    change
        .files
        .iter()
        .any(|changed| normalized_relative_path(&changed.path) == file)
        .then_some(change)
}

/// Ask the default `ripr check` about one already-gripped seam. The check
/// runs only when `change`, the diff a bare `ripr check` would read, touches the
/// seam.
/// The finding binds to the seam through the shared location join
/// ([`finding_names_seam_by_location`]); a gap leads over a static limit on
/// the same seam, as in [`reopen_gripped_that_check_reads_open`].
///
/// [`finding_names_seam_by_location`]: super::repair_card_handoff::finding_names_seam_by_location
pub(crate) fn check_reading_of_gripped_seam(
    root: &Path,
    base: Option<&str>,
    config: &crate::config::RiprConfig,
    entry: &crate::analysis::ClassifiedSeam,
    classified: &[crate::analysis::ClassifiedSeam],
    change: RepairChange,
) -> CheckReadingOfGrippedSeam {
    if !seam_touches_change(entry, &change.files) {
        return CheckReadingOfGrippedSeam::Stands;
    }
    let Ok(output) = super::diff_source::check_for_loaded_change(root, base, config, change.check)
    else {
        return CheckReadingOfGrippedSeam::Unavailable;
    };
    check_reading_from_findings(&output.findings, entry, classified)
}

/// How many strongly gripped seams on the change (`on_change`) the default
/// `ripr check` reads as a gap or a limit (#15278), for `ripr pilot`.
/// `check_findings` runs check at most once, and only when such a seam
/// exists; the caller bounds it by pilot's deadline. `None` when such a seam
/// exists but check produced no findings (it failed or ran out of time), so
/// pilot cannot let "already gripped" stand unqualified.
pub(crate) fn count_gripped_seams_check_reads_open(
    classified: &[crate::analysis::ClassifiedSeam],
    on_change: impl Fn(&crate::analysis::ClassifiedSeam) -> bool,
    check_findings: impl FnOnce() -> Option<Vec<crate::domain::Finding>>,
) -> Option<usize> {
    let gripped: Vec<&crate::analysis::ClassifiedSeam> = classified
        .iter()
        .filter(|entry| {
            entry.class == crate::analysis::seams::SeamGripClass::StronglyGripped
                && on_change(entry)
        })
        .collect();
    if gripped.is_empty() {
        return Some(0);
    }
    let findings = check_findings()?;
    Some(
        gripped
            .into_iter()
            .filter(|entry| {
                matches!(
                    check_reading_from_findings(&findings, entry, classified),
                    CheckReadingOfGrippedSeam::Open { .. }
                )
            })
            .count(),
    )
}

/// How many seams pilot withholds on the change (`withheld_on_change`) the
/// default `ripr check` reads as a gap (#16230): a finding on that seam that
/// is neither `exposed` nor unreached or limited. Check's Start here can then
/// name a spot pilot's ranking never lists. `findings` is the one check run
/// the caller already made for the change.
pub(crate) fn count_withheld_seams_check_reads_as_gap(
    classified: &[crate::analysis::ClassifiedSeam],
    withheld_on_change: impl Fn(&crate::analysis::ClassifiedSeam) -> bool,
    findings: &[crate::domain::Finding],
) -> usize {
    classified
        .iter()
        .filter(|entry| withheld_on_change(entry))
        .filter(|entry| {
            findings.iter().any(|finding| {
                finding.class != crate::domain::ExposureClass::Exposed
                    && !super::gap_bound_repair::finding_reads_unreached_or_limited(finding)
                    && super::repair_card_handoff::finding_names_seam_by_location(
                        finding, entry, classified,
                    )
            })
        })
        .count()
}

/// The ids of the `offered` seams whose exact start
/// [`changed_seam_no_path_start_refusal`] would refuse, from check's findings
/// for the same change (#22136). `candidates` holds every seam that could share
/// such a finding: a finding that names two of them refuses neither.
pub(crate) fn seams_check_refuses_to_start(
    classified: &[crate::analysis::ClassifiedSeam],
    offered: impl Fn(&crate::analysis::ClassifiedSeam) -> bool,
    findings: &[crate::domain::Finding],
    candidates: &[crate::analysis::ClassifiedSeam],
) -> std::collections::BTreeSet<String> {
    classified
        .iter()
        .filter(|entry| offered(entry))
        .filter(|entry| {
            super::repair_card_handoff::bound_no_path_start_refusal(findings, entry, candidates)
                .is_some()
        })
        .map(|entry| entry.seam.id().as_str().to_string())
        .collect()
}

/// An exact seam start still needs the same no-path veto as the editor and
/// MCP when the current change binds an unreached finding to it.
pub(crate) fn changed_seam_no_path_start_refusal(
    root: &Path,
    base: Option<&str>,
    config: &crate::config::RiprConfig,
    seam_id: &str,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<&'static str> {
    let entry = classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)?;
    if !seam_start_may_lack_a_test_path(entry) {
        return None;
    }
    // Check scopes the evidence to the live change. Its producer can place
    // the finding at an unchanged consumer, so bind the exact occurrence
    // from that one run instead of filtering on the literal diff span.
    let check = super::gap_bound_repair::default_check_output(root, base, config).ok()?;
    changed_seam_no_path_refusal_among(&check.findings, entry, classified)
}

fn seam_start_may_lack_a_test_path(entry: &crate::analysis::ClassifiedSeam) -> bool {
    entry.evidence.reach.state == crate::domain::StageState::No
        && repair_packet_eligibility(entry)
            .readiness
            .canonical_gap_id
            .is_some()
}

/// [`changed_seam_no_path_start_refusal`] over findings the caller already
/// holds, for a surface that must not run a second check.
fn changed_seam_no_path_refusal_among(
    findings: &[crate::domain::Finding],
    entry: &crate::analysis::ClassifiedSeam,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<&'static str> {
    if !seam_start_may_lack_a_test_path(entry) {
        return None;
    }
    super::repair_card_handoff::bound_no_path_start_refusal(findings, entry, classified)
        .map(check_limited_reason)
}

/// Why `ripr agent repair --phase before` would refuse to start a seam, as far
/// as it can be read without running or writing anything.
pub(crate) enum SeamStartHold {
    /// The root is not the exact Git top-level (#15363).
    BelowGitTopLevel,
    /// Check reads the changed seam as having no test path.
    NoTestPath(&'static str),
    /// No test file the edit can be confined to.
    NoTestFileRoute,
    /// Uncommitted tracked files the before phase refuses to start over.
    Uncommitted(Vec<String>),
    /// The tracked working-tree changes could not be read.
    UnreadableWorktree,
    /// Cargo's build directory is not Git-ignored, or could not be inspected.
    BuildOutput(crate::edit_cage::BuildOutputPreconditionError),
    /// Cargo's build directory does not exist, so no ignore rule can be judged.
    BuildOutputMissing(String),
}

/// The before phase's start preconditions for `entry` (#20435), for a surface
/// that offers the command without running it (the MCP repair packet). Every
/// check is the predicate the CLI before phase itself calls, so the two cannot
/// disagree about one of them.
///
/// Not answered here, because only the start itself can: the seam-id
/// resolution (the caller's own, through [`resolve_repair_subject_in`]), the
/// workflow and before-phase locks, writability and containment of
/// `target/ripr`, capture of the edit-cage baseline, and any change to the
/// workspace after this read.
pub(crate) fn seam_start_hold(
    root: &Path,
    findings: &[crate::domain::Finding],
    entry: &crate::analysis::ClassifiedSeam,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<SeamStartHold> {
    let seam_id = entry.seam.id().as_str();
    if crate::edit_cage::subdirectory_attempt_root_refusal(root).is_some() {
        return Some(SeamStartHold::BelowGitTopLevel);
    }
    if let Some(reason) = changed_seam_no_path_refusal_among(findings, entry, classified) {
        return Some(SeamStartHold::NoTestPath(reason));
    }
    let Ok(policy) = crate::app::repair_attempt::seam_start_edit_cage_policy(root, entry) else {
        return Some(SeamStartHold::NoTestFileRoute);
    };
    // The inline-target hold reads the index too (#16499), which the
    // worktree-against-HEAD inventory does not.
    let held = held_inline_start_file(root, seam_id, std::slice::from_ref(entry));
    let Ok(mut files) = crate::app::repair_attempt::seam_start_refused_files(root, None, entry)
    else {
        return Some(SeamStartHold::UnreadableWorktree);
    };
    if let Some(held) = held
        && !files.contains(&held)
    {
        files.push(held);
    }
    if !files.is_empty() {
        return Some(SeamStartHold::Uncommitted(files));
    }
    if let Some(output) = policy
        .ignored_build_output
        .as_ref()
        .map(|output| output.path())
        && !root.join(output).is_dir()
    {
        return Some(SeamStartHold::BuildOutputMissing(output.to_string()));
    }
    crate::edit_cage::check_build_output_precondition(root, &policy)
        .err()
        .map(SeamStartHold::BuildOutput)
}

/// The reading of [`check_reading_of_gripped_seam`] from check's findings,
/// for a seam already known to be on the change.
fn check_reading_from_findings(
    findings: &[crate::domain::Finding],
    entry: &crate::analysis::ClassifiedSeam,
    classified: &[crate::analysis::ClassifiedSeam],
) -> CheckReadingOfGrippedSeam {
    let open: Vec<&crate::domain::Finding> = findings
        .iter()
        .filter(|finding| {
            finding.class != crate::domain::ExposureClass::Exposed
                && super::repair_card_handoff::finding_names_seam_by_location(
                    finding, entry, classified,
                )
        })
        .collect();
    let lead = open
        .iter()
        .find(|finding| !super::gap_bound_repair::finding_reads_unreached_or_limited(finding))
        .or_else(|| open.first());
    match lead {
        Some(finding) => CheckReadingOfGrippedSeam::Open {
            class: finding.class.clone(),
            reason: check_reads_open_reason(finding),
        },
        None => CheckReadingOfGrippedSeam::Stands,
    }
}

/// The inventory-taking core of [`resolve_repair_subject_outcome`]: resolve
/// one explicit repair item against an already-classified seam inventory and
/// apply the shared repair-admission gate to the one seam it names. The MCP
/// refresh runs this over its own diff-scoped inventory so a session item's
/// repair readiness is this exact decision, not a parallel one. `root` names
/// where the sources live (read to tell whether `ripr agent stub` would
/// refuse the seam) and whether an emitted next command carries `--root`;
/// the MCP server passes [`RefusalRoot::implicit`] because its verdicts are
/// already relative to the server's workspace root.
pub(crate) fn resolve_repair_subject_in(
    classified: &[crate::analysis::ClassifiedSeam],
    policy: AgentBriefPolicy<'_>,
    item: &str,
    root: RefusalRoot<'_>,
) -> RepairSubjectOutcome {
    let outcome_for = |entry: &crate::analysis::ClassifiedSeam| {
        let seam_id = entry.seam.id().as_str().to_string();
        match repair_refusal(entry, policy, root) {
            None => RepairSubjectOutcome::Seam(seam_id),
            Some((kind, reason)) => RepairSubjectOutcome::Ineligible {
                seam_id,
                reason,
                kind,
            },
        }
    };
    if let Some(entry) = classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == item)
    {
        return outcome_for(entry);
    }
    let matches: Vec<&crate::analysis::ClassifiedSeam> = classified
        .iter()
        .filter(|entry| {
            canonical_gap_identity(entry).is_some_and(|identity| identity.id == item)
                || producer_gap_id_names_seam(item, entry)
                || probe_id_names_seam(item, entry, classified)
                || super::selector::selector_matches_file_line(
                    crate::analysis::stable_path_text(entry.seam.file()).as_ref(),
                    entry.seam.display_line(),
                    item,
                )
        })
        .collect();
    // #14719: a producer gap id is content-derived, so a compound predicate's
    // id (`a && s.len() > 1` names `s.len==1`) also names the inner
    // comparison seam on the same line. When only producer-gap matches
    // remain, the most-specific seam wins, as the repair-card join already
    // does (#7179); any other collision stays ambiguous.
    if matches.len() > 1
        && matches
            .iter()
            .all(|entry| producer_gap_id_names_seam(item, entry))
        && let Some(innermost) = unique_innermost_seam(&matches)
    {
        return outcome_for(innermost);
    }
    match matches.len() {
        1 => outcome_for(matches[0]),
        0 => RepairSubjectOutcome::Unknown,
        _ => RepairSubjectOutcome::Ambiguous {
            seam_ids: matches
                .iter()
                .map(|entry| entry.seam.id().as_str().to_string())
                .collect(),
            descriptions: matches
                .iter()
                .map(|entry| describe_ambiguous_seam(entry))
                .collect(),
        },
    }
}

/// The one seam every other candidate strictly encloses, if there is one
/// (#7179 most-specific span selection). Identical or crossing spans have no
/// unique innermost seam.
fn unique_innermost_seam<'a>(
    candidates: &[&'a crate::analysis::ClassifiedSeam],
) -> Option<&'a crate::analysis::ClassifiedSeam> {
    let mut innermost = candidates.iter().copied().filter(|entry| {
        candidates.iter().all(|other| {
            other.seam.id() == entry.seam.id() || other.seam.strictly_encloses(&entry.seam)
        })
    });
    let found = innermost.next()?;
    innermost.next().is_none().then_some(found)
}

/// #18062: a `probe:` finding id re-mints from the seam's kind, owner and
/// expression but carries no line, so two identical arms in one owner
/// (`None => return false,` over two matches) name the same id. The diff
/// producer minted that id for a changed line, so when exactly one of the
/// ambiguous candidates is on the change (`on_change`), it is the seam the
/// id names. Several candidates on the change, or none, keep the ambiguity.
/// A single candidate off the change is not the one the id names either: the
/// changed code has no gap of its own (it sits in macro arguments, say) and
/// the match is an identical line the diff did not touch (#20497), so the id
/// names no gap.
/// Other selectors and `repo-probe:` ids (minted over the whole repo, not a
/// diff) are left as they are.
pub(crate) fn narrow_probe_id_to_change(
    outcome: RepairSubjectOutcome,
    item: &str,
    classified: &[crate::analysis::ClassifiedSeam],
    policy: AgentBriefPolicy<'_>,
    root: RefusalRoot<'_>,
    on_change: impl Fn(&crate::analysis::ClassifiedSeam) -> bool,
) -> RepairSubjectOutcome {
    if !item.starts_with("probe:") {
        return outcome;
    }
    let changed_seam = |seam_id: &str| {
        classified
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id)
            .is_some_and(&on_change)
    };
    let seam_ids = match &outcome {
        RepairSubjectOutcome::Ambiguous { seam_ids, .. } => seam_ids,
        RepairSubjectOutcome::Seam(seam_id) | RepairSubjectOutcome::Ineligible { seam_id, .. }
            if !changed_seam(seam_id) =>
        {
            return RepairSubjectOutcome::Unknown;
        }
        _ => return outcome,
    };
    let mut changed = seam_ids.iter().filter(|seam_id| changed_seam(seam_id));
    match (changed.next(), changed.next()) {
        (Some(only), None) => resolve_repair_subject_in(classified, policy, only, root),
        _ => outcome,
    }
}

/// Whether a seam's span (or its display line, without one) holds `line` of
/// `file` (root-relative), for a finding located on one changed line.
pub(crate) fn seam_holds_line(
    entry: &crate::analysis::ClassifiedSeam,
    file: &Path,
    line: usize,
) -> bool {
    let (start, end) = entry.seam.span().map_or(
        (entry.seam.display_line(), entry.seam.display_line()),
        |span| (span.start_line, span.end_line),
    );
    line > 0
        && normalized_relative_path(entry.seam.file()) == normalized_relative_path(file)
        && (start..=end).contains(&line)
}

/// Why one named seam may not start a repair attempt right now (#8766), as
/// computed by the shared admission gate ([`repair_refusal`]).
pub(crate) struct RepairStartRefusal {
    /// The gate's own label, for example "repair route not ready".
    pub(crate) reason: String,
    /// The related test the remaining by-hand work targets, rendered as
    /// `name` (file:line), when the seam's evidence names one.
    pub(crate) related_test: Option<String>,
    /// The test file (or `--test` identifier) an ended repair attempt for
    /// this gap edited, read from that attempt's receipt (#17339). When set,
    /// the by-hand work targets that test, not an existing related test the
    /// edit cage forbids changing.
    pub(crate) edited_test: Option<String>,
    /// The recorded diff base of the gap-bound attempt that edited
    /// `edited_test`, when it has one (#17339): the by-hand recheck names it
    /// instead of a placeholder for the commit before the source change.
    pub(crate) recheck_base: Option<String>,
    /// What kind of refusal this is; `Unverified` when the gate could not
    /// decide and the start is withheld because it could not be verified.
    pub(crate) kind: RefusalKind,
}

impl RepairStartRefusal {
    fn unverified(reason: String) -> Self {
        Self {
            reason,
            related_test: None,
            edited_test: None,
            recheck_base: None,
            kind: RefusalKind::Unverified,
        }
    }
}

/// The repair-admission gate behind every repair-start command `status` and
/// `continue` print (#8766). It loads the seam inventory once, lazily, so a
/// status read that checks several seams or attempts pays one load, and a
/// read that never needs a start pays none. The verdict for one seam is the
/// same eligibility `ripr repair` and `ripr agent repair --phase before`
/// apply to it: [`repair_refusal`], the recommended-test edit-target
/// predicate and the held-inline-target (uncommitted production file) check.
/// A dirty tracked tree elsewhere (the before phase's premise check) is
/// state-dependent and deliberately not re-derived here; the start itself
/// still re-checks it. No parallel validator.
///
/// Where the gate cannot decide (unreadable config, an inventory that cannot
/// be built, a seam the inventory no longer names because seam ids move with
/// byte offsets, or a seam beyond the seam-limit window) it does not admit by
/// default: it returns an *unverified* refusal, so no bare start is printed
/// and the note says the seam could not be verified.
pub(crate) struct RepairStartGate {
    root: std::path::PathBuf,
    state: std::cell::OnceCell<GateState>,
    /// Build the inventory without mutating the seam cache (#13945).
    cache_read_only: bool,
    /// Apply the exact-Git-top-level attempt-root gate (#15488). Test gates
    /// over a fixed inventory (`preloaded`) skip it: their roots are fixture
    /// directories, not attempt roots.
    apply_root_gate: bool,
    /// Unit-test builds only: seam ids admitted regardless of the inventory.
    #[cfg(test)]
    admitted: Vec<String>,
}

enum GateState {
    Loaded {
        config: Box<crate::config::RiprConfig>,
        classified: Vec<crate::analysis::ClassifiedSeam>,
        truncated: bool,
    },
    Unavailable(String),
    /// Unit-test builds only: admits every start.
    #[cfg(test)]
    Open,
}

impl RepairStartGate {
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The real gate: the inventory loads lazily on the first check.
    pub(crate) fn real(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            state: std::cell::OnceCell::new(),
            cache_read_only: false,
            apply_root_gate: true,
            #[cfg(test)]
            admitted: Vec::new(),
        }
    }

    /// The gate a read-only command uses: its inventory is computed without
    /// writing, pruning or sweeping anything under the seam cache. `ripr agent
    /// status` is read-only with respect to repair-attempt custody, and an
    /// attempt's bound verdict may list `target/ripr/cache` files that an
    /// ordinary inventory would rewrite or prune (#13945).
    pub(crate) fn read_only(mut self) -> Self {
        self.cache_read_only = true;
        self
    }

    /// The gate every production caller uses.
    #[cfg(not(test))]
    pub(crate) fn new(root: &Path) -> Self {
        Self::real(root)
    }

    /// Unit-test builds: the lib's own unit tests exercise status with
    /// fabricated seam ids in empty directories, so `new` is an explicitly
    /// open gate there and those tests keep asserting recorded commands.
    /// Tests that need a real verdict use [`Self::real`] or
    /// [`Self::preloaded`]; the facade integration tests run the real binary.
    #[cfg(test)]
    pub(crate) fn new(root: &Path) -> Self {
        let gate = Self::real(root);
        let _ = gate.state.set(GateState::Open);
        gate
    }

    /// A gate over a fixed classified inventory, for unit tests that need a
    /// real verdict.
    #[cfg(test)]
    pub(crate) fn preloaded(root: &Path, classified: Vec<crate::analysis::ClassifiedSeam>) -> Self {
        let mut gate = Self::real(root);
        gate.apply_root_gate = false;
        let _ = gate.state.set(GateState::Loaded {
            config: Box::default(),
            classified,
            truncated: false,
        });
        gate
    }

    /// Like [`Self::preloaded`], but the named seam ids are admitted, so a
    /// test can mix admitted and refused seams.
    #[cfg(test)]
    pub(crate) fn preloaded_admitting(
        root: &Path,
        classified: Vec<crate::analysis::ClassifiedSeam>,
        admitted: &[&str],
    ) -> Self {
        let mut gate = Self::preloaded(root, classified);
        gate.admitted = admitted.iter().map(|id| id.to_string()).collect();
        gate
    }

    /// `None` when the gate admits a start for `seam_id`.
    pub(crate) fn check(&self, seam_id: &str) -> Option<RepairStartRefusal> {
        // #15488: the root gate applies to gap-bound subjects too; a start
        // under a subdirectory root refuses at the before phase regardless
        // of subject namespace. Seam subjects reach the same gate in
        // check_state below.
        if super::gap_bound_repair::is_gap_bound_subject(seam_id)
            && self.apply_root_gate
            && let Some(refusal) = crate::edit_cage::subdirectory_attempt_root_refusal(&self.root)
        {
            return Some(RepairStartRefusal {
                reason: format!("{refusal}; rerun the start from the Git top-level"),
                related_test: None,
                edited_test: None,
                recheck_base: None,
                kind: RefusalKind::Other,
            });
        }
        // #9103 (RIPR-SPEC-0311): a gap-bound attempt's subject is a
        // canonical TypeScript gap id, not a Rust seam, so this seam-inventory
        // gate has no verdict to give. Its admission is decided where the
        // start is: the shared agent-packet validator at the gap-bound before
        // phase, which re-checks it on every restart.
        if super::gap_bound_repair::is_gap_bound_subject(seam_id) {
            return None;
        }
        #[cfg(test)]
        if self.admitted.iter().any(|id| id == seam_id) {
            return None;
        }
        let state = self
            .state
            .get_or_init(|| load_gate_state(&self.root, self.cache_read_only));
        check_state(&self.root, state, seam_id, self.apply_root_gate)
    }

    /// Like [`Self::check`] for a recorded start that names no seam id: it
    /// cannot be verified, so it is withheld without naming a seam.
    pub(crate) fn check_optional(&self, seam_id: Option<&str>) -> Option<RepairStartRefusal> {
        match seam_id {
            Some(seam_id) => self.check(seam_id),
            None => {
                #[cfg(test)]
                if matches!(self.state.get(), Some(GateState::Open)) {
                    return None;
                }
                Some(RepairStartRefusal::unverified(
                    "the recorded start names no gap".to_string(),
                ))
            }
        }
    }

    /// A short `file:line` label for one seam id when the inventory is loaded,
    /// for select_item human rendering (#9006).
    pub(crate) fn select_item_label_for_seam(&self, seam_id: &str) -> Option<String> {
        if super::gap_bound_repair::is_gap_bound_subject(seam_id) {
            return None;
        }
        #[cfg(test)]
        if matches!(self.state.get(), Some(GateState::Open)) {
            return None;
        }
        let state = self
            .state
            .get_or_init(|| load_gate_state(&self.root, self.cache_read_only));
        let GateState::Loaded { classified, .. } = state else {
            return None;
        };
        classified
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id)
            .map(|entry| {
                format!(
                    "{}:{}",
                    printed_path(entry.seam.file()),
                    entry.seam.display_line()
                )
            })
    }
}

fn load_gate_state(root: &Path, cache_read_only: bool) -> GateState {
    let _suppressed = cache_read_only.then(|| {
        crate::atomic_file::CacheMutationSuppressed::under(
            &crate::analysis::seam_cache::cache_base_dir(root),
        )
    });
    let config = match load_for_root(root) {
        Ok(config) => config,
        Err(error) => {
            return GateState::Unavailable(format!(
                "the configuration could not be read ({error})"
            ));
        }
    };
    match inventory_for_repair(root, &config) {
        Ok((classified, limit_info)) => GateState::Loaded {
            truncated: limit_info.as_ref().is_some_and(|info| info.is_truncated()),
            config: Box::new(config),
            classified,
        },
        Err(error) => {
            GateState::Unavailable(format!("the gap inventory could not be built ({error})"))
        }
    }
}

fn check_state(
    root: &Path,
    state: &GateState,
    seam_id: &str,
    apply_root_gate: bool,
) -> Option<RepairStartRefusal> {
    let (config, classified, truncated) = match state {
        GateState::Loaded {
            config,
            classified,
            truncated,
        } => (config, classified, *truncated),
        GateState::Unavailable(why) => return Some(RepairStartRefusal::unverified(why.clone())),
        #[cfg(test)]
        GateState::Open => return None,
    };
    // #15488: a start under a subdirectory root refuses at the before
    // phase (the attempt exists only at the exact Git top-level), so the
    // gate refuses it here instead of admitting a start that cannot run.
    if apply_root_gate
        && let Some(refusal) = crate::edit_cage::subdirectory_attempt_root_refusal(root)
    {
        return Some(RepairStartRefusal {
            reason: format!("{refusal}; rerun the start from the Git top-level"),
            related_test: None,
            edited_test: None,
            recheck_base: None,
            kind: RefusalKind::Other,
        });
    }
    // The explicit-subject resolver refuses every start from a truncated
    // inventory, so no seam in one can be verified as startable.
    if truncated {
        return Some(RepairStartRefusal::unverified(format!(
            "the gap inventory was truncated by the gap limit, and a start from a truncated inventory is refused; {WIDEN_SEAM_BUDGET}"
        )));
    }
    let Some(entry) = classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)
    else {
        return Some(RepairStartRefusal::unverified(
            "the current inventory no longer names this gap (gap ids change when the code shifts)"
                .to_string(),
        ));
    };
    repair_start_refusal_for_entry(root, entry, AgentBriefPolicy::from_config(config))
}

/// Whether the shared repair-admission gate refuses a start for `seam_id`.
/// One-shot form of [`RepairStartGate`] for callers that check one seam.
pub(crate) fn repair_start_refusal(root: &Path, seam_id: &str) -> Option<RepairStartRefusal> {
    RepairStartGate::new(root).check(seam_id)
}

/// The production file whose uncommitted changes make the before phase refuse
/// `seam_id` (#9033), read from the inventory the before phase already loaded
/// (no second load) and the same held-inline-target predicate the edit cage
/// applies. Asked before any workflow artifact is written, it lets a start
/// refuse with nothing on disk. `None` when the inventory does not name the
/// seam or its target is committed.
pub(crate) fn held_inline_start_file(
    root: &Path,
    seam_id: &str,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<String> {
    let entry = classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)?;
    held_inline_target(root, &repair_packet_eligibility(entry).readiness)
}

/// The selected external test file of `seam_id` when its tracked copy has
/// uncommitted changes, so `ripr repair` refuses the start before writing any
/// workflow artifact (#15265), as [`held_inline_start_file`] does for an
/// inline target. Asks the edit cage's own predicate.
pub(crate) fn held_external_test_start_file(
    root: &Path,
    seam_id: &str,
    classified: &[crate::analysis::ClassifiedSeam],
) -> Option<String> {
    use crate::analysis::repair_route::RepairTargetSelection;
    let entry = classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)?;
    let readiness = repair_packet_eligibility(entry).readiness;
    let file = match &readiness.target_selection {
        RepairTargetSelection::Existing(target) => target.file().to_path_buf(),
        RepairTargetSelection::Proposed(proposal) => proposal.file.clone(),
        RepairTargetSelection::Missing => return None,
    };
    let relative = file.strip_prefix(root).unwrap_or(&file);
    let relative = relative.to_string_lossy().replace('\\', "/");
    (!Path::new(&relative).is_absolute()
        && crate::analysis::is_test_surface(root, &relative)
        && Path::new(&relative)
            .extension()
            .is_some_and(|ext| ext == "rs")
        && crate::edit_cage::external_test_target_is_uncommitted(root, &relative))
    .then_some(relative)
}

/// The refusal for a start held by an uncommitted external test file. After
/// one repair the focused test file holds the new test until it is
/// committed, so the refusal says that is the usual cause (#15265).
pub(crate) fn uncommitted_test_start_refusal_message(rerun: &str, file: &str) -> String {
    let file = &crate::output::path::prose_path_text(file);
    start_refusal_with_next(
        &format!(
            "No repair attempt started. The test file `{file}` has uncommitted changes (after an earlier repair, usually the test it added). Commit or stash `{file}`, then run `{rerun}`. A repair adds tests to an existing test file only from its committed copy"
        ),
        &format!("commit or stash `{file}`, then run `{rerun}`"),
    )
}

/// The refusal for a start held by an uncommitted production target: states
/// that no attempt started and what to do about it (#9033).
/// `rerun` is the start command to repeat, from
/// [`crate::app::repair_attempt::seam_start_command`].
pub(crate) fn uncommitted_start_refusal_message(rerun: &str, file: &str) -> String {
    let file = &crate::output::path::prose_path_text(file);
    start_refusal_with_next(
        &format!(
            "No repair attempt started. Commit or stash `{file}`, then run `{rerun}`. A repair confined to its inline `#[cfg(test)]` module starts only from the committed file"
        ),
        &format!("commit or stash `{file}`, then run `{rerun}`"),
    )
}

/// The one spelling of the repair start every not-started refusal and card
/// hold names as its rerun command.
pub(crate) fn repair_rerun_command(root: &Path, seam_id: &str) -> String {
    format!(
        "ripr repair {} --root {}",
        shell_arg(seam_id),
        shell_arg(&bound_root(&root.to_string_lossy()))
    )
}

/// Map a build-output precondition failure to its refusal. Only the typed
/// [`BuildOutputPreconditionError::NotIgnored`] hold is a not-started refusal
/// (exit 3 on the facade); an inspection failure stays operational. The
/// decision reads the variant, never the rendered wording.
pub(crate) fn build_output_precondition_refusal(
    rerun: &str,
    error: crate::edit_cage::BuildOutputPreconditionError,
) -> (Option<RepairRefusalCode>, String) {
    match error {
        crate::edit_cage::BuildOutputPreconditionError::NotIgnored(detail) => (
            Some(RepairRefusalCode::BuildOutputNotIgnored),
            start_refusal_with_next(
                &format!("{detail} Nothing was started."),
                &format!("add Cargo's build directory to .gitignore, then run {rerun}"),
            ),
        ),
        crate::edit_cage::BuildOutputPreconditionError::Inspection(detail) => {
            (None, format!("{detail} Nothing was started."))
        }
    }
}

/// The plain cause of a build-output precondition failure, without any
/// not-started claim. A caller that already wrote shared files words its own
/// consequence around this instead of rewriting the refusal text (#13452).
pub(crate) fn build_output_precondition_detail(
    error: crate::edit_cage::BuildOutputPreconditionError,
) -> String {
    match error {
        crate::edit_cage::BuildOutputPreconditionError::NotIgnored(detail)
        | crate::edit_cage::BuildOutputPreconditionError::Inspection(detail) => detail,
    }
}

/// The one shape every not-started repair refusal shares: the plain reason,
/// then a single `next:` line naming the recovery.
fn start_refusal_with_next(reason: &str, next: &str) -> String {
    format!("{}\nnext: {next}", reason.trim_end())
}

/// The one sentence for a start held by an uncommitted test target, shared by
/// `ripr repair`, the agent card and the MCP admission so every surface names
/// the same cause (#11397).
pub(crate) fn held_inline_reason(file: &str) -> String {
    let file = crate::output::path::prose_path_text(file);
    format!("{HELD_INLINE_OPENING}{file}{HELD_INLINE_CLOSING}")
}

const HELD_INLINE_OPENING: &str = "the inline test target `";
const HELD_INLINE_CLOSING: &str = "` has uncommitted changes; commit or stash them first";

impl RepairStartRefusal {
    /// Whether the start is held only because its inline test target has
    /// uncommitted changes ([`held_inline_reason`]). Undoing or committing
    /// those changes lifts this hold, unlike a refusal about the gap itself.
    pub(crate) fn held_by_uncommitted_target(&self) -> bool {
        self.reason.starts_with(HELD_INLINE_OPENING) && self.reason.ends_with(HELD_INLINE_CLOSING)
    }
}

/// What the human agent card says when the shared start gate holds a seam
/// back: the plain cause and, when the gate's remedy is a command, the one
/// next step. Derived from [`repair_start_refusal_for_entry`] only; the card
/// keeps no gate of its own (#11397).
pub(crate) struct CardStartHold {
    pub(crate) reason: String,
    pub(crate) next: Option<String>,
    /// The bash command `next` names, so a plain-text surface can print its
    /// PowerShell pair beside it.
    pub(crate) command: Option<String>,
}

pub(crate) fn card_start_hold(
    root: &Path,
    entry: &crate::analysis::ClassifiedSeam,
    policy: AgentBriefPolicy<'_>,
) -> Option<CardStartHold> {
    let refusal = repair_start_refusal_for_entry(root, entry, policy)?;
    let seam_id = entry.seam.id().as_str();
    let held = held_inline_target(root, &repair_packet_eligibility(entry).readiness).map(|file| {
        let command = repair_rerun_command(root, seam_id);
        (
            format!("commit or stash `{file}`, then run `{command}`"),
            command,
        )
    });
    let (next, command) = match held {
        Some((next, command)) => (Some(next), Some(command)),
        None => (None, None),
    };
    Some(CardStartHold {
        reason: refusal.reason,
        next,
        command,
    })
}

/// The gate applied to one classified seam: [`repair_refusal`], the
/// edit-target predicate and the held inline target, plus the related test
/// the by-hand work targets.
pub(crate) fn repair_start_refusal_for_entry(
    root: &Path,
    entry: &crate::analysis::ClassifiedSeam,
    policy: AgentBriefPolicy<'_>,
) -> Option<RepairStartRefusal> {
    let (kind, reason) = repair_refusal(entry, policy, RefusalRoot::named(root))
        .or_else(|| {
            (!crate::output::agent_seam_packets::recommended_test_is_repair_edit_target(entry))
                .then(|| {
                    (
                        RefusalKind::Other,
                        "no test file ripr may edit: the recommended test target is neither a test surface nor the gap's governed inline test module".to_string(),
                    )
                })
        })
        .or_else(|| {
            held_inline_target(root, &repair_packet_eligibility(entry).readiness).map(|file| {
                (RefusalKind::Other, held_inline_reason(&file))
            })
        })?;
    let related = crate::analysis::test_grip_evidence::related_test_to_follow(&entry.evidence);
    let related_test = related.map(|test| {
        let file = test.file.strip_prefix(root).unwrap_or(&test.file);
        format!(
            "`{}` ({}:{})",
            test.test_name,
            crate::output::path::prose_path_text(&file.to_string_lossy().replace('\\', "/")),
            test.line
        )
    });
    Some(RepairStartRefusal {
        reason,
        related_test,
        edited_test: None,
        recheck_base: None,
        kind,
    })
}

/// The prose that replaces a refused repair-start command: it states the
/// refusal and that the remaining work is strengthening the named test's
/// oracle by hand (#8766; automated strengthening of existing tests is #7217).
pub(crate) fn repair_start_withheld_note(
    root_display: &str,
    seam_id: &str,
    refusal: &RepairStartRefusal,
) -> String {
    let recheck = format!("rerun `ripr check --root {}`", shell_arg(root_display));
    // A recorded start that names no seam is withheld without naming one.
    let subject = if seam_id.is_empty() {
        "the recorded start".to_string()
    } else {
        format!("gap `{seam_id}`")
    };
    match refusal.kind {
        RefusalKind::Unverified => format!(
            "no new repair attempt is offered for {subject}: could not verify that the repair gate admits it ({}); {recheck} to re-read the current gaps",
            refusal.reason
        ),
        // A static reading of current evidence, not a runtime result, and
        // not a receipt: no completion is claimed for any attempt.
        RefusalKind::AlreadyGripped => format!(
            "no new repair attempt is offered for {subject}: {}. This is a static reading of the current evidence, not a runtime-verified result, and no completion is claimed for any attempt; {recheck} to re-read the gap",
            refusal.reason
        ),
        RefusalKind::RouteNotReady => {
            let work = match (&refusal.edited_test, &refusal.related_test) {
                // #17339: after an ended attempt, the remaining work is the
                // test that attempt added, not a caged existing test.
                (Some(edited), _) => format!(
                    "strengthening the assertion of the test you added (`{edited}`) by hand, leaving the existing tests unchanged: assert the exact value the change is meant to produce at the changed input (if the code produces something else, report it instead of asserting it)"
                ),
                (None, Some(test)) => {
                    format!("strengthening the oracle of the related test {test} by hand")
                }
                (None, None) => "adding or strengthening a test for that gap by hand".to_string(),
            };
            // The ended attempt's source change is committed, so a recheck
            // without a base would read only the test edit.
            let recheck = match (&refusal.edited_test, &refusal.recheck_base) {
                (Some(_), Some(base)) => format!(
                    "rerun `ripr check --root {} --base {}`",
                    shell_arg(root_display),
                    shell_arg(base)
                ),
                (Some(_), None) => format!(
                    "rerun `ripr check --root {} --base <commit before your source change>`",
                    shell_arg(root_display)
                ),
                (None, _) => recheck,
            };
            format!(
                "no new repair attempt is offered for {subject}: {} (the repair eligibility gate behind `ripr repair` and the before phase refuses it). The remaining work is {work}; then {recheck} to re-read the gap",
                refusal.reason
            )
        }
        RefusalKind::Other => format!(
            "no new repair attempt is offered for {subject}: {} (the repair eligibility gate behind `ripr repair` and the before phase refuses it); {recheck} to re-read the gap",
            refusal.reason
        ),
    }
}

/// The gap-bound start admission (#9103, RIPR-SPEC-0311; Python #10373) for
/// one finding of a check run: a TypeScript or Python finding that is not
/// static-limited, from a run that recorded its diff base, whose GapRecord the
/// shared agent-packet validator accepts. This is the single admission both
/// `ripr check` (the printed start line) and `ripr agent status` (the routed
/// warning, #10001) consult; it forks no validator and fails closed.
pub(crate) fn gap_bound_route(
    output: &super::CheckOutput,
    check_config: &crate::config::RiprConfig,
    finding: &crate::domain::Finding,
) -> Result<Option<crate::app::GapRepairRoute>, super::navigation::RepairRouteRefusal> {
    use super::navigation::RepairRouteRefusal::{AnalysisIncomplete, GapRouteUnavailable};
    let Some((base, record)) = gap_bound_record(output, check_config, finding) else {
        if let Some(language) = patch_only_gap_bound_language(output, check_config, finding) {
            return Err(super::navigation::RepairRouteRefusal::PatchNeedsBase {
                language: language.to_string(),
            });
        }
        return Ok(None);
    };
    // #11136: the after phase refuses a before artifact whose analysis is
    // incomplete, so a start printed beside "analysis incomplete" cannot
    // finish. Ask the same predicate the verify/after phases apply instead of
    // forking one; fail closed when the run carries no outcome at all.
    let analysis_complete = output
        .analysis_outcome
        .as_ref()
        .map(|outcome| outcome.kind.is_complete());
    if !crate::agent::artifact::check_findings_outcome_is_complete(analysis_complete, None) {
        return Err(AnalysisIncomplete {
            limitation: incomplete_limitation_summary(output),
        });
    }
    let uncommitted_files =
        uncommitted_production_files(&output.root, &record).map_err(|_error| {
            super::navigation::RepairRouteRefusal::unreadable_premise(
                &output.root,
                GapRouteUnavailable {
                    reason: "could not validate the prerequisites for the repair start",
                },
            )
        })?;
    let repair_base = if uncommitted_files.is_empty() {
        base
    } else {
        if output
            .analyzed_revisions
            .as_ref()
            .is_some_and(|r| !r.working_tree)
        {
            return Err(GapRouteUnavailable {
                reason: "the committed-only check excluded dirty tracked files; commit or restore them before rerunning",
            });
        }
        if output.unanalyzed_working_tree {
            return Err(GapRouteUnavailable {
                reason: "the working tree contains source or test changes that were not analyzed",
            });
        }
        let origin = resolved_dirty_origin(&output.root, output.analyzed_revisions.as_ref())
            .map_err(|reason| GapRouteUnavailable { reason })?;
        // #16518: the printed commit must record the files as they are.
        if let Some(refusal) = path_commit_refusal(&output.root, &uncommitted_files, None) {
            return Err(refusal);
        }
        return Ok(Some(crate::app::GapRepairRoute {
            finding_id: finding.id.clone(),
            gap_id: record.canonical_gap_id,
            base: origin,
            uncommitted_files,
        }));
    };
    Ok(Some(crate::app::GapRepairRoute {
        finding_id: finding.id.clone(),
        gap_id: record.canonical_gap_id,
        base: repair_base.to_string(),
        uncommitted_files,
    }))
}

/// The named cause of an incomplete run for the withheld repair start
/// (#11136): the first limitation the producer disclosed, in plain words with
/// its file and recovery, or the bare fact when the run carries none.
pub(crate) fn incomplete_limitation_summary(output: &super::CheckOutput) -> String {
    let Some(limitation) = output
        .analysis_outcome
        .as_ref()
        .and_then(|outcome| outcome.limitations.first())
    else {
        return "the run disclosed no analysis outcome".to_string();
    };
    let mut summary = limitation.plain_label().to_string();
    if let Some(path) = &limitation.path {
        summary.push_str(&format!(
            " (in `{}`)",
            crate::output::path::prose_path_text(path)
        ));
    }
    summary.push_str(&format!(
        "; to proceed: {}",
        limitation.recovery.detail.trim_end_matches('.')
    ));
    summary
}

fn resolved_dirty_origin(
    root: &Path,
    revisions: Option<&crate::analysis::AnalyzedRevisions>,
) -> Result<String, &'static str> {
    let _ = root;
    revisions
        .and_then(|r| r.loaded_diff_origin.as_ref())
        .cloned()
        .ok_or("could not establish the analyzed diff origin")
}

fn gap_bound_record<'a>(
    output: &'a super::CheckOutput,
    check_config: &crate::config::RiprConfig,
    finding: &crate::domain::Finding,
) -> Option<(&'a str, crate::output::gap_decision_ledger::GapRecord)> {
    if super::gap_bound_repair::finding_is_static_limited(finding) {
        return None;
    }
    let base = output.base.as_deref()?;
    let record = startable_gap_bound_record(output, check_config, finding)?;
    Some((base, record))
}

/// The startable gap-bound record for a TypeScript or Python finding,
/// independent of whether the run analyzed a Git base.
fn startable_gap_bound_record(
    output: &super::CheckOutput,
    check_config: &crate::config::RiprConfig,
    finding: &crate::domain::Finding,
) -> Option<crate::output::gap_decision_ledger::GapRecord> {
    match non_rust_language(&finding.probe.location.file)? {
        "TypeScript" | "JavaScript" => {
            super::gap_bound_repair::startable_typescript_gap_record(finding)
        }
        "Python" => {
            super::gap_bound_repair::startable_python_gap_record(output, check_config, finding)
        }
        _ => None,
    }
}

/// #17363: a patch-only run (`--diff` without `--base`) has no base to bind
/// a gap-bound start to. When the finding would otherwise be startable, name
/// that cause instead of the Rust-only seam inventory or an incomplete
/// packet, so the recovery is the Git-selected check that prints the start.
fn patch_only_gap_bound_language(
    output: &super::CheckOutput,
    check_config: &crate::config::RiprConfig,
    finding: &crate::domain::Finding,
) -> Option<&'static str> {
    if output.base.is_some()
        || output.analyzed_revisions.is_some()
        || super::gap_bound_repair::finding_is_static_limited(finding)
    {
        return None;
    }
    startable_gap_bound_record(output, check_config, finding)?;
    non_rust_language(&finding.probe.location.file)
}

/// Dirty paths the gap-bound start would refuse to begin from (#10698),
/// spelled for the user's working directory. The start refuses every dirty
/// tracked path outside the packet's allowed edit surface (normally only the
/// selected test file), so this asks the same packet, policy and
/// `trusted_head_surface_violations` predicate the start itself uses rather
/// than guessing from path shapes. If the packet, policy, HEAD or Git cannot answer, the route is withheld.
fn uncommitted_production_files(
    root: &Path,
    record: &crate::output::gap_decision_ledger::GapRecord,
) -> Result<Vec<String>, String> {
    let display = format!(
        "target/ripr/workflow/{}",
        super::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_FILE
    );
    let packet =
        crate::output::agent_seam_packets::render_gap_bound_repair_packet(&display, record)?;
    let policy = crate::app::repair_attempt::edit_cage_policy_from_packet_in(
        root,
        &packet,
        &record.canonical_gap_id,
    )?;
    dirty_paths_outside_surface(root, &policy)
}

/// The dirty tracked paths the start's own premise check refuses. The check
/// already spells them relative to `root` (paths outside it as `../x`), which
/// is where the user runs the printed `git commit` (#10698, #13947).
fn dirty_paths_outside_surface(
    root: &Path,
    policy: &crate::edit_cage::EditCagePolicy,
) -> Result<Vec<String>, String> {
    let head = crate::agent::artifact::current_git_head(root).map_err(|e| e.to_string())?;
    let paths =
        crate::app::repair_attempt::trusted_head_surface_violations(root, policy, &[], &head)
            .map_err(|e| e.to_string())?;
    crate::app::repair_attempt::refuse_line_break_paths(paths)
}

/// The gap-bound start the default human `ripr check` would print for this
/// run's selected finding, or `None` when check would print none (#10001).
pub(crate) fn selected_gap_bound_route(
    output: &super::CheckOutput,
    check_config: &crate::config::RiprConfig,
) -> Option<crate::app::GapRepairRoute> {
    let finding = crate::output::human::selected_triage_finding(output, check_config)?;
    gap_bound_route(output, check_config, finding)
        .ok()
        .flatten()
}

/// The repair route for the one finding the default human `ripr check`
/// selects (#8166 Slice C), or the named refusal when that finding may not
/// be offered a repair start (#8729). The seam↔finding binding is the
/// shared
/// [`finding_for_seam`](super::repair_card_handoff::finding_for_seam)
/// authority, and admission is the same [`repair_refusal`] gate
/// the explicit resolver applies, so the printed seam ID round-trips
/// through [`resolve_repair_subject`] to the same seam.
///
/// The classified seams are derived only from the evidence this check
/// run already computed: the selected finding's canonical gap names its
/// file, and its related tests name the files that carry their evidence.
/// Only that file's seams a join can read are classified
/// (`seams_a_finding_join_reads`, #18343), with test-grip evidence from
/// the finding's own related-test files
/// ([`classify_seams_in_file_with_shared_index_where`](crate::analysis::classify_seams_in_file_with_shared_index_where)).
/// A fresh workspace inventory — full or diff-scoped — is not built to
/// find a route: on a large workspace either one builds a workspace-wide
/// index and evidence context, and the full inventory additionally
/// classified every seam in the repo, spinning human `ripr check`
/// indefinitely (#8320). The one exception (#20755) is a changed return
/// value of a function nothing calls that is about to be offered a start:
/// that one seam is read over the workspace index, inside the time budget
/// of the lookup. Scoping to the finding's file is sound for the binding
/// because both binding branches require the seam's file to equal the
/// finding's gap file, so no seam outside that file could claim this
/// finding. Fail-closed throughout: a seam-limit-truncated candidate
/// set, zero or several binding seams, an ineligible or policy-omitted
/// seam, and any unreadable authority refuse with a named reason rather
/// than a guessed or silent route. `Silent` is deliberate only: the
/// renderer never prints a runnable line for a static-limited finding
/// (F3 — its limitation guidance on the same screen is authoritative), so
/// an eligible seam under a static-limited finding still yields no route,
/// and a run with no selected finding has nothing to name. A refusal the
/// pipeline did compute is named even for a static-limited finding (#8729):
/// "the gate refused this seam" must not read as "analysis could not
/// decide". When bounded evidence cannot decide eligibility the refusal
/// names the state; `ripr repair` itself re-checks admission against the
/// full inventory before starting any attempt.
pub(crate) fn check_repair_route(
    root: &Path,
    check_config: &crate::config::RiprConfig,
    output: &super::CheckOutput,
    seam_index: &mut Option<crate::analysis::FileSeamIndex>,
) -> crate::app::CheckRepairRoute {
    use super::navigation::{CheckRepairRoute, RepairRouteRefusal};
    let selected = crate::output::human::selected_triage_finding(output, check_config);
    let route = repair_route_lookup(root, check_config, output, selected, seam_index);
    // `ripr check` runs this lookup under what is left of its time budget. A
    // lookup that deadline stopped is named as such, whatever it had read by
    // then: neither a start nor a refusal built on partial evidence is shown.
    // A finding that prints no route line at all stays silent.
    if !matches!(route, CheckRepairRoute::Silent)
        && crate::analysis::cancellation::current_abort_kind()
            == Some(crate::analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
    {
        return CheckRepairRoute::Refused(RepairRouteRefusal::LookupBudgetSpent);
    }
    route
}

/// The repair start of the gap the selected finding leads ahead of only because
/// no test reaches it (#21212), when the selected finding has no start itself.
/// Without it the order of two findings would take a start away. A refusal of
/// this second lookup is not reported: the screen explains its own finding.
pub(crate) fn displaced_repair_route(
    root: &Path,
    check_config: &crate::config::RiprConfig,
    output: &super::CheckOutput,
    selected: &crate::app::CheckRepairRoute,
    seam_index: &mut Option<crate::analysis::FileSeamIndex>,
) -> Option<crate::app::RepairRoute> {
    use super::navigation::CheckRepairRoute;
    if matches!(
        selected,
        CheckRepairRoute::Route(_) | CheckRepairRoute::GapRoute(_)
    ) {
        return None;
    }
    let gap = crate::output::human::displaced_gap_in(output, check_config)?;
    let route = repair_route_lookup(root, check_config, output, Some(gap), seam_index);
    match route {
        CheckRepairRoute::Route(route)
            if crate::analysis::cancellation::current_abort_kind().is_none() =>
        {
            Some(route)
        }
        _ => None,
    }
}

fn repair_route_lookup(
    root: &Path,
    check_config: &crate::config::RiprConfig,
    output: &super::CheckOutput,
    finding: Option<&crate::domain::Finding>,
    seam_index: &mut Option<crate::analysis::FileSeamIndex>,
) -> crate::app::CheckRepairRoute {
    use super::navigation::{CheckRepairRoute, RepairRouteRefusal};
    let Some(finding) = finding else {
        return CheckRepairRoute::Silent;
    };
    // #8166 residual (F3): a static-limited finding never gets a runnable
    // repair line — the same static-limited definition the human triage
    // state uses (a named static limitation, or a class static analysis
    // could not establish a path for). Offering a repair start beside
    // "inspect the static limitation before treating this as repair-ready"
    // contradicts that guidance on one screen. The renderer enforces F3 on
    // the `Route` arm; here the eligibility pipeline still runs so that a
    // computed refusal is named instead of silent (#8729): a static-limited
    // finding whose seam the gate refused must not read as "analysis could
    // not decide" either.
    let static_limited = super::gap_bound_repair::finding_is_static_limited(finding);
    // #10702: an `exposed` finding means the related tests already notice the
    // change. That is `check`'s own verdict; the seam view below can only
    // disagree by reading older or wider evidence, so it must not surface a
    // "missing evidence" or "no seam" refusal beside an exposed finding.
    if finding.class == crate::domain::ExposureClass::Exposed && !static_limited {
        return CheckRepairRoute::Refused(RepairRouteRefusal::FindingAlreadyExposed);
    }
    // #15488: a repair attempt starts only at the exact Git top-level, so a
    // start this route is about to print (gap-bound or seam-bound) under a
    // subdirectory root would refuse at the before phase. Gate only the
    // printed start, after every finding-specific refusal: a not-ready or
    // otherwise ineligible finding keeps its own reason instead of being
    // rewritten as a root problem.
    let subdirectory_refusal = || {
        crate::edit_cage::exact_git_top_level_above(root).map(|top| {
            CheckRepairRoute::Refused(RepairRouteRefusal::SubdirectoryRoot {
                top_level: crate::agent::loop_commands::root_path_display(&top),
            })
        })
    };
    // #9103 (RIPR-SPEC-0311): a TypeScript preview finding carries no Rust
    // canonical gap, but its GapRecord validates through the shared
    // agent-packet validator and starts a gap-bound attempt. The canonical
    // gap id and the base this run analyzed are the whole start. A finding
    // that does not validate, a static-limited one, and a run without a base
    // keep the refusals below. A Python finding takes the same route
    // (#10373); the other routed languages are unchanged.
    if !static_limited {
        match gap_bound_route(output, check_config, finding) {
            Ok(Some(route)) => {
                if let Some(refusal) = subdirectory_refusal() {
                    return refusal;
                }
                return CheckRepairRoute::GapRoute(route);
            }
            Err(refusal) => return CheckRepairRoute::Refused(refusal),
            Ok(None) => {}
        }
    }
    let Some(gap) = finding.canonical_gap.as_ref() else {
        // A TypeScript/JavaScript preview finding never has a Rust canonical
        // gap; its start is the gap-bound packet route above, so "no seam" is
        // the wrong reason. Name the packet state when a plain blocker is
        // known (unresolved expected value, moved assertion selection); other
        // causes fall back to the preview authority's own reason (#16326), so
        // the line never says "no gap ID" for a finding that carries one.
        if let Some(language) = finding.language.filter(|language| {
            matches!(
                language,
                crate::domain::LanguageId::TypeScript | crate::domain::LanguageId::JavaScript
            )
        }) && let Some((reason, from_static_limit)) =
            crate::output::typescript_packet_projection::typescript_advisory_blocker(finding)
                .map(|reason| (reason, false))
                .or_else(|| {
                    crate::output::typescript_packet_projection::typescript_not_actionable_reason(
                        finding,
                    )
                    .map(|reason| (reason, true))
                })
        {
            // The reason is the classifier's internal wording ("probe
            // evidence"); the refusal prints in default human text, so it
            // takes the glossary words the Hidden list uses. Only the
            // preview authority's own reason names the finding's static
            // limit; a named advisory blocker is a different cause (#17693).
            return CheckRepairRoute::Refused(RepairRouteRefusal::PreviewPacketNotComplete {
                input_step: crate::output::typescript_preview_card::typescript_input_gap(finding)
                    .map(|input| input.repair_refusal_step()),
                language: language.display_name().to_string(),
                reason: crate::output::human::plain_internal_wording(&reason),
                production_side_limit: from_static_limit
                    && finding
                        .static_limit_kind
                        .is_some_and(|kind| kind.is_production_side_in_typescript()),
                // #19440: every TypeScript `static_unknown` Next step without
                // a structured limit asks for a hand check (reach through a
                // caller, an unresolved callback, a registration that may
                // never run); the class is the signal, not its wording.
                exposure_not_established: finding.class
                    == crate::domain::ExposureClass::StaticUnknown
                    && finding.static_limit_kind.is_none()
                    || crate::output::gap_vocabulary::existing_check_unread(finding),
                // #18347: `no_static_path_recommendation` asks for inspection
                // only for some owners, so read the step this finding prints;
                // every other finding keeps the existing tail.
                inspect_first: finding.class == crate::domain::ExposureClass::NoStaticPath
                    && crate::output::next_step::reconcile_next_step(finding)
                        .contains(crate::domain::TYPESCRIPT_INSPECT_CALLS_STEP),
            });
        }
        if finding.language == Some(crate::domain::LanguageId::Python)
            && let Some(reason) = crate::output::human::python_no_repair_packet_reason(finding)
        {
            return CheckRepairRoute::Refused(RepairRouteRefusal::PreviewPacketNotComplete {
                input_step: None,
                language: crate::domain::LanguageId::Python.display_name().to_string(),
                reason: crate::output::human::plain_internal_wording(&reason),
                production_side_limit: false,
                exposure_not_established: false,
                inspect_first: false,
            });
        }
        return CheckRepairRoute::Refused(RepairRouteRefusal::NoCanonicalGap);
    };
    // #17344: a Python finding whose card was withheld because an existing
    // test already calls the owner on the changed boundary has no repair
    // target or verify command to follow by hand; the manual-route wording of
    // the seam-inventory refusal below would contradict its run-first Safe
    // next action, so name the withheld card instead.
    if finding.language == Some(crate::domain::LanguageId::Python)
        && crate::output::human::uncredited_boundary_test(&finding.evidence).is_some()
        && let Some(reason) = crate::output::human::python_no_repair_packet_reason(finding)
    {
        return CheckRepairRoute::Refused(RepairRouteRefusal::PreviewPacketNotComplete {
            input_step: None,
            language: crate::domain::LanguageId::Python.display_name().to_string(),
            reason: crate::output::human::plain_internal_wording(&reason),
            production_side_limit: false,
            exposure_not_established: false,
            inspect_first: false,
        });
    }
    // #9102: the seam inventory `ripr repair` binds from is built from the
    // Rust index only. A finding in another routed language therefore has no
    // seam to bind, whatever its gap, test node and verify command say; name
    // that terminal state instead of the misleading "no seam binds" refusal.
    if let Some(language) = non_rust_language(Path::new(&gap.file)) {
        if finding.language == Some(crate::domain::LanguageId::Python)
            && (finding
                .confidence_basis
                .contains(&crate::domain::ConfidenceCap::BoundaryInputNotEstablished)
                || finding.class == crate::domain::ExposureClass::NoStaticPath
                || crate::output::gap_vocabulary::reached_only_through_helpers(&finding.missing))
            && let Some(reason) = crate::output::human::python_no_repair_packet_reason(finding)
        {
            // An unplaced test input is a test-side limit, not production.
            return CheckRepairRoute::Refused(RepairRouteRefusal::PreviewPacketNotComplete {
                input_step: None,
                language: language.to_string(),
                reason,
                production_side_limit: false,
                exposure_not_established: false,
                inspect_first: false,
            });
        }
        return CheckRepairRoute::Refused(RepairRouteRefusal::NoSeamInventory {
            language: language.to_string(),
            file: gap.file.clone(),
        });
    }
    let Ok(config) = load_for_root(root) else {
        return CheckRepairRoute::Refused(RepairRouteRefusal::ConfigUnreadable);
    };
    let evidence_files: Vec<std::path::PathBuf> = finding
        .related_tests
        .iter()
        .filter_map(|test| {
            let relative = if test.file.is_absolute() {
                test.file.strip_prefix(root).ok()?.to_path_buf()
            } else {
                test.file.clone()
            };
            (relative.extension().is_some_and(|ext| ext == "rs") && root.join(&relative).is_file())
                .then_some(relative)
        })
        .collect();
    // `gap.file` is stable path text (`%` escaped as `%25`); the seam
    // classifier opens the file, so it needs the native name.
    let gap_file = crate::analysis::decode_stable_path_text(&gap.file);
    // Evidence is per seam, and only two kinds of seam are ever read below:
    // a seam this finding's gap names (only those can bind it, or be named by
    // the gripped and same-line fallbacks), and a sibling the binding join
    // compares one against, which some other finding's gap names. So the
    // evidence pass runs on exactly those (`seams_a_finding_join_reads`):
    // in a large file the other seams were classified and never read. The
    // limit and "no seam" counts still read the whole file.
    let Ok((classified, seams_in_file)) =
        crate::analysis::classify_seams_in_file_with_shared_index_where(
            root,
            &config,
            &gap_file,
            &evidence_files,
            seam_index,
            finding.is_unreferenced_no_static_path(),
            &|seams| {
                super::repair_card_handoff::seams_a_finding_join_reads(gap, &output.findings, seams)
            },
        )
    else {
        return CheckRepairRoute::Refused(RepairRouteRefusal::ClassificationFailed);
    };
    match crate::analysis::repo_exposure_seam_limit() {
        Ok(Some((limit, _))) if seams_in_file > limit => {
            return CheckRepairRoute::Refused(RepairRouteRefusal::SeamLimit);
        }
        Ok(_) => {}
        Err(_) => return CheckRepairRoute::Refused(RepairRouteRefusal::SeamLimit),
    }
    let policy = AgentBriefPolicy::from_config(&config);
    let mut bound = classified.iter().filter(|entry| {
        let canonical_gap_id = repair_packet_eligibility(entry).readiness.canonical_gap_id;
        super::repair_card_handoff::finding_for_seam(
            &output.findings,
            entry,
            canonical_gap_id.as_deref(),
            &classified,
        )
        .is_some_and(|bound_finding| bound_finding.id == finding.id)
    });
    let Some(entry) = bound.next() else {
        // #10702: a strongly gripped seam has no canonical gap id, so the
        // id-keyed join above never binds it. Name it by file, owner, kind
        // and line instead, and only when it is the one such seam: the
        // disagreement is then the whole story, not "no seam".
        let mut gripped = classified.iter().filter(|entry| {
            entry.class == crate::analysis::seams::SeamGripClass::StronglyGripped
                && super::repair_card_handoff::finding_names_seam_by_location(
                    finding,
                    entry,
                    &classified,
                )
        });
        if gripped.next().is_some() && gripped.next().is_none() {
            return CheckRepairRoute::Refused(RepairRouteRefusal::SeamGrippedFindingNot);
        }
        // #15157: a changed `a < b && c == d` line holds one spot per
        // comparison; the join refuses to pick between them, which is a tie
        // on the changed line, not a line no spot could be tied to.
        let tied = super::repair_card_handoff::seams_tied_on_finding_line(finding, &classified);
        if !tied.is_empty() {
            return CheckRepairRoute::Refused(RepairRouteRefusal::SeveralSpotsOnChangedLine {
                spots: tied
                    .iter()
                    .map(|entry| entry.seam.expression().to_string())
                    .collect(),
            });
        }
        return CheckRepairRoute::Refused(RepairRouteRefusal::NoBindingSeam { seams_in_file });
    };
    if bound.next().is_some() {
        return CheckRepairRoute::Refused(RepairRouteRefusal::SeveralBindingSeams);
    }
    // #20755: the value start for a function nothing calls rests on what no
    // test in the workspace does, and the bounded index above read only the
    // finding's file and its listed tests. A test it did not read can still
    // leave the spot undecided for `ripr repair`, which reads the whole
    // workspace, so read this one spot the same way before offering that
    // start. Every other start keeps the bounded lookup alone.
    let workspace_entry;
    let entry = if entry.evidence.owner_is_uncalled_value()
        && repair_refusal(entry, policy, RefusalRoot::named(root)).is_none()
    {
        let seam_id = entry.seam.id().as_str();
        let scoped = crate::analysis::inventory_diff_scoped_seam_at_with_config(
            root,
            &config,
            std::slice::from_ref(&gap_file),
            seam_id,
        )
        .and_then(|scoped| {
            scoped.require_complete_evidence("repair start")?;
            Ok(scoped.classified)
        });
        let Some(found) = scoped.ok().and_then(|classified| {
            classified
                .into_iter()
                .find(|found| found.seam.id().as_str() == seam_id)
        }) else {
            return CheckRepairRoute::Refused(RepairRouteRefusal::ClassificationFailed);
        };
        workspace_entry = found;
        &workspace_entry
    } else {
        entry
    };
    if let Some((kind, reason)) = repair_refusal(entry, policy, RefusalRoot::named(root)) {
        // #12867: a static-limited finding never offered a start, so the new
        // no-card refusal adds nothing to its screen (its limitation
        // guidance is the whole story); only a finding that would otherwise
        // have been offered a start names it.
        // #14084: the same holds for a seam the before phase withholds as
        // evidence-limited; the finding's own limitation guidance covers it.
        if static_limited
            && (reason == NO_TEST_TARGET_REASON || reason == evidence_limited_reason(entry))
        {
            return CheckRepairRoute::Silent;
        }
        // A bound seam carries a canonical gap id, which a strongly gripped
        // seam never does, so `AlreadyGripped` cannot reach here: that case is
        // named by the location fallback above (#10702).
        // #9244: carry the typed kind and the producer-owned missing list so
        // the check screen words a not-ready route without parsing `reason`.
        let missing = repair_packet_eligibility(entry).readiness.missing_evidence;
        return CheckRepairRoute::Refused(RepairRouteRefusal::Ineligible {
            reason,
            kind,
            missing,
            // #10622: a related test already reaching the boundary input
            // makes the weak oracle, not the input, the remaining work.
            boundary_input_observed: finding.boundary_input_observed_with_weak_oracle(),
        });
    }
    // #11402: the shared start gate also requires a test file the repair may
    // edit. Bare `ripr repair` refuses a seam without one (no test route), so
    // the check screen must not offer that start either; it names the same
    // gate's reason the agent card shows.
    if !crate::output::agent_seam_packets::recommended_test_is_repair_edit_target(entry)
        && let Some(refusal) = repair_start_refusal_for_entry(root, entry, policy)
    {
        return CheckRepairRoute::Refused(RepairRouteRefusal::Ineligible {
            reason: refusal.reason,
            kind: refusal.kind,
            missing: Vec::new(),
            boundary_input_observed: false,
        });
    }
    if static_limited {
        // F3: no runnable line for a static-limited finding. The refusal
        // arms above still named any concrete ineligibility; reaching here
        // means the seam was eligible, so the limitation guidance on the
        // same screen is the whole story and no advisory is added.
        return CheckRepairRoute::Silent;
    }
    // #22981: the seam is read from the new line alone, so for a moved limit
    // it asks for the new limit, which may not tell the two versions apart.
    if matches!(
        entry.seam.required_discriminator(),
        crate::analysis::seams::RequiredDiscriminator::BoundaryValue { .. }
    ) && let Some(values) = moved_limit(root, &gap_file, &output.findings, finding)
    {
        return CheckRepairRoute::Refused(RepairRouteRefusal::MovedLimit(values));
    }
    // `ripr repair` confines a production-file target to its inline test
    // module and starts only from the committed file. Ask the edit cage's own
    // predicate so the check screen never offers a start the attempt refuses.
    let uncommitted_target = held_inline_target(root, &repair_packet_eligibility(entry).readiness);
    // #16381: a held target whose name breaks a line cannot be named in a
    // printed commit, and the start refuses until it is committed, so no
    // start is offered.
    if uncommitted_target
        .as_deref()
        .is_some_and(crate::app::repair_attempt::breaks_line)
    {
        return CheckRepairRoute::Refused(RepairRouteRefusal::SeamRouteUnavailable {
            reason: "could not validate the prerequisites for the repair start",
        });
    }
    // #13636: the before phase refuses a dirty production premise ("commit
    // first ... Nothing was started"). Ask its own preflight so the screen
    // names that commit before the start; an unreadable premise offers no
    // start rather than one that may refuse.
    let Ok(uncommitted_files) =
        seam_start_uncommitted_files(root, uncommitted_target.as_deref(), entry)
    else {
        return CheckRepairRoute::Refused(RepairRouteRefusal::unreadable_premise(
            root,
            RepairRouteRefusal::SeamRouteUnavailable {
                reason: "could not validate the prerequisites for the repair start",
            },
        ));
    };
    if let Some(refusal) = seam_commit_step_refusal(output, &uncommitted_files) {
        return CheckRepairRoute::Refused(refusal);
    }
    // A commit step already checks for a nested root in `path_commit_refusal`
    // before the edit cage verifies the root independently. Only a start
    // without a commit step needs a separate root check here (#21209).
    if uncommitted_files.is_empty()
        && let Some(refusal) = subdirectory_refusal()
    {
        return refusal;
    }
    // #16518: the commit step must record the files as the user has them.
    if let Some(refusal) =
        path_commit_refusal(root, &uncommitted_files, uncommitted_target.as_deref())
    {
        return CheckRepairRoute::Refused(refusal);
    }
    CheckRepairRoute::Route(crate::app::RepairRoute {
        finding_id: finding.id.clone(),
        seam_id: entry.seam.id().as_str().to_string(),
        uncommitted_target,
        uncommitted_files,
    })
}

/// [`crate::analysis::moved_limit_values`] of `finding`, read from the changed
/// file `file` below `root`.
fn moved_limit(
    root: &Path,
    file: &Path,
    findings: &[crate::domain::Finding],
    finding: &crate::domain::Finding,
) -> Option<crate::analysis::MovedLimitValues> {
    let bytes = std::fs::read(root.join(file)).ok();
    let source = bytes
        .as_deref()
        .map(|bytes| crate::analysis::rust_source_text(bytes).text);
    let only_change = !findings.iter().any(|other| {
        other.id != finding.id
            && other.probe.owner == finding.probe.owner
            && other.probe.location.file == finding.probe.location.file
    });
    crate::analysis::moved_limit_values(finding, source.as_deref(), only_change)
}

/// The refusal for a commit step that would not record `uncommitted_files`
/// (plus a held inline target, the set `RepairRoute::commit_prerequisite`
/// commits) as the user has them (#16518): the edit cage's
/// `path_commit_hazards`, the check `ripr pilot` runs over the same files
/// (#16409). `None` when nothing is dirty or every file commits safely.
fn path_commit_refusal(
    root: &Path,
    uncommitted_files: &[String],
    held_target: Option<&str>,
) -> Option<super::navigation::RepairRouteRefusal> {
    if uncommitted_files.is_empty() {
        return None;
    }
    let mut files = uncommitted_files.to_vec();
    if let Some(target) = held_target
        && !files.iter().any(|file| file == target)
    {
        files.push(target.to_string());
    }
    // The hazard read needs the exact Git top-level, and the attempt refuses
    // every other root once a commit is due, so such a root is named as pilot
    // names it (`seam_start_premise`) instead of reading as unverifiable.
    if let Some(top) = crate::edit_cage::exact_git_top_level_above(root) {
        return Some(super::navigation::RepairRouteRefusal::SubdirectoryRoot {
            top_level: root_path_display(&top),
        });
    }
    let hazards = crate::edit_cage::path_commit_hazards(root, &files);
    if hazards.is_empty() {
        return None;
    }
    Some(super::navigation::RepairRouteRefusal::PathCommitUnsafe(
        crate::app::path_commit_unsafe(&bound_root(&root_path_display(root)), &hazards),
    ))
}

/// Why the seam route cannot print a commit step for `uncommitted_files`, in
/// the gap-bound route's terms for the same state (#13636, #10698): a run that
/// did not analyze those files must not vouch for them with a commit step.
/// `None` when nothing is dirty or the run analyzed the working tree. A run
/// with no analyzed revisions read a patch (`--diff`), and rerunning it
/// refuses the same way, so that refusal names the Git-selected check.
fn seam_commit_step_refusal(
    output: &super::CheckOutput,
    uncommitted_files: &[String],
) -> Option<super::navigation::RepairRouteRefusal> {
    use super::navigation::RepairRouteRefusal;
    if uncommitted_files.is_empty() {
        return None;
    }
    let unavailable = |reason| Some(RepairRouteRefusal::SeamRouteUnavailable { reason });
    let Some(revisions) = output.analyzed_revisions.as_ref() else {
        return Some(RepairRouteRefusal::PatchHasNoRevisions);
    };
    if !revisions.working_tree {
        return unavailable(
            "the committed-only check excluded dirty tracked files; commit or restore them before rerunning",
        );
    }
    if output.unanalyzed_working_tree {
        return unavailable(
            "the working tree contains source or test changes that were not analyzed",
        );
    }
    None
}

/// The dirty files the seam start refuses today (#13636): every path the
/// shared before-phase preflight reports, none dropped, including deleted
/// files and dirty inline-test files other than the held target (#16408),
/// then those its exact surface check names (#16519). The
/// preflight already spells them relative to the analyzed `root` (paths
/// outside it as `../...`, #13962), which is where the user runs the printed
/// commit step. A non-empty list means the start refuses; an empty one means
/// neither check names a file.
fn seam_start_uncommitted_files(
    root: &Path,
    held_target: Option<&str>,
    entry: &crate::analysis::ClassifiedSeam,
) -> Result<Vec<String>, String> {
    crate::app::repair_attempt::seam_start_refused_files(root, held_target, entry)
}

fn ineligible_repair_item(root: &Path, item: &str, seam_id: &str, reason: &str) -> String {
    let item = crate::output::path::prose_path_text(item);
    let list = format!(
        "`ripr pilot --root {}`",
        shell_arg(&bound_root(&root.to_string_lossy()))
    );
    format!(
        "repair item `{item}` names gap `{seam_id}`, which is not ready for an automatic repair: {reason}; no repair attempt was started. Run {list} to list current repair IDs"
    )
}

/// Output label of the routed non-Rust language a file belongs to, or
/// `None` for Rust and for files no adapter routes. Reads the language
/// router, the same authority the pipeline dispatches on, then keeps the
/// JavaScript output label the TypeScript-family adapter preserves for JS
/// suffixes.
fn non_rust_language(file: &Path) -> Option<&'static str> {
    match crate::analysis::route(file)? {
        crate::domain::LanguageId::Rust => None,
        language => Some(routed_output_language(language, file)),
    }
}

/// A non-Rust language the changed code under the selected root touches, and
/// whether any of its changes adds or edits lines (`false`: deletion-only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChangedNonRust {
    pub(crate) language: &'static str,
    /// Wire name of the language (`python`), for the `[languages]` line.
    pub(crate) wire: &'static str,
    pub(crate) adds_code: bool,
    /// Whether the effective `[languages].enabled` set analyzes this
    /// language for the root. `false` means `ripr check` could not analyze
    /// the change at all (#13571), so it names no gap for it.
    pub(crate) enabled: bool,
}

/// What an unscoped note is about, so one note serves the refusal list, the
/// selection menu and a single start (#13701). Each is the phrase that
/// precedes "not narrowed to your change".
pub(crate) mod unscoped_subject {
    /// The refusal's list of spots, printed after the note.
    pub(crate) const REFUSAL_SPOTS: &str = "the spots below are";
    /// A refusal that found no repairable spot at all, so no list follows
    /// (#16113).
    pub(crate) const REFUSAL_SEARCH: &str = "the search for repairable spots is";
    /// A refusal whose spots are only counted, not listed (`ripr continue`).
    pub(crate) const COUNTED_SPOTS: &str = "the spots counted here are";
    /// The selection menu's choices.
    pub(crate) const OFFERED_CHOICES: &str = "the repairs ripr offers here are";
    /// The one spot a bare `ripr repair` started on.
    pub(crate) const STARTED_SPOT: &str = "the spot this repair starts on is";
}

/// Why repair could not narrow its spots to the change, when it could not
/// (#11246): no diff was readable (no base resolved), the diff against the
/// base changed nothing, or (#13701) the diff changes no Rust production line
/// (only tests, benches, docs or other files), so no seam can be the change.
/// A diff that changes Rust production lines adds no note here. `subject`
/// names what is not narrowed (see [`unscoped_subject`]). Callers skip it when
/// the diff touches a seam: that selection is narrowed.
fn unscoped_diff_note(
    diff: Option<&[crate::analysis::ChangedFile]>,
    base: Option<&str>,
    subject: &str,
) -> Option<String> {
    match (diff, base) {
        (None, Some(base)) => Some(format!(
            "ripr could not tell which lines you changed, because it could not read a diff against `{base}`, so {subject} not narrowed to your change; check that `{base}` names a ref that exists here"
        )),
        (None, None) => Some(format!(
            "ripr could not tell which lines you changed, because no base to compare against could be found (the same base `ripr check` uses), so {subject} not narrowed to your change; pass `--base <ref>` to name it"
        )),
        (Some([]), Some(base)) => Some(format!(
            "ripr could not tell which lines you changed, because nothing differs from `{base}`, so {subject} not narrowed to your change; pass `--base <ref>` to name another base"
        )),
        (Some([]), None) => Some(format!(
            "ripr could not tell which lines you changed, because nothing differs from the base `ripr check` compares against (for example, you are on the default branch itself), so {subject} not narrowed to your change; pass `--base <ref>` to name another base"
        )),
        (Some(files), _) if changed_rust_production_lines(files).is_none() => Some(format!(
            "ripr read your change, but it touches no Rust production code (only tests or other files), so {subject} not narrowed to it; pass `--base <ref>` to name another base"
        )),
        (Some(_), _) => None,
    }
}

#[cfg(test)]
mod unscoped_note_tests;

pub(crate) struct RepairChange {
    files: Vec<crate::analysis::ChangedFile>,
    check: Option<super::diff_source::DefaultBranchCheck>,
}

/// The changed files of the diff a bare `ripr check` would read under `root`
/// (or under an explicit `base`, which wins over inference): check's own
/// diff-source selection (committed history, or the working tree when it
/// holds uncommitted work), base resolution, root scoping through the
/// shared loaders, and check's last-commit rescope on a clean checkout of
/// the comparison base (#16082), so the change these readers scope to is
/// the one check reports on. `None` when no such diff is readable.
fn live_check_diff(
    root: &Path,
    base: Option<&str>,
    prior: Option<super::diff_source::DefaultBranchCheck>,
) -> Option<RepairChange> {
    let source = super::diff_source::select_live_diff_source(
        root,
        super::diff_source::DiffSourceRequest::Default,
        None,
    );
    let (text, check) = if source.is_working_tree() {
        (
            crate::analysis::load_worktree_diff(root, base, None).ok()?,
            None,
        )
    } else {
        let mut loaded =
            crate::analysis::load_diff_with_effective_base_core(root, base, None, None).ok()?;
        let check = if base.is_none()
            && let Ok(config) = load_for_root(root)
        {
            super::diff_source::apply_last_commit_fallback(root, &mut loaded, &config, None, prior)
        } else {
            None
        };
        (loaded.text, check)
    };
    Some(RepairChange {
        files: crate::analysis::parse_unified_diff(&text),
        check,
    })
}

/// The non-Rust languages in the diff `ripr check` would analyze under `root`
/// (#10682). Reads check's own diff-source selection (committed history, or
/// the working tree when it holds uncommitted work), base resolution and
/// root scoping through the shared loaders, and the diff parser's own path
/// decoding, so a committed-only branch, a package root and a C-quoted
/// filename agree with `check`. Best effort: an unreadable diff reads as no
/// such languages, so the caller keeps its generic message.
pub(crate) fn changed_non_rust_languages(
    root: &Path,
    base: Option<&str>,
    prior: Option<super::diff_source::DefaultBranchCheck>,
) -> Vec<ChangedNonRust> {
    let Some(change) = live_check_diff(root, base, prior) else {
        return Vec::new();
    };
    // An unreadable config keeps the earlier message: only a loaded
    // `[languages]` set can say a language is switched off.
    let enabled_languages = crate::config::load_for_root(root)
        .ok()
        .map(|config| config.languages.enabled);
    let mut found: Vec<ChangedNonRust> = Vec::new();
    for file in change.files {
        let Some(id) = crate::analysis::route(&file.path) else {
            continue;
        };
        if id == crate::domain::LanguageId::Rust {
            continue;
        }
        let language = routed_output_language(id, &file.path);
        let enabled = enabled_languages.as_ref().is_none_or(|set| {
            set.contains(&id)
                // The TypeScript adapter also analyzes JavaScript files.
                || (id == crate::domain::LanguageId::JavaScript
                    && set.contains(&crate::domain::LanguageId::TypeScript))
        });
        let adds_code = !file.added_lines.is_empty();
        match found.iter_mut().find(|entry| entry.language == language) {
            Some(entry) => entry.adds_code |= adds_code,
            None => found.push(ChangedNonRust {
                language,
                wire: id.as_str(),
                adds_code,
                enabled,
            }),
        }
    }
    found.sort_by_key(|entry| entry.language);
    found
}

/// The output label a routed file's own language carries. Routing returns the
/// TypeScript-family adapter for every TS/JS suffix, while RIPR-SPEC-0026
/// keeps JavaScript as its own output label; derive that label through the
/// shared extension identity instead of letting each repair surface re-derive
/// it from path text.
fn routed_output_language(id: crate::domain::LanguageId, path: &Path) -> &'static str {
    if id == crate::domain::LanguageId::TypeScript
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(|ext| crate::analysis::ts_js_source_kind(&ext.to_ascii_lowercase()))
            == Some(crate::analysis::TsJsSourceKind::JavaScript)
    {
        crate::domain::LanguageId::JavaScript.display_name()
    } else {
        id.display_name()
    }
}

/// The `ripr repair` zero-seam message when the changed code is non-Rust
/// (#10682): the seam inventory behind `ripr repair` covers Rust only, so
/// "analyze the workspace" would loop through `ripr pilot` and `ripr check`.
/// Names the gap-bound start for TypeScript-family languages and Python
/// (#10373) and the manual route otherwise. A deletion-only change gets no
/// `check` finding, so it is not promised one.
pub(crate) fn non_rust_repair_guidance(
    root: &Path,
    root_display: &str,
    changed: &[ChangedNonRust],
) -> String {
    let off: Vec<&ChangedNonRust> = changed.iter().filter(|entry| !entry.enabled).collect();
    if !off.is_empty() {
        // #13571: an adapter is switched off here (no project marker and no
        // `ripr.toml`), so `ripr check` analyzes none of that change and a
        // zero-gap result is not a clean one. Say that, with the fix, not the
        // by-hand route that `check` cannot back. `root` is the real path:
        // `root_display` is shell-quoted for the message only.
        let mut names: Vec<&str> = Vec::new();
        let mut build_steps = String::new();
        if crate::domain::enablement_tip_keeps_rust(root) {
            names.push("rust");
        }
        // The list replaces detection, so a language that is on here already
        // stays in it (#22768).
        if let Ok(config) = crate::config::load_for_root(root) {
            names.extend(
                config
                    .languages()
                    .enabled()
                    .iter()
                    .filter(|id| **id != crate::domain::LanguageId::Rust)
                    .map(crate::domain::LanguageId::as_str),
            );
        }
        for entry in &off {
            // The TypeScript adapter also analyzes JavaScript files.
            let wire = if entry.wire == "javascript" {
                "typescript"
            } else {
                entry.wire
            };
            if !names.contains(&wire) {
                names.push(wire);
                if let Some(notice) = crate::domain::LanguageId::from_wire(wire)
                    .and_then(crate::domain::LanguageId::unavailable_adapter_notice)
                {
                    build_steps.push_str(&format!("\nMissing adapter: {notice}"));
                }
            }
        }
        let toml = crate::domain::format_languages_enabled_toml(&names);
        let languages = off
            .iter()
            .map(|entry| entry.language)
            .collect::<Vec<_>>()
            .join(" and ");
        return format!(
            "the changed code under {root_display} is {languages}, and ripr did not analyze it: the adapter is not enabled here, so there is no gap to repair, and finding nothing is not a clean result.{build_steps} To analyze it, add this to ripr.toml and rerun `ripr check --root {root_display}`:\n\n[languages]\n{toml}"
        );
    }
    let languages = changed
        .iter()
        .map(|entry| entry.language)
        .collect::<Vec<_>>()
        .join(" and ");
    // #13790: short lines that say what is true. Only the seam flow behind
    // `ripr repair` is Rust-only; a TypeScript or Python preview gap can still
    // start the delegated loop by gap id, but only through the start `ripr
    // check` prints, which that check prints only when the shared readiness
    // owner accepts the gap. No start command is composed here.
    let head = format!(
        "the changed code under {root_display} is {languages}.\nThe `ripr repair` seam flow is Rust only."
    );
    let check = format!("`ripr check --root {root_display}`");
    if !changed.iter().any(|entry| entry.adds_code) {
        return format!(
            "{head}\nThe change only removes code, so {check} names no gap for it.\nLook at the tests of the remaining behavior by hand."
        );
    }
    let gap_bound = changed
        .iter()
        .filter(|entry| entry.adds_code && !gap_bound_start_pointer(entry.language).is_empty())
        .map(|entry| entry.language)
        .collect::<Vec<_>>();
    if gap_bound.is_empty() {
        return format!(
            "{head}\nAdd the test by hand: {check} names the test and its verify command."
        );
    }
    let manual = if gap_bound.contains(&"Python") {
        format!(
            "Otherwise, follow the finding's safe next action in {check}. Run the focused test when one is named."
        )
    } else {
        format!("Otherwise, add the test by hand: {check} names the test and its verify command.")
    };
    let gap_bound = gap_bound.join(" and ");
    format!(
        "{head}\n{gap_bound} preview gaps start with the `ripr agent repair --gap-id ...` command that {check} prints when one is ready.\n{manual}"
    )
}

/// Display name of the non-Rust language a repair item names, or `None` for
/// any other item: a canonical gap id (`gap:<language>:<file>:...`) or the
/// preview-adapter finding id `ripr check` prints
/// (`probe:<file>:<language>_preview:<hash>`). Reads only the typed language
/// wire strings, never a file name.
pub(crate) fn non_rust_item_language(item: &str) -> Option<&'static str> {
    let wire = if let Some(rest) = item.strip_prefix("gap:") {
        rest.split(':').next()?
    } else {
        let parts: Vec<&str> = item.split(':').collect();
        match parts.as_slice() {
            ["probe" | "repo-probe", _file, tagged, _hash] => tagged.strip_suffix("_preview")?,
            _ => return None,
        }
    };
    match crate::domain::LanguageId::from_wire(wire)? {
        crate::domain::LanguageId::Rust => None,
        language => Some(language.display_name()),
    }
}

/// The precise terminal reason a finding or gap in a non-Rust language gets
/// no repair start (#9102). `file` is the finding's file, or empty when only
/// the gap id names the language.
pub(crate) fn no_seam_inventory_reason(language: &str, file: &str) -> String {
    render_no_seam_inventory_reason(language, file, false)
}

/// The same terminal reason in the plain words the default `ripr check`
/// screen uses (RIPR-SPEC-0122, glossary: seam to spot, discriminator to
/// missing check). Only the human check triage renders this; repair, agent
/// and JSON surfaces keep `no_seam_inventory_reason` (#11619). TypeScript and
/// Python findings get their own gap-start wording on the check screen
/// instead (#17401), since they can start from a gap.
pub(crate) fn no_seam_inventory_reason_plain(language: &str, file: &str) -> String {
    render_no_seam_inventory_reason(language, file, true)
}

fn render_no_seam_inventory_reason(language: &str, file: &str, plain: bool) -> String {
    let subject = if file.is_empty() {
        format!("this {language} gap")
    } else {
        format!("this {language} finding in `{file}`")
    };
    let verified_route = if matches!(language, "TypeScript" | "JavaScript") {
        // The check-findings artifact kind makes the manual TypeScript-family
        // route verifiable by gap id (#9103, RIPR-SPEC-0310). The route names
        // each rule `agent verify` enforces on it (#18825): both files inside
        // the root, the gap id as the saved file spells it (the check screen
        // prints no `Gap ID` line for these findings; the id shows there only
        // inside a printed gap-bound start), and a complete analysis.
        "; to verify the repair by gap id, save `ripr check --base <base> --format check-findings-json` to a file inside this root before and after the edit (`agent verify` refuses a path outside the root), then run `ripr agent verify --before <before> --after <after> --gap-id <the finding's canonical_gap_id in the saved file> --json`, which reports the gap closed only when it reads exposed in the after snapshot. That verify refuses a saved file that records an incomplete analysis (its `analysis_outcome.analysis_complete` is not true); this route then ends at the hand-written test and the project's own test run"
    } else {
        ""
    };
    let (inventory, start_noun, missing) = if plain {
        ("spot list", "spot", "check")
    } else {
        ("seam inventory", "seam", "discriminator")
    };
    // The identity-only command has no finding or test placement. The check
    // screen has already explained unresolved operands and absent paths.
    let manual = if language == "Python" && !plain {
        format!(
            "Follow the finding's safe next action in `ripr check`. If it names a missing {missing}, add it by hand. If it prints a verify command, run it."
        )
    } else {
        format!(
            "The gap, test node and verify command that `ripr check` prints are the manual route: add the missing {missing} to that test by hand and run the printed verify command{verified_route}"
        )
    };
    format!(
        "the {inventory} behind `ripr repair` and `ripr agent repair --phase before` covers Rust files only, so {subject} has no {start_noun} to start a repair from; this is a terminal state of the delegated loop, not a stale id. {manual}"
    )
}

/// The pointer a seam-addressed refusal of a TypeScript-family or Python item
/// adds (#10373): such a finding can still start the delegated loop by gap, so
/// "terminal" must not read as "no repair start exists anywhere". Empty for
/// the other non-Rust languages.
pub(crate) fn gap_bound_start_pointer(language: &str) -> &'static str {
    if matches!(language, "TypeScript" | "JavaScript" | "Python") {
        ". When the finding's repair packet is complete and the check analysis is complete, `ripr check --base <base>` prints a gap-bound start (`ripr agent repair --gap-id <gap> --base <base> --phase before`) that runs the delegated loop from the gap itself"
    } else {
        ""
    }
}

/// The preview languages of a scope's changed files when that scope is
/// TypeScript/Python preview code only (#13791): every routed file is a
/// TypeScript or Python file whose adapter `enabled` analyzes, and none is
/// Rust or another language. Routing is the shared language router's;
/// unrouted files (docs, config) are ignored. Empty means the scope is not
/// preview-only, so callers keep their generic wording.
pub(crate) fn preview_only_scope_languages(
    files: &[std::path::PathBuf],
    enabled: &[crate::domain::LanguageId],
) -> Vec<&'static str> {
    use crate::domain::LanguageId;
    let mut languages: Vec<&'static str> = Vec::new();
    for file in files {
        let Some(id) = crate::analysis::route(file) else {
            continue;
        };
        if !matches!(id, LanguageId::TypeScript | LanguageId::Python) || !enabled.contains(&id) {
            return Vec::new();
        }
        let name = routed_output_language(id, file);
        if !languages.contains(&name) {
            languages.push(name);
        }
    }
    languages.sort_unstable();
    languages
}

/// The disabled-Python sibling of [`preview_only_scope_languages`]
/// (#13571): `["Python"]` when a scope has at least one routed file, every
/// routed file routes to Python, and Python is not in `enabled` — the
/// flat-layout repo with no root marker and no `ripr.toml`, where `ripr
/// check` analyzes none of the change. Unrouted files are ignored; any
/// Rust, TypeScript, Perl or other routed file, an enabled Python adapter,
/// or no routed file at all returns empty, so callers keep their generic
/// or preview wording. Routing is the shared language router's.
pub(crate) fn disabled_python_scope_languages(
    files: &[std::path::PathBuf],
    enabled: &[crate::domain::LanguageId],
) -> Vec<&'static str> {
    use crate::domain::LanguageId;
    if enabled.contains(&LanguageId::Python) {
        return Vec::new();
    }
    let mut routed = false;
    for file in files {
        let Some(id) = crate::analysis::route(file) else {
            continue;
        };
        if id != LanguageId::Python {
            return Vec::new();
        }
        routed = true;
    }
    if routed { vec!["Python"] } else { Vec::new() }
}

/// The TypeScript/Python subset of [`non_rust_item_language`] (#13791): the
/// preview languages whose finding and gap ids the seam surfaces route to
/// `ripr check --format agent`. Other non-Rust ids keep their terminal
/// no-seam-inventory wording.
pub(crate) fn preview_item_language(item: &str) -> Option<&'static str> {
    non_rust_item_language(item).filter(|language| matches!(*language, "TypeScript" | "Python"))
}

/// The input a preview route's `ripr check --format agent` replays (#13791).
/// A brief that selected a saved patch replays that patch, a `--base` brief
/// replays its base, and a `--files` brief can only point at the current
/// diff, which the wording qualifies instead of presenting as equivalent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewCheckInput<'a> {
    /// No working set to replay: `check`'s own default diff.
    Default,
    /// The brief's `--base` revision.
    Base(&'a str),
    /// The brief's saved patch, already resolved by the brief's own diff
    /// path owner; rendered absolute so it reads the same from any cwd.
    Diff(&'a Path),
    /// A `--files` selection: `check` reads the current diff, which need not
    /// match the selected files.
    CurrentDiffNotFiles,
}

/// The single owner of the preview route's `ripr check ... --format agent`
/// command (#13791). The brief warning, the card/packet prose and the card's
/// typed `remedy_route` all render it here so their machine remedies agree.
pub(crate) fn preview_check_command(root: &Path, input: PreviewCheckInput<'_>) -> String {
    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let scope = match input {
        PreviewCheckInput::Base(base) => format!(" --base {}", shell_arg(base)),
        PreviewCheckInput::Diff(diff) => {
            format!(
                " --diff {}",
                shell_arg(&bound_root(&diff.to_string_lossy()))
            )
        }
        PreviewCheckInput::Default | PreviewCheckInput::CurrentDiffNotFiles => String::new(),
    };
    format!("ripr check --root {root_arg}{scope} --format agent")
}

/// What a preview route's `check` command reports for its input: a
/// `--files` brief points at the current diff, which need not match the
/// selected files, so the wording qualifies that instead of presenting
/// the current diff as equivalent to the selection.
pub(crate) fn preview_check_findings(input: PreviewCheckInput<'_>) -> &'static str {
    match input {
        PreviewCheckInput::CurrentDiffNotFiles => {
            "for the current diff's findings (that diff need not match the --files selection)"
        }
        _ => "for its findings",
    }
}

/// The one-line working route for a seam-addressed agent command (`agent
/// brief`, `agent card`, `agent packet`) whose subject is TypeScript/Python
/// preview code (#13791). The seam inventory those commands read covers
/// Rust files only, so no seam exists and no config change adds one; the
/// route that works is `ripr check --format agent` over the same input,
/// then the gap-bound start `check` prints only when the shared readiness
/// owner admits it. This names that start conditionally and never claims
/// one is ready.
pub(crate) fn preview_seam_route(
    root: &Path,
    input: PreviewCheckInput<'_>,
    languages: &[&str],
) -> String {
    let subject = format!("{} preview code", languages.join(" and "));
    let command = preview_check_command(root, input);
    let base_value = match input {
        PreviewCheckInput::Base(base) => shell_arg(base),
        _ => "<base>".to_string(),
    };
    let findings = preview_check_findings(input);
    format!(
        "run `{command}` {findings}, and when that prints a `ripr agent repair --gap-id <gap> --base {base_value} --phase before` start, run that start. The seam inventory behind `agent brief`, `agent card` and `agent packet` covers Rust files only, so no seam exists for {subject} and no config change adds one",
    )
}

/// A diff probe can identify a changed expression for inspection even when
/// its family has no corresponding seam. The id alone carries no diff scope.
pub(crate) fn static_unknown_repair_hint(item: &str) -> Option<&'static str> {
    // #17156: the canonical gap ID `ripr check` prints for the same finding
    // (`gap:rust:{file}:{owner}:static_unknown:static_unknown:{expr}`) names
    // the static_unknown family too, and no seam carries that family either.
    // Owners hold `::` and expressions hold arbitrary text, so the family pair
    // is matched as a whole single-colon segment rather than by splitting.
    if let Some(rest) = item.strip_prefix("gap:rust:") {
        return (rest.contains(":static_unknown:static_unknown:")
            && !rest.starts_with(':'))
        .then_some(
            "a static_unknown gap ID has no repair seam; inspect this ID with `ripr explain` using the same root and diff options as the ripr check run that printed it",
        );
    }
    let (file, suffix) = item.strip_prefix("probe:")?.split_once(':')?;
    let fingerprint = suffix.strip_prefix("static_unknown:")?;
    let hash = match fingerprint.split_once('.') {
        Some((hash, ordinal)) if ordinal.parse::<u32>().ok()? >= 2 => hash,
        Some(_) => return None,
        None => fingerprint,
    };
    (!file.is_empty() && hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(
        "a static_unknown finding ID has no repair seam; inspect this ID with `ripr explain` using the same root and diff options as the original `ripr check`",
    )
}

fn unknown_repair_item(root: &Path, item: &str) -> String {
    unknown_repair_item_reason(Some(root), item)
}

/// Whether [`unknown_repair_item_reason`] words `item` as a terminal state
/// rather than a stale id: a non-Rust item (the seam inventory is Rust-only)
/// or a `static_unknown` finding id never gains a seam, so re-listing current
/// ids cannot change the refusal. Every other unknown item keeps the re-list
/// route. One predicate over the same branches the reason sentence takes, so
/// a transport choosing a recovery never re-derives the distinction.
pub(crate) fn unknown_repair_item_is_terminal(item: &str) -> bool {
    non_rust_item_language(item).is_some() || static_unknown_repair_hint(item).is_some()
}

/// The refusal sentence for a repair item that names no seam. `ripr repair`
/// words it with its selected root; the MCP adapter, whose verdicts are
/// already relative to its workspace root, passes `None` and so shares the
/// cause text without an emitted root (#10718).
pub(crate) fn unknown_repair_item_reason(root: Option<&Path>, item: &str) -> String {
    // Often a path pasted from another report: echo it on one line.
    let item = &crate::output::path::prose_path_text(item);
    if let Some(language) = non_rust_item_language(item) {
        return format!(
            "repair item `{item}` names no gap in the selected root: {}{}",
            no_seam_inventory_reason(language, ""),
            gap_bound_start_pointer(language)
        );
    }
    if let Some(hint) = static_unknown_repair_hint(item) {
        return format!("repair item `{item}` cannot start a repair: {hint}");
    }
    let list = match root {
        Some(root) => format!(
            "`ripr pilot --root {}` to list current repair IDs",
            shell_arg(&bound_root(&root.to_string_lossy()))
        ),
        None => "`ripr pilot` to list current repair IDs".to_string(),
    };
    if item.starts_with("probe:") || item.starts_with("repo-probe:") {
        return format!(
            "repair item `{item}` names no gap in the selected root; the `ripr check` finding ID is stale or maps to no current gap; run {list}"
        );
    }
    format!("repair item `{item}` names no gap in the selected root; run {list}")
}

/// One candidate in an ambiguous-item listing: the seam ID (what the retry
/// takes) followed by what distinguishes it, so several seams on one line can
/// be told apart without opening `ripr pilot` (#11466).
fn describe_ambiguous_seam(entry: &crate::analysis::ClassifiedSeam) -> String {
    const MAX_EXPRESSION: usize = 48;
    let expression = entry
        .seam
        .expression()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let expression = if expression.chars().count() > MAX_EXPRESSION {
        let cut: String = expression.chars().take(MAX_EXPRESSION).collect();
        format!("{cut}...")
    } else {
        expression
    };
    format!(
        "{} ({} `{expression}` in {}, line {})",
        entry.seam.id().as_str(),
        entry.seam.kind().as_str(),
        crate::output::path::prose_path_text(entry.seam.owner()),
        entry.seam.display_line()
    )
}

fn ambiguous_gap_item(root: &Path, item: &str, matches: &[&str]) -> String {
    const MAX_LISTED: usize = 8;
    let item = crate::output::path::prose_path_text(item);
    let mut listed: Vec<&str> = matches.iter().take(MAX_LISTED).copied().collect();
    listed.sort_unstable();
    let mut message = format!(
        "repair item `{item}` names {} gaps; select one explicitly: {}",
        matches.len(),
        listed.join(", ")
    );
    if matches.len() > MAX_LISTED {
        message.push_str(&format!(" (and {} more)", matches.len() - MAX_LISTED));
    }
    message.push_str(&format!(
        ". Retry: `ripr repair <seam-id> --root {}`",
        shell_arg(&bound_root(&root.to_string_lossy()))
    ));
    message
}

/// Message when the façade's follow-on card render fails after the
/// before phase already published `attempt_id`: the start succeeded, so
/// the message names the attempt and its recovery instead of implying no
/// attempt exists. The card's own reason is preserved verbatim after the
/// start facts; a retry must reuse this attempt, not start another.
pub(crate) fn card_after_publish_message(
    attempt_id: &str,
    seam_id: &str,
    root_display: &str,
    card_error: &str,
) -> String {
    format!(
        "repair started attempt `{attempt_id}` for gap `{seam_id}`, but the handoff card is unavailable: {card_error}. The attempt awaits its edit; inspect it with `ripr status --attempt {attempt_id} --root {root_display}`, or continue after editing with `ripr continue --attempt {attempt_id} --root {root_display}`"
    )
}

/// The typed reason behind a `ripr repair` / `ripr continue` refusal (#11597).
///
/// The exit code says only "decision" (3) or "could not complete" (2); this
/// closed vocabulary says which state produced it, so a script switches on
/// the code instead of parsing prose. One owner: the façade and the shared
/// after phase both print [`RepairRefusalCode::stderr_line`], and a JSON
/// carrier added later reads the same value. Prose is unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairRefusalCode {
    /// `repair <item>`: no current seam is named by the item.
    ItemNamesNoSeam,
    /// `repair <item>`: the item names several seams.
    ItemNamesSeveralSeams,
    /// `repair <item>`: the one seam it names is not repair-eligible.
    SeamNotRepairEligible,
    /// Bare `repair`: no seam is repair-eligible.
    NoEligibleSeam,
    /// Bare `repair`: several eligible seams; the caller selects one.
    SeveralEligibleSeams,
    /// Bare `repair`: the selector needs an explicit item.
    RepairNeedsItem,
    /// The start was refused: the focused test file has uncommitted changes.
    StartRefusedUncommittedTarget,
    /// The start was refused: tracked files outside the repair's allowed edit
    /// surface (usually production source, or another test file) have
    /// uncommitted changes, so a new test could not be told apart (#15265).
    StartRefusedDirtyPremise,
    /// Cargo's build directory is not Git-ignored, so a Rust repair cannot
    /// start: the same not-started shape as the uncommitted-target hold.
    BuildOutputNotIgnored,
    /// The start was refused: no test file or module ripr can safely edit.
    NoTestRoute,
    /// `continue`: the attempt awaits the focused test edit; retry after it.
    AwaitingEdit,
    /// `continue`: the attempt spent its after-phase retry budget.
    RetryBudgetExhausted,
    /// `continue`: no current attempt exists.
    NoCurrentAttempt,
    /// `continue`: the retained before capture is ambiguous or unavailable.
    AttemptBaselineBlocked,
    /// The repair spellings ran where no workspace, package or Git repository
    /// anchors the current directory, so there is no project to answer about
    /// (#12417). An explicit `--root` skips that discovery gate.
    UnanchoredRoot,
    /// `continue`: several current attempts; select one with `--attempt`.
    AmbiguousAttempts,
    /// `continue`: the attempt ended without a receipt.
    AttemptEndedWithoutReceipt,
    /// `continue`: the attempt finished but no compliant receipt confirms it.
    AttemptCompletionUnconfirmed,
    /// `continue`: the edit cage rejected the edit; the attempt is terminal.
    EditCageViolation,
    /// `continue`: HEAD moved after the repair started; the attempt is stale.
    AttemptStale,
    /// `continue`: the cage could not compare the files; the attempt is terminal.
    AttemptIncomparable,
    /// The root is below the Git top-level, so a repair attempt cannot start there (#15488).
    SubdirectoryRoot,
}

/// What the caller can do about a refusal, so retryable and terminal states
/// are not told apart by prose (#11597).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairRefusalDisposition {
    /// The same attempt can proceed after the stated action.
    Retryable,
    /// The attempt is over; only a fresh `ripr repair` can proceed.
    Terminal,
    /// The caller must name one of several choices.
    NeedsSelection,
    /// The requested phase did not start; fix the stated cause before retrying.
    NotStarted,
}

impl RepairRefusalDisposition {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Retryable => "retryable",
            Self::Terminal => "terminal",
            Self::NeedsSelection => "needs_selection",
            Self::NotStarted => "not_started",
        }
    }
}

impl RepairRefusalCode {
    /// Every code, for the docs/help parity test.
    #[cfg(test)]
    pub(crate) const ALL: [Self; 22] = [
        Self::ItemNamesNoSeam,
        Self::ItemNamesSeveralSeams,
        Self::SeamNotRepairEligible,
        Self::NoEligibleSeam,
        Self::SeveralEligibleSeams,
        Self::RepairNeedsItem,
        Self::StartRefusedUncommittedTarget,
        Self::StartRefusedDirtyPremise,
        Self::BuildOutputNotIgnored,
        Self::NoTestRoute,
        Self::AwaitingEdit,
        Self::RetryBudgetExhausted,
        Self::NoCurrentAttempt,
        Self::AttemptBaselineBlocked,
        Self::UnanchoredRoot,
        Self::AmbiguousAttempts,
        Self::AttemptEndedWithoutReceipt,
        Self::AttemptCompletionUnconfirmed,
        Self::EditCageViolation,
        Self::AttemptStale,
        Self::AttemptIncomparable,
        Self::SubdirectoryRoot,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ItemNamesNoSeam => "item_names_no_seam",
            Self::ItemNamesSeveralSeams => "item_names_several_seams",
            Self::SeamNotRepairEligible => "seam_not_repair_eligible",
            Self::NoEligibleSeam => "no_eligible_seam",
            Self::SeveralEligibleSeams => "several_eligible_seams",
            Self::RepairNeedsItem => "repair_needs_item",
            Self::StartRefusedUncommittedTarget => "start_refused_uncommitted_target",
            Self::StartRefusedDirtyPremise => "start_refused_dirty_premise",
            Self::BuildOutputNotIgnored => "build_output_not_ignored",
            Self::NoTestRoute => "no_test_route",
            Self::AwaitingEdit => "awaiting_edit",
            Self::RetryBudgetExhausted => "retry_budget_exhausted",
            Self::NoCurrentAttempt => "no_current_attempt",
            Self::AttemptBaselineBlocked => "attempt_baseline_blocked",
            Self::UnanchoredRoot => "unanchored_root",
            Self::AmbiguousAttempts => "ambiguous_attempts",
            Self::AttemptEndedWithoutReceipt => "attempt_ended_without_receipt",
            Self::AttemptCompletionUnconfirmed => "attempt_completion_unconfirmed",
            Self::EditCageViolation => "edit_cage_violation",
            Self::AttemptStale => "attempt_stale",
            Self::AttemptIncomparable => "attempt_incomparable",
            Self::SubdirectoryRoot => "subdirectory_root",
        }
    }

    pub(crate) const fn disposition(self) -> RepairRefusalDisposition {
        match self {
            Self::AwaitingEdit => RepairRefusalDisposition::Retryable,
            Self::RetryBudgetExhausted
            | Self::AttemptEndedWithoutReceipt
            | Self::AttemptCompletionUnconfirmed
            | Self::EditCageViolation
            | Self::AttemptStale
            | Self::AttemptIncomparable => RepairRefusalDisposition::Terminal,
            Self::SeveralEligibleSeams
            | Self::ItemNamesSeveralSeams
            | Self::AmbiguousAttempts
            | Self::RepairNeedsItem => RepairRefusalDisposition::NeedsSelection,
            Self::ItemNamesNoSeam
            | Self::SeamNotRepairEligible
            | Self::NoEligibleSeam
            | Self::StartRefusedUncommittedTarget
            | Self::StartRefusedDirtyPremise
            | Self::BuildOutputNotIgnored
            | Self::NoTestRoute
            | Self::NoCurrentAttempt
            | Self::AttemptBaselineBlocked
            | Self::UnanchoredRoot
            | Self::SubdirectoryRoot => RepairRefusalDisposition::NotStarted,
        }
    }

    /// The code an attempt that the after phase finished as not
    /// receipt-ready carries, from its durable state.
    pub(crate) fn for_finished_state(state: &RepairAttemptState) -> Self {
        match state {
            RepairAttemptState::Stale => Self::AttemptStale,
            RepairAttemptState::Incomparable => Self::AttemptIncomparable,
            _ => Self::EditCageViolation,
        }
    }

    /// The one stderr line a script greps for, printed after the refusal
    /// prose: `ripr: refusal code=<code> disposition=<disposition>`.
    pub(crate) fn stderr_line(self) -> String {
        format!(
            "ripr: refusal code={} disposition={}",
            self.as_str(),
            self.disposition().as_str()
        )
    }

    /// The refusal prose with the machine line on its own later line, so the
    /// first stderr line is the plain-words reason and next step (#12193).
    pub(crate) fn message_with_stderr_line(self, message: &str) -> String {
        format!("{}\n{}", message.trim_end(), self.stderr_line())
    }

    /// The inverse of [`Self::message_with_stderr_line`]: the code and the
    /// plain-words prose of a message whose last line is this code's machine
    /// line. A message routed through a layer that carries only the rendered
    /// text (the before phase's start refusal) keeps its typed code this
    /// way (#14931). `None` when the last line is not a known code's line.
    pub(crate) fn split_stderr_line(message: &str) -> Option<(Self, &str)> {
        let (prose, line) = message.trim_end().rsplit_once('\n')?;
        let name = line
            .strip_prefix("ripr: refusal code=")?
            .split_once(" disposition=")?
            .0;
        let code = Self::from_code_name(name)?;
        (line == code.stderr_line()).then_some((code, prose.trim_end()))
    }

    fn from_code_name(name: &str) -> Option<Self> {
        Some(match name {
            "item_names_no_seam" => Self::ItemNamesNoSeam,
            "item_names_several_seams" => Self::ItemNamesSeveralSeams,
            "seam_not_repair_eligible" => Self::SeamNotRepairEligible,
            "no_eligible_seam" => Self::NoEligibleSeam,
            "several_eligible_seams" => Self::SeveralEligibleSeams,
            "repair_needs_item" => Self::RepairNeedsItem,
            "start_refused_uncommitted_target" => Self::StartRefusedUncommittedTarget,
            "start_refused_dirty_premise" => Self::StartRefusedDirtyPremise,
            "build_output_not_ignored" => Self::BuildOutputNotIgnored,
            "no_test_route" => Self::NoTestRoute,
            "awaiting_edit" => Self::AwaitingEdit,
            "retry_budget_exhausted" => Self::RetryBudgetExhausted,
            "no_current_attempt" => Self::NoCurrentAttempt,
            "attempt_baseline_blocked" => Self::AttemptBaselineBlocked,
            "unanchored_root" => Self::UnanchoredRoot,
            "ambiguous_attempts" => Self::AmbiguousAttempts,
            "attempt_ended_without_receipt" => Self::AttemptEndedWithoutReceipt,
            "attempt_completion_unconfirmed" => Self::AttemptCompletionUnconfirmed,
            "edit_cage_violation" => Self::EditCageViolation,
            "attempt_stale" => Self::AttemptStale,
            "attempt_incomparable" => Self::AttemptIncomparable,
            "subdirectory_root" => Self::SubdirectoryRoot,
            _ => return None,
        })
    }
}

/// Bound full status reconstruction after a complete eligibility inventory.
pub(crate) const CONTINUE_BASELINE_REPORT_LIMIT: usize = 8;

/// What `ripr continue` resolved to: run the after path, report an ended
/// attempt, or ask for a current attempt explicitly.
pub(crate) enum ContinueSelection {
    /// Exactly one current attempt is eligible: run the after path for it.
    /// Awaiting attempts proceed; an explicitly named prepared attempt
    /// proceeds into the shared after selection, which names its honest
    /// restart instead of running.
    Proceed { attempt_id: RepairAttemptId },
    /// The selected attempt already ended: report it, do not run.
    AlreadyComplete {
        report: Box<AgentAttemptStatusReport>,
    },
    /// The selected attempt ended without a receipt (`stale`, `failed`,
    /// or `incomparable`): report it, but refuse with a typed outcome
    /// instead of claiming completion. Scripts must not read a failed
    /// repair as finished.
    EndedUnsuccessfully {
        report: Box<AgentAttemptStatusReport>,
    },
    /// The selected attempt's manifest says `ready_to_finish`, but the
    /// status authority's fail-closed projection cannot confirm a
    /// compliant receipt (`limited`, `corrupt_or_unavailable`, or
    /// `legacy_compatibility_only`): the after phase committed, yet no
    /// retained evidence confirms the gap closed. Report the facts and
    /// refuse with a typed outcome instead of claiming completion
    /// (#7032): the manifest state alone is not a completion claim.
    EndedUnconfirmed {
        report: Box<AgentAttemptStatusReport>,
    },
    /// No eligible continuation remains. Preserve each blocked attempt's
    /// shared status/recovery instead of executing an already limited after.
    BaselineBlocked {
        reports: Vec<AgentAttemptStatusReport>,
        total: usize,
    },
    /// No current nonterminal attempt exists under the selected root.
    NoneAvailable {
        prepared: usize,
        terminal: usize,
        trust_bound: usize,
    },
    /// Several current attempts exist: select one explicitly.
    Ambiguous { candidates: Vec<ContinueCandidate> },
}

/// One current attempt offered for explicit selection (#15266): its id plus
/// what it repairs, so the list needs no separate `ripr status` call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ContinueCandidate {
    pub(crate) attempt_id: String,
    pub(crate) seam_id: String,
    /// `file:line` of the changed code, read from the attempt's retained
    /// `agent_packet` artifact; `None` when that packet is missing,
    /// unreadable or carries no location for the attempt's seam.
    pub(crate) location: Option<String>,
}

/// An eligible attempt as tallied, before its location is resolved. The
/// packet read is deferred until selection is actually ambiguous.
struct EligibleAttempt {
    attempt_id: String,
    seam_id: String,
    manifest: Box<RepairAttemptManifest>,
}

/// The `file:line` the retained packet names for `seam_id`, if any.
/// The packet is read through the store's verified, bounded artifact reader.
fn retained_packet_location(
    root: &Path,
    manifest: &RepairAttemptManifest,
    seam_id: &str,
) -> Option<String> {
    let bytes = crate::app::repair_attempt::read_attempt_artifact_by_role(
        root,
        manifest,
        "agent_packet",
        crate::app::repair_attempt::ATTEMPT_ARTIFACT_DISPLAY_READ_LIMIT,
    )?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let packet = value.get("packets")?.as_array()?.iter().find(|packet| {
        packet.get("seam_id").and_then(serde_json::Value::as_str) == Some(seam_id)
    })?;
    let file = packet
        .get("file")?
        .as_str()
        .filter(|file| !file.is_empty())?;
    let line = packet.get("line")?.as_u64()?;
    Some(format!("{file}:{line}"))
}

/// Tally of the attempts an implicit `ripr continue` sees. The newest attempt
/// is tracked so a repeated `continue` after a confirmed finish reports that
/// attempt's already-complete status instead of refusing (#11597); that route
/// is only open when the newest creation time is unique, the attempt finished,
/// and no prepared or trust-bound attempt exists anywhere in the store.
#[derive(Default)]
struct ContinueTally {
    eligible: Vec<EligibleAttempt>,
    prepared: usize,
    terminal: usize,
    trust_bound: usize,
    latest_ms: Option<u64>,
    latest_count: usize,
    latest_finished: Option<RepairAttemptId>,
}

impl ContinueTally {
    fn add(&mut self, manifest: &RepairAttemptManifest) {
        let created = manifest.created_unix_ms;
        if self.latest_ms.is_none_or(|ms| created > ms) {
            self.latest_ms = Some(created);
            self.latest_count = 1;
            self.latest_finished = matches!(manifest.state, RepairAttemptState::ReadyToFinish)
                .then(|| manifest.repair_attempt_id.clone());
        } else if self.latest_ms == Some(created) {
            self.latest_count += 1;
            self.latest_finished = None;
        }
        match manifest.state {
            RepairAttemptState::AwaitingEdit => {
                // The façade passes no edit authorization, so a trust-bound
                // attempt can never continue on this route: the after phase
                // would refuse it. Exclude it from implicit selection and name
                // the advanced route instead. The binding is an immutable
                // manifest fact, so this filter cannot go stale between
                // selection and the after phase. An explicitly named bound
                // attempt still proceeds into the shared after selection,
                // whose refusal names the missing signals.
                if find_manifest_artifact_by_role(
                    manifest,
                    crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
                )
                .is_some()
                {
                    self.trust_bound += 1;
                } else if crate::app::repair_attempt::after_refusal_budget_exhausted(manifest) {
                    // #8726: a spent retry budget refuses the after phase, so
                    // the attempt is ended, not a continue candidate.
                    self.terminal += 1;
                } else {
                    self.eligible.push(EligibleAttempt {
                        attempt_id: manifest.repair_attempt_id.as_str().to_string(),
                        seam_id: manifest.seam_id.clone(),
                        manifest: Box::new(manifest.clone()),
                    });
                }
            }
            RepairAttemptState::Prepared => self.prepared += 1,
            RepairAttemptState::ReadyToFinish
            | RepairAttemptState::Stale
            | RepairAttemptState::Incomparable
            | RepairAttemptState::Failed => self.terminal += 1,
        }
    }

    /// The attempt an implicit already-complete report may name, if any.
    fn already_complete_candidate(&self) -> Option<&RepairAttemptId> {
        match (
            &self.latest_finished,
            self.latest_count,
            self.prepared,
            self.trust_bound,
            self.eligible.is_empty(),
        ) {
            (Some(id), 1, 0, 0, true) => Some(id),
            _ => None,
        }
    }
}

/// Resolve the attempt `ripr continue` acts on. An explicit ID loads
/// directly, like the advanced route; without one, exactly one awaiting
/// attempt must be visible — several require selection and a corrupt row
/// refuses rather than letting a partial listing misselect.
pub(crate) fn select_continue_attempt(
    root: &Path,
    attempt_id: Option<&str>,
) -> Result<ContinueSelection, String> {
    if let Some(id) = attempt_id {
        let parsed = RepairAttemptId::parse(id.to_string())
            .map_err(|error| format!("continue --attempt: {error}"))?;
        let manifest = load_repair_attempt_manifest_from(root, None, &parsed)?;
        if matches!(
            manifest.state,
            RepairAttemptState::AwaitingEdit | RepairAttemptState::Prepared
        ) {
            // Ordinary continue stops before invoking after when its retained
            // before evidence is already limited, even if another refusal
            // also applies. This changes no budget/trust facts; the explicitly
            // invoked advanced after route retains its own refusal order.
            if !crate::app::repair_attempt::repair_attempt_baseline_reading(root, &manifest)
                .permits_continuation()
            {
                return Ok(ContinueSelection::BaselineBlocked {
                    reports: vec![build_agent_attempt_status(root, root, None, &parsed)?],
                    total: 1,
                });
            }
            return Ok(ContinueSelection::Proceed { attempt_id: parsed });
        }
        let report = build_agent_attempt_status(root, root, None, &parsed)?;
        // The status authority owns the completion claim: its fail-closed
        // projection (#4798) reads `finished_current`/`finished_historical`
        // only from a compliant, bound receipt. A `ready_to_finish` manifest
        // whose receipt is unissued, unbound, unreadable, or shows the gap
        // still open (`limited`), whose retained receipt is unavailable
        // (`corrupt_or_unavailable`), or that predates attempt-local
        // terminal retention (`legacy_compatibility_only`) stays
        // unconfirmed — the façade refuses instead of overriding the
        // authoritative reading. The other terminal states ended without
        // success; the CLI reports them and refuses too.
        if matches!(manifest.state, RepairAttemptState::ReadyToFinish) {
            if matches!(
                report.attempt.status_class,
                "finished_current" | "finished_historical"
            ) {
                return Ok(ContinueSelection::AlreadyComplete {
                    report: Box::new(report),
                });
            }
            return Ok(ContinueSelection::EndedUnconfirmed {
                report: Box::new(report),
            });
        }
        return Ok(ContinueSelection::EndedUnsuccessfully {
            report: Box::new(report),
        });
    }
    let mut tally = ContinueTally::default();
    let mut baseline_blocked = Vec::new();
    for entry in inventory_repair_attempts_from(root, None)? {
        match entry {
            RepairAttemptInventoryEntry::Valid(manifest) => {
                if manifest.state == RepairAttemptState::AwaitingEdit
                    && !crate::app::repair_attempt::after_refusal_budget_exhausted(&manifest)
                    && find_manifest_artifact_by_role(
                        &manifest,
                        crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
                    )
                    .is_none()
                    && !crate::app::repair_attempt::repair_attempt_baseline_reading(root, &manifest)
                        .permits_continuation()
                {
                    baseline_blocked.push(manifest.repair_attempt_id.clone());
                } else {
                    tally.add(&manifest);
                }
            }
            RepairAttemptInventoryEntry::Invalid { directory, error } => {
                return Err(format!(
                    "continue selection refused: attempt row `{directory}` is invalid: {error}; remove `{}/{directory}` to discard that attempt, then rerun `ripr continue`",
                    crate::app::repair_attempt::REPAIR_ATTEMPT_DIRECTORY
                ));
            }
        }
    }
    let already_complete_id = tally.already_complete_candidate().cloned();
    let ContinueTally {
        eligible,
        prepared,
        terminal,
        trust_bound,
        ..
    } = tally;
    if eligible.len() > 1 {
        let candidates = eligible
            .into_iter()
            .map(|attempt| ContinueCandidate {
                location: retained_packet_location(root, &attempt.manifest, &attempt.seam_id),
                attempt_id: attempt.attempt_id,
                seam_id: attempt.seam_id,
            })
            .collect();
        return Ok(ContinueSelection::Ambiguous { candidates });
    }
    match eligible.into_iter().next() {
        Some(attempt) => Ok(ContinueSelection::Proceed {
            attempt_id: RepairAttemptId::parse(attempt.attempt_id)
                .map_err(|error| format!("continue selection: {error}"))?,
        }),
        None => {
            if !baseline_blocked.is_empty() {
                let reports = baseline_blocked
                    .iter()
                    .take(CONTINUE_BASELINE_REPORT_LIMIT)
                    .map(|id| build_agent_attempt_status(root, root, None, id))
                    .collect::<Result<Vec<_>, _>>()?;
                return Ok(ContinueSelection::BaselineBlocked {
                    reports,
                    total: baseline_blocked.len(),
                });
            }
            if let Some(id) = already_complete_id {
                let report = build_agent_attempt_status(root, root, None, &id)?;
                if matches!(
                    report.attempt.status_class,
                    "finished_current" | "finished_historical"
                ) {
                    return Ok(ContinueSelection::AlreadyComplete {
                        report: Box::new(report),
                    });
                }
            }
            Ok(ContinueSelection::NoneAvailable {
                prepared,
                terminal,
                trust_bound,
            })
        }
    }
}

/// An attempt a repeated `ripr repair` resumes instead of duplicating
/// (#8742).
pub(crate) struct ReusableAttempt {
    pub(crate) attempt_id: String,
    /// The persisted after-phase command; render it with
    /// [`crate::agent::human_after_phase_follow_up`].
    pub(crate) next_command: String,
}

/// The attempt a second `ripr repair` for `seam_id` resumes: an ordinary
/// attempt (no Python trust binding) for the same seam that is still
/// awaiting its edit and was prepared at exactly the current HEAD. Its
/// before evidence is the evidence a fresh start would record, so a second
/// attempt adds nothing and would make `ripr continue` ambiguous. Any
/// other state, another seam, or a moved HEAD starts a new attempt. An
/// unreadable store or HEAD also starts a new attempt, and an unreadable
/// manifest is skipped: the attempt authority then makes its own decision.
pub(crate) fn reusable_awaiting_attempt(root: &Path, seam_id: &str) -> Option<ReusableAttempt> {
    scan_reusable_awaiting_attempt(root, seam_id)
        .ok()
        .and_then(|scan| scan.reusable)
}

/// At most this many unreadable-manifest diagnostics are named in a checked
/// refusal; the rest are counted.
const MAX_NAMED_INVALID_ATTEMPTS: usize = 4;

/// [`reusable_awaiting_attempt`] with an incomplete inspection kept: `Err`
/// means the HEAD or the attempt store could not be read, or the store holds
/// a manifest that could not be read. An unreadable manifest's seam cannot be
/// told, so it could be a live attempt for this seam; either way the fact is
/// not "no live attempt". The CLI has its own attempt authority behind the
/// lenient form; the MCP adapter has none and refuses on `Err` (#15244).
pub(crate) fn checked_reusable_awaiting_attempt(
    root: &Path,
    seam_id: &str,
) -> Result<Option<ReusableAttempt>, String> {
    let scan = scan_reusable_awaiting_attempt(root, seam_id)?;
    if scan.invalid.is_empty() {
        return Ok(scan.reusable);
    }
    let named = scan
        .invalid
        .iter()
        .take(MAX_NAMED_INVALID_ATTEMPTS)
        .map(|(directory, error)| format!("{directory}: {error}"))
        .collect::<Vec<_>>()
        .join("; ");
    let more = scan
        .invalid
        .len()
        .saturating_sub(MAX_NAMED_INVALID_ATTEMPTS);
    let more = if more == 0 {
        String::new()
    } else {
        format!("; and {more} more")
    };
    Err(format!(
        "{} repair attempt manifest(s) in the store could not be read, and an unreadable manifest's seam cannot be told: {named}{more}; repair or remove those attempt directories, then retry",
        scan.invalid.len()
    ))
}

struct ReusableAttemptScan {
    reusable: Option<ReusableAttempt>,
    /// `(directory, error)` for each manifest the inventory could not read.
    invalid: Vec<(String, String)>,
}

fn scan_reusable_awaiting_attempt(
    root: &Path,
    seam_id: &str,
) -> Result<ReusableAttemptScan, String> {
    let head = current_git_head(root)?;
    let entries = inventory_repair_attempts_from(root, None)?;
    let invalid = entries
        .iter()
        .filter_map(|entry| match entry {
            RepairAttemptInventoryEntry::Valid(_) => None,
            RepairAttemptInventoryEntry::Invalid { directory, error } => {
                Some((directory.clone(), error.clone()))
            }
        })
        .collect();
    let manifests = entries
        .iter()
        .filter_map(|entry| match entry {
            RepairAttemptInventoryEntry::Valid(manifest) => Some(manifest.as_ref()),
            RepairAttemptInventoryEntry::Invalid { .. } => None,
        })
        .filter(|manifest| {
            manifest.state == RepairAttemptState::AwaitingEdit
                && manifest.seam_id == seam_id
                && manifest.repository_head == head
                && crate::app::repair_attempt::repair_attempt_baseline_reading(root, manifest)
                    .permits_continuation()
        });
    Ok(ReusableAttemptScan {
        reusable: pick_reusable_attempt(manifests, seam_id, &head),
        invalid,
    })
}

/// Decision law after [`reusable_awaiting_attempt`] has admitted the retained
/// baseline, free of the filesystem.
/// The newest matching attempt wins when earlier duplicates already exist.
fn pick_reusable_attempt<'a>(
    manifests: impl Iterator<Item = &'a RepairAttemptManifest>,
    seam_id: &str,
    head: &str,
) -> Option<ReusableAttempt> {
    manifests
        .filter(|manifest| {
            manifest.state == RepairAttemptState::AwaitingEdit
                && manifest.seam_id == seam_id
                && manifest.repository_head == head
                // #8726: an attempt whose after-phase retry budget is spent
                // refuses its after phase, so reusing it would strand `ripr
                // repair` on a dead attempt instead of starting a fresh one.
                && !crate::app::repair_attempt::after_refusal_budget_exhausted(manifest)
                && find_manifest_artifact_by_role(
                    manifest,
                    crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
                )
                .is_none()
        })
        .max_by_key(|manifest| manifest.created_unix_ms)
        .map(|manifest| ReusableAttempt {
            attempt_id: manifest.repair_attempt_id.as_str().to_string(),
            next_command: manifest.next_command.clone(),
        })
}

/// The production file whose uncommitted changes would make `ripr repair`
/// refuse this seam: the selected edit target (an existing test target or a
/// producer-owned proposal, the same selection the repair packet's
/// recommended test file uses), when it is a non-test-surface Rust file that
/// differs from HEAD.
fn held_inline_target(
    root: &Path,
    readiness: &crate::analysis::repair_route::RepairRouteReadiness,
) -> Option<String> {
    use crate::analysis::repair_route::RepairTargetSelection;
    let file = match &readiness.target_selection {
        RepairTargetSelection::Existing(target) => target.file(),
        RepairTargetSelection::Proposed(proposal) => proposal.file.as_path(),
        RepairTargetSelection::Missing => return None,
    };
    let relative = file.strip_prefix(root).unwrap_or(file);
    let relative = relative.to_string_lossy().replace('\\', "/");
    (!Path::new(&relative).is_absolute()
        && !crate::analysis::is_test_surface(root, &relative)
        && Path::new(&relative)
            .extension()
            .is_some_and(|ext| ext == "rs")
        && crate::edit_cage::inline_target_is_uncommitted(root, &relative))
    .then_some(relative)
}

#[cfg(test)]
pub(crate) mod tests;
