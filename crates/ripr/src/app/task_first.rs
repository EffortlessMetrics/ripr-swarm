//! Task-first repair selection services (#6305).
//!
//! The `ripr repair` / `ripr continue` façade decides here; the CLI adapter
//! only parses arguments and renders the outcome. Item discovery reuses the
//! classified-seam inventory and the repair-packet eligibility flip, the
//! start/stop decision goes through the shared #6304 selector, and attempt
//! selection reuses the attempt inventory. Nothing here mints lifecycle,
//! currentness, cage, or receipt facts: the attempt authority keeps those.

use std::path::Path;

use crate::agent::artifact::current_git_head;
use crate::agent::command_specs::repair_start_command_spec;
use crate::agent::loop_commands::{bound_root, root_path_display, shell_arg};
use crate::analysis::canonical_gap::{
    canonical_gap_identity, probe_id_names_seam, producer_gap_id_names_seam,
};
use crate::analysis::repair_route::{
    RepairPacketIneligibility, humanize_evidence, repair_packet_eligibility,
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
                // hunting for what to strengthen (#9604). The parenthetical
                // matches the agent card's readiness line so both surfaces
                // read the same way.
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
    } else if let Some(test) = entry.evidence.related_tests.first() {
        format!(
            "a related test is `{}` ({}:{}), but ripr cannot show that it runs this code",
            test.test_name,
            crate::analysis::stable_path_text(&test.file),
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

/// The route-not-ready refusal wording: the plain-language missing evidence
/// plus any concrete manual route (predicate or return-value stub).
fn route_not_ready_reason(
    entry: &crate::analysis::ClassifiedSeam,
    label: &str,
    missing_evidence: &[String],
    root: RefusalRoot<'_>,
) -> String {
    let missing = missing_evidence
        .iter()
        .map(|evidence| humanize_evidence(evidence))
        .collect::<Vec<_>>()
        .join("; ");
    let mut label = if missing.is_empty() {
        label.to_string()
    } else {
        format!("{label} (missing evidence: {missing})")
    };
    // A file with no test module blocks the producer's own new-test proposal,
    // but `ripr agent stub` adds one, so the target facts do not keep the
    // manual routes below from applying: only the discriminator fact does.
    let routable = stub_routable_missing_evidence(entry, missing_evidence);
    let adds_module = routable.is_some();
    let missing_evidence = routable.as_deref().unwrap_or(missing_evidence);
    // The skeleton's call to the owner is the missing test input when no test
    // calls the owner at all, so that gap does not keep the stub route back.
    let without_owner_gap = owner_call_gap_covered_by_stub(entry, missing_evidence);
    // Nothing else missing once the module blocker or the owner-call gap is
    // routed means only the test home or the call is absent, and the stub
    // supplies it (#11466, #11895).
    let stub_supplies_rest = adds_module || without_owner_gap.is_some();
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
        if let Some(why) = stub_refusal_reason(entry, root) {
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
        if let Some(why) = stub_refusal_reason(entry, root) {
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
        let test = entry
            .evidence
            .related_tests
            .iter()
            .find(|test| test.relation_reason == RelationReason::DirectOwnerCall)?;
        let file = root
            .source
            .and_then(|root| test.file.strip_prefix(root).ok())
            .unwrap_or(&test.file);
        return Some(format!(
            "`{}` ({}:{}) calls this code, but ripr cannot show that its input reaches the changed branch. Check by hand that it does and asserts on the result there, and add a test input only if the existing one does not",
            test.test_name,
            crate::analysis::stable_path_text(file),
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
    let related = &entry.evidence.related_tests;
    let test = related
        .iter()
        .find(|test| test.relation_reason == RelationReason::DirectOwnerCall)
        .or_else(|| related.first())?;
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
        crate::analysis::stable_path_text(file),
        test.line
    ))
}

/// Why `ripr agent stub` would refuse this seam, read through the stub's own
/// owner, or `None` when it would write one or the source cannot be read
/// (the existing route text then stands).
fn stub_refusal_reason(
    entry: &crate::analysis::ClassifiedSeam,
    root: RefusalRoot<'_>,
) -> Option<&'static str> {
    let root = root.source?;
    let source = std::fs::read_to_string(root.join(entry.seam.file())).ok()?;
    crate::analysis::test_stub::rust_test_stub_for_classified_seam(root, entry, &source)
        .err()
        .map(|refusal| refusal.reason())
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
    let related = &entry.evidence.related_tests;
    // Same pick as `RepairStartRefusal::related_test` (no direct owner call
    // exists here, so that is the first related test), so one refusal never
    // names two different tests.
    let test = related.first()?;
    let file = root
        .source
        .and_then(|root| test.file.strip_prefix(root).ok())
        .unwrap_or(&test.file);
    Some(format!(
        "ripr observed no direct test call of this code; the closest related test is `{}` ({}:{}). If it runs the changed code through a public call, add the assertion there, otherwise write a new test",
        test.test_name,
        crate::analysis::stable_path_text(file),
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
    if admission.blocker != Some(NewTestProposalBlocker::NoTestModule) {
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

/// `check`'s boundary-observed weak-oracle wording (the one domain constant)
/// followed by the existing related test, when the seam is in that case
/// (#10683). Shared by the repair refusal and `agent stub`.
pub(crate) fn weak_oracle_guidance(entry: &crate::analysis::ClassifiedSeam) -> Option<String> {
    let test = crate::analysis::repair_route::boundary_observed_weak_oracle_test(entry)?;
    Some(format!(
        "{} Related test: {}:{} {}",
        crate::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP,
        crate::analysis::stable_path_text(&test.file),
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

/// Spots outside the changed lines, by state, for the compact summary row a
/// capped refusal shows after the changed spots (#15615).
#[derive(Clone, Copy, Default)]
struct OutsideCounts {
    repairable: usize,
    blocked: usize,
    noticed: usize,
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
        Some(format!(
            "outside your changed lines, {list}; they are not listed, since that says nothing about your change{hint}"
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

/// Largest repository a repair start widens the built-in seam cap to cover.
/// Past it the refusal stands, so the cap still bounds pathological monorepos.
const REPAIR_SEAM_CEILING: usize = 2 * crate::analysis::DEFAULT_REPO_EXPOSURE_SEAM_LIMIT;

/// Discover the bounded repair inventory and choose its final prefix before
/// classifying seams. CLI, agent status and MCP share this completeness gate.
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
    let report = repair_inventory_report(root, config, false)?;
    Ok((report.classified, report.limit_info))
}

fn repair_inventory_report(
    root: &Path,
    config: &crate::config::RiprConfig,
    capture_sources: bool,
) -> Result<crate::analysis::ClassifiedSeamsReport, String> {
    let report = crate::analysis::inventory_repair_seams_report(
        root,
        config,
        REPAIR_SEAM_CEILING,
        capture_sources,
    )?;
    report.require_complete_evidence("seam inventory")?;
    Ok(report)
}

const REPAIR_SOURCE_CHANGED: &str =
    "The repair source may have changed during analysis. Retry the same repair command.";

/// Remember the loader and bytes that actually scoped the repair. Replay
/// just that Git read, never the classification that selected HEAD~1.
struct RepairDiffInput {
    working_tree: bool,
    base: Option<String>,
    digest: String,
}

impl RepairDiffInput {
    /// Check what the nested analysis actually consumed, even when the
    /// working tree returned to its original state before final validation.
    fn verify_reading(
        &self,
        reading: &super::gap_bound_repair::RepairCheck,
        inventory: &crate::analysis::consumed_source::ConsumedRustSources,
    ) -> Result<(), String> {
        let observed = reading
            .output
            .analysis_outcome
            .as_ref()
            .and_then(|outcome| outcome.identity.input_identity.as_deref())
            .ok_or_else(|| {
                "Repair cannot verify the nested check because it recorded no diff identity."
                    .to_owned()
            })?;
        if observed != self.digest {
            return Err(REPAIR_SOURCE_CHANGED.to_owned());
        }
        crate::analysis::consumed_source::ConsumedRustSources::establish_agreement(
            &reading.sources,
            inventory,
        )
        .map(|_| ())
        .map_err(|reason| match reason {
            crate::analysis::consumed_source::CustodyRefusal::Moved(_) => {
                format!("{}. Retry the same repair command.", reason.describe())
            }
            _ => format!(
                "Repair cannot verify the nested check because {}.",
                reason.describe()
            ),
        })
    }

    fn verify(&self, root: &Path) -> Result<(), String> {
        let timeout = Some(super::default_cli_git_timeout());
        let dirty = crate::analysis::probe_uncommitted_changes(root, timeout)?;
        if dirty != self.working_tree {
            return Err(REPAIR_SOURCE_CHANGED.to_owned());
        }
        let text = if dirty {
            crate::analysis::load_worktree_diff(root, self.base.as_deref(), timeout)?
        } else {
            crate::analysis::load_diff_with_effective_base_core(
                root,
                self.base.as_deref(),
                None,
                timeout,
            )
            .map_err(|error| error.to_string())?
            .text
        };
        if crate::domain::guarded_edit::sha256_digest(&text) != self.digest {
            return Err(REPAIR_SOURCE_CHANGED.to_owned());
        }
        Ok(())
    }
}

/// Reconcile against the bytes admitted by inventory, including on a cached
/// check or an unavailable check. This does not classify the corpus again.
fn verify_repair_inventory_source(
    root: &Path,
    config: &crate::config::RiprConfig,
    consumed: &str,
) -> Result<(), String> {
    let current = crate::analysis::current_rust_files_content_hash(root, config)?;
    if current != consumed {
        return Err(REPAIR_SOURCE_CHANGED.to_owned());
    }
    Ok(())
}

/// The total a repair resolver can cover, or `None` when the cut stands: only
/// a built-in default cut of a repository within [`REPAIR_SEAM_CEILING`]
/// widens, to its exact total. An explicit limit is the operator's choice.
pub(crate) fn repair_widened_cap(info: &crate::analysis::SeamLimitInfo) -> Option<usize> {
    (info.is_truncated()
        && info.source == crate::analysis::SeamLimitSource::Default
        && info.total <= REPAIR_SEAM_CEILING)
        .then_some(info.total)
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
    let config = load_for_root(root)?;
    let report = repair_inventory_report(root, &config, true)?;
    let (classified, limit_info) = (report.classified, report.limit_info);
    if let Some(info) = &limit_info
        && info.is_truncated()
    {
        return Err(format!(
            "repair start refused: the seam inventory is truncated ({} of {} seams); next step: {WIDEN_SEAM_BUDGET}",
            info.analyzed, info.total
        ));
    }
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
    let loaded = live_check_diff(root, base, None);
    let (diff, selected_input, mut prior_check) = loaded.map_or((None, None, None), |change| {
        (Some(change.files), Some(change.input), change.check)
    });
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
    let zero_seam_check = if classified.is_empty() {
        prior_check.take()
    } else {
        None
    };
    let check_run = std::cell::OnceCell::new();
    let mut read_check = || {
        check_run
            .get_or_init(|| {
                super::diff_source::check_for_loaded_change_with_sources(
                    root,
                    base,
                    &config,
                    prior_check.take(),
                )
                .ok()
            })
            .as_ref()
            .map(|reading| &reading.output)
    };
    let refusals = notice_what_check_notices(
        refusals,
        &classified,
        |entry| matches!(scope, Some(ChangeScope::TouchesSeams(_))) && !off_change(entry),
        |entry| {
            let dirs = manifest_dirs
                .get_or_init(|| crate::analysis::seam_cache::workspace_manifest_dir_prefixes(root));
            call_may_cross_a_crate(root, entry, dirs)
        },
        || read_check().map(|output| output.findings.clone()),
    );
    // #15278: the reverse of the screen above. The seam inventory reads a
    // whole seam as already gripped from tests anywhere in the repository, but
    // `ripr check` judges the changed line; when it reads that line as anything
    // but exposed, "the existing tests already check it" contradicts it.
    let refusals = reopen_gripped_that_check_reads_open(
        refusals,
        &classified,
        |entry| matches!(scope, Some(ChangeScope::TouchesSeams(_))) && !off_change(entry),
        || read_check().map(|output| output.findings.clone()),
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
    let mut change = if all_changed_checked {
        NoEligibleChange::AlreadyChecked
    } else if matches!(scope, Some(ChangeScope::TouchesNoSeam(_))) {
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
        };
        if eligible_off_change > 0 {
            let (noun, verb) = if eligible_off_change == 1 {
                ("spot", "is")
            } else {
                ("spots", "are")
            };
            let lead = match &scope {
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
        if eligible_off_change == 0
            && let Some(ChangeScope::TouchesNoSeam(lines)) = &scope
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
    let subject = if classified.is_empty() {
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
        && let Some(output) = read_check()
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
                        } else if super::gap_bound_repair::finding_is_static_limited(finding) {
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
        total_seams: classified.len(),
        ineligible_reasons: &reasons,
        ineligible_reasons_total: reasons_total,
        head: head.as_deref(),
        candidate_notes: &candidate_notes,
        start_spec: spec.as_ref(),
        change,
    })?;
    // #13701: a menu or a single start chosen with no readable change is not
    // narrowed to it either, so it carries the same note the refusal leads
    // with. The refusal already has it among its reasons.
    let subject = match &decision {
        RepairStartDecision::Start { .. } => Some(unscoped_subject::STARTED_SPOT),
        RepairStartDecision::Action(..) => Some(unscoped_subject::OFFERED_CHOICES),
        RepairStartDecision::NoEligible { .. } => None,
    };
    let unscoped_note = subject
        .filter(|_| !narrowed)
        .and_then(|subject| unscoped_diff_note(diff.as_deref(), base, subject));
    if let Some(input) = selected_input {
        input.verify(root)?;
        if let Some(Some(reading)) = check_run.get() {
            input.verify_reading(reading, &report.consumed_sources)?;
        }
    }
    verify_repair_inventory_source(root, &config, &report.files_content_hash)?;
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
    /// The unscoped note (#11246) when the start or the menu was chosen with
    /// no readable change, so it is not narrowed to the change; `None` when
    /// the diff was read (the selection is then scoped by it) and always for
    /// a no-eligible outcome, whose reasons already lead with the note.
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
mod reason_group_tests {
    use super::{reason_hint, reason_state};

    /// #12959: the state is the part before the by-hand hint, so seams in
    /// one state group even when their hints differ; a reason without the
    /// hint delimiter is its own state, unchanged.
    #[test]
    fn same_state_with_different_hints_shares_a_state() {
        let stub = "repair route not ready (missing evidence: x): write the test by hand, or run `ripr agent stub --at a:1 --kind field_construction`";
        let why = "repair route not ready (missing evidence: x): write the test by hand; ripr cannot write a fill-in skeleton here because y";
        assert_eq!(reason_state(stub), reason_state(why));
        assert_eq!(
            reason_state(stub),
            "repair route not ready (missing evidence: x)"
        );
        assert_ne!(reason_hint(stub), reason_hint(why));
        let other = "repair route not ready (missing evidence: z): write the test by hand";
        assert_ne!(reason_state(stub), reason_state(other));
        let bare = "no delimiter here";
        assert_eq!(reason_state(bare), bare);
        assert_eq!(reason_hint(bare), None);
    }
}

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
    recommended_seam(
        check_repair_route(root, config, output, &mut None),
        candidates,
    )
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
        format!(
            "`ripr check` reads this changed code as {} (tests reach it but do not clearly notice it), and the existing tests that grip the spot elsewhere do not close that: write or strengthen the test by hand",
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

fn normalized_relative_path(path: &Path) -> String {
    let text = crate::analysis::stable_path_text(path);
    text.strip_prefix("./").unwrap_or(&text).to_string()
}

/// `the code at src/lib.rs:6 `acc``: where a refused seam is and its own code, so a
/// whole-seam reason is never read as the verdict on another line.
fn seam_label(entry: &crate::analysis::ClassifiedSeam) -> String {
    let file = crate::analysis::stable_path_text(entry.seam.file());
    format!(
        "the code at {file}:{} `{}`",
        entry.seam.display_line(),
        collapsed_code(entry.seam.expression())
    )
}

/// The two-sentence refusal for a seam whose repair has no test file ripr can
/// edit (#10978): where the change is, why ripr cannot pick a place for the
/// test, and what to do next, with the stub command pre-filled. `source` is
/// the seam's file text, read only to name its inline test modules.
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
    let file = crate::analysis::stable_path_text(entry.seam.file());
    let line = entry.seam.display_line();
    let family = crate::analysis::probe_family_for_seam_kind(entry.seam.kind());
    let selector = super::test_stub::stub_selector_args(Some(root), &entry.seam, family);
    let stub = format!("ripr agent stub --root {root_arg} {selector}");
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
    let (why, place) = match inline.as_slice() {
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
                "one of those modules or in a file in `tests/`".to_string(),
            )
        }
        _ => (
            "it found no test file it can safely edit".to_string(),
            "a file in `tests/`".to_string(),
        ),
    };
    format!(
        "ripr did not start a repair for the change at `{file}:{line}`: {why}. Write the test by hand in {place}, or run `{stub}` to preview a starter test; no repair attempt was started."
    )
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
    let file = crate::analysis::stable_path_text(entry.seam.file());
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
    let report = repair_inventory_report(root, &config, true)?;
    let (classified, limit_info) = (report.classified, report.limit_info);
    if let Some(info) = &limit_info
        && info.is_truncated()
    {
        return Err(format!(
            "repair item refused: the seam inventory is truncated ({} of {} seams); next step: {WIDEN_SEAM_BUDGET}",
            info.analyzed, info.total
        ));
    }
    let outcome = resolve_repair_subject_in(
        &classified,
        AgentBriefPolicy::from_config(&config),
        item,
        RefusalRoot::named(root),
    );
    // #15278: the inventory reads the whole seam as already gripped, but the
    // item may sit on changed lines `ripr check` reads as a gap or a limit
    // (the item is often check's own finding id). "Existing tests already
    // check it" then contradicts check, so the refusal carries check's
    // reading, the same as a bare `ripr repair` does.
    let outcome = if let RepairSubjectOutcome::Ineligible {
        seam_id,
        kind: RefusalKind::AlreadyGripped,
        ..
    } = &outcome
        && let Some(entry) = classified
            .iter()
            .find(|entry| entry.seam.id().as_str() == seam_id)
        && let Some((kind, reason)) = check_reading_of_gripped_seam(
            root,
            None,
            &config,
            entry,
            &classified,
            &report.consumed_sources,
        )?
        .refusal()
    {
        RepairSubjectOutcome::Ineligible {
            seam_id: seam_id.clone(),
            reason,
            kind,
        }
    } else {
        outcome
    };
    verify_repair_inventory_source(root, &config, &report.files_content_hash)?;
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

/// Ask the default `ripr check` about one already-gripped seam. The check
/// runs only when the diff a bare `ripr check` would read touches the seam.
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
    inventory: &crate::analysis::consumed_source::ConsumedRustSources,
) -> Result<CheckReadingOfGrippedSeam, String> {
    let Some(change) = live_check_diff(root, base, None) else {
        return Ok(CheckReadingOfGrippedSeam::Stands);
    };
    let reading = if seam_touches_change(entry, &change.files) {
        let checked = super::diff_source::check_for_loaded_change_with_sources(
            root,
            base,
            config,
            change.check,
        );
        change.input.verify(root)?;
        match checked {
            Ok(checked) => {
                change.input.verify_reading(&checked, inventory)?;
                check_reading_from_findings(&checked.output.findings, entry, classified)
            }
            Err(_) => CheckReadingOfGrippedSeam::Unavailable,
        }
    } else {
        change.input.verify(root)?;
        CheckReadingOfGrippedSeam::Stands
    };
    Ok(reading)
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

/// [`check_reading_of_gripped_seam`] against changed `files` the caller has
/// already read.
pub(crate) fn check_reading_of_gripped_seam_on_change(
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
    if entry.evidence.reach.state != crate::domain::StageState::No
        || repair_packet_eligibility(entry)
            .readiness
            .canonical_gap_id
            .is_none()
    {
        return None;
    }
    // Check scopes the evidence to the live change. Its producer can place
    // the finding at an unchanged consumer, so bind the exact occurrence
    // from that one run instead of filtering on the literal diff span.
    let check = super::gap_bound_repair::default_check_output(root, base, config).ok()?;
    super::repair_card_handoff::bound_no_path_start_refusal(&check.findings, entry, classified)
        .map(check_limited_reason)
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

/// Why one named seam may not start a repair attempt right now (#8766), as
/// computed by the shared admission gate ([`repair_refusal`]).
pub(crate) struct RepairStartRefusal {
    /// The gate's own label, for example "repair route not ready".
    pub(crate) reason: String,
    /// The related test the remaining by-hand work targets, rendered as
    /// `name` (file:line), when the seam's evidence names one.
    pub(crate) related_test: Option<String>,
    /// What kind of refusal this is; `Unverified` when the gate could not
    /// decide and the start is withheld because it could not be verified.
    pub(crate) kind: RefusalKind,
}

impl RepairStartRefusal {
    fn unverified(reason: String) -> Self {
        Self {
            reason,
            related_test: None,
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
                    crate::analysis::stable_path_text(entry.seam.file()),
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
    let related = entry
        .evidence
        .related_tests
        .iter()
        .find(|test| test.relation_reason == crate::domain::RelationReason::DirectOwnerCall)
        .or_else(|| entry.evidence.related_tests.first());
    let related_test = related.map(|test| {
        let file = test.file.strip_prefix(root).unwrap_or(&test.file);
        format!(
            "`{}` ({}:{})",
            test.test_name,
            file.to_string_lossy().replace('\\', "/"),
            test.line
        )
    });
    Some(RepairStartRefusal {
        reason,
        related_test,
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
            let work = match &refusal.related_test {
                Some(test) => {
                    format!("strengthening the oracle of the related test {test} by hand")
                }
                None => "adding or strengthening a test for that gap by hand".to_string(),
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
fn gap_bound_route(
    output: &super::CheckOutput,
    check_config: &crate::config::RiprConfig,
    finding: &crate::domain::Finding,
) -> Result<Option<crate::app::GapRepairRoute>, super::navigation::RepairRouteRefusal> {
    use super::navigation::RepairRouteRefusal::{AnalysisIncomplete, GapRouteUnavailable};
    let Some((base, record)) = gap_bound_record(output, check_config, finding) else {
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
            GapRouteUnavailable {
                reason: "could not validate the prerequisites for the repair start",
            }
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
    let record = match non_rust_language(&finding.probe.location.file)? {
        "TypeScript" => super::gap_bound_repair::startable_typescript_gap_record(finding)?,
        "Python" => {
            super::gap_bound_repair::startable_python_gap_record(output, check_config, finding)?
        }
        _ => return None,
    };
    Some((base, record))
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
/// Only that file's seams are classified, with test-grip evidence from
/// the finding's own related-test files
/// ([`classify_seams_in_file_with_shared_index`](crate::analysis::classify_seams_in_file_with_shared_index)).
/// A fresh workspace inventory — full or diff-scoped — is never built
/// here: on a large workspace either one builds a workspace-wide index
/// and evidence context, and the full inventory additionally classified
/// every seam in the repo, spinning human `ripr check` indefinitely
/// (#8320). Scoping to the finding's file is sound for the binding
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
    let route = repair_route_lookup(root, check_config, output, seam_index);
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

fn repair_route_lookup(
    root: &Path,
    check_config: &crate::config::RiprConfig,
    output: &super::CheckOutput,
    seam_index: &mut Option<crate::analysis::FileSeamIndex>,
) -> crate::app::CheckRepairRoute {
    use super::navigation::{CheckRepairRoute, RepairRouteRefusal};
    let Some(finding) = crate::output::human::selected_triage_finding(output, check_config) else {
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
        crate::edit_cage::enclosing_git_top_level_above(root).map(|top| {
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
        // causes keep the existing line until their wording is owned.
        if let Some(language) = finding.language.filter(|language| {
            matches!(
                language,
                crate::domain::LanguageId::TypeScript | crate::domain::LanguageId::JavaScript
            )
        }) && let Some(reason) =
            crate::output::typescript_packet_projection::typescript_advisory_blocker(finding)
        {
            return CheckRepairRoute::Refused(RepairRouteRefusal::PreviewPacketNotComplete {
                language: language.display_name().to_string(),
                reason,
            });
        }
        return CheckRepairRoute::Refused(RepairRouteRefusal::NoCanonicalGap);
    };
    // #9102: the seam inventory `ripr repair` binds from is built from the
    // Rust index only. A finding in another routed language therefore has no
    // seam to bind, whatever its gap, test node and verify command say; name
    // that terminal state instead of the misleading "no seam binds" refusal.
    if let Some(language) = non_rust_language(Path::new(&gap.file)) {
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
    let Ok(classified) = crate::analysis::classify_seams_in_file_with_shared_index(
        root,
        &config,
        &gap_file,
        &evidence_files,
        seam_index,
    ) else {
        return CheckRepairRoute::Refused(RepairRouteRefusal::ClassificationFailed);
    };
    match crate::analysis::repo_exposure_seam_limit() {
        Ok(Some((limit, _))) if classified.len() > limit => {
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
        return CheckRepairRoute::Refused(RepairRouteRefusal::NoBindingSeam {
            seams_in_file: classified.len(),
        });
    };
    if bound.next().is_some() {
        return CheckRepairRoute::Refused(RepairRouteRefusal::SeveralBindingSeams);
    }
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
        return CheckRepairRoute::Refused(RepairRouteRefusal::SeamRouteUnavailable {
            reason: "could not validate the prerequisites for the repair start",
        });
    };
    if let Some(reason) = seam_commit_step_refusal(output, &uncommitted_files) {
        return CheckRepairRoute::Refused(RepairRouteRefusal::SeamRouteUnavailable { reason });
    }
    if let Some(refusal) = subdirectory_refusal() {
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
/// `None` when nothing is dirty or the run analyzed the working tree.
fn seam_commit_step_refusal(
    output: &super::CheckOutput,
    uncommitted_files: &[String],
) -> Option<&'static str> {
    if uncommitted_files.is_empty() {
        return None;
    }
    let Some(revisions) = output.analyzed_revisions.as_ref() else {
        return Some("could not establish which revisions the check analyzed");
    };
    if !revisions.working_tree {
        return Some(
            "the committed-only check excluded dirty tracked files; commit or restore them before rerunning",
        );
    }
    if output.unanalyzed_working_tree {
        return Some("the working tree contains source or test changes that were not analyzed");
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
    let list = format!(
        "`ripr pilot --root {}`",
        shell_arg(&bound_root(&root.to_string_lossy()))
    );
    format!(
        "repair item `{item}` names gap `{seam_id}`, which is not ready for an automatic repair: {reason}; no repair attempt was started. Run {list} to list current repair IDs"
    )
}

/// Display name of the routed non-Rust language a file belongs to, or
/// `None` for Rust and for files no adapter routes. Reads the language
/// router, the same authority the pipeline dispatches on.
fn non_rust_language(file: &Path) -> Option<&'static str> {
    match crate::analysis::route(file)? {
        crate::domain::LanguageId::Rust => None,
        language => Some(language.display_name()),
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
mod unscoped_note_tests {
    use super::unscoped_diff_note;
    use super::unscoped_subject::REFUSAL_SPOTS as SPOTS;

    #[test]
    fn unreadable_diff_says_no_base_could_be_found() {
        let note = unscoped_diff_note(None, None, SPOTS).unwrap_or_default();
        assert!(note.contains("could not tell which lines you changed"));
        assert!(note.contains("no base to compare against could be found"));
        assert!(note.contains("--base <ref>"));
    }

    #[test]
    fn an_explicit_base_is_named_when_its_diff_cannot_be_read() {
        let unreadable = unscoped_diff_note(None, Some("no-such-ref"), SPOTS).unwrap_or_default();
        assert!(unreadable.contains("could not read a diff against `no-such-ref`"));
        assert!(!unreadable.contains("no base to compare against could be found"));
        let empty = unscoped_diff_note(Some(&[]), Some("main"), SPOTS).unwrap_or_default();
        assert!(empty.contains("nothing differs from `main`"));
    }

    #[test]
    fn empty_diff_says_nothing_differs_from_the_base() {
        let note = unscoped_diff_note(Some(&[]), None, SPOTS).unwrap_or_default();
        assert!(note.contains("could not tell which lines you changed"));
        assert!(note.contains("nothing differs from the base"));
    }

    #[test]
    fn a_readable_nonempty_diff_adds_no_note() {
        let files = crate::analysis::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n",
        );
        assert!(!files.is_empty(), "fixture must parse to a changed file");
        assert_eq!(unscoped_diff_note(Some(&files), None, SPOTS), None);
        assert_eq!(unscoped_diff_note(Some(&files), Some("main"), SPOTS), None);
    }

    /// #13701: a readable diff that changes no Rust production line says so
    /// in its own words, not as an unreadable change.
    #[test]
    fn a_diff_with_no_rust_production_line_says_it_touches_none() {
        let files = crate::analysis::parse_unified_diff(
            "diff --git a/tests/t.rs b/tests/t.rs\n--- a/tests/t.rs\n+++ b/tests/t.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n",
        );
        assert_eq!(files.len(), 2, "fixture must parse to two changed files");
        let note = unscoped_diff_note(Some(&files), None, SPOTS).unwrap_or_default();
        assert!(note.contains("touches no Rust production code"), "{note}");
        assert!(
            note.contains("the spots below are not narrowed to it"),
            "{note}"
        );
        assert!(
            !note.contains("could not tell which lines you changed"),
            "{note}"
        );
    }
}

pub(crate) struct RepairChange {
    input: RepairDiffInput,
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
    let (text, selected_base, check) = if source.is_working_tree() {
        (
            crate::analysis::load_worktree_diff(root, base, None).ok()?,
            base.map(str::to_owned),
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
        (
            loaded.text,
            if loaded.effective_base.as_deref() == Some(super::diff_source::LAST_COMMIT_BASE) {
                loaded.effective_base
            } else {
                base.map(str::to_owned)
            },
            check,
        )
    };
    Some(RepairChange {
        input: RepairDiffInput {
            working_tree: source.is_working_tree(),
            base: selected_base,
            digest: crate::domain::guarded_edit::sha256_digest(&text),
        },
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
        let language = id.display_name();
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

/// The `ripr repair` zero-seam message when the changed code is non-Rust
/// (#10682): the seam inventory behind `ripr repair` covers Rust only, so
/// "analyze the workspace" would loop through `ripr pilot` and `ripr check`.
/// Names the gap-bound start for TypeScript and Python (#10373) and the
/// manual route otherwise. A deletion-only change gets no `check` finding,
/// so it is not promised one.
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
        if crate::domain::rust_markers_at(root) {
            names.push("rust");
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
            }
        }
        let toml = crate::domain::format_languages_enabled_toml(&names);
        let languages = off
            .iter()
            .map(|entry| entry.language)
            .collect::<Vec<_>>()
            .join(" and ");
        return format!(
            "the changed code under {root_display} is {languages}, and ripr did not analyze it: the adapter is not enabled here, so there is no gap to repair, and finding nothing is not a clean result. To analyze it, add this to ripr.toml and rerun `ripr check --root {root_display}`:\n\n[languages]\n{toml}"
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
    let gap_bound = gap_bound.join(" and ");
    format!(
        "{head}\n{gap_bound} preview gaps start with the `ripr agent repair --gap-id ...` command that {check} prints when one is ready.\nOtherwise, add the test by hand: {check} names the test and its verify command."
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
/// and JSON surfaces keep `no_seam_inventory_reason` (#11619).
pub(crate) fn no_seam_inventory_reason_plain(language: &str, file: &str) -> String {
    render_no_seam_inventory_reason(language, file, true)
}

fn render_no_seam_inventory_reason(language: &str, file: &str, plain: bool) -> String {
    let subject = if file.is_empty() {
        format!("this {language} gap")
    } else {
        format!("this {language} finding in `{file}`")
    };
    let verified_route = if language == "TypeScript" {
        // The check-findings artifact kind makes the manual TypeScript route
        // verifiable by gap id (#9103, RIPR-SPEC-0310).
        "; to verify the repair by gap id, save `ripr check --base <base> --format check-findings-json` before and after the edit, then run `ripr agent verify --before <before> --after <after> --gap-id <canonical gap printed by check> --json`, which reports the gap closed only when it reads exposed in the after snapshot"
    } else {
        ""
    };
    let (inventory, start_noun, missing) = if plain {
        ("spot list", "spot", "check")
    } else {
        ("seam inventory", "seam", "discriminator")
    };
    format!(
        "the {inventory} behind `ripr repair` and `ripr agent repair --phase before` covers Rust files only, so {subject} has no {start_noun} to start a repair from; this is a terminal state of the delegated loop, not a stale id. The gap, test node and verify command that `ripr check` prints are the manual route: add the missing {missing} to that test by hand and run the printed verify command{verified_route}"
    )
}

/// The pointer a seam-addressed refusal of a TypeScript or Python item adds
/// (#10373): such a finding can still start the delegated loop by gap, so
/// "terminal" must not read as "no repair start exists anywhere". Empty for
/// the other non-Rust languages.
pub(crate) fn gap_bound_start_pointer(language: &str) -> &'static str {
    if matches!(language, "TypeScript" | "Python") {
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
        // The TypeScript adapter also analyzes JavaScript; name the files'
        // own language so a JavaScript-only scope is not called TypeScript.
        let javascript = id == LanguageId::TypeScript
            && file
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "js" | "mjs" | "cjs" | "jsx"
                    )
                });
        let name = if javascript {
            "JavaScript"
        } else {
            id.display_name()
        };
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

/// The refusal sentence for a repair item that names no seam. `ripr repair`
/// words it with its selected root; the MCP adapter, whose verdicts are
/// already relative to its workspace root, passes `None` and so shares the
/// cause text without an emitted root (#10718).
pub(crate) fn unknown_repair_item_reason(root: Option<&Path>, item: &str) -> String {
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
        "{} ({} `{expression}` in {})",
        entry.seam.id().as_str(),
        entry.seam.kind().as_str(),
        entry.seam.owner()
    )
}

fn ambiguous_gap_item(root: &Path, item: &str, matches: &[&str]) -> String {
    const MAX_LISTED: usize = 8;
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
    Ambiguous { candidates: Vec<String> },
}

/// Tally of the attempts an implicit `ripr continue` sees. The newest attempt
/// is tracked so a repeated `continue` after a confirmed finish reports that
/// attempt's already-complete status instead of refusing (#11597); that route
/// is only open when the newest creation time is unique, the attempt finished,
/// and no prepared or trust-bound attempt exists anywhere in the store.
#[derive(Default)]
struct ContinueTally {
    eligible: Vec<String>,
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
                    self.eligible
                        .push(manifest.repair_attempt_id.as_str().to_string());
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
                    "continue selection refused: attempt row `{directory}` is invalid: {error}"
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
        return Ok(ContinueSelection::Ambiguous {
            candidates: eligible,
        });
    }
    match eligible.into_iter().next() {
        Some(id) => Ok(ContinueSelection::Proceed {
            attempt_id: RepairAttemptId::parse(id)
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
pub(crate) mod tests {
    /// A changed finding bound by location to one strongly gripped seam at
    /// line 88 (#15926 gripped-seam reading).
    fn gripped_reading_fixture() -> crate::analysis::ClassifiedSeam {
        let mut entry = crate::app::repair_card_handoff::tests::spanned_twin_boundary_entry(
            10,
            88,
            crate::analysis::seams::SeamSpan {
                start_line: 88,
                end_line: 88,
                start_column: 1,
                end_column: 10,
            },
        );
        entry.class = crate::analysis::seams::SeamGripClass::StronglyGripped;
        entry
    }

    fn located_finding(id: &str, reached: bool) -> crate::domain::Finding {
        let mut finding = crate::app::repair_card_handoff::tests::producer_gap_finding(
            id,
            "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate",
            "src/pricing.rs",
            "pricing::discounted_total",
            "predicate",
        );
        finding.probe.location.line = 88;
        if !reached {
            finding.class = crate::domain::ExposureClass::NoStaticPath;
            finding.ripr.reach.state = crate::domain::StageState::No;
            finding.ripr.reach.summary = format!(
                "No static test path found for the changed owner {}",
                crate::domain::UNREFERENCED_IN_WORKSPACE
            );
            finding.related_tests.clear();
        }
        finding
    }

    fn open_reading(
        findings: &[crate::domain::Finding],
    ) -> Result<(crate::domain::ExposureClass, String), String> {
        let entry = gripped_reading_fixture();
        match super::check_reading_from_findings(findings, &entry, std::slice::from_ref(&entry)) {
            super::CheckReadingOfGrippedSeam::Open { class, reason } => Ok((class, reason)),
            _ => Err("the bound finding must open the gripped seam".to_string()),
        }
    }

    /// #15926: an unreferenced no-path finding is start-eligible, but the
    /// gripped-seam reading still says no test reaches it, and does not say
    /// check offers no start.
    #[test]
    fn a_gripped_seam_read_as_unreferenced_says_no_test_reaches_it() -> Result<(), String> {
        let finding = located_finding("finding:unref", false);
        if !finding.is_unreferenced_no_static_path() {
            return Err("fixture: the finding must read as unreferenced".to_string());
        }
        let (class, reason) = open_reading(std::slice::from_ref(&finding))?;
        if class != crate::domain::ExposureClass::NoStaticPath {
            return Err(format!(
                "the reading must keep the no-path class: {class:?}"
            ));
        }
        if !reason.contains("finds no test that reaches this changed code")
            || reason.contains("tests reach it")
            || reason.contains("offers no repair start")
        {
            return Err(format!(
                "wrong reason for an unreferenced finding: {reason}"
            ));
        }
        Ok(())
    }

    /// #15926: with a reached gap and an unreferenced no-path finding on the
    /// same seam, the reached gap leads in either report order.
    #[test]
    fn a_reached_gap_leads_an_unreferenced_reading_in_either_order() -> Result<(), String> {
        let reached = located_finding("finding:reached", true);
        let unreferenced = located_finding("finding:unref", false);
        for findings in [
            vec![reached.clone(), unreferenced.clone()],
            vec![unreferenced.clone(), reached.clone()],
        ] {
            let (class, reason) = open_reading(&findings)?;
            if class != reached.class
                || !reason.contains("tests reach it but do not clearly notice it")
            {
                return Err(format!("the reached gap must lead: {class:?}: {reason}"));
            }
        }
        Ok(())
    }

    #[test]
    fn build_output_refusal_is_decided_by_variant_not_wording() {
        use crate::edit_cage::BuildOutputPreconditionError::{Inspection, NotIgnored};
        // Wording that matches none of the production text still takes the
        // typed hold, because the variant decides.
        let (code, message) = build_output_precondition_refusal(
            "`ripr repair seam-1`",
            NotIgnored("completely reworded detail".to_string()),
        );
        assert_eq!(code, Some(RepairRefusalCode::BuildOutputNotIgnored));
        assert!(message.contains("completely reworded detail Nothing was started."));
        assert!(message.contains("\nnext: add Cargo's build directory to .gitignore"));
        // The reverse: production wording carried by an inspection failure
        // never becomes the typed hold.
        let (code, _) = build_output_precondition_refusal(
            "`ripr repair seam-1`",
            Inspection(
                "requires Cargo's build directory to be Git-ignored before the test edit"
                    .to_string(),
            ),
        );
        assert_eq!(code, None);
    }

    /// #14931: the before phase's start refusal reaches the façade as
    /// rendered text; its typed code is recovered only from an exact line.
    #[test]
    fn split_stderr_line_inverts_message_with_stderr_line_for_every_code() {
        for code in RepairRefusalCode::ALL {
            let message = code.message_with_stderr_line("Plain words.\nnext: do it\n");
            assert_eq!(
                RepairRefusalCode::split_stderr_line(&message),
                Some((code, "Plain words.\nnext: do it")),
                "{message}"
            );
        }
        for message in [
            "no code line",
            "prose\nripr: refusal code=not_a_code disposition=terminal",
            // A known code with the wrong disposition is not its line.
            "prose\nripr: refusal code=awaiting_edit disposition=terminal",
            "ripr: refusal code=awaiting_edit disposition=retryable",
        ] {
            assert_eq!(
                RepairRefusalCode::split_stderr_line(message),
                None,
                "{message}"
            );
        }
    }

    /// #14931: the `cli_refusal` schema's closed `code` and `disposition`
    /// enums carry every repair/continue code and disposition, so the JSON
    /// document a typed refusal writes under `--json` validates.
    #[test]
    fn cli_refusal_schema_names_every_refusal_code_and_disposition() -> Result<(), String> {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../schemas/ripr/cli-refusal.schema.json"),
        )
        .map_err(|error| format!("read cli-refusal schema: {error}"))?;
        let schema: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| format!("parse schema: {error}"))?;
        let error = &schema["properties"]["error"]["properties"];
        let enum_of = |key: &str| -> Vec<String> {
            error[key]["enum"]
                .as_array()
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let codes = enum_of("code");
        let dispositions = enum_of("disposition");
        for code in RepairRefusalCode::ALL {
            if !codes.iter().any(|known| known == code.as_str()) {
                return Err(format!("schema code enum misses {}", code.as_str()));
            }
            let disposition = code.disposition().as_str();
            if !dispositions.iter().any(|known| known == disposition) {
                return Err(format!("schema disposition enum misses {disposition}"));
            }
        }
        if dispositions.len() != 4 {
            return Err(format!("unexpected dispositions {dispositions:?}"));
        }
        Ok(())
    }

    /// #11597: the refusal-code vocabulary is closed and snake_case, every
    /// code is unique, each is documented with its disposition in
    /// `docs/EXIT_CODES.md`, and the stderr line carries both.
    #[test]
    fn refusal_codes_are_unique_documented_and_render_one_line() -> Result<(), String> {
        let docs = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/EXIT_CODES.md"),
        )
        .map_err(|error| format!("read EXIT_CODES.md: {error}"))?;
        let mut seen = std::collections::BTreeSet::new();
        for code in RepairRefusalCode::ALL {
            let name = code.as_str();
            if !seen.insert(name) {
                return Err(format!("duplicate refusal code {name}"));
            }
            if !name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
            {
                return Err(format!("refusal code {name} is not snake_case"));
            }
            let row = format!(
                "| `{name}` | {} | `{}` |",
                if matches!(
                    code,
                    RepairRefusalCode::NoTestRoute
                        | RepairRefusalCode::EditCageViolation
                        | RepairRefusalCode::AttemptStale
                        | RepairRefusalCode::AttemptIncomparable
                ) {
                    "2"
                } else {
                    "3"
                },
                code.disposition().as_str()
            );
            if !docs.contains(&row) {
                return Err(format!("EXIT_CODES.md is missing the row `{row}`"));
            }
            let line = code.stderr_line();
            if line.contains('\n')
                || line
                    != format!(
                        "ripr: refusal code={name} disposition={}",
                        code.disposition().as_str()
                    )
            {
                return Err(format!("unexpected stderr line {line:?}"));
            }
        }
        // Retryable and terminal states are told apart by disposition alone.
        if RepairRefusalCode::AwaitingEdit.disposition() != RepairRefusalDisposition::Retryable
            || RepairRefusalCode::EditCageViolation.disposition()
                != RepairRefusalDisposition::Terminal
        {
            return Err(
                "awaiting_edit must be retryable and a cage violation terminal".to_string(),
            );
        }
        for (state, expected) in [
            (
                RepairAttemptState::Failed,
                RepairRefusalCode::EditCageViolation,
            ),
            (RepairAttemptState::Stale, RepairRefusalCode::AttemptStale),
            (
                RepairAttemptState::Incomparable,
                RepairRefusalCode::AttemptIncomparable,
            ),
        ] {
            if RepairRefusalCode::for_finished_state(&state) != expected {
                return Err(format!("finished state {state:?} must map to {expected:?}"));
            }
        }
        Ok(())
    }

    use super::*;

    /// A default-cap cut within the ceiling reruns at its exact total; an
    /// explicit limit, a repository past the ceiling and a complete inventory
    /// are left alone, so the truncation refusal still guards them.
    #[test]
    fn repair_widens_only_a_default_cut_within_the_ceiling() {
        use crate::analysis::{SeamLimitInfo, SeamLimitSource};
        let cut = |analyzed, total, source| SeamLimitInfo {
            analyzed,
            total,
            source,
        };
        let default_cap = crate::analysis::DEFAULT_REPO_EXPOSURE_SEAM_LIMIT;
        assert_eq!(
            repair_widened_cap(&cut(default_cap, 12_754, SeamLimitSource::Default)),
            Some(12_754)
        );
        assert_eq!(
            repair_widened_cap(&cut(
                default_cap,
                REPAIR_SEAM_CEILING,
                SeamLimitSource::Default
            )),
            Some(REPAIR_SEAM_CEILING)
        );
        assert_eq!(
            repair_widened_cap(&cut(
                default_cap,
                REPAIR_SEAM_CEILING + 1,
                SeamLimitSource::Default
            )),
            None,
            "past the ceiling the refusal stands"
        );
        assert_eq!(
            repair_widened_cap(&cut(default_cap, 12_754, SeamLimitSource::Configured)),
            None,
            "an explicit RIPR_REPO_EXPOSURE_SEAM_LIMIT is never overridden"
        );
        assert_eq!(
            repair_widened_cap(&cut(500, 500, SeamLimitSource::Default)),
            None,
            "a complete inventory needs no rerun"
        );
    }

    /// #13340: a repair start over a walk whose evidence warm failed refuses
    /// with the pass-wide `producer_failure` error instead of reading the
    /// opaque stand-ins as "no eligible seam". Every gate maps it to its
    /// existing refusal; the unarmed control stays loaded.
    #[test]
    fn repair_gates_fail_closed_on_a_failed_evidence_warm() -> Result<(), String> {
        use crate::analysis::test_grip_evidence::WarmPanicGuard;
        let make_root = |label: &str| -> Result<std::path::PathBuf, String> {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("ripr-warm-{label}-{}-{stamp}", std::process::id()));
            std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
            std::fs::write(
                root.join("Cargo.toml"),
                "[package]\nname = \"warm\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .map_err(|error| error.to_string())?;
            std::fs::write(
                root.join("src/lib.rs"),
                "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
            )
            .map_err(|error| error.to_string())?;
            Ok(root)
        };

        // Unarmed control on its own root, so its cached healthy walk cannot
        // answer the armed runs: the repair inventory and the gate load.
        let control_root = make_root("control")?;
        let _control_guard = TempRootGuard {
            root: control_root.clone(),
        };
        let control_config = load_for_root(&control_root)?;
        let (classified, _) = inventory_for_repair(&control_root, &control_config)?;
        assert!(!classified.is_empty(), "fixture must classify seams");
        assert!(matches!(
            load_gate_state(&control_root, false),
            GateState::Loaded { .. }
        ));

        let root = make_root("armed")?;
        let _guard = TempRootGuard { root: root.clone() };
        let config = load_for_root(&root)?;

        for point in [1u8, 2u8] {
            let _armed = WarmPanicGuard::arm(point);
            let Err(error) = inventory_for_repair(&root, &config) else {
                return Err(format!("point {point}: inventory_for_repair must refuse"));
            };
            assert!(error.contains("producer_failure"), "{error}");
            assert!(error.contains("pass-wide"), "{error}");

            let Err(subject) = resolve_repair_subject_outcome(&root, "gap:rust:src/lib.rs:1")
            else {
                return Err(format!("point {point}: the subject resolver must refuse"));
            };
            assert!(subject.contains("producer_failure"), "{subject}");

            let Err(start) = resolve_repair_start(&root, None) else {
                return Err(format!("point {point}: the start resolver must refuse"));
            };
            assert!(start.contains("producer_failure"), "{start}");

            match load_gate_state(&root, false) {
                GateState::Unavailable(why) => assert!(why.contains("producer_failure"), "{why}"),
                _ => return Err(format!("point {point}: the gate must be unavailable")),
            }

            let selection = crate::app::selector::select_finding_with_seam_reverse(
                &[],
                &root,
                &config,
                "0123456789abcdef",
            );
            assert!(
                matches!(
                    selection,
                    crate::app::selector::FindingSelection::Undecided(
                        crate::app::selector::SelectorLimitation::InventoryUnreadable
                    )
                ),
                "point {point}: the selector must be undecided, not a clean miss"
            );
        }
        Ok(())
    }

    /// #13945: the status gate's inventory must not rewrite, prune or add any
    /// seam-cache file, because a repair attempt's bound verdict can list those
    /// files. The same inventory with the default gate does write them, so the
    /// unchanged snapshot is attributable to the read-only gate.
    #[test]
    fn read_only_gate_inventory_leaves_the_seam_cache_untouched() -> Result<(), String> {
        fn snapshot(
            dir: &Path,
            out: &mut std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
        ) -> Result<(), String> {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return Ok(());
            };
            for entry in entries {
                let path = entry.map_err(|error| error.to_string())?.path();
                if path.is_dir() {
                    snapshot(&path, out)?;
                } else {
                    let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
                    out.insert(path, bytes);
                }
            }
            Ok(())
        }
        let cache_files = |root: &Path| -> Result<_, String> {
            let mut files = std::collections::BTreeMap::new();
            snapshot(
                &crate::analysis::seam_cache::cache_base_dir(root),
                &mut files,
            )?;
            Ok(files)
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("ripr-readonly-gate-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let _guard = TempRootGuard { root: root.clone() };
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"gate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .map_err(|error| error.to_string())?;
        let lib = root.join("src/lib.rs");
        std::fs::write(
            &lib,
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )
        .map_err(|error| error.to_string())?;

        // Cold cache: the read-only gate still loads the inventory and writes
        // nothing.
        assert!(matches!(
            load_gate_state(&root, true),
            GateState::Loaded { .. }
        ));
        assert!(
            cache_files(&root)?.is_empty(),
            "a read-only gate must not create cache files"
        );

        // Discriminating control: the default gate populates the cache.
        assert!(matches!(
            load_gate_state(&root, false),
            GateState::Loaded { .. }
        ));
        let warm = cache_files(&root)?;
        assert!(!warm.is_empty(), "the default gate must populate the cache");

        // New source bytes miss every cache key. The read-only gate leaves the
        // warm snapshot byte-identical; the default gate then changes it.
        std::fs::write(
            &lib,
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount > threshold }\n",
        )
        .map_err(|error| error.to_string())?;
        assert!(matches!(
            load_gate_state(&root, true),
            GateState::Loaded { .. }
        ));
        assert_eq!(
            cache_files(&root)?,
            warm,
            "read-only gate mutated the cache"
        );
        assert!(matches!(
            load_gate_state(&root, false),
            GateState::Loaded { .. }
        ));
        assert_ne!(
            cache_files(&root)?,
            warm,
            "the default gate must record the changed source"
        );
        Ok(())
    }

    /// End to end over a real repository above the 10,000-seam default cap
    /// (#1887): the plain inventory is cut, while the repair inventory, the
    /// gate behind `ripr agent status` and the MCP completeness read all
    /// agree the inventory is complete. The ordinary cap
    /// is restored afterwards, and a repository past the ceiling still cuts.
    #[test]
    fn repair_surfaces_agree_on_a_repository_above_the_default_seam_cap() -> Result<(), String> {
        use crate::analysis::{DEFAULT_REPO_EXPOSURE_SEAM_LIMIT, SeamLimitSource};
        if std::env::var_os("RIPR_REPO_EXPOSURE_SEAM_LIMIT").is_some() {
            return Ok(());
        }
        let _stable_cap = crate::analysis::hold_seam_limit_mutators();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ripr-widen-{}-{stamp}", std::process::id()));
        let _guard = TempRootGuard { root: root.clone() };
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"wide\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .map_err(|error| error.to_string())?;
        let write_module = |file: usize| -> Result<(), String> {
            let mut body = String::new();
            for item in 0..100 {
                body.push_str(&format!(
                    "pub fn f{file}_{item}(x: i32) -> bool {{ x > {item} }}\n"
                ));
            }
            std::fs::write(root.join(format!("src/m{file}.rs")), body)
                .map_err(|error| error.to_string())
        };
        let write_lib = |modules: usize| -> Result<(), String> {
            let lib: String = (0..modules)
                .map(|file| format!("pub mod m{file};\n"))
                .collect();
            std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())
        };
        // Calibrate the seams one 100-function module yields, so the fixture
        // lands between the default cap and the repair ceiling whatever the
        // extractor's per-function count is.
        write_module(0)?;
        write_lib(1)?;
        let config = load_for_root(&root)?;
        let per_module =
            crate::analysis::inventory_classified_seams_at_with_config(&root, &config)?
                .0
                .len();
        assert!(per_module > 0, "calibration module yields seams");
        let before_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
        assert_eq!(inventory_for_repair(&root, &config)?.0.len(), per_module);
        assert_eq!(
            crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
            before_hit,
            "repair reuses a healthy complete ordinary entry"
        );

        let modules = (DEFAULT_REPO_EXPOSURE_SEAM_LIMIT + per_module) / per_module + 5;
        for file in 1..modules {
            write_module(file)?;
        }
        write_lib(modules)?;

        // A damaged ordinary entry must neither hide a widened entry nor
        // disable the cache-base trust checks on either lookup.
        let key = crate::analysis::workspace_cache_key_at_with_config(&root, &config)?;
        let [(entry_dir, _), _] =
            crate::analysis::seam_cache::RepoSeamFactCache::at(&root).entry_dirs();
        std::fs::create_dir_all(&entry_dir).map_err(|error| error.to_string())?;
        let damaged = entry_dir.join(key.filename());
        std::fs::write(&damaged, b"invalid cache entry").map_err(|error| error.to_string())?;

        // Run repair cold: an ordinary cached prefix would hide a redundant pass.
        let before = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
        let (classified, info) = inventory_for_repair(&root, &config)?;
        assert_eq!(
            crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get() - before,
            classified.len()
        );
        assert!(info.is_none_or(|info| !info.is_truncated()));

        let before_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
        let (warm, limit) = inventory_for_repair(&root, &config)?;
        assert_eq!(warm.len(), classified.len());
        assert!(limit.is_none());
        assert_eq!(
            crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
            before_hit,
            "a malformed ordinary entry must not hide a healthy widened entry"
        );
        std::fs::remove_file(damaged).map_err(|error| error.to_string())?;

        // The same input past a lower repair ceiling still returns the
        // original cap and its canonical prefix.
        let before_cut = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
        let past_ceiling = crate::analysis::inventory_repair_seams_report(
            &root,
            &config,
            DEFAULT_REPO_EXPOSURE_SEAM_LIMIT + 1,
            false,
        )?;
        assert_eq!(
            crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get() - before_cut,
            DEFAULT_REPO_EXPOSURE_SEAM_LIMIT,
            "cold over-ceiling repair classifies exactly the ordinary prefix"
        );

        // The lower ceiling has written the ordinary prefix. Read it back
        // without reclassifying, so repair faces two healthy cache entries.
        let before_plain_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
        let (_, plain) =
            crate::analysis::inventory_classified_seams_at_with_config(&root, &config)?;
        assert_eq!(
            crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
            before_plain_hit,
            "plain inventory reuses the healthy capped ordinary entry"
        );
        let plain = plain.ok_or("expected a limit fact")?;
        assert!(plain.is_truncated(), "fixture must exceed the default cap");
        assert_eq!(plain.analyzed, DEFAULT_REPO_EXPOSURE_SEAM_LIMIT);
        assert_eq!(plain.source, SeamLimitSource::Default);
        assert!(plain.total <= REPAIR_SEAM_CEILING, "fixture stays in range");

        assert_eq!(classified.len(), plain.total);

        let before_widened_hit = crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get();
        let (widened, widened_limit) = inventory_for_repair(&root, &config)?;
        assert_eq!(
            crate::analysis::WORKSPACE_SEAMS_CLASSIFIED.get(),
            before_widened_hit,
            "a healthy capped ordinary entry must not force widened repair to reclassify"
        );
        assert!(widened_limit.is_none());
        assert!(
            widened
                .iter()
                .map(|entry| entry.seam.id())
                .eq(classified.iter().map(|entry| entry.seam.id())),
            "repair must return the full widened entry rather than the ordinary prefix"
        );

        // Agent-status gate: same answer, not withheld as truncated.
        let gate = load_gate_state(&root, false);
        assert!(
            matches!(
                gate,
                GateState::Loaded {
                    truncated: false,
                    ..
                }
            ),
            "the status gate must use the widened inventory"
        );

        let cut = past_ceiling.limit_info.ok_or("expected the original cut")?;
        assert_eq!(
            (cut.analyzed, cut.total, cut.source),
            (plain.analyzed, plain.total, plain.source.clone())
        );
        assert!(
            past_ceiling
                .classified
                .iter()
                .map(|entry| entry.seam.id())
                .eq(classified[..plain.analyzed]
                    .iter()
                    .map(|entry| entry.seam.id()))
        );

        // A declined Rust file leaves the known prefix truncated even when
        // every discovered seam fits. Changing the bytes forces a cache miss.
        std::fs::write(root.join("src/declined.rs"), [0xff]).map_err(|e| e.to_string())?;
        let (declined, info) = inventory_for_repair(&root, &config)?;
        let cut = info.ok_or("declined file must preserve the original cut")?;
        assert_eq!(
            (cut.analyzed, cut.total, cut.source),
            (plain.analyzed, plain.total, plain.source)
        );
        assert_eq!(declined.len(), plain.analyzed);

        // Later plain reads still return their ordinary cap.
        let (_, after) =
            crate::analysis::inventory_classified_seams_at_with_config(&root, &config)?;
        assert!(after.is_some_and(|info| info.is_truncated()));
        assert_eq!(
            crate::analysis::repo_exposure_seam_limit()?,
            Some((DEFAULT_REPO_EXPOSURE_SEAM_LIMIT, SeamLimitSource::Default))
        );
        Ok(())
    }

    fn key<'a>(
        kind: crate::analysis::seams::SeamKind,
        file: &'a str,
        line: usize,
        expression: &'a str,
    ) -> SeamKey<'a> {
        SeamKey {
            kind,
            file: Path::new(file),
            line,
            expression,
        }
    }

    /// A wrapper is matched only by the exact same-file, same-line error
    /// variant; every near miss stays an open reason.
    #[test]
    fn wrapper_match_is_exact_and_never_looser() {
        use crate::analysis::seams::SeamKind::{ErrorVariant, ReturnValue};
        let variant = key(ErrorVariant, "src/lib.rs", 9, "Err(ParseError::Empty)");
        let wrapper = key(
            ReturnValue,
            "src/lib.rs",
            9,
            "return  Err(ParseError::Empty)",
        );
        assert!(
            restates_error_variant(&wrapper, &variant),
            "whitespace-insensitive match"
        );
        let near_misses = [
            (
                "different variant",
                key(
                    ReturnValue,
                    "src/lib.rs",
                    9,
                    "return Err(ParseError::TooLong)",
                ),
            ),
            (
                "different line",
                key(
                    ReturnValue,
                    "src/lib.rs",
                    10,
                    "return Err(ParseError::Empty)",
                ),
            ),
            (
                "different file",
                key(
                    ReturnValue,
                    "src/other.rs",
                    9,
                    "return Err(ParseError::Empty)",
                ),
            ),
            (
                "not a return value",
                key(
                    ErrorVariant,
                    "src/lib.rs",
                    9,
                    "return Err(ParseError::Empty)",
                ),
            ),
            (
                "bare expression",
                key(ReturnValue, "src/lib.rs", 9, "Err(ParseError::Empty)"),
            ),
            (
                "extra tail",
                key(
                    ReturnValue,
                    "src/lib.rs",
                    9,
                    "return Err(ParseError::Empty).into()",
                ),
            ),
        ];
        for (why, near) in &near_misses {
            assert!(
                !restates_error_variant(near, &variant),
                "{why} must not match"
            );
        }
        let not_variant = key(ReturnValue, "src/lib.rs", 9, "Err(ParseError::Empty)");
        assert!(
            !restates_error_variant(&wrapper, &not_variant),
            "the gripped sibling must be an error variant"
        );
    }

    /// #10978: the candidate list is bounded by the stop's own cap, and every
    /// described candidate carries the bound root.
    #[test]
    fn decide_describes_only_the_candidates_the_stop_lists() -> Result<(), String> {
        let eligible: Vec<String> = (0..10).map(|n| format!("seam:{n}")).collect();
        let notes: Vec<RepairCandidateNote> = (0..10)
            .map(|n| note(&format!("src/lib.rs:{n}"), "x", &format!("seam:{n}")))
            .collect();
        let facts = RepairStartFacts {
            candidate_notes: &notes,
            ..facts(&eligible, 10, &[], 0, None)
        };
        match decide_repair_start(&facts)? {
            RepairStartDecision::Action(_, described) => {
                // The stop lists at most eight candidates.
                assert_eq!(described.len(), 8);
                assert_eq!(
                    described.first().map(|n| n.location.as_str()),
                    Some("src/lib.rs:0")
                );
                // The disclosure names the remainder and the route listing it.
                let text = render_repair_choice(&described, 10, ".");
                assert!(text.contains("10 different repairs"), "{text}");
                assert!(text.contains("2 more not shown"), "{text}");
                Ok(())
            }
            _ => Err("ten eligible seams must select".to_string()),
        }
    }

    fn note(location: &str, code: &str, seam: &str) -> RepairCandidateNote {
        RepairCandidateNote {
            location: location.to_string(),
            code: code.to_string(),
            test_need: crate::analysis::seams::SeamKind::ReturnValue.plain_test_need(),
            command: format!("ripr repair {seam} --root ."),
            column: None,
        }
    }

    /// #11111: two candidates on the same changed code are told apart by what
    /// a test must check, the change is named once, and no line reads the same
    /// as another; the closing line points at the command `ripr check` printed.
    #[test]
    fn same_change_candidates_are_told_apart_by_what_a_test_checks() {
        use crate::analysis::seams::SeamKind;
        let mut boundary = note("src/lib.rs:2", "age >= 18", "aaa");
        boundary.test_need = SeamKind::PredicateBoundary.plain_test_need();
        let value = note("src/lib.rs:2", "age >= 18", "bbb");
        let text = render_repair_choice(&[boundary, value], 2, ".");
        assert!(
            text.starts_with(
                "ripr can start a repair for the change at src/lib.rs:2 `age >= 18` in 2 ways"
            ),
            "{text}"
        );
        assert_eq!(text.matches("age >= 18").count(), 1, "{text}");
        assert!(
            text.contains(SeamKind::PredicateBoundary.plain_test_need()),
            "{text}"
        );
        assert!(
            text.contains(SeamKind::ReturnValue.plain_test_need()),
            "{text}"
        );
        let lines: Vec<&str> = text.lines().collect();
        let mut unique = lines.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), lines.len(), "no two lines may match:\n{text}");
        assert!(text.contains("If `ripr check` printed a `ripr repair` command"));
        for jargon in ["choose_item", "select_item", "seam", "PowerShell"] {
            assert!(!text.contains(jargon), "no `{jargon}`:\n{text}");
        }
    }

    /// Different changes keep their own location beside each choice.
    #[test]
    fn different_change_candidates_name_each_location() {
        let text = render_repair_choice(
            &[
                note("src/lib.rs:2", "a >= b", "aaa"),
                note("src/lib.rs:10", "c >= d", "bbb"),
            ],
            2,
            ".",
        );
        assert!(
            text.starts_with("ripr can start 2 different repairs"),
            "{text}"
        );
        assert!(text.contains("1. src/lib.rs:2  `a >= b`:"), "{text}");
        assert!(text.contains("2. src/lib.rs:10  `c >= d`:"), "{text}");
        assert!(!text.contains("more not shown"), "{text}");
    }

    /// A root with an apostrophe quotes differently in PowerShell, so each
    /// concrete command is paired with its PowerShell spelling; an ordinary
    /// root prints none.
    #[test]
    fn candidate_commands_carry_a_powershell_form_when_quoting_differs() {
        let root = "/home/o'neil/proj";
        // The Bash single-quote form is the stimulus on every host: Windows
        // prints a double-quoted root that PowerShell reads identically.
        let bash_root = crate::agent::loop_commands::shell_arg_for(root, false);
        let mut first = note("src/lib.rs:2", "a >= b", "aaa");
        first.command = format!("ripr repair aaa --root {bash_root}");
        let mut second = note("src/lib.rs:10", "c >= d", "bbb");
        second.command = format!("ripr repair bbb --root {bash_root}");
        let text = render_repair_choice(&[first, second], 2, root);
        for seam in ["aaa", "bbb"] {
            assert!(
                text.contains(&format!(
                    "     (PowerShell) ripr repair {seam} --root '/home/o''neil/proj'\n"
                )),
                "{text}"
            );
        }
        assert!(
            !render_repair_choice(&[note("src/lib.rs:2", "a >= b", "aaa")], 1, ".")
                .contains("PowerShell")
        );
    }

    /// Two choices with the same location, code and test need are told apart
    /// by column; distinct choices carry no column.
    #[test]
    fn identical_choices_are_told_apart_by_column() {
        let mut left = note("src/lib.rs:2", "a + a", "aaa");
        left.column = Some(5);
        let mut right = note("src/lib.rs:2", "a + a", "bbb");
        right.column = Some(11);
        let text = render_repair_choice(&[left, right], 2, ".");
        assert!(text.contains(" (column 5)\n"), "{text}");
        assert!(text.contains(" (column 11)\n"), "{text}");
        let mut other = note("src/lib.rs:9", "b", "ccc");
        other.column = Some(3);
        let plain = render_repair_choice(&[note("src/lib.rs:2", "a", "aaa"), other], 2, ".");
        assert!(!plain.contains("column"), "{plain}");
    }

    /// Descriptions follow the stop's ids and order, not the inventory's.
    #[test]
    fn notes_follow_the_stops_ids_and_order() {
        let eligible: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let notes: Vec<RepairCandidateNote> = ["a", "b", "c"].map(|id| note(id, "x", id)).to_vec();
        let stop: Vec<String> = ["c", "a", "zzz"].map(String::from).to_vec();
        assert_eq!(
            notes_for_stop_ids(&stop, &eligible, &notes),
            vec![note("c", "x", "c"), note("a", "x", "a")]
        );
    }

    /// #10978: only a genuinely missing edit target takes the plain refusal;
    /// a malformed packet keeps its own diagnostic.
    #[test]
    fn missing_edit_target_is_told_from_other_cage_rejections() {
        let rejection = |packet: &str| {
            crate::app::repair_attempt::edit_cage_policy_from_packet(packet, "s")
                .err()
                .unwrap_or_default()
        };
        for packet in [
            r#"{"seam_id":"s","recommended_test":{"file":"not_applicable"}}"#,
            r#"{"seam_id":"s","allowed_edit_surface":[]}"#,
            r#"{"seam_id":"s","recommended_test":{}}"#,
        ] {
            let error = rejection(packet);
            assert!(is_missing_edit_target_error(&error), "{packet}: {error}");
        }
        for packet in [
            "not json",
            r#"{"seam_id":"other","allowed_edit_surface":["tests/t.rs"]}"#,
            r#"{"seam_id":"s","allowed_edit_surface":["tests/t.rs",7],"denied_edit_surface":[]}"#,
        ] {
            let error = rejection(packet);
            assert!(
                !error.is_empty() && !is_missing_edit_target_error(&error),
                "{packet}: {error}"
            );
        }
    }
    fn proposed_readiness(
        kind: crate::analysis::new_test_target::NewTestKind,
        file: &str,
    ) -> crate::analysis::repair_route::RepairRouteReadiness {
        use crate::analysis::new_test_target::{NewTestProposalProvenance, NewTestTargetProposal};
        use crate::analysis::repair_route::{
            RepairRouteReadiness, RepairRouteState, RepairTargetSelection,
        };
        RepairRouteReadiness {
            state: RepairRouteState::Ready,
            seam_id: String::new(),
            canonical_gap_id: None,
            required_evidence: Vec::new(),
            present_evidence: Vec::new(),
            missing_evidence: Vec::new(),
            target_selection: RepairTargetSelection::Proposed(NewTestTargetProposal {
                kind,
                file: std::path::PathBuf::from(file),
                owner: "price".to_string(),
                provenance: NewTestProposalProvenance::ProducerOwned,
                workspace_identity: String::new(),
            }),
            test_target: None,
            proposed_oracle: None,
            current_oracle: None,
            authority_boundary: "",
        }
    }

    /// A producer-proposed inline-unit target (no existing test target) names
    /// its production file as the edit target, so a dirty one is held while a
    /// clean one, an integration proposal and a missing target are not.
    #[test]
    fn held_inline_target_follows_the_selected_proposal_file() -> Result<(), String> {
        use crate::analysis::new_test_target::NewTestKind;
        use crate::analysis::repair_route::RepairTargetSelection;
        use crate::testing::fixture_git::fixture_git_ok as git_ok;
        let root = std::env::temp_dir().join(format!(
            "ripr-held-inline-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|err| err.to_string())?
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
        std::fs::write(root.join("src/lib.rs"), "pub fn price() {}\n")
            .map_err(|err| err.to_string())?;
        git_ok(&root, &["-c", "init.templateDir=", "init", "-q"])?;
        git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
        git_ok(&root, &["config", "user.name", "RIPR Test"])?;
        git_ok(&root, &["config", "commit.gpgSign", "false"])?;
        git_ok(&root, &["add", "."])?;
        git_ok(&root, &["commit", "-qm", "base"])?;
        let inline = proposed_readiness(NewTestKind::InlineUnit, "src/lib.rs");

        // Clean control: the committed proposed target is not held.
        assert_eq!(held_inline_target(&root, &inline), None);

        std::fs::write(root.join("src/lib.rs"), "pub fn price() { }\n")
            .map_err(|err| err.to_string())?;
        assert_eq!(
            held_inline_target(&root, &inline).as_deref(),
            Some("src/lib.rs")
        );
        // Not an inline production target: integration proposals live in tests/.
        let integration = proposed_readiness(NewTestKind::Integration, "tests/price.rs");
        assert_eq!(held_inline_target(&root, &integration), None);
        let mut missing = proposed_readiness(NewTestKind::InlineUnit, "src/lib.rs");
        missing.target_selection = RepairTargetSelection::Missing;
        assert_eq!(held_inline_target(&root, &missing), None);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    pub(crate) fn gate_entry(
        class: crate::analysis::seams::SeamGripClass,
        related: Vec<crate::analysis::test_grip_evidence::RelatedTestGrip>,
    ) -> crate::analysis::ClassifiedSeam {
        use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
        use crate::domain::{Confidence, StageEvidence, StageState};
        let stage = || StageEvidence::new(StageState::Yes, Confidence::Medium, "test stage");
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
        let seam_id = seam.id().clone();
        crate::analysis::ClassifiedSeam {
            seam,
            evidence: crate::analysis::test_grip_evidence::TestGripEvidence {
                seam_id,
                related_tests: related.into_iter().map(std::sync::Arc::new).collect(),
                reach: stage(),
                unresolved_reach_limit: None,
                activate: stage(),
                propagate: stage(),
                observe: stage(),
                discriminate: stage(),
                observed_values: Vec::new(),
                missing_discriminators: Vec::new(),
                new_test_target: None,
                statically_contradicted_related_tests: 0,
            },
            class,
        }
    }

    pub(crate) fn weak_related_test() -> crate::analysis::test_grip_evidence::RelatedTestGrip {
        crate::analysis::test_grip_evidence::RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "at_threshold_runs".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 12,
            test_target: None,
            oracle_kind: crate::domain::OracleKind::RelationalCheck,
            oracle_strength: crate::domain::OracleStrength::Weak,
            evidence_summary: "relational assertion".to_string(),
            relation_reason: crate::domain::RelationReason::DirectOwnerCall,
            relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
        }
    }

    /// #11401: the check run happens at most once, only when an open seam on
    /// the changed lines could be closed by it, and a check that cannot run
    /// leaves every refusal exactly as the seam producer made it.
    #[test]
    fn check_runs_only_when_it_could_close_a_start_and_a_failed_run_changes_nothing() {
        use crate::analysis::seams::SeamGripClass;
        let open = gate_entry(
            SeamGripClass::ReachableUnrevealed,
            vec![weak_related_test()],
        );
        let classified = vec![open];
        let refusal = || Some((RefusalKind::RouteNotReady, "not ready".to_string()));
        let base = || vec![(&classified[0], refusal())];
        let runs = std::cell::Cell::new(0usize);
        let counted = |findings: Option<Vec<crate::domain::Finding>>| {
            runs.set(runs.get() + 1);
            findings
        };
        // Could close and on the change, but check cannot run: unchanged.
        let kept =
            notice_what_check_notices(base(), &classified, |_| true, |_| true, || counted(None));
        assert_eq!(runs.get(), 1);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].1, refusal());
        // Check ran and found nothing exposed: unchanged.
        let kept = notice_what_check_notices(
            base(),
            &classified,
            |_| true,
            |_| true,
            || counted(Some(Vec::new())),
        );
        assert_eq!(runs.get(), 2);
        assert_eq!(kept[0].1, refusal());
        // The cheap pre-test says no: check is never run.
        let kept = notice_what_check_notices(
            base(),
            &classified,
            |_| true,
            |_| false,
            || counted(Some(Vec::new())),
        );
        // Off the change: check is never run.
        let kept_off = notice_what_check_notices(
            base(),
            &classified,
            |_| false,
            |_| true,
            || counted(Some(Vec::new())),
        );
        assert_eq!(runs.get(), 2, "neither case may run check");
        assert_eq!(kept[0].1, refusal());
        assert_eq!(kept_off[0].1, refusal());
        // Already gripped: nothing is open, so check is never run.
        let gripped = vec![(
            &classified[0],
            Some((RefusalKind::AlreadyGripped, "gripped".to_string())),
        )];
        let _ = notice_what_check_notices(
            gripped,
            &classified,
            |_| true,
            |_| true,
            || counted(Some(Vec::new())),
        );
        assert_eq!(runs.get(), 2);
    }

    /// #12861: all candidates dropped as already noticed is nothing to do, not
    /// "write that test by hand".
    #[test]
    fn closure_outcome_says_nothing_to_do_when_everything_was_noticed() {
        use NoEligibleChange::*;
        assert_eq!(
            change_after_closure(Other, false, false, true),
            AlreadyChecked
        );
        assert_eq!(change_after_closure(Other, false, true, true), OpenOnChange);
        assert_eq!(change_after_closure(Other, true, false, true), OpenOnChange);
        assert_eq!(change_after_closure(Other, false, false, false), Other);
        assert_eq!(
            change_after_closure(OpenOnChange, false, false, true),
            OpenOnChange
        );
        assert_eq!(
            change_after_closure(AlreadyChecked, false, false, true),
            AlreadyChecked
        );
    }

    /// #12831: the noticed-by-check screen and the recommended-start
    /// narrowing share one check run per `resolve_repair_start`.
    #[test]
    fn both_check_consumers_share_one_check_run() {
        let runs = std::cell::Cell::new(0usize);
        let shared = std::cell::LazyCell::new(|| {
            runs.set(runs.get() + 1);
            Some(Vec::<crate::domain::Finding>::new())
        });
        let classified: Vec<crate::analysis::ClassifiedSeam> = Vec::new();
        let _ = notice_what_check_notices(
            Vec::new(),
            &classified,
            |_| true,
            |_| true,
            || shared.as_ref().cloned(),
        );
        // Nothing was open, so the first consumer never asked for check.
        assert_eq!(runs.get(), 0);
        assert!(shared.as_ref().is_some());
        assert!(shared.as_ref().is_some());
        assert_eq!(runs.get(), 1, "two reads, one run");
        // A run that cannot answer is not retried either.
        let none_runs = std::cell::Cell::new(0usize);
        let failing = std::cell::LazyCell::new(|| {
            none_runs.set(none_runs.get() + 1);
            None::<u8>
        });
        assert!(failing.as_ref().is_none() && failing.as_ref().is_none());
        assert_eq!(none_runs.get(), 1);
    }

    /// #15278: the reverse screen only ever opens a changed gripped seam,
    /// and only on check's non-exposed reading of it (or when check cannot
    /// run); its reason does not depend on the order of check's findings.
    #[test]
    fn reopen_opens_only_changed_gripped_seams_check_reads_open() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        use crate::domain::{ExposureClass, Finding};
        let classified = vec![gate_entry(
            SeamGripClass::StronglyGripped,
            vec![weak_related_test()],
        )];
        let gripped = || {
            vec![(
                &classified[0],
                Some((RefusalKind::AlreadyGripped, "gripped".to_string())),
            )]
        };
        let finding = |class: ExposureClass| -> Finding {
            let mut finding = crate::app::repair_card_handoff::tests::producer_gap_finding(
                "probe:src_pricing.rs:88:predicate",
                "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate:amount==discount_threshold",
                "src/pricing.rs",
                "pricing::discounted_total",
                "predicate",
            );
            finding.probe.location = crate::domain::SourceLocation::new("src/pricing.rs", 88, 5);
            finding.class = class;
            finding
        };
        // Fixture check: the synthetic finding binds the seam through the
        // shared join, so the cases below exercise the real binding.
        assert!(
            crate::app::repair_card_handoff::finding_names_seam_by_location(
                &finding(ExposureClass::WeaklyExposed),
                &classified[0],
                &classified,
            ),
            "the synthetic finding must bind the gripped seam"
        );
        let kind = |refusals: &[(
            &crate::analysis::ClassifiedSeam,
            Option<(RefusalKind, String)>,
        )]| { refusals[0].1.clone() };
        let runs = std::cell::Cell::new(0usize);
        let counted = |findings: Option<Vec<Finding>>| {
            runs.set(runs.get() + 1);
            findings
        };
        // Off the change: untouched, and check never runs.
        let kept = reopen_gripped_that_check_reads_open(
            gripped(),
            &classified,
            |_| false,
            || counted(Some(vec![finding(ExposureClass::WeaklyExposed)])),
        );
        assert_eq!(runs.get(), 0);
        assert_eq!(kind(&kept), gripped()[0].1);
        // An open (not gripped) seam is never touched, and check never runs.
        let open = vec![(
            &classified[0],
            Some((RefusalKind::RouteNotReady, "not ready".to_string())),
        )];
        let kept = reopen_gripped_that_check_reads_open(
            open,
            &classified,
            |_| true,
            || counted(Some(Vec::new())),
        );
        assert_eq!(runs.get(), 0);
        assert_eq!(
            kind(&kept),
            Some((RefusalKind::RouteNotReady, "not ready".to_string()))
        );
        // Check reads the seam exposed, or binds nothing: still gripped.
        for findings in [vec![finding(ExposureClass::Exposed)], Vec::new()] {
            let kept = reopen_gripped_that_check_reads_open(
                gripped(),
                &classified,
                |_| true,
                || counted(Some(findings)),
            );
            assert_eq!(kind(&kept), gripped()[0].1);
        }
        // Check cannot run: opened, with a reason that claims nothing of check.
        let kept = reopen_gripped_that_check_reads_open(
            gripped(),
            &classified,
            |_| true,
            || counted(None),
        );
        assert_eq!(
            kind(&kept),
            Some((
                RefusalKind::Unverified,
                CHECK_UNAVAILABLE_REASON.to_string()
            ))
        );
        // Weak beside exposed on one seam: opened with check's weak reading.
        let kept = reopen_gripped_that_check_reads_open(
            gripped(),
            &classified,
            |_| true,
            || {
                counted(Some(vec![
                    finding(ExposureClass::Exposed),
                    finding(ExposureClass::WeaklyExposed),
                ]))
            },
        );
        let Some((RefusalKind::RouteNotReady, reason)) = kind(&kept) else {
            return Err(format!(
                "a weak reading must open the seam: {:?}",
                kind(&kept)
            ));
        };
        assert!(
            reason.starts_with("`ripr check` reads this changed code as weak"),
            "{reason}"
        );
        // A static limit alone opens it with the limit's reason.
        let kept = reopen_gripped_that_check_reads_open(
            gripped(),
            &classified,
            |_| true,
            || counted(Some(vec![finding(ExposureClass::StaticUnknown)])),
        );
        assert_eq!(
            kind(&kept),
            Some((RefusalKind::RouteNotReady, CHECK_UNKNOWN_REASON.to_string()))
        );
        // A gap leads over a static limit whatever check's order.
        for findings in [
            vec![
                finding(ExposureClass::StaticUnknown),
                finding(ExposureClass::WeaklyExposed),
            ],
            vec![
                finding(ExposureClass::WeaklyExposed),
                finding(ExposureClass::StaticUnknown),
            ],
        ] {
            let kept = reopen_gripped_that_check_reads_open(
                gripped(),
                &classified,
                |_| true,
                || counted(Some(findings)),
            );
            let Some((RefusalKind::RouteNotReady, reason)) = kind(&kept) else {
                return Err(format!("a gap must open the seam: {:?}", kind(&kept)));
            };
            assert!(reason.contains("as weak"), "{reason}");
        }
        Ok(())
    }

    fn candidate(id: &str) -> (String, RepairCandidateNote) {
        (
            id.to_string(),
            RepairCandidateNote {
                location: "src/lib.rs:2".to_string(),
                code: "x".to_string(),
                test_need: "a test",
                command: format!("ripr repair {id}"),
                column: None,
            },
        )
    }

    /// #13636: the seam route refuses a commit step in exactly the states the
    /// gap-bound route refuses one: revisions unknown, a committed-only run,
    /// or unanalyzed working-tree changes. Each branch is exercised alone.
    #[test]
    fn seam_commit_step_refuses_when_the_run_did_not_analyze_the_dirt() {
        let revisions = |working_tree| crate::analysis::AnalyzedRevisions {
            base_ref: "HEAD".to_string(),
            base_commit: Some("a".repeat(40)),
            merge_base_commit: None,
            loaded_diff_origin: None,
            head_commit: Some("b".repeat(40)),
            working_tree,
        };
        let output = |analyzed_revisions, unanalyzed_working_tree| crate::app::CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            owner_opt_outs: Vec::new(),
            file_fact_cache: None,
            schema_version: "0.2".to_string(),
            tool: "ripr".to_string(),
            mode: crate::app::Mode::Fast,
            root: std::path::PathBuf::from("."),
            base: None,
            summary: crate::domain::Summary::default(),
            findings: Vec::new(),
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            analyzed_revisions,
        };
        let dirty = vec!["../src/lib.rs".to_string()];
        let analyzed = output(Some(revisions(true)), false);
        assert_eq!(seam_commit_step_refusal(&analyzed, &dirty), None);
        assert_eq!(
            seam_commit_step_refusal(&output(Some(revisions(false)), true), &[]),
            None,
            "nothing dirty means no commit step to withhold"
        );
        assert_eq!(
            seam_commit_step_refusal(&output(None, false), &dirty),
            Some("could not establish which revisions the check analyzed")
        );
        assert_eq!(
            seam_commit_step_refusal(&output(Some(revisions(false)), false), &dirty),
            Some(
                "the committed-only check excluded dirty tracked files; commit or restore them before rerunning"
            )
        );
        assert_eq!(
            seam_commit_step_refusal(&output(Some(revisions(true)), true), &dirty),
            Some("the working tree contains source or test changes that were not analyzed")
        );
    }

    /// #12831: check's pick narrows the choice only when it is an eligible
    /// seam with no held inline target.
    #[test]
    fn check_pick_narrows_only_when_eligible_and_committed() {
        use crate::app::{CheckRepairRoute, RepairRoute};
        let candidates = vec![candidate("aaa"), candidate("bbb")];
        let route = |seam: &str, uncommitted: Option<&str>| {
            CheckRepairRoute::Route(RepairRoute {
                finding_id: "f".to_string(),
                seam_id: seam.to_string(),
                uncommitted_target: uncommitted.map(str::to_string),
                uncommitted_files: Vec::new(),
            })
        };
        assert_eq!(
            recommended_seam(route("bbb", None), &candidates),
            Some("bbb".to_string())
        );
        // Check's pick is not among the eligible seams: prompt kept.
        assert_eq!(recommended_seam(route("zzz", None), &candidates), None);
        // Check's pick needs a commit first: prompt kept.
        assert_eq!(
            recommended_seam(route("bbb", Some("src/lib.rs")), &candidates),
            None
        );
        assert_eq!(
            recommended_seam(CheckRepairRoute::Silent, &candidates),
            None
        );
    }

    /// #11401: the pre-test needs a second package and a top-level `pub fn`
    /// of a library root; a single-package repository never passes.
    #[test]
    fn the_pre_test_needs_another_package_and_a_nameable_public_function() -> Result<(), String> {
        use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
        let root = std::env::temp_dir().join(format!("ripr-crate-pretest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("wscore/src")).map_err(|e| e.to_string())?;
        let entry_for = |file: &str, owner: &str| {
            let seam = RepoSeam::new(
                file,
                owner,
                SeamKind::PredicateBoundary,
                2,
                2,
                "price >= 100",
                RequiredDiscriminator::BoundaryValue {
                    description: "price >= 100".to_string(),
                },
                ExpectedSink::ReturnValue,
            );
            let mut entry = gate_entry(
                crate::analysis::seams::SeamGripClass::ReachableUnrevealed,
                Vec::new(),
            );
            entry.seam = seam;
            entry
        };
        std::fs::write(
            root.join("wscore/src/lib.rs"),
            "pub fn discount(price: u32) -> u32 {\n    price\n}\nfn hidden(price: u32) -> u32 {\n    price\n}\n",
        )
        .map_err(|e| e.to_string())?;
        let both = vec!["app/".to_string(), "wscore/".to_string()];
        let alone = vec!["wscore/".to_string()];
        let public = entry_for("wscore/src/lib.rs", "discount");
        let private = entry_for("wscore/src/lib.rs", "hidden");
        assert!(call_may_cross_a_crate(&root, &public, &both));
        assert!(!call_may_cross_a_crate(&root, &public, &alone));
        // A virtual workspace root (empty prefix) is a manifest besides the
        // owner's own; so is a nested one.
        assert!(call_may_cross_a_crate(
            &root,
            &public,
            &["".to_string(), "wscore/".to_string()]
        ));
        assert!(call_may_cross_a_crate(
            &root,
            &public,
            &["wscore/".to_string(), "fuzz/".to_string()]
        ));
        assert!(!call_may_cross_a_crate(&root, &private, &both));
        // A module file of the library, an inline module's function, and a
        // binary target.
        std::fs::create_dir_all(root.join("wscore/src/pricing")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("wscore/src/pricing/rules.rs"),
            "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("wscore/src/main.rs"),
            "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
        )
        .map_err(|e| e.to_string())?;
        assert!(call_may_cross_a_crate(
            &root,
            &entry_for("wscore/src/pricing/rules.rs", "discount"),
            &both
        ));
        assert!(!call_may_cross_a_crate(
            &root,
            &entry_for("wscore/src/pricing/rules.rs", "discount"),
            &["wscore/".to_string()]
        ));
        assert!(!call_may_cross_a_crate(
            &root,
            &entry_for("wscore/src/main.rs", "discount"),
            &both
        ));
        assert!(declares_public_fn(
            "pub unsafe fn discount(p: u32)",
            "discount"
        ));
        assert!(declares_public_fn(
            "pub const unsafe fn discount<T>()",
            "discount"
        ));
        assert!(declares_public_fn(
            "pub extern \"C\" fn discount()",
            "discount"
        ));
        assert!(declares_public_fn("pub async fn discount()", "discount"));
        assert!(declares_public_fn("pub\tfn discount()", "discount"));
        assert!(declares_public_fn("pub\tconst\tfn\tdiscount()", "discount"));
        assert!(!declares_public_fn("pubfn discount()", "discount"));
        assert!(!declares_public_fn("pub fndiscount()", "discount"));
        assert!(!declares_public_fn("pub(crate) fn discount()", "discount"));
        assert!(!declares_public_fn("pub fn discounted()", "discount"));
        assert!(!declares_public_fn("fn discount()", "discount"));
        // A seam file spelled absolute under the root reads as its relative
        // form: the owner's own manifest is not "another" one.
        let absolute = root
            .join("wscore/src/lib.rs")
            .to_string_lossy()
            .into_owned();
        std::fs::write(
            root.join("wscore/src/lib.rs"),
            "pub fn discount(price: u32) -> u32 {\n    price\n}\n",
        )
        .map_err(|e| e.to_string())?;
        assert!(call_may_cross_a_crate(
            &root,
            &entry_for(&absolute, "discount"),
            &both
        ));
        assert!(!call_may_cross_a_crate(
            &root,
            &entry_for(&absolute, "discount"),
            &alone
        ));
        // A root spelled differently from the seam path (relative here)
        // cannot be stripped: the pre-test then keeps the full path as the
        // package directory, which can only answer "may cross" (fail-safe),
        // never wrongly "cannot".
        assert!(call_may_cross_a_crate(
            Path::new("relative-root"),
            &entry_for(&absolute, "discount"),
            &alone
        ));
        assert!(!call_may_cross_a_crate(
            &root,
            &entry_for("wscore/examples/lib.rs", "discount"),
            &both
        ));
        std::fs::write(
            root.join("wscore/src/lib.rs"),
            "pub mod pricing {\n    pub fn inner(price: u32) -> u32 {\n        price\n    }\n}\n",
        )
        .map_err(|e| e.to_string())?;
        assert!(call_may_cross_a_crate(
            &root,
            &entry_for("wscore/src/lib.rs", "inner"),
            &both
        ));
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #8766: a weakly gripped seam whose route is not ready is refused by
    /// the shared gate, the related test is named for the by-hand work, and
    /// the withheld note replaces a start command. The admitted-seam control
    /// (a restart still printed) lives in the facade integration test.
    #[test]
    fn route_not_ready_seam_is_refused_with_the_related_test_named() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new("/repo");

        let not_ready = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
        assert!(
            !repair_packet_eligibility(&not_ready).eligible(),
            "precondition: the producer flip must refuse this seam"
        );
        let refusal = repair_start_refusal_for_entry(root, &not_ready, policy)
            .ok_or("the shared gate must refuse a route that is not ready")?;
        // #9604: the verdict now names the evidence the route still needs.
        assert!(
            refusal
                .reason
                .starts_with("repair route not ready (missing evidence: "),
            "{}",
            refusal.reason
        );
        assert_eq!(
            refusal.related_test.as_deref(),
            Some("`at_threshold_runs` (tests/pricing.rs:12)")
        );
        let note = repair_start_withheld_note("/repo", "seam-1", &refusal);
        assert!(
            note.contains("strengthening the oracle of the related test `at_threshold_runs`")
                && note.contains("by hand")
                && !note.contains("--phase before"),
            "{note}"
        );

        // An already-gripped seam is refused with the exposed wording and,
        // having no related test, points at adding one by hand.
        let gripped = gate_entry(SeamGripClass::StronglyGripped, Vec::new());
        let gripped_refusal = repair_start_refusal_for_entry(root, &gripped, policy)
            .ok_or("an already gripped seam has no gap to repair")?;
        assert!(
            gripped_refusal.reason.contains("already check it"),
            "{}",
            gripped_refusal.reason
        );
        assert_eq!(gripped_refusal.related_test, None);
        assert_eq!(gripped_refusal.kind, RefusalKind::AlreadyGripped);
        // An already-gripped seam has no gap: the note must not send the
        // reader to strengthen anything by hand, and says it is a static
        // reading rather than a runtime result.
        let no_test_note = repair_start_withheld_note("/repo", "seam-2", &gripped_refusal);
        assert!(
            no_test_note.contains("already check it")
                && no_test_note.contains("static reading")
                && no_test_note.contains("not a runtime-verified result")
                && !no_test_note.contains("by hand")
                && !no_test_note.contains("--phase before"),
            "{no_test_note}"
        );
        // A refusal that is neither already-gripped nor route-not-ready
        // (here a policy-style reason) is stated as is, with no by-hand claim.
        let other = RepairStartRefusal {
            reason: "not a headline repair target".to_string(),
            related_test: None,
            kind: RefusalKind::Other,
        };
        let other_note = repair_start_withheld_note("/repo", "seam-3", &other);
        assert!(
            other_note.contains("not a headline repair target") && !other_note.contains("by hand"),
            "{other_note}"
        );
        Ok(())
    }

    /// #11111 burn-down: an opaque seam names what ripr could not establish;
    /// a class with its own policy reason keeps the generic label. The
    /// `*_unknown` classes are headline classes and never take this branch.
    #[test]
    fn opaque_refusal_names_what_could_not_be_established() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new("/repo");
        let opaque = repair_start_refusal_for_entry(
            root,
            &gate_entry(SeamGripClass::Opaque, Vec::new()),
            policy,
        )
        .ok_or("an opaque seam must be refused")?;
        if opaque.reason != OPAQUE_SPOT_REASON || opaque.kind != RefusalKind::Other {
            return Err(format!("opaque refusal changed: {}", opaque.reason));
        }
        let intentional = repair_start_refusal_for_entry(
            root,
            &gate_entry(SeamGripClass::Intentional, Vec::new()),
            policy,
        )
        .ok_or("an intentional seam must be refused")?;
        if intentional.reason.contains("could not establish") {
            return Err(format!(
                "only an opaque seam names what could not be established: {}",
                intentional.reason
            ));
        }
        for class in [
            SeamGripClass::ActivationUnknown,
            SeamGripClass::PropagationUnknown,
            SeamGripClass::ObservationUnknown,
            SeamGripClass::DiscriminationUnknown,
        ] {
            if !class.is_headline_eligible() {
                return Err(format!("{class:?} must stay a headline class"));
            }
        }
        Ok(())
    }

    /// #8766: where the gate cannot decide it does not admit by default: an
    /// unreadable inventory, a seam the inventory no longer names (stale seam
    /// ids) and a seam beyond a truncated inventory are all *unverified*
    /// refusals whose note prints no start command.
    #[test]
    fn undecidable_seams_are_unverified_not_admitted() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let root = Path::new("/repo");
        let unverified = |state: &GateState, seam: &str| {
            check_state(root, state, seam, false)
                .filter(|refusal| refusal.kind == RefusalKind::Unverified)
                .ok_or_else(|| format!("seam `{seam}` must be unverified, not admitted"))
        };

        let unavailable =
            GateState::Unavailable("the seam inventory could not be built (boom)".into());
        let refusal = unverified(&unavailable, "seam-1")?;
        let note = repair_start_withheld_note("/repo", "seam-1", &refusal);
        assert!(
            note.contains("could not verify")
                && note.contains("boom")
                && !note.contains("--phase before"),
            "{note}"
        );

        let truncated = GateState::Loaded {
            config: Box::default(),
            classified: Vec::new(),
            truncated: true,
        };
        assert!(
            unverified(&truncated, "seam-1")?
                .reason
                .contains("truncated")
        );
        // A seam the truncated inventory does name is still unverified: the
        // explicit-subject resolver refuses every start from such an inventory.
        let in_truncated = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
        let in_truncated_id = in_truncated.seam.id().as_str().to_string();
        let truncated_known = GateState::Loaded {
            config: Box::default(),
            classified: vec![in_truncated],
            truncated: true,
        };
        assert!(
            unverified(&truncated_known, &in_truncated_id)?
                .reason
                .contains("truncated")
        );

        let not_ready = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
        let known = not_ready.seam.id().as_str().to_string();
        let loaded = GateState::Loaded {
            config: Box::default(),
            classified: vec![not_ready],
            truncated: false,
        };
        assert!(
            unverified(&loaded, "stale-seam-id")?
                .reason
                .contains("no longer names this gap")
        );
        // A seam the inventory does name gets the gate's own verdict, not
        // the unverified one.
        let refused =
            check_state(root, &loaded, &known, false).ok_or("known seam must be refused")?;
        assert_eq!(refused.kind, RefusalKind::RouteNotReady);
        assert!(
            refused
                .reason
                .starts_with("repair route not ready (missing evidence: "),
            "{}",
            refused.reason
        );
        Ok(())
    }

    /// Only the uncommitted-target hold is one that undoing a change lifts.
    #[test]
    fn held_by_uncommitted_target_reads_only_the_held_inline_reason() {
        let refusal = |reason: String| RepairStartRefusal {
            reason,
            related_test: None,
            kind: RefusalKind::Other,
        };
        assert!(refusal(held_inline_reason("src/lib.rs")).held_by_uncommitted_target());
        assert!(!refusal(GRIPPED_SPOT_REASON.to_string()).held_by_uncommitted_target());
        assert!(!refusal(NO_TEST_TARGET_REASON.to_string()).held_by_uncommitted_target());
    }

    /// #14084: the gate words the first unknown or opaque stage of a seam the
    /// agent brief withholds, and the brief's predicate (not this wording)
    /// makes the decision.
    #[test]
    fn evidence_limited_reason_names_the_first_unclear_stage() {
        use crate::analysis::seams::SeamGripClass;
        use crate::domain::{Confidence, StageEvidence, StageState};
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let unclear = |state| StageEvidence::new(state, Confidence::Low, "test stage");

        let clear = gate_entry(
            SeamGripClass::ReachableUnrevealed,
            vec![weak_related_test()],
        );
        assert!(!crate::app::agent_brief::agent_brief_withholds(
            &clear, policy
        ));

        let mut propagate = gate_entry(
            SeamGripClass::ReachableUnrevealed,
            vec![weak_related_test()],
        );
        propagate.evidence.propagate = unclear(StageState::Unknown);
        assert!(crate::app::agent_brief::agent_brief_withholds(
            &propagate, policy
        ));
        assert_eq!(
            evidence_limited_reason(&propagate),
            "ripr does not start an automatic repair here because it cannot tell from reading the code whether the changed value reaches a result a test can check; write the test by hand"
        );

        // The earliest unclear stage is the one named.
        let mut observe = gate_entry(
            SeamGripClass::ReachableUnrevealed,
            vec![weak_related_test()],
        );
        observe.evidence.observe = unclear(StageState::Opaque);
        observe.evidence.discriminate = unclear(StageState::Unknown);
        assert!(
            evidence_limited_reason(&observe).contains(
                "it cannot tell from reading the code whether a test reads the changed result;"
            ),
            "{}",
            evidence_limited_reason(&observe)
        );
    }

    /// An opaque seam is still refused (class and eligibility unchanged), but
    /// the refusal names the candidate test ripr found instead of ending at
    /// "no automatic repair for this kind of finding".
    #[test]
    fn opaque_reach_refusal_names_the_candidate_test() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        use crate::domain::{Confidence, StageEvidence, StageState};
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new("/repo");

        let mut unresolved = gate_entry(SeamGripClass::Opaque, Vec::new());
        unresolved.evidence.reach = StageEvidence::new(
            StageState::Opaque,
            Confidence::Low,
            "Reach unresolved (rust_transitive_reach_unresolved): `doc - new (line 9)` (src/lib.rs:9) calls `new`, which may lead to `price` through a call path ripr does not fully trace; no gap is reported",
        );
        let refusal = repair_start_refusal_for_entry(root, &unresolved, policy)
            .ok_or("an opaque seam must still be refused")?;
        assert!(
            refusal
                .reason
                .contains("`doc - new (line 9)` (src/lib.rs:9) calls `new`")
                && refusal.reason.starts_with(
                    "ripr does not start an automatic repair here because it could not establish which test runs this code: "
                )
                && refusal.reason.contains("Check by hand")
                && !refusal.reason.contains("rust_transitive_reach_unresolved")
                && !refusal.reason.contains("no gap is reported"),
            "{}",
            refusal.reason
        );

        let mut weak = gate_entry(SeamGripClass::Opaque, vec![weak_related_test()]);
        weak.evidence.reach =
            StageEvidence::new(StageState::Weak, Confidence::Low, "nearby tests only");
        let refusal = repair_start_refusal_for_entry(root, &weak, policy)
            .ok_or("an opaque seam must still be refused")?;
        assert!(
            refusal.reason.contains("a related test is"),
            "{}",
            refusal.reason
        );

        // Macro and trait-dispatch summaries do not leak their own wording.
        let mut macro_reach = gate_entry(SeamGripClass::Opaque, vec![weak_related_test()]);
        macro_reach.evidence.reach = StageEvidence::new(
            StageState::Opaque,
            Confidence::Low,
            "Reach unresolved (rust_macro_reach_unresolved): `t` (a.rs:1) calls `r`, which reaches macro `m!` (b.rs:2) that names `price`; ripr does not expand macros, so no gap is reported",
        );
        let refusal = repair_start_refusal_for_entry(root, &macro_reach, policy)
            .ok_or("an opaque seam must still be refused")?;
        assert!(
            refusal.reason.contains("a related test is")
                && !refusal.reason.contains("no gap is reported")
                && !refusal.reason.contains("macro"),
            "{}",
            refusal.reason
        );
        assert_eq!(refusal.kind, RefusalKind::Other);

        // Negative: weak reach with no related test has nothing to name and
        // keeps the original class label.
        let mut nothing = gate_entry(SeamGripClass::Opaque, Vec::new());
        nothing.evidence.reach = StageEvidence::new(StageState::Weak, Confidence::Low, "x");
        let refusal = repair_start_refusal_for_entry(root, &nothing, policy)
            .ok_or("an opaque seam must still be refused")?;
        assert!(
            !refusal.reason.contains("Check by hand"),
            "{}",
            refusal.reason
        );
        Ok(())
    }

    /// A seam whose only target blocker is "the owner file has no test
    /// module" still names the stub route, because `agent stub` adds that
    /// module; any other target blocker keeps the bare label.
    #[test]
    fn no_test_module_blocker_still_names_the_stub_route() -> Result<(), String> {
        use crate::analysis::new_test_target::{NewTestProposalBlocker, NewTestTargetAdmission};
        use crate::analysis::seams::SeamGripClass;
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new("/repo");
        let admission = |blocker| NewTestTargetAdmission {
            blocker: Some(blocker),
            ..NewTestTargetAdmission::default()
        };

        let mut no_module = gate_entry(SeamGripClass::Ungripped, Vec::new());
        no_module.evidence.new_test_target = Some(admission(NewTestProposalBlocker::NoTestModule));
        let refusal = repair_start_refusal_for_entry(root, &no_module, policy)
            .ok_or("a seam without a target must be refused")?;
        assert!(
            refusal
                .reason
                .contains("--at src/pricing.rs:88 --kind predicate")
                && refusal.reason.contains("the stub adds one")
                && refusal
                    .reason
                    .contains("new test proposal blocked: no governed inline cfg-test module"),
            "{}",
            refusal.reason
        );
        // #14308: the route names the stub once, in the same short shape as
        // the return-value route.
        let printed_root = shell_arg(&bound_root(&root.to_string_lossy()));
        assert!(
            refusal.reason.contains(&format!(
                "or run `ripr agent stub --root {printed_root} --at src/pricing.rs:88 --kind predicate` for a fill-in skeleton"
            )) && refusal.reason.ends_with("the stub adds one), then rerun `ripr repair`"),
            "{}",
            refusal.reason
        );

        // Discriminating negatives: a different target blocker names no
        // route and carries no module note.
        let mut other_blocker = gate_entry(SeamGripClass::Ungripped, Vec::new());
        other_blocker.evidence.new_test_target =
            Some(admission(NewTestProposalBlocker::GeneratedOrVendor));
        let bare = repair_start_refusal_for_entry(root, &other_blocker, policy)
            .ok_or("a seam without a target must be refused")?;
        assert!(!bare.reason.contains("--kind predicate"), "{}", bare.reason);
        assert!(
            !bare.reason.contains("no test module yet"),
            "{}",
            bare.reason
        );

        Ok(())
    }

    /// #11427: an activation-unknown seam with no direct owner call names the
    /// closest related test as a by-hand check, without promising a repair.
    #[test]
    fn owner_call_absent_refusal_names_the_related_test() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        use crate::domain::RelationReason;
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new("/repo");
        let summary = "No direct owner call observed for value-insensitive seam";

        let mut affinity = weak_related_test();
        affinity.relation_reason = RelationReason::AssertionTargetAffinity;
        let mut entry = gate_entry(SeamGripClass::ActivationUnknown, vec![affinity]);
        entry.evidence.activate.summary = summary.to_string();
        let refusal = repair_start_refusal_for_entry(root, &entry, policy)
            .ok_or("an activation-unknown seam must be refused")?;
        assert!(
            refusal
                .reason
                .contains("the closest related test is `at_threshold_runs` (tests/pricing.rs:12)")
                && refusal.reason.contains("otherwise write a new test"),
            "{}",
            refusal.reason
        );

        // Negatives: no related test, or a different activate summary, keeps
        // the bare label.
        let mut none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
        none.evidence.activate.summary = summary.to_string();
        let bare = repair_start_refusal_for_entry(root, &none, policy)
            .ok_or("an activation-unknown seam must be refused")?;
        assert!(
            !bare.reason.contains("closest related test"),
            "{}",
            bare.reason
        );
        let mut other = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
        other.evidence.activate.summary = "test stage".to_string();
        let bare = repair_start_refusal_for_entry(root, &other, policy)
            .ok_or("an activation-unknown seam must be refused")?;
        assert!(
            !bare.reason.contains("closest related test"),
            "{}",
            bare.reason
        );
        Ok(())
    }

    /// #11460: a boundary seam that also misses the owner-call input names the
    /// stub route when no related test calls the owner directly (the skeleton's
    /// call is that input), and keeps the bare label when one does.
    #[test]
    fn owner_call_gap_does_not_hide_the_stub_route() {
        use crate::analysis::seams::SeamGripClass;
        let boundary = "producer-owned missing discriminator fact: boundary_value".to_string();
        let activation = "incomplete evidence stage: activation".to_string();
        let missing = vec![boundary, activation];
        let root = RefusalRoot::named(Path::new("/repo"));

        let none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
        let reason = route_not_ready_reason(&none, "repair route not ready", &missing, root);
        assert!(
            reason.contains("--at src/pricing.rs:88 --kind predicate")
                && reason.contains("a test input that reaches the changed code"),
            "{reason}"
        );

        // With the guidance trigger set too, only the stub route is printed.
        let mut both = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
        both.evidence.activate.summary =
            "No direct owner call observed for value-insensitive seam".to_string();
        both.evidence.related_tests = Vec::new();
        let reason = route_not_ready_reason(&both, "repair route not ready", &missing, root);
        assert!(
            reason.contains("--kind predicate") && !reason.contains("closest related test"),
            "{reason}"
        );

        // Negative: a test that already calls the owner means the gap is real.
        let direct = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
        let reason = route_not_ready_reason(&direct, "repair route not ready", &missing, root);
        assert!(!reason.contains("--kind predicate"), "{reason}");

        // Negative: another missing fact still keeps the bare label.
        let mut more = missing.clone();
        more.push("safe test target".to_string());
        let reason = route_not_ready_reason(&none, "repair route not ready", &more, root);
        assert!(!reason.contains("--kind predicate"), "{reason}");
    }

    /// #11466: an opaque seam with no related test still names why the path is
    /// unresolved from the reach summary (trait dispatch, macro), without
    /// leaking ripr's own "no gap is reported" tail.
    #[test]
    fn opaque_reach_without_related_tests_quotes_the_dispatch_detail() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        use crate::domain::{Confidence, StageEvidence, StageState};
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new("/repo");
        let mut entry = gate_entry(SeamGripClass::Opaque, Vec::new());
        entry.evidence.reach = StageEvidence::new(
            StageState::Opaque,
            Confidence::Low,
            "Reach unresolved (rust_trait_dispatch_unresolved): `fmt` is a trait method of `Comparator`, which operators, formatting and generic calls run without naming it; test `test` (tests/test_autotrait.rs:6) uses `Comparator`. ripr does not trace trait dispatch, so no gap is reported",
        );
        let refusal = repair_start_refusal_for_entry(root, &entry, policy)
            .ok_or("an opaque seam must be refused")?;
        assert!(
            refusal
                .reason
                .contains("`fmt` is a trait method of `Comparator`")
                && refusal.reason.contains("tests/test_autotrait.rs:6")
                && !refusal.reason.contains("no gap is reported")
                && !refusal.reason.contains("does not trace trait dispatch"),
            "{}",
            refusal.reason
        );

        // Negative: a summary that is not an unresolved-reach sentence stays bare.
        let mut bare = gate_entry(SeamGripClass::Opaque, Vec::new());
        bare.evidence.reach =
            StageEvidence::new(StageState::Opaque, Confidence::Low, "something else");
        let refusal = repair_start_refusal_for_entry(root, &bare, policy)
            .ok_or("an opaque seam must be refused")?;
        assert!(
            !refusal.reason.contains("ripr found that"),
            "{}",
            refusal.reason
        );
        Ok(())
    }

    /// #11466: a predicate seam whose only blocker is the missing test module
    /// names the stub route (it adds the module); another blocker still keeps
    /// the bare label.
    #[test]
    fn module_only_blocker_names_the_predicate_stub_route() -> Result<(), String> {
        use crate::analysis::new_test_target::{NewTestProposalBlocker, NewTestTargetAdmission};
        use crate::analysis::seams::SeamGripClass;
        let root = RefusalRoot::named(Path::new("/repo"));
        let mut entry = gate_entry(SeamGripClass::Ungripped, Vec::new());
        entry.evidence.new_test_target = Some(NewTestTargetAdmission {
            blocker: Some(NewTestProposalBlocker::NoTestModule),
            ..NewTestTargetAdmission::default()
        });
        let blocked = entry
            .evidence
            .new_test_target
            .as_ref()
            .and_then(|admission| admission.missing_reason())
            .ok_or("the module blocker must name a missing reason")?;
        let only_target = vec![
            crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE.to_string(),
            blocked.clone(),
        ];
        let reason = route_not_ready_reason(&entry, "repair route not ready", &only_target, root);
        assert!(
            reason.contains("--at src/pricing.rs:88 --kind predicate")
                && reason.contains("no test module yet"),
            "{reason}"
        );

        // Negative: an unrelated extra fact keeps the bare label.
        let mut more = only_target.clone();
        more.push("incomplete evidence stage: propagation".to_string());
        let reason = route_not_ready_reason(&entry, "repair route not ready", &more, root);
        assert!(!reason.contains("--kind predicate"), "{reason}");

        // Negative: an empty list without the module blocker names no route.
        let plain = gate_entry(SeamGripClass::Ungripped, Vec::new());
        let reason = route_not_ready_reason(&plain, "repair route not ready", &[], root);
        assert!(!reason.contains("--kind predicate"), "{reason}");
        Ok(())
    }

    /// #11895: when the only missing fact is the test input that reaches the
    /// owner and no test calls the owner directly, the stub's own call supplies
    /// it, so the predicate stub route is named; a direct caller or a second
    /// missing fact keeps it out.
    #[test]
    fn owner_call_gap_alone_names_the_predicate_stub_route() {
        use crate::analysis::seams::SeamGripClass;
        let root = RefusalRoot::named(Path::new("/repo"));
        let activation = vec!["incomplete evidence stage: activation".to_string()];

        let none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
        let reason = route_not_ready_reason(&none, "repair route not ready", &activation, root);
        assert!(
            reason.contains("--at src/pricing.rs:88 --kind predicate"),
            "{reason}"
        );

        // Negatives: a direct caller keeps the gap (the stub would not close
        // it), and another missing fact means the stub alone is not enough.
        let direct = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
        let reason = route_not_ready_reason(&direct, "repair route not ready", &activation, root);
        assert!(!reason.contains("ripr agent stub"), "{reason}");
        let mut more = activation.clone();
        more.push("incomplete evidence stage: propagation".to_string());
        let reason = route_not_ready_reason(&none, "repair route not ready", &more, root);
        assert!(!reason.contains("ripr agent stub"), "{reason}");
        let mut target = activation.clone();
        target.push(crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE.to_string());
        let reason = route_not_ready_reason(&none, "repair route not ready", &target, root);
        assert!(!reason.contains("ripr agent stub"), "{reason}");
    }

    /// #11895: the return-value and error-path stubs are named too when the
    /// owner-call gap is the only missing fact; a direct caller or a seam kind
    /// with no stub kind keeps them out.
    #[test]
    fn owner_call_gap_alone_names_the_return_and_error_stub_routes() {
        use crate::analysis::seams::{
            ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
        };
        let root = RefusalRoot::named(Path::new("/repo"));
        let activation = vec!["incomplete evidence stage: activation".to_string()];
        let build = |kind, required, related: Vec<_>| {
            let mut entry = gate_entry(SeamGripClass::ActivationUnknown, related);
            entry.seam = RepoSeam::new(
                "src/pricing.rs",
                "pricing::discounted_total",
                kind,
                42,
                88,
                "changed value",
                required,
                ExpectedSink::ReturnValue,
            );
            entry
        };
        let ret_required = || RequiredDiscriminator::ReturnValue {
            description: "changed value".to_string(),
        };

        let ret = build(SeamKind::ReturnValue, ret_required(), Vec::new());
        let reason = route_not_ready_reason(&ret, "repair route not ready", &activation, root);
        assert!(
            reason.contains("--at src/pricing.rs:88 --kind return_value"),
            "{reason}"
        );

        let err = build(
            SeamKind::ErrorVariant,
            RequiredDiscriminator::ErrorVariant {
                variant: "Bad".to_string(),
            },
            Vec::new(),
        );
        let reason = route_not_ready_reason(&err, "repair route not ready", &activation, root);
        assert!(reason.contains("--kind error_path"), "{reason}");

        // Negatives: a direct caller keeps the gap, and a second missing fact
        // keeps the stub out.
        let direct = build(
            SeamKind::ReturnValue,
            ret_required(),
            vec![weak_related_test()],
        );
        let reason = route_not_ready_reason(&direct, "repair route not ready", &activation, root);
        assert!(!reason.contains("ripr agent stub"), "{reason}");
        let mut more = activation.clone();
        more.push("incomplete evidence stage: propagation".to_string());
        let reason = route_not_ready_reason(&ret, "repair route not ready", &more, root);
        assert!(!reason.contains("ripr agent stub"), "{reason}");
    }

    /// #11466: a propagation/observation-unknown seam that a test already runs
    /// names that test; a seam no test calls directly, or a class past the
    /// unknown stages, stays bare.
    #[test]
    fn unknown_stage_refusal_names_the_test_that_runs_the_code() {
        use crate::analysis::seams::SeamGripClass;
        let root = RefusalRoot::named(Path::new("/repo"));
        let missing = vec!["incomplete evidence stage: propagation".to_string()];

        let entry = gate_entry(SeamGripClass::PropagationUnknown, vec![weak_related_test()]);
        let reason = route_not_ready_reason(&entry, "repair route not ready", &missing, root);
        assert!(
            reason.contains("`at_threshold_runs` (tests/pricing.rs:12) calls this code"),
            "{reason}"
        );

        // The refusal's own pick wins: a direct owner call listed after a
        // helper call is the one named, and other unknown stages name it too.
        let mut helper = weak_related_test();
        helper.test_name = "via_helper".to_string();
        helper.relation_reason = crate::domain::RelationReason::HelperOwnerCall;
        for class in [
            SeamGripClass::ObservationUnknown,
            SeamGripClass::DiscriminationUnknown,
        ] {
            let both = gate_entry(class, vec![helper.clone(), weak_related_test()]);
            let reason = route_not_ready_reason(&both, "repair route not ready", &missing, root);
            assert!(reason.contains("`at_threshold_runs`"), "{reason}");
            assert!(!reason.contains("`via_helper`"), "{reason}");
        }

        // Negatives: no related test, a non-reaching relation, another class.
        let none = gate_entry(SeamGripClass::PropagationUnknown, Vec::new());
        let reason = route_not_ready_reason(&none, "repair route not ready", &missing, root);
        assert!(!reason.contains("calls this code"), "{reason}");
        let mut weak = weak_related_test();
        weak.relation_reason = crate::domain::RelationReason::SameModule;
        let same_module = gate_entry(SeamGripClass::PropagationUnknown, vec![weak]);
        let reason = route_not_ready_reason(&same_module, "repair route not ready", &missing, root);
        assert!(!reason.contains("calls this code"), "{reason}");
        let weakly = gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
        let reason = route_not_ready_reason(&weakly, "repair route not ready", &missing, root);
        assert!(!reason.contains("calls this code"), "{reason}");
    }

    /// Activation-unknown seam that a test calls directly: the refusal names
    /// that test and says its input may not reach the changed branch. A weaker
    /// relation, or a seam with no related test, names nothing.
    #[test]
    fn activation_unknown_with_a_direct_call_names_the_calling_test() {
        use crate::analysis::seams::SeamGripClass;
        let root = RefusalRoot::named(Path::new("/repo"));
        let missing = vec!["incomplete evidence stage: activation".to_string()];

        let entry = gate_entry(SeamGripClass::ActivationUnknown, vec![weak_related_test()]);
        let reason = route_not_ready_reason(&entry, "repair route not ready", &missing, root);
        assert!(
            reason.contains("`at_threshold_runs` (tests/pricing.rs:12) calls this code")
                && reason.contains("its input reaches the changed branch"),
            "{reason}"
        );

        // A weaker relation listed before the direct caller never wins.
        let mut via_helper = weak_related_test();
        via_helper.test_name = "via_helper".to_string();
        via_helper.relation_reason = crate::domain::RelationReason::HelperOwnerCall;
        let both = gate_entry(
            SeamGripClass::ActivationUnknown,
            vec![via_helper, weak_related_test()],
        );
        let reason = route_not_ready_reason(&both, "repair route not ready", &missing, root);
        assert!(reason.contains("`at_threshold_runs`"), "{reason}");
        assert!(!reason.contains("`via_helper`"), "{reason}");

        // Negatives: a weaker relation and no related test.
        let mut weak = weak_related_test();
        weak.relation_reason = crate::domain::RelationReason::HelperOwnerCall;
        let helper = gate_entry(SeamGripClass::ActivationUnknown, vec![weak]);
        let reason = route_not_ready_reason(&helper, "repair route not ready", &missing, root);
        assert!(!reason.contains("calls this code"), "{reason}");
        let none = gate_entry(SeamGripClass::ActivationUnknown, Vec::new());
        let reason = route_not_ready_reason(&none, "repair route not ready", &missing, root);
        assert!(!reason.contains("calls this code"), "{reason}");
    }

    /// #11466: a return-value or error-path seam whose only blocker is the
    /// missing test module names its stub route too (the stub adds the module);
    /// a seam kind with no stub kind stays bare.
    #[test]
    fn module_only_blocker_names_the_return_and_error_stub_routes() -> Result<(), String> {
        use crate::analysis::new_test_target::{NewTestProposalBlocker, NewTestTargetAdmission};
        use crate::analysis::seams::{
            ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
        };
        let root = RefusalRoot::named(Path::new("/repo"));
        let build = |kind, required| {
            let mut entry = gate_entry(SeamGripClass::Ungripped, Vec::new());
            entry.seam = RepoSeam::new(
                "src/pricing.rs",
                "pricing::discounted_total",
                kind,
                42,
                88,
                "changed value",
                required,
                ExpectedSink::ReturnValue,
            );
            entry.evidence.new_test_target = Some(NewTestTargetAdmission {
                blocker: Some(NewTestProposalBlocker::NoTestModule),
                ..NewTestTargetAdmission::default()
            });
            entry
        };
        let only_target = |entry: &crate::analysis::ClassifiedSeam| -> Result<Vec<String>, String> {
            let blocked = entry
                .evidence
                .new_test_target
                .as_ref()
                .and_then(|admission| admission.missing_reason())
                .ok_or("the module blocker must name a missing reason")?;
            Ok(vec![
                crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE.to_string(),
                blocked,
            ])
        };

        let ret = build(
            SeamKind::ReturnValue,
            RequiredDiscriminator::ReturnValue {
                description: "changed value".to_string(),
            },
        );
        let missing = only_target(&ret)?;
        let reason = route_not_ready_reason(&ret, "repair route not ready", &missing, root);
        assert!(
            reason.contains("--at src/pricing.rs:88 --kind return_value")
                && reason.contains("no test module yet"),
            "{reason}"
        );

        let err = build(
            SeamKind::ErrorVariant,
            RequiredDiscriminator::ErrorVariant {
                variant: "Bad".to_string(),
            },
        );
        let missing = only_target(&err)?;
        let reason = route_not_ready_reason(&err, "repair route not ready", &missing, root);
        assert!(reason.contains("--kind error_path"), "{reason}");

        // Negatives: another missing fact keeps the bare label, and a seam
        // kind without a stub kind names no route.
        let mut more = only_target(&ret)?;
        more.push("incomplete evidence stage: propagation".to_string());
        let reason = route_not_ready_reason(&ret, "repair route not ready", &more, root);
        assert!(!reason.contains("ripr agent stub"), "{reason}");
        // Negative: no module blocker and nothing missing names no route.
        let mut plain = build(
            SeamKind::ReturnValue,
            RequiredDiscriminator::ReturnValue {
                description: "changed value".to_string(),
            },
        );
        plain.evidence.new_test_target = None;
        let reason = route_not_ready_reason(&plain, "repair route not ready", &[], root);
        assert!(!reason.contains("ripr agent stub"), "{reason}");
        let field = build(
            SeamKind::SideEffect,
            RequiredDiscriminator::Effect {
                sink: "log".to_string(),
            },
        );
        let missing = only_target(&field)?;
        let reason = route_not_ready_reason(&field, "repair route not ready", &missing, root);
        assert!(!reason.contains("--kind return_value"), "{reason}");
        assert!(!reason.contains("--kind error_path"), "{reason}");
        Ok(())
    }

    /// #10622: a predicate boundary whose only missing evidence is the
    /// boundary discriminator names the concrete manual route — the
    /// predicate stub derives the boundary input from the changed
    /// comparison — instead of leaving the reader at the jargon dead end.
    /// A seam that also misses a safe test target keeps the bare label:
    /// the stub alone would not ready that route.
    #[test]
    fn boundary_only_not_ready_names_the_stub_route() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let config = crate::config::RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new("/repo");

        let targeted = crate::analysis::test_grip_evidence::RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "it_works".to_string(),
            file: std::path::PathBuf::from("src/lib.rs"),
            line: 14,
            test_target: Some(
                crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                    "it_works",
                    std::path::Path::new("src/lib.rs"),
                    14,
                ),
            ),
            oracle_kind: crate::domain::OracleKind::RelationalCheck,
            oracle_strength: crate::domain::OracleStrength::Weak,
            evidence_summary: "relational assertion".to_string(),
            relation_reason: crate::domain::RelationReason::DirectOwnerCall,
            relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
        };
        let mut boundary_only = gate_entry(SeamGripClass::WeaklyGripped, vec![targeted.clone()]);
        // Activation not observed: the boundary input is what is missing, so
        // the stub route applies (an observed boundary is #10683, below).
        boundary_only.evidence.activate = crate::domain::StageEvidence::new(
            crate::domain::StageState::Unknown,
            crate::domain::Confidence::Low,
            "test stage",
        );
        let refusal = repair_start_refusal_for_entry(root, &boundary_only, policy)
            .ok_or("a boundary-only not-ready seam must be refused")?;
        // `/repo` gains a drive on Windows and is console-quoted when it needs
        // it, so the expected root goes through the same binding the refusal
        // prints.
        let printed_root = shell_arg(&bound_root(&root.to_string_lossy()));
        assert!(
            refusal.reason.contains(&format!(
                "ripr agent stub --root {printed_root} --at src/pricing.rs:88 --kind predicate"
            )) && refusal
                .reason
                .contains("--kind predicate` for a fill-in skeleton, then rerun `ripr repair`"),
            "{}",
            refusal.reason
        );

        // Control: a seam that also misses a safe test target names no stub
        // route, because the skeleton alone would not ready that route.
        let also_missing_target =
            gate_entry(SeamGripClass::WeaklyGripped, vec![weak_related_test()]);
        let bare = repair_start_refusal_for_entry(root, &also_missing_target, policy)
            .ok_or("a target-missing not-ready seam must be refused")?;
        assert!(!bare.reason.contains("--kind predicate"), "{}", bare.reason);

        // #10683: activation observed and only a weak oracle on an admitted
        // direct test: reuse `check`'s wording, name that test, no stub route
        // and no internal jargon. Eligibility stays fail-closed.
        let mut observed = gate_entry(SeamGripClass::WeaklyGripped, vec![targeted.clone()]);
        // The discriminate stage grades the oracle weak (finding-side parity).
        observed.evidence.discriminate = crate::domain::StageEvidence::new(
            crate::domain::StageState::Weak,
            crate::domain::Confidence::High,
            "Only relational oracle found",
        );
        assert!(!repair_packet_eligibility(&observed).eligible());
        let refusal = repair_start_refusal_for_entry(root, &observed, policy)
            .ok_or("a weak-oracle boundary seam must be refused")?;
        assert_eq!(
            refusal.reason,
            format!(
                "repair route not ready: {} Related test: src/lib.rs:14 it_works",
                crate::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP
            )
        );
        assert!(
            !refusal.reason.contains("producer-owned")
                && !refusal.reason.contains("agent stub")
                && !refusal.reason.contains("boundary test"),
            "{}",
            refusal.reason
        );

        // Discriminating negative: a credited strong oracle elsewhere is a
        // different gap, so the weak-oracle wording must not apply.
        let mut not_weak = observed.clone();
        not_weak.evidence.discriminate = crate::domain::StageEvidence::new(
            crate::domain::StageState::Unknown,
            crate::domain::Confidence::Low,
            "test stage",
        );
        assert!(super::weak_oracle_guidance(&observed).is_some());
        assert!(super::weak_oracle_guidance(&not_weak).is_none());
        // Several related tests: the boundary observer is ambiguous.
        let mut two = observed.clone();
        let mut other = targeted.clone();
        other.test_name = "other".to_string();
        two.evidence.related_tests.push(std::sync::Arc::new(other));
        assert!(super::weak_oracle_guidance(&two).is_none());

        let mut strong = targeted;
        strong.test_name = "pinned".to_string();
        strong.oracle_strength = crate::domain::OracleStrength::Strong;
        let mixed = gate_entry(
            SeamGripClass::WeaklyGripped,
            vec![weak_related_test(), strong],
        );
        assert!(super::weak_oracle_guidance(&mixed).is_none());
        Ok(())
    }

    /// A real (non-test-open) gate over a root with no usable workspace never
    /// admits a seam it cannot find.
    #[test]
    fn the_real_gate_does_not_admit_a_seam_it_cannot_find() -> Result<(), String> {
        let gate = RepairStartGate::real(Path::new("/nonexistent-ripr-gate-root"));
        let refusal = gate
            .check("seam-1")
            .ok_or("an unfindable seam must not be admitted")?;
        assert_eq!(refusal.kind, RefusalKind::Unverified);
        let unnamed = gate
            .check_optional(None)
            .ok_or("a start naming no seam must not be admitted")?;
        let note = repair_start_withheld_note("/repo", "", &unnamed);
        assert!(
            note.contains("the recorded start") && !note.contains("seam ``"),
            "{note}"
        );
        Ok(())
    }

    /// #8728 follow-up: the displayed reason list bounds at three, but the
    /// disclosed total counts distinct reasons across the whole inventory.
    /// A fourth reason repeated by later seams must not inflate the total:
    /// A, B, C, D, D has exactly one omitted distinct reason.
    #[test]
    fn no_eligible_reasons_total_dedups_repeated_omitted_reasons() {
        let (reasons, total) =
            collect_no_eligible_reasons(["a", "b", "c", "d", "d", "a", "e", "e", "e"].into_iter());
        assert_eq!(
            reasons,
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );
        assert_eq!(total, 5, "five distinct reasons, not one per seam");
    }

    /// #15615: a changed spot is listed ahead of the outside counts, which
    /// collapse into one summary row when the rows overflow the cap. The
    /// fully changed-first control shows that ordering alone would push the
    /// outside counts into the remainder instead.
    #[test]
    fn no_eligible_reasons_list_the_changed_spot_before_outside_counts() {
        let rows = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let outside_rows = rows(&[
            "2 repairable outside",
            "4 blocked outside",
            "3 noticed outside",
        ]);
        let outside = OutsideCounts {
            repairable: 2,
            blocked: 4,
            noticed: 3,
        };
        let (listed, total) =
            order_no_eligible_reasons(&[], &rows(&["changed at :12"]), &outside_rows, outside);
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert_eq!(listed[0], "changed at :12");
        assert_eq!(
            listed[1],
            "outside your changed lines, 2 repairable spots are not offered, 4 cannot start a repair and 3 are already noticed by existing tests; they are not listed, since that says nothing about your change (to repair an outside spot anyway, pass its id: `ripr repair <seam-id>`)"
        );
        assert_eq!(total, 2, "nothing is hidden behind a remainder");

        // Changed detail past the cap: two changed rows and the summary are
        // listed, and the third changed row is the remainder.
        let (listed, total) = order_no_eligible_reasons(
            &[],
            &rows(&["changed at :11", "changed at :19", "changed at :27"]),
            &outside_rows,
            outside,
        );
        assert_eq!(listed[..2], rows(&["changed at :11", "changed at :19"]));
        assert!(
            listed[2].starts_with("outside your changed lines, "),
            "{listed:?}"
        );
        assert_eq!(total, 4);

        // Rows that fit keep their own wording, changed first.
        let (listed, total) = order_no_eligible_reasons(
            &[],
            &rows(&["changed at :12"]),
            &rows(&["3 noticed outside"]),
            OutsideCounts {
                noticed: 3,
                ..OutsideCounts::default()
            },
        );
        assert_eq!(listed, rows(&["changed at :12", "3 noticed outside"]));
        assert_eq!(total, 2);

        // Without a changed row the outside rows keep the plain cap.
        let (listed, total) = order_no_eligible_reasons(&[], &[], &outside_rows, outside);
        assert_eq!(listed, outside_rows);
        assert_eq!(total, 3);
    }

    fn awaiting(
        id_tail: char,
        seam: &str,
        head: &str,
        created: u64,
    ) -> Result<RepairAttemptManifest, String> {
        Ok(RepairAttemptManifest {
            schema_version: crate::app::repair_attempt::REPAIR_ATTEMPT_SCHEMA_VERSION.to_string(),
            kind: "repair_attempt".to_string(),
            repair_attempt_id: RepairAttemptId::parse(format!(
                "repair-attempt-{}",
                id_tail.to_string().repeat(24)
            ))?,
            state: RepairAttemptState::AwaitingEdit,
            root: ".".to_string(),
            store: None,
            repository_head: head.to_string(),
            producer_version: "test".to_string(),
            seam_id: seam.to_string(),
            gap_binding: None,
            created_unix_ms: created,
            artifacts: Vec::new(),
            next_command: format!("ripr agent repair --root . --attempt {id_tail} --phase after"),
            limitations: Vec::new(),
            non_claims: Vec::new(),
            after: None,
            focused_receipt_evaluation: None,
            last_after_refusal: None,
            after_refusal_count: 0,
            after_refusal_history: Vec::new(),
            terminal_artifacts: Vec::new(),
        })
    }

    fn tally_of(
        attempts: &[(char, RepairAttemptState, u64, bool)],
    ) -> Result<ContinueTally, String> {
        let mut tally = ContinueTally::default();
        for (tail, state, created, bound) in attempts {
            let mut manifest = awaiting(*tail, "seam1", "head1", *created)?;
            manifest.state = state.clone();
            if *bound {
                manifest
                    .artifacts
                    .push(crate::app::repair_attempt::RepairAttemptArtifact {
                        role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
                        path: "binding.json".to_string(),
                        sha256: "0".repeat(64),
                        bytes: 2,
                    });
            }
            tally.add(&manifest);
        }
        Ok(tally)
    }

    /// #11597: the implicit already-complete route is open only when the
    /// newest creation time is unique and finished, with no prepared,
    /// trust-bound or eligible attempt anywhere in the store.
    #[test]
    fn implicit_already_complete_is_fail_closed_on_every_other_attempt() -> Result<(), String> {
        use RepairAttemptState::{AwaitingEdit, Failed, Prepared, ReadyToFinish};
        let id = |tail: char| format!("repair-attempt-{}", tail.to_string().repeat(24));
        // Positive: a lone newest finished attempt, older terminal ones ignored.
        let open = tally_of(&[('a', Failed, 1, false), ('b', ReadyToFinish, 2, false)])?;
        assert_eq!(
            open.already_complete_candidate()
                .map(|id| id.as_str().to_string()),
            Some(id('b'))
        );
        // Tied newest creation times: no attempt is the newest.
        let tied = tally_of(&[
            ('a', ReadyToFinish, 5, false),
            ('b', ReadyToFinish, 5, false),
        ])?;
        assert!(tied.already_complete_candidate().is_none());
        // A newer prepared attempt is the newest and not finished.
        let newer_prepared =
            tally_of(&[('a', ReadyToFinish, 1, false), ('b', Prepared, 2, false)])?;
        assert!(newer_prepared.already_complete_candidate().is_none());
        // An older prepared attempt still blocks the report.
        let older_prepared =
            tally_of(&[('a', Prepared, 1, false), ('b', ReadyToFinish, 2, false)])?;
        assert!(older_prepared.already_complete_candidate().is_none());
        // An older trust-bound attempt blocks it too.
        let older_bound =
            tally_of(&[('a', AwaitingEdit, 1, true), ('b', ReadyToFinish, 2, false)])?;
        assert_eq!(older_bound.trust_bound, 1);
        assert!(older_bound.already_complete_candidate().is_none());
        // An older eligible awaiting attempt means continue proceeds instead.
        let older_eligible = tally_of(&[
            ('a', AwaitingEdit, 1, false),
            ('b', ReadyToFinish, 2, false),
        ])?;
        assert!(older_eligible.already_complete_candidate().is_none());
        Ok(())
    }

    #[test]
    fn reuse_picks_the_newest_awaiting_attempt_for_the_same_seam_and_head() -> Result<(), String> {
        let older = awaiting('a', "seam1", "head1", 10)?;
        let newer = awaiting('b', "seam1", "head1", 20)?;
        let picked = pick_reusable_attempt([&older, &newer].into_iter(), "seam1", "head1");
        assert_eq!(
            picked.map(|attempt| attempt.attempt_id),
            Some(newer.repair_attempt_id.as_str().to_string())
        );
        Ok(())
    }

    #[test]
    fn reuse_ignores_other_seams_other_heads_and_non_awaiting_states() -> Result<(), String> {
        let other_seam = awaiting('a', "seam2", "head1", 10)?;
        let other_head = awaiting('b', "seam1", "head0", 10)?;
        let mut finished = awaiting('c', "seam1", "head1", 10)?;
        finished.state = RepairAttemptState::ReadyToFinish;
        let mut failed = awaiting('d', "seam1", "head1", 10)?;
        failed.state = RepairAttemptState::Failed;
        assert!(
            pick_reusable_attempt(
                [&other_seam, &other_head, &finished, &failed].into_iter(),
                "seam1",
                "head1"
            )
            .is_none()
        );
        Ok(())
    }

    /// #8726: an attempt that spent its after-phase retry budget refuses its
    /// after phase, so a repeated repair must start a fresh attempt instead of
    /// resuming it. An older attempt still within budget remains reusable.
    #[test]
    fn reuse_skips_an_attempt_that_spent_its_retry_budget() -> Result<(), String> {
        let mut spent = awaiting('a', "seam1", "head1", 20)?;
        spent.after_refusal_count = crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET;
        assert!(pick_reusable_attempt([&spent].into_iter(), "seam1", "head1").is_none());
        let within = awaiting('b', "seam1", "head1", 10)?;
        let picked = pick_reusable_attempt([&spent, &within].into_iter(), "seam1", "head1");
        assert_eq!(
            picked.map(|attempt| attempt.attempt_id),
            Some(within.repair_attempt_id.as_str().to_string())
        );
        Ok(())
    }

    /// RIPR-SPEC-0310: only TypeScript has a gap-bound verify route; Python
    /// keeps the plain manual route of #9102.
    #[test]
    fn terminal_reason_names_gap_bound_verify_only_for_typescript() {
        let typescript = no_seam_inventory_reason("TypeScript", "src/pricing.ts");
        assert!(
            typescript.contains("--format check-findings-json"),
            "{typescript}"
        );
        assert!(typescript.contains("--gap-id"), "{typescript}");
        let python = no_seam_inventory_reason("Python", "pricing/core.py");
        assert!(!python.contains("check-findings-json"), "{python}");
        assert!(
            python.contains("run the printed verify command"),
            "{python}"
        );
    }

    /// #11619: the check screen's plain terminal reason keeps the same route
    /// and verify pointers as the shared reason and only swaps jargon, so the
    /// repair, agent and JSON surfaces stay on the shared wording.
    #[test]
    fn plain_terminal_reason_swaps_only_jargon() {
        for (language, file) in [
            ("TypeScript", "src/pricing.ts"),
            ("Python", "pricing/core.py"),
        ] {
            let shared = no_seam_inventory_reason(language, file);
            let plain = no_seam_inventory_reason_plain(language, file);
            assert!(shared.contains("seam inventory") && shared.contains("discriminator"));
            assert!(
                !plain.contains("seam") && !plain.contains("discriminator"),
                "{plain}"
            );
            assert_eq!(
                plain,
                shared
                    .replace("seam inventory", "spot list")
                    .replace("no seam to start", "no spot to start")
                    .replace("missing discriminator", "missing check"),
                "plain wording drifted from the shared route"
            );
        }
    }

    /// #9102: a canonical gap id or preview finding id of a routed non-Rust
    /// language is a terminal state of the delegated loop, named by the
    /// typed language wire string.
    #[test]
    fn non_rust_item_language_names_gap_and_preview_probe_ids() {
        let cases = [
            (
                "gap:python:pricing/core.py:bulk_discount_rate:predicate_boundary:predicate:units>=20",
                Some("Python"),
            ),
            (
                "probe:pricing_core.py:python_preview:6705c5d5",
                Some("Python"),
            ),
            (
                "repo-probe:src_discount.ts:typescript_preview:2396aec1",
                Some("TypeScript"),
            ),
            (
                "gap:typescript:typescript_preview:2396aec1",
                Some("TypeScript"),
            ),
            // Discriminating negatives: Rust ids, stale-looking ids, an
            // unknown language wire and malformed shapes stay un-named so
            // they keep the generic stale-id guidance.
            ("gap:rust:src/lib.rs:add:call_deletion:x", None),
            ("probe:src_lib.rs:12:predicate", None),
            ("probe:src_lib.rs:rust_preview:abcd1234", None),
            ("gap:cobol:legacy.cbl:run:x", None),
            ("probe:a_py:python_preview", None),
            ("probe:a.py:python_preview:abcd:extra", None),
            ("python_preview", None),
            ("seam-discount-boundary-equality", None),
        ];
        for (item, expected) in cases {
            assert_eq!(non_rust_item_language(item), expected, "item `{item}`");
        }
    }

    /// #9102: the unknown-item message for a non-Rust gap names the
    /// terminal reason and the manual route; a Rust-shaped stale id keeps
    /// the stale-id guidance and never claims the terminal reason.
    #[test]
    fn unknown_repair_item_names_terminal_reason_only_for_non_rust_items() {
        let root = Path::new("repo");
        let python = unknown_repair_item(root, "probe:pricing_core.py:python_preview:6705c5d5");
        assert!(
            python.contains("covers Rust files only")
                && python.contains("Python")
                && python.contains("not a stale id"),
            "{python}"
        );
        let rust = unknown_repair_item(root, "probe:src_lib.rs:12:predicate");
        assert!(
            rust.contains("stale or maps to no current gap")
                && !rust.contains("covers Rust files only"),
            "{rust}"
        );
    }

    /// #13791: only a scope whose routed changed files are all enabled
    /// TypeScript/Python preview files reads as preview-only; any Rust or
    /// other-language file, or a disabled adapter, keeps the generic
    /// wording.
    #[test]
    fn preview_only_scope_languages_requires_every_routed_file_to_be_enabled_preview() {
        use crate::domain::LanguageId::{Python, Rust, TypeScript};
        use std::path::PathBuf;
        let files = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        let all = [Rust, TypeScript, Python];
        assert_eq!(
            preview_only_scope_languages(&files(&["src/a.ts", "README.md", "t/a.test.ts"]), &all),
            vec!["TypeScript"]
        );
        assert_eq!(
            preview_only_scope_languages(&files(&["b.py", "a.ts"]), &all),
            vec!["Python", "TypeScript"]
        );
        assert_eq!(
            preview_only_scope_languages(&files(&["web/app.js", "web/a.mjs"]), &all),
            vec!["JavaScript"]
        );
        assert_eq!(
            preview_only_scope_languages(&files(&["web/app.js", "src/a.ts"]), &all),
            vec!["JavaScript", "TypeScript"]
        );
        for (scope, enabled) in [
            (files(&["src/a.ts", "src/lib.rs"]), &all[..]),
            (files(&["src/lib.rs"]), &all[..]),
            (files(&["lib/Pricing.pm", "a.py"]), &all[..]),
            (files(&["src/a.ts"]), &[Rust][..]),
            (files(&["README.md"]), &all[..]),
            (Vec::new(), &all[..]),
        ] {
            assert!(
                preview_only_scope_languages(&scope, enabled).is_empty(),
                "{scope:?} under {enabled:?} must not read as preview-only"
            );
        }
    }

    /// #13571: only a scope whose routed files are all Python, with Python
    /// not enabled, reads as disabled-Python; enabled Python, any other
    /// routed language, or no routed file stays empty.
    #[test]
    fn disabled_python_scope_languages_requires_all_routed_python_and_disabled() {
        use crate::domain::LanguageId::{Python, Rust, TypeScript};
        use std::path::PathBuf;
        let files = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(
            disabled_python_scope_languages(
                &files(&["lib/pricing.py", "README.md", "t/test_pricing.py"]),
                &[Rust]
            ),
            vec!["Python"]
        );
        for (scope, enabled) in [
            (files(&["lib/pricing.py"]), &[Rust, Python][..]),
            (files(&["lib/pricing.py", "src/lib.rs"]), &[Rust][..]),
            (files(&["lib/pricing.py", "src/a.ts"]), &[Rust][..]),
            (files(&["lib/pricing.py", "lib/Pricing.pm"]), &[Rust][..]),
            (files(&["web/app.js"]), &[Rust][..]),
            (files(&["README.md"]), &[Rust][..]),
            (Vec::new(), &[Rust][..]),
            (files(&["src/a.ts"]), &[Rust, TypeScript][..]),
        ] {
            assert!(
                disabled_python_scope_languages(&scope, enabled).is_empty(),
                "{scope:?} under {enabled:?} must not read as disabled-Python"
            );
        }
    }

    /// #13791: the route names `check --format agent` first (the remedy a
    /// refusal envelope derives) and the gap-bound start only conditionally.
    #[test]
    fn preview_seam_route_names_check_agent_first_and_the_start_conditionally() {
        let route = preview_seam_route(
            Path::new("repo"),
            PreviewCheckInput::Base("main"),
            &["TypeScript"],
        );
        assert!(
            route.starts_with("run `ripr check --root ")
                && route.contains(" --base main --format agent` for its findings")
                && route.contains("when that prints a `ripr agent repair --gap-id <gap> --base main --phase before` start")
                && route.contains("no seam exists for TypeScript preview code")
                && route.contains("covers Rust files only")
                && !route.contains("current config")
                && !route.contains('\n'),
            "{route}"
        );
        let unbased =
            preview_seam_route(Path::new("repo"), PreviewCheckInput::Default, &["Python"]);
        assert!(
            unbased.starts_with("run `ripr check --root ")
                && unbased.contains("repo --format agent` for its findings")
                && unbased.contains("--base <base> --phase before"),
            "{unbased}"
        );
    }

    /// #13791 review: a saved-patch brief's route replays that patch with
    /// `--diff <absolute path>` (never `--base`), and a `--files` brief's
    /// route says the current diff need not match the selection.
    #[test]
    fn preview_seam_route_replays_a_saved_patch_and_qualifies_a_files_scope() {
        let diff = Path::new("/work/repo dir/change.diff");
        let route = preview_seam_route(
            Path::new("repo"),
            PreviewCheckInput::Diff(diff),
            &["TypeScript"],
        );
        let expected = preview_check_command(Path::new("repo"), PreviewCheckInput::Diff(diff));
        assert!(
            route.starts_with(&format!("run `{expected}` for its findings"))
                && expected.ends_with(&format!(
                    " --diff {} --format agent",
                    shell_arg(&bound_root("/work/repo dir/change.diff"))
                ))
                && (cfg!(windows) || expected.contains(" --diff '/work/repo dir/change.diff' "))
                && !expected.contains("--base")
                && route.contains("--base <base> --phase before")
                && !route.contains('\n'),
            "{route}"
        );
        let files = preview_seam_route(
            Path::new("repo"),
            PreviewCheckInput::CurrentDiffNotFiles,
            &["Python"],
        );
        assert!(
            files.contains("repo --format agent` for the current diff's findings (that diff need not match the --files selection)")
                && !files.contains("--diff")
                && !files.contains(" --base main"),
            "{files}"
        );
        assert_eq!(
            preview_check_command(Path::new("repo"), PreviewCheckInput::Base("main")),
            preview_check_command(Path::new("repo"), PreviewCheckInput::Default)
                .replace(" --format agent", " --base main --format agent")
        );
        assert_eq!(
            preview_item_language("probe:src_a.ts:typescript_preview:abcd1234"),
            Some("TypeScript")
        );
        assert_eq!(preview_item_language("gap:python:a.py:f:x"), Some("Python"));
        assert_eq!(preview_item_language("probe:src_lib.rs:12:predicate"), None);
        assert_eq!(preview_item_language("seam-discount"), None);
    }

    #[test]
    fn reuse_refuses_a_python_trust_bound_attempt() -> Result<(), String> {
        let mut bound = awaiting('a', "seam1", "head1", 10)?;
        bound
            .artifacts
            .push(crate::app::repair_attempt::RepairAttemptArtifact {
                role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
                path: "binding.json".to_string(),
                sha256: "0".repeat(64),
                bytes: 1,
            });
        assert!(pick_reusable_attempt([&bound].into_iter(), "seam1", "head1").is_none());
        Ok(())
    }

    /// Owns a temp test root so a mid-test failure cleans up instead of
    /// leaking the directory; mirrors the facade `Fixture` guard.
    struct TempRootGuard {
        root: std::path::PathBuf,
    }

    impl Drop for TempRootGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn facts<'a>(
        eligible_ids: &'a [String],
        total_seams: usize,
        reasons: &'a [String],
        reasons_total: usize,
        start_spec: Option<&'a CommandSpec>,
    ) -> RepairStartFacts<'a> {
        RepairStartFacts {
            root_display: ".",
            eligible_ids,
            total_seams,
            ineligible_reasons: reasons,
            ineligible_reasons_total: reasons_total,
            head: Some("head1"),
            candidate_notes: &[],
            start_spec,
            change: NoEligibleChange::Other,
        }
    }

    #[test]
    fn decide_zero_visible_seams_yields_setup_outcome() -> Result<(), String> {
        match decide_repair_start(&facts(&[], 0, &[], 0, None))? {
            RepairStartDecision::NoEligible {
                total_seams,
                reasons,
                reasons_total,
                ..
            } => {
                if total_seams != 0 || !reasons.is_empty() || reasons_total != 0 {
                    return Err("setup outcome must carry zero seams".to_string());
                }
                Ok(())
            }
            RepairStartDecision::Start { .. } | RepairStartDecision::Action(..) => {
                Err("zero visible seams must not start or select".to_string())
            }
        }
    }

    #[test]
    fn decide_zero_eligible_seams_yields_limitation_outcome() -> Result<(), String> {
        let reasons = vec!["repair route not ready".to_string()];
        match decide_repair_start(&facts(&[], 2, &reasons, 1, None))? {
            RepairStartDecision::NoEligible {
                total_seams,
                reasons,
                reasons_total,
                ..
            } => {
                if total_seams != 2
                    || reasons != ["repair route not ready".to_string()]
                    || reasons_total != 1
                {
                    return Err("limitation outcome must carry the evidence".to_string());
                }
                Ok(())
            }
            RepairStartDecision::Start { .. } | RepairStartDecision::Action(..) => {
                Err("zero eligible seams must not start or select".to_string())
            }
        }
    }

    /// #8728: the bounded reason list and its total travel together, so a
    /// truncated list can disclose its remainder instead of reading as
    /// complete.
    #[test]
    fn decide_zero_eligible_carries_reason_total_for_disclosure() -> Result<(), String> {
        let reasons = vec![
            "repair route not ready".to_string(),
            "cross-language oracle visibility unresolved".to_string(),
            "repair target unresolved".to_string(),
        ];
        match decide_repair_start(&facts(&[], 5, &reasons, 5, None))? {
            RepairStartDecision::NoEligible {
                reasons,
                reasons_total,
                ..
            } => {
                if reasons.len() != 3 || reasons_total != 5 {
                    return Err(format!(
                        "bounded list must stay at three with the total beside it: {reasons:?} of {reasons_total}"
                    ));
                }
                Ok(())
            }
            RepairStartDecision::Start { .. } | RepairStartDecision::Action(..) => {
                Err("zero eligible seams must not start or select".to_string())
            }
        }
    }

    /// A single candidate without an offered command is not executable:
    /// the decision degrades to inspect, never to a start.
    #[test]
    fn decide_single_candidate_without_spec_does_not_start() -> Result<(), String> {
        let eligible = vec!["seam:demo".to_string()];
        match decide_repair_start(&facts(&eligible, 1, &[], 0, None))? {
            RepairStartDecision::Action(action, _) => {
                if action.is_executable() {
                    return Err("an unoffered candidate must not execute".to_string());
                }
                Ok(())
            }
            RepairStartDecision::Start { .. } => {
                Err("an unoffered candidate must not start".to_string())
            }
            RepairStartDecision::NoEligible { .. } => {
                Err("one eligible seam is not a zero outcome".to_string())
            }
        }
    }

    /// Several eligible seams never start: the shared selector binds a
    /// bounded choice, and the offered command is ignored for a list.
    #[test]
    fn decide_several_candidates_select_instead_of_starting() -> Result<(), String> {
        let eligible = vec!["seam:a".to_string(), "seam:b".to_string()];
        let spec = repair_start_command_spec(".", "seam:a");
        match decide_repair_start(&facts(&eligible, 2, &[], 0, Some(&spec)))? {
            RepairStartDecision::Action(action, _) => {
                if action.action_class() != NextActionClass::ChooseItem {
                    return Err("several candidates must choose, not run".to_string());
                }
                if action.is_executable() {
                    return Err("a candidate list must not be executable".to_string());
                }
                Ok(())
            }
            RepairStartDecision::Start { .. } => {
                Err("several eligible seams must not start implicitly".to_string())
            }
            RepairStartDecision::NoEligible { .. } => {
                Err("eligible seams are not a zero outcome".to_string())
            }
        }
    }

    /// One candidate with its offered command and a readable HEAD starts
    /// exactly that seam; an unreadable HEAD must not start.
    #[test]
    fn decide_single_candidate_starts_only_with_spec_and_head() -> Result<(), String> {
        let eligible = vec!["seam:demo".to_string()];
        let spec = repair_start_command_spec(".", "seam:demo");
        match decide_repair_start(&facts(&eligible, 1, &[], 0, Some(&spec)))? {
            RepairStartDecision::Start { seam_id } if seam_id == "seam:demo" => {}
            _ => return Err("one offered candidate at a fresh HEAD must start".to_string()),
        }
        let mut headless = facts(&eligible, 1, &[], 0, Some(&spec));
        headless.head = None;
        if matches!(
            decide_repair_start(&headless)?,
            RepairStartDecision::Start { .. }
        ) {
            return Err("an unreadable HEAD must not start a repair".to_string());
        }
        Ok(())
    }

    /// Every ineligibility reason keeps its own distinct, human label.
    #[test]
    fn ineligibility_labels_are_distinct_and_exact() -> Result<(), String> {
        // #9604: labels render verbatim in user-facing refusal lists, so they
        // must read as sentences, not internal-enum spellings.
        let labels = [
            (
                RepairPacketIneligibility::ClassNotHeadlineEligible,
                "ripr does not start an automatic repair for this kind of finding",
            ),
            (
                RepairPacketIneligibility::CrossLanguageOracleVisibilityUnresolved,
                "ripr cannot resolve which external-language observer would notice this gap",
            ),
            (
                RepairPacketIneligibility::CrossLanguageTestTargetUnresolved,
                "ripr cannot resolve a safe external-language test target for this gap",
            ),
            (
                RepairPacketIneligibility::RouteNotReady,
                "repair route not ready",
            ),
        ];
        for (reason, expected) in labels {
            if ineligibility_label(reason) != expected {
                return Err(format!("{reason:?} must read {expected:?}"));
            }
        }
        Ok(())
    }

    /// An ambiguous item lists at most eight seams, sorted, and counts the
    /// rest; the retry names the explicit seam form, never a pick.
    #[test]
    fn ambiguous_gap_item_sorts_and_bounds_the_listing() -> Result<(), String> {
        let root = Path::new("/ripr-task-first-root");
        let few = ambiguous_gap_item(root, "gap:x", &["seam:b", "seam:a"]);
        if !few.contains("names 2 gaps; select one explicitly: seam:a, seam:b.")
            || few.contains("more)")
        {
            return Err(format!(
                "two matches must list sorted without a tail:\n{few}"
            ));
        }
        let ids: Vec<String> = (0..10).map(|n| format!("seam:{n}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let many = ambiguous_gap_item(root, "gap:x", &refs);
        for expected in [
            "names 10 gaps",
            "seam:0, seam:1, seam:2, seam:3, seam:4, seam:5, seam:6, seam:7 (and 2 more).",
            "ripr repair <seam-id> --root",
        ] {
            if !many.contains(expected) {
                return Err(format!("bounded listing must carry {expected:?}:\n{many}"));
            }
        }
        if many.contains("seam:8") || many.contains("seam:9") {
            return Err(format!("listing must stop at eight seams:\n{many}"));
        }
        Ok(())
    }

    /// #11466: each ambiguous candidate carries its seam ID first (what the
    /// retry takes), then kind, normalized expression and owner; a long
    /// expression is cut so one line stays readable.
    #[test]
    fn ambiguous_candidates_describe_what_tells_them_apart() {
        use crate::analysis::seams::SeamGripClass;
        let entry = gate_entry(SeamGripClass::Ungripped, Vec::new());
        let text = describe_ambiguous_seam(&entry);
        assert!(
            text.starts_with(entry.seam.id().as_str())
                && text.contains("`amount >= discount_threshold`")
                && text.contains("in pricing::discounted_total"),
            "{text}"
        );
        let mut long = gate_entry(SeamGripClass::Ungripped, Vec::new());
        long.seam = crate::analysis::seams::RepoSeam::new(
            "src/pricing.rs",
            "pricing::discounted_total",
            crate::analysis::seams::SeamKind::PredicateBoundary,
            42,
            88,
            format!("a\n   {}", "b".repeat(80)),
            crate::analysis::seams::RequiredDiscriminator::BoundaryValue {
                description: "x".to_string(),
            },
            crate::analysis::seams::ExpectedSink::ReturnValue,
        );
        let text = describe_ambiguous_seam(&long);
        assert!(text.contains("`a bbbb") && text.contains("...`"), "{text}");
        assert!(!text.contains('\n'), "{text}");
    }

    /// The bound keeps the first eight matches in the order the caller supplied
    /// (analysis order), then sorts only that window for display: it is not the
    /// eight lowest IDs overall.
    #[test]
    fn ambiguous_gap_item_bounds_before_sorting() -> Result<(), String> {
        let root = Path::new("/ripr-task-first-root");
        let ids: Vec<String> = (0..10).rev().map(|n| format!("seam:{n}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let many = ambiguous_gap_item(root, "gap:x", &refs);
        let expected =
            "seam:2, seam:3, seam:4, seam:5, seam:6, seam:7, seam:8, seam:9 (and 2 more).";
        if !many.contains(expected) {
            return Err(format!(
                "the first eight supplied matches must list sorted:\n{many}"
            ));
        }
        if many.contains("seam:0") || many.contains("seam:1,") {
            return Err(format!(
                "the two omitted matches must not be listed:\n{many}"
            ));
        }
        Ok(())
    }

    /// A stale check-printed finding ID is named as stale; any other
    /// unknown item gets the plain no-seam message. Both route to pilot.
    #[test]
    fn unknown_repair_item_distinguishes_stale_finding_ids() -> Result<(), String> {
        let root = Path::new("/ripr-task-first-root");
        for item in ["probe:abc", "repo-probe:abc"] {
            let message = unknown_repair_item(root, item);
            if !message.contains("finding ID is stale or maps to no current gap")
                || !message.contains("ripr pilot --root")
            {
                return Err(format!("{item} must be named stale:\n{message}"));
            }
        }
        let plain = unknown_repair_item(root, "seam:ghost");
        if plain.contains("stale")
            || !plain.contains("repair item `seam:ghost` names no gap in the selected root")
            || !plain.contains("ripr pilot --root")
        {
            return Err(format!("plain unknown item message drifted:\n{plain}"));
        }
        Ok(())
    }

    /// An ineligible subject names item, seam and reason, states that no
    /// attempt started, and points at the seam listing.
    #[test]
    fn ineligible_repair_item_names_reason_and_no_attempt() -> Result<(), String> {
        let message = ineligible_repair_item(
            Path::new("/ripr-task-first-root"),
            "gap:x",
            "seam:y",
            "configured off",
        );
        for expected in [
            "repair item `gap:x` names gap `seam:y`",
            "not ready for an automatic repair: configured off",
            "no repair attempt was started",
            "ripr pilot --root",
        ] {
            if !message.contains(expected) {
                return Err(format!("refusal must carry {expected:?}:\n{message}"));
            }
        }
        Ok(())
    }

    /// An explicit attempt ID that is not a valid ID refuses before any
    /// store read, naming the flag; it never falls through to selection.
    #[test]
    fn explicit_invalid_attempt_id_is_refused_by_flag() -> Result<(), String> {
        let root = Path::new("/ripr-task-first-root-missing");
        match select_continue_attempt(root, Some("../escape")) {
            Err(error) if error.starts_with("continue --attempt: ") => Ok(()),
            Err(error) => Err(format!("refusal must name the flag, got: {error}")),
            Ok(_) => Err("a path-shaped attempt ID must be refused".to_string()),
        }
    }

    /// A card failure after publication names the started attempt and its
    /// recovery: the message must never imply no attempt exists.
    #[test]
    fn card_after_publish_message_names_the_started_attempt() -> Result<(), String> {
        let message = card_after_publish_message("attempt-1", "seam:demo", "ROOT", "card refused");
        for expected in [
            "repair started attempt `attempt-1`",
            "gap `seam:demo`",
            "card refused",
            "ripr status --attempt attempt-1 --root ROOT",
            "ripr continue --attempt attempt-1 --root ROOT",
        ] {
            if !message.contains(expected) {
                return Err(format!("message must carry {expected:?}:\n{message}"));
            }
        }
        for forbidden in ["failed to start", "no attempt"] {
            if message.contains(forbidden) {
                return Err(format!(
                    "message must not imply no attempt exists:\n{message}"
                ));
            }
        }
        Ok(())
    }

    /// #10698: the files check names for the commit step are exactly the
    /// tracked production files that differ from HEAD, so the printed start
    /// is never one the before phase refuses for a dirty tree.
    #[test]
    fn dirty_paths_outside_surface_mirror_the_start_premise_check() -> Result<(), String> {
        use crate::testing::fixture_git::fixture_git_ok as run_git;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("test clock failed: {error}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-task-first-dirty-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("tests"))
            .and_then(|()| std::fs::create_dir_all(root.join("src")))
            .map_err(|error| format!("create {} failed: {error}", root.display()))?;
        let root = root
            .canonicalize()
            .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))?;
        let _guard = TempRootGuard { root: root.clone() };
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        for (file, text) in [
            ("pricing.py", "x = 1\n"),
            ("tests/test_pricing.py", "y = 1\n"),
            ("tests/conftest.py", "z = 1\n"),
            ("util.py", "u = 1\n"),
            ("src/[ab].py", "g = 1\n"),
        ] {
            std::fs::write(root.join(file), text)
                .map_err(|error| format!("write {file} failed: {error}"))?;
        }
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;

        let packet = serde_json::json!({
            "packets": [{
                "seam_id": "gap-1",
                "allowed_edit_surface": ["tests/test_pricing.py"],
                "forbidden_files": ["pricing.py"],
                "recommended_test": {"file": "tests/test_pricing.py", "name": "tests/test_pricing.py::t"}
            }]
        });
        let policy =
            crate::app::repair_attempt::edit_cage_policy_from_packet(&packet.to_string(), "gap-1")?;

        // A missing repository is unknown, never a clean tree.
        let Err(_error) = dirty_paths_outside_surface(&root.join("missing"), &policy) else {
            return Err("missing repository was treated as clean".to_string());
        };

        // Clean tree: nothing to commit, so the start prints bare.
        assert!(dirty_paths_outside_surface(&root, &policy)?.is_empty());

        // The selected test file is the only dirty path the start allows.
        std::fs::write(root.join("tests/test_pricing.py"), "y = 2\n")
            .map_err(|error| format!("write test failed: {error}"))?;
        assert!(dirty_paths_outside_surface(&root, &policy)?.is_empty());
        // A second test-looking file is NOT allowed: the start refuses it.
        std::fs::write(root.join("tests/conftest.py"), "z = 2\n")
            .map_err(|error| format!("write conftest failed: {error}"))?;
        assert_eq!(
            dirty_paths_outside_surface(&root, &policy)?,
            ["tests/conftest.py"]
        );
        std::fs::write(root.join("pricing.py"), "x = 2\n")
            .map_err(|error| format!("write production failed: {error}"))?;
        run_git(&root, &["add", "pricing.py"])?;
        assert_eq!(
            dirty_paths_outside_surface(&root, &policy)?,
            ["pricing.py", "tests/conftest.py"]
        );
        // A deleted tracked production file also differs from HEAD, and the
        // start refuses it, so it is named too.
        std::fs::remove_file(root.join("util.py"))
            .map_err(|error| format!("delete util.py failed: {error}"))?;
        assert_eq!(
            dirty_paths_outside_surface(&root, &policy)?,
            ["pricing.py", "tests/conftest.py", "util.py"]
        );
        // A tracked file whose name looks like a glob is named literally.
        std::fs::write(root.join("src/[ab].py"), "g = 2\n")
            .map_err(|error| format!("write glob-named file failed: {error}"))?;
        assert_eq!(
            dirty_paths_outside_surface(&root, &policy)?,
            ["pricing.py", "src/[ab].py", "tests/conftest.py", "util.py"]
        );
        Ok(())
    }

    #[test]
    fn dirty_origin_requires_captured_revisions_and_resolvable_git() -> Result<(), String> {
        let Err(_error) = resolved_dirty_origin(Path::new("."), None) else {
            return Err("missing revisions were accepted".to_string());
        };
        let revisions = crate::analysis::AnalyzedRevisions {
            base_ref: "HEAD".to_string(),
            base_commit: Some("a".repeat(40)),
            merge_base_commit: None,
            loaded_diff_origin: None,
            head_commit: Some("b".repeat(40)),
            working_tree: true,
        };
        let Err(_error) = resolved_dirty_origin(Path::new("."), Some(&revisions)) else {
            return Err("missing origin was accepted".to_string());
        };
        Ok(())
    }

    /// #10698, #13947: the commit hint is spelled relative to the analyzed
    /// root exactly once, even when the root is a subdirectory of the
    /// repository.
    #[test]
    fn commit_hint_paths_are_relative_to_a_subdirectory_root() -> Result<(), String> {
        use crate::testing::fixture_git::fixture_git_ok as run_git;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("test clock failed: {error}"))?
            .as_nanos();
        let repo = std::env::temp_dir().join(format!(
            "ripr-task-first-subdir-hint-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(repo.join("svc"))
            .map_err(|error| format!("create {} failed: {error}", repo.display()))?;
        let repo = repo
            .canonicalize()
            .map_err(|error| format!("canonicalize {} failed: {error}", repo.display()))?;
        let _guard = TempRootGuard { root: repo.clone() };
        run_git(&repo, &["init"])?;
        run_git(
            &repo,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&repo, &["config", "user.name", "RIPR Test"])?;
        for file in ["pricing.py", "svc/pricing.py"] {
            std::fs::write(repo.join(file), "x = 1\n")
                .map_err(|error| format!("write {file} failed: {error}"))?;
        }
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        for file in ["pricing.py", "svc/pricing.py"] {
            std::fs::write(repo.join(file), "x = 2\n")
                .map_err(|error| format!("rewrite {file} failed: {error}"))?;
        }

        let packet = serde_json::json!({
            "packets": [{
                "seam_id": "gap-1",
                "allowed_edit_surface": ["tests/test_pricing.py"],
                "forbidden_files": ["pricing.py"],
                "recommended_test": {"file": "tests/test_pricing.py", "name": "tests/test_pricing.py::t"}
            }]
        });
        let policy =
            crate::app::repair_attempt::edit_cage_policy_from_packet(&packet.to_string(), "gap-1")?;

        let mut paths = dirty_paths_outside_surface(&repo.join("svc"), &policy)?;
        paths.sort();
        assert_eq!(
            paths,
            vec!["../pricing.py".to_string(), "pricing.py".to_string()],
            "the root's own file is spelled root-relative once and the repo-level namesake outside it as ../"
        );
        Ok(())
    }

    /// Implicit continue skips trust-bound awaiting attempts: the façade
    /// passes no edit authorization, so they can never continue on this
    /// route. The attempts are minted by the attempt authority itself,
    /// so the store and its commitments are exactly what production
    /// reads; only the selector's exclusion is under test.
    #[test]
    fn implicit_continue_skips_trust_bound_attempts() -> Result<(), String> {
        use crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE;
        use crate::app::repair_attempt::{
            BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
            edit_cage_policy_from_packet, write_edit_cage_baseline,
        };
        use crate::testing::fixture_git::fixture_git_ok as run_git;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("test clock failed: {error}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-task-first-trust-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("create {} failed: {error}", root.display()))?;
        let root = root
            .canonicalize()
            .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))?;
        let _guard = TempRootGuard { root: root.clone() };
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        std::fs::write(root.join("README.md"), "# test\n")
            .map_err(|error| format!("write README failed: {error}"))?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;

        let before = root.join("before.json");
        std::fs::write(&before, "{}").map_err(|error| format!("write before failed: {error}"))?;
        let binding = root.join("binding.json");
        std::fs::write(&binding, "{}").map_err(|error| format!("write binding failed: {error}"))?;
        let baseline = root.join("baseline.json");
        let policy = edit_cage_policy_from_packet(
            r#"{"seam_id":"seam:plain","allowed_edit_surface":["tests/target.rs"],"forbidden_files":[]}"#,
            "seam:plain",
        )?;
        write_edit_cage_baseline(&root, &baseline, &policy)?;
        let begin = |seam_id: &str, bound: bool| {
            let mut sources = vec![
                BeforeArtifactSource {
                    role: "before_snapshot",
                    path: &before,
                },
                BeforeArtifactSource {
                    role: "edit_cage_baseline",
                    path: &baseline,
                },
            ];
            if bound {
                sources.push(BeforeArtifactSource {
                    role: BINDING_ARTIFACT_ROLE,
                    path: &binding,
                });
            }
            begin_repair_attempt_with(BeginRepairAttemptOptions {
                root: &root,
                root_argument: &root,
                seam_id,
                sources: &sources,
                expected_repository_head: None,
                next_command_suffix: None,
                store: None,
            })
        };

        begin("seam:bound", true)?;
        match select_continue_attempt(&root, None)? {
            ContinueSelection::NoneAvailable {
                prepared,
                terminal,
                trust_bound,
            } => {
                if (prepared, terminal, trust_bound) != (0, 0, 1) {
                    return Err(format!(
                        "a bound-only store must report one trust-bound attempt, got prepared={prepared} terminal={terminal} trust_bound={trust_bound}"
                    ));
                }
            }
            _ => {
                return Err("a lone trust-bound attempt must not proceed implicitly".to_string());
            }
        }
        let unbound = begin("seam:plain", false)?;
        match select_continue_attempt(&root, None)? {
            ContinueSelection::Proceed { attempt_id }
                if attempt_id.as_str() == unbound.manifest.repair_attempt_id.as_str() => {}
            _ => {
                return Err("implicit continue must select the lone unbound attempt".to_string());
            }
        }
        // #13216: a second, genuinely ambiguous capture cannot grant a
        // trust-bound attempt an ordinary continuation or alter its binding.
        crate::testing::fixture_git::stage_case_collision_index_entries(&root)?;
        write_edit_cage_baseline(&root, &baseline, &policy)?;
        let limited_bound = begin("seam:limited-bound", true)?;
        let id = &limited_bound.manifest.repair_attempt_id;
        assert!(matches!(
            select_continue_attempt(&root, Some(id.as_str()))?,
            ContinueSelection::BaselineBlocked { .. }
        ));
        assert_eq!(
            load_repair_attempt_manifest_from(&root, None, id)?,
            limited_bound.manifest
        );
        Ok(())
    }

    /// #15488: the gap-bound branch of `RepairStartGate::check` applies the
    /// exact-top-level gate before it returns the seam-inventory `None`, so a
    /// gap-bound start under a subdirectory root refuses with the cage's own
    /// reason instead of being admitted by the namespace shortcut.
    #[test]
    fn gap_bound_start_refuses_a_subdirectory_root() -> Result<(), String> {
        use crate::testing::fixture_git::fixture_git_ok as run_git;
        let root = std::env::temp_dir().join(format!(
            "ripr-gap-bound-subdir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).map_err(|error| error.to_string())?;
        run_git(&root, &["init", "-q"])?;
        let gate = RepairStartGate::real(&root.join("sub"));
        let refusal = gate
            .check("gap:typescript:typescript_preview:abc123")
            .ok_or("a gap-bound start under a subdirectory root must refuse")?;
        if !refusal.reason.contains("not the exact Git top-level") {
            return Err(format!(
                "the refusal must name the exact-top-level rule: {}",
                refusal.reason
            ));
        }
        // Control: the same subject at the top-level is not refused by the
        // root gate (the seam-inventory shortcut still admits it).
        let top = RepairStartGate::real(&root);
        if top
            .check("gap:typescript:typescript_preview:abc123")
            .is_some()
        {
            return Err(
                "a gap-bound start at the top-level must not hit the root gate".to_string(),
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
