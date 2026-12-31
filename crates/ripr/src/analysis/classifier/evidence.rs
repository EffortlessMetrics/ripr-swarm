use crate::analysis::classify::written_imports_reach_owner;
use crate::analysis::classify::{
    ASSERTION_CONTEXT_UNESTABLISHED, ASSERTION_CONTEXT_UNESTABLISHED_DISCRIMINATE_SUMMARY,
    ASSERTIONS_NOT_OBSERVING_DISCRIMINATE_SUMMARY, ArmSelector, AssertionRefusal,
    BindingReturnFlow, ConstFlow, EffectStateCarrier, HELPER_RESULT_NOT_FORWARDED,
    NO_ASSERTION_DISCRIMINATE_SUMMARY, NO_OBSERVING_ASSERTION_SUMMARY, OwnerInputs, OwnerPinSyntax,
    OwnerReturnPin, ProbeContext, PropagationWitnessV1, RecordFieldLine, ReturnOracleAdmission,
    TransitiveReachIndex, WrapperEntryPairing, activation_and_boundary_input,
    adaptor_tail_return_pairing_probe, assertion_calls_only_a_free_function_namesake,
    assertion_compares_hand_built_field, assertion_observes_collection_argument,
    assertion_observes_scope_end, assertion_out_parameter, assertion_pins_pushed_collection_count,
    body_contains_owner_call, bool_field_assertion, call_parameter_names,
    call_text_may_call_free_function, callee_is_unique, chain_entry_pin_admits,
    chain_forwards_to_observed_hops, chain_passes_effect_target_to_observed_hops, classify,
    confidence_score, constructor_starts_empty, contains_as_whole_word,
    current_path_witness_with_operators, diff_flow_sinks, direct_collection_mutation_receiver,
    error_path_selector_probe, expected_operand_value, fallible_check_receipt,
    fallible_literal_witness, function_returns_value, getter_plainly_reads,
    getter_plainly_reads_key, has_same_test_boundary_oracle_pairing, helper_only_reach,
    helper_pins_owner_call, infection_evidence_for_owner, is_drop_destructor, method_cannot_store,
    moved_constant_oracle_pairs, observes_returned_element_field, operand_only_pin,
    oracle_crediting_relations, outer_imported_names, owner_record_read_masked_anywhere,
    owner_returns_record, owner_touches_field_only_at, owner_tuple_component_read_masked_anywhere,
    package_prefix, parameter_rebound, predicate_initialized_field,
    propagation_evidence_with_witness, pushed_collection_compared_whole, pushed_literal_path,
    removed_exit_guard, returned_array_construction_plain, returned_comparison_view,
    returned_tuple_holding_predicate, reveal_outcome, same_test_pairing_missing_summary,
    setter_plainly_writes, signature_parameters, test_calls_the_owner_in_its_dependency,
    threshold_move_oracle_pairs, unconditional_owner_insert_field, unexercised_mask_bits,
    use_may_rebind_owner, wrapper_return_boundary_pinned,
};
use crate::analysis::classify::{
    chain_forwards_owner_result, holds_other_names, reads_code_outside_the_index,
    workspace_has_uncapitalised_non_plain_drop, workspace_has_visible_non_plain_drop,
};
use crate::analysis::extract::{
    PlaceholderScope, assertion_reads_placeholder, mask_comments_and_strings,
};
use crate::analysis::facts::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use crate::analysis::sync_memo::SyncMemo;
use crate::domain::*;
use crate::value_origins::LocatedActivationEvidence as ActivationEvidence;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::analysis::classify::{paired_panic_guard, panic_guard_summary};

/// Evidence line for a finding kept out of `reachable_unrevealed` because its
/// related tests are proximity guesses and a production caller chain leads to
/// a function tests call (#12900).
const PROXIMITY_REACH_OF_TESTED_CALLER_NOTE: &str = "Related tests share only a file or name token with this function, and a production caller that tests call leads to it; their missing assertion does not show the change goes unnoticed";

mod noticing_row;
mod reach_only_chain;

/// The owner's whole old text, when the diff shows it.
fn old_owner_text(context: &ProbeContext<'_>) -> Option<String> {
    let owner = context.owner_fn?;
    let Some(old_line) = &context.owner_sole_change else {
        return context
            .owner_old_body
            .clone()
            .filter(|_| context.owner_suffix_unchanged);
    };
    let at = context.probe.location.line.checked_sub(owner.start_line)?;
    let mut lines: Vec<&str> = owner.body.lines().collect();
    *lines.get_mut(at)? = old_line;
    Some(lines.join("\n"))
}

/// The changed text of the owner on both versions.
fn probe_change<'a>(
    context: &'a ProbeContext<'_>,
    old_owner: Option<&'a str>,
    tests_agree: bool,
) -> Option<(&'a str, &'a str)> {
    // #20956: a probe may hold part of the changed line (an arm, a write), so
    // the question about the tests is asked of the whole owner on both versions.
    if tests_agree
        && let Some(whole) = old_owner.zip(context.owner_fn.map(|owner| owner.body.as_str()))
    {
        return Some(whole);
    }
    let before = context.probe.before.as_deref()?;
    Some((before, context.probe.expression.as_str()))
}

/// #20831: whether the related tests have one value on both versions of a
/// change that another input tells apart, so that none of them observes it.
/// The other kinds of change are not asked about.
pub(in crate::analysis) fn related_tests_agree(context: &ProbeContext<'_>) -> bool {
    let Some(owner) = context.owner_fn.filter(|_| {
        matches!(
            context.probe.family,
            ProbeFamily::ReturnValue | ProbeFamily::MatchArm
        )
    }) else {
        return false;
    };
    let forwarders: Vec<&FunctionSummary> = context
        .helper_chain
        .as_ref()
        .filter(|chain| chain_forwards_owner_result(&owner.name, chain))
        .map(|chain| chain.hops.iter().map(|hop| &hop.caller).collect())
        .unwrap_or_default();
    let tests: Vec<&TestSummary> = context
        .related_tests
        .iter()
        .map(|(test, _)| *test)
        .collect();
    let files: BTreeSet<&PathBuf> = tests
        .iter()
        .map(|test| &test.file)
        .chain([&owner.file])
        .collect();
    let sources: Vec<&str> = files
        .into_iter()
        .filter_map(|file| Some(context.index.files().get(file)?.data().source.as_ref()))
        .collect();
    let old_owner = old_owner_text(context);
    // A name the owner's body declares may hide a parameter or a constant.
    if [Some(owner.body.as_str()), old_owner.as_deref()]
        .into_iter()
        .flatten()
        .any(holds_other_names)
    {
        return false;
    }
    let agree = crate::analysis::test_grip_evidence::tests_agree_on_the_change(
        owner,
        &forwarders,
        probe_change(context, old_owner.as_deref(), true),
        &tests,
        &sources,
        crate::analysis::test_grip_evidence::OperandFiles {
            helper_ignores_argument: &|_| false,
            rebind_a_read_name: &|_| false,
            returned_value_change: true,
            old_owner: old_owner.as_deref(),
        },
    );
    agree
        && !owner_value_runs_drop_code(owner, old_owner.as_deref(), context.index)
        // A test the index does not hold may tell the versions apart.
        && !context
            .index
            .files()
            .iter()
            .any(|(path, file)| {
                reads_code_outside_the_index(path, &file.data().source, context.index)
            })
        && !another_file_may_run(owner, context)
}

/// Whether a test that is not among the related ones may run `owner` through a
/// function that calls it, or an example of the documentation may.
fn another_file_may_run(owner: &FunctionSummary, context: &ProbeContext<'_>) -> bool {
    let read: BTreeSet<&PathBuf> = context
        .related_tests
        .iter()
        .map(|(test, _)| &test.file)
        .chain([&owner.file])
        .collect();
    let tests: Vec<&TestSummary> = context
        .related_tests
        .iter()
        .map(|(test, _)| *test)
        .collect();
    crate::analysis::test_grip_evidence::an_unread_example_runs(owner, &tests, context.index)
        || crate::analysis::test_grip_evidence::runs_from_another_file(owner, &read, context.index)
}

/// Whether a value either version builds may run a destructor of the workspace,
/// which can panic on one version while the asserted part is equal.
fn owner_value_runs_drop_code(
    owner: &FunctionSummary,
    old_owner: Option<&str>,
    index: &RustIndex,
) -> bool {
    let texts = format!("{}\n{}", owner.body, old_owner.unwrap_or_default());
    workspace_has_visible_non_plain_drop(index)
        && (workspace_has_uncapitalised_non_plain_drop(index)
            || crate::analysis::test_grip_evidence::names_non_plain_drop_type(owner, &texts, index))
}
mod side_flip;
mod tuple_match;
mod wrapper_operand;
pub(in crate::analysis) use reach_only_chain::{BorrowedCredit, borrowed_credit};
pub(in crate::analysis) use tuple_match::assertion_namespace_verified;

pub(super) const PROPAGATION_BOUNDARY_UNVERIFIED: &str =
    "propagation_boundary_activation_unestablished";

pub(in crate::analysis) struct ClassifiedProbeEvidence {
    pub(in crate::analysis) ripr: RiprEvidence,
    pub(in crate::analysis) evidence: Vec<String>,
    pub(in crate::analysis) flow_sinks: Vec<FlowSinkFact>,
    /// Retained diagnostic witness outcome for the PR-A migration slice.  It
    /// is not projected into `Finding` or used to strengthen a stage yet.
    pub(in crate::analysis) propagation_witness: Option<PropagationWitnessDiagnostic>,
    pub(in crate::analysis) activation: ActivationEvidence,
    pub(in crate::analysis) related_tests: Vec<RelatedTest>,
    pub(in crate::analysis) related_tests_matched_total: usize,
    pub(in crate::analysis) complete_proximity_oracles_only: bool,
    pub(in crate::analysis) direct_rows: Vec<RelatedTest>,
    pub(in crate::analysis) reach: StageEvidence,
    pub(in crate::analysis) infect: StageEvidence,
    pub(in crate::analysis) propagate: StageEvidence,
    /// The credited fixture-specific pin has read its actual receiver data.
    pub(in crate::analysis) literal_fixture_receiver_pinned: bool,
    /// An owner-return pin matched an assertion on the owner's own call
    /// (`RevealOutcome::owner_pin_credited`).
    pub(in crate::analysis) owner_pin_credited: bool,
    pub(in crate::analysis) observe: StageEvidence,
    pub(in crate::analysis) discriminate: StageEvidence,
    /// Reach is `No` for a resolved owner that nothing in the workspace
    /// names (see `owner_may_be_reached_unseen`), so no test can run the
    /// change. An owner with an unresolved caller chain keeps its
    /// shape-based class even when no related test was found.
    pub(in crate::analysis) reach_ruled_out: bool,
    /// Reach is `Weak` only because every related test is a proximity guess
    /// (same file, name token, module), the owner is not a trait-impl method,
    /// and a chain of production callers leads to a function tests call
    /// (`owner_tested_through_production_caller`). The guessed tests are not
    /// shown to run the owner, so their missing assertion is not evidence
    /// that the change goes unnoticed: tests may run the owner through that
    /// caller chain (a private helper behind a public entry).
    /// `classify` keeps such a finding out of `reachable_unrevealed` (#12900).
    pub(in crate::analysis) proximity_reach_of_named_owner: bool,
    /// #11870: a related test reads the field this probe's assignment writes
    /// with a weak relational check, under the start policy the seam side asks
    /// too (`assigned_field_weak_read_start`), or reads only other fields of
    /// the receiver (RIPR-SPEC-0228 examples 3, 4 and 6;
    /// `assigned_field_gap_is_placed`). Only then does a weakly exposed field
    /// assignment keep its class instead of abstaining.
    pub(in crate::analysis) assigned_field_weakly_read: bool,
    /// When the reveal is not fully established: where a refused related
    /// assertion is, why it was refused, and whether its text calls the
    /// changed owner. Only an owner-calling refusal could have observed
    /// the change had it been credited, so only that one may be presented
    /// as a possible static limit.
    pub(in crate::analysis) assertion_refusal: Option<AssertionRefusalNote>,
    /// When Observe is `rust_assertion_context_unestablished`: every refused
    /// related `assert_eq!` was refused for an analyzer limit, so the gap
    /// rests on what ripr could not read (RIPR-SPEC-0240).
    pub(in crate::analysis) refusals_are_analyzer_limits: bool,
    /// An admitted weaker oracle sits beside a refused `assert_eq!` that
    /// calls the owner, and every such refusal rests on an analyzer limit
    /// (#5431, RIPR-SPEC-0240).
    pub(in crate::analysis) mixed_refusal_is_analyzer_limit: bool,
    /// Related tests `(file, name)` whose reach to the owner is established
    /// by indexed implicit dispatch (a trait impl the language runs without
    /// a named call). Their relation reason is proximity-only, so
    /// annotation must not read "reason does not establish reach" as
    /// "never calls the owner" for them.
    pub(in crate::analysis) implicit_dispatch_tests: BTreeSet<(PathBuf, String)>,
    /// #8051: related direct-call tests (labelled `name` (file:line)) whose
    /// bare `debug_assert_eq!` the owner-return pin would admit as
    /// `assert_eq!`. Never credit; the gap-admission post-pass reads it.
    pub(in crate::analysis) debug_assert_eq_pins: Vec<String>,
    /// #8600: some related test (before the render cap trims the rows) has a
    /// line at the per-line call-fact budget, so a call there may be missing.
    pub(in crate::analysis) related_call_budget_saturated: bool,
}

#[derive(Clone, Debug)]
pub(in crate::analysis) struct AssertionRefusalNote {
    pub(in crate::analysis) macro_name: String,
    pub(in crate::analysis) location: String,
    pub(in crate::analysis) reason: String,
    pub(in crate::analysis) calls_owner: bool,
    /// Whether the refusal is a limit of ripr's own reading rather than a
    /// shape that can keep the assertion from running (RIPR-SPEC-0240).
    pub(in crate::analysis) is_analyzer_limit: bool,
    /// Whether the test itself holds a statement that fails whatever the
    /// owner returns (#19186): a test defect, not a placement problem.
    pub(in crate::analysis) is_always_failing: bool,
}

/// #9871: reach for a changed constant whose same-file readers are called by
/// tests. A call to a reader is not a call that executes the read, so the
/// stage is `weak`, never `yes`, and the class stays `static_unknown`.
fn const_reader_reach(context: &ProbeContext<'_>) -> StageEvidence {
    let constant = context.probe.changed_const_name().unwrap_or("the constant");
    let readers = context
        .const_readers
        .iter()
        .take(3)
        .map(|reader| format!("`{}`", reader.name))
        .collect::<Vec<_>>()
        .join(", ");
    let tests = context
        .related_tests
        .iter()
        .filter(|(_, reason)| crate::analysis::classify::relation_establishes_reach(*reason, true))
        .take(3)
        .map(|(test, _)| test.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    StageEvidence::new(
        StageState::Weak,
        Confidence::Low,
        format!(
            "Tests call {readers}, which reads the changed constant `{constant}`; whether the tested path executes that read is not established: {tests}"
        ),
    )
}

fn return_ledger_limit(
    owner: &str,
    ledger: &crate::analysis::classify::ReturnedLedger,
) -> StageEvidence {
    StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        format!(
            "Propagation unknown: `{owner}` parameter `{}` mutably borrows local `{}` from `{}`, which returns that same local ledger; transfer to the exact indexed field observer is unestablished (returned_mutable_ledger_observer_unresolved)",
            ledger.parameter, ledger.local, ledger.caller.0
        ),
    )
}

impl ClassifiedProbeEvidence {
    #[cfg(feature = "lang-rust")]
    pub(in crate::analysis) fn apply_tier_flow(
        &mut self,
        flow: &crate::analysis::classify::TierFlow,
    ) -> ExposureClass {
        let stage =
            |summary: String| StageEvidence::new(StageState::Yes, Confidence::Medium, summary);
        self.reach = stage(format!("`{}` calls `{}`", flow.test, flow.owner));
        self.infect = stage(format!(
            "The selected branch contains the changed literal `{}`",
            flow.literal
        ));
        self.propagate = stage(format!(
            "The selected branch value reaches `{}`'s whole return",
            flow.owner
        ));
        self.observe = stage(format!(
            "`{}` compares that return to an exact value",
            flow.assertion
        ));
        self.discriminate = stage(format!(
            "`{}` distinguishes the selected tier value",
            flow.assertion
        ));
        self.flow_sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: flow.sink.clone(),
            line: flow.sink_line,
            owner: None,
        }];
        self.cite_verified_row(&flow.test, &flow.file, flow.line, &flow.assertion)
    }

    /// #21357: the class of a changed match arm's value that a test notices.
    #[cfg(feature = "lang-rust")]
    pub(in crate::analysis) fn apply_arm_value_flow(
        &mut self,
        flow: &crate::analysis::classify::ArmValueFlow,
    ) -> ExposureClass {
        let stage =
            |summary: String| StageEvidence::new(StageState::Yes, Confidence::Medium, summary);
        self.reach = stage(format!("`{}` calls `{}`", flow.test, flow.owner));
        self.infect = stage(format!(
            "The test's input selects the arm that returns `{}`",
            flow.value
        ));
        self.propagate = stage(format!("The arm's value is what `{}` returns", flow.owner));
        self.observe = stage(format!(
            "`{}` compares that return to an exact value",
            flow.assertion
        ));
        self.discriminate = stage(format!(
            "`{}` holds with `{}` and fails with the line put back",
            flow.assertion, flow.value
        ));
        self.flow_sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: flow.value.clone(),
            line: flow.value_line,
            owner: None,
        }];
        self.cite_verified_row(&flow.test, &flow.file, flow.line, &flow.assertion)
    }

    /// Whether [`Self::cite_verified_row`] can show `assertion` without
    /// replacing a row: its row exists, or every matched row is present and
    /// one more fits.
    #[cfg(feature = "lang-rust")]
    pub(in crate::analysis) fn can_cite_row(
        &self,
        test: &str,
        file: &std::path::Path,
        line: usize,
        assertion: &str,
    ) -> bool {
        let matching = |row: &RelatedTest| row.name == test && row.file == file && row.line == line;
        self.related_tests
            .iter()
            .any(|row| matching(row) && row.oracle.as_deref() == Some(assertion))
            || (self.related_tests_matched_total == self.related_tests.len()
                && self.related_tests.len() < crate::analysis::classify::RELATED_TESTS_RENDER_CAP
                && self.related_tests.iter().any(matching))
    }

    #[cfg(feature = "lang-rust")]
    fn cite_verified_row(
        &mut self,
        test: &str,
        file: &std::path::Path,
        line: usize,
        assertion: &str,
    ) -> ExposureClass {
        // Add the verified assertion when the renderer has a free slot, and
        // otherwise show it in place of this test's last row.
        let matches_test =
            |row: &RelatedTest| row.name == test && row.file == file && row.line == line;
        let mark = |row: &mut RelatedTest| {
            row.oracle = Some(assertion.to_string());
            row.oracle_kind = OracleKind::ExactValue;
            row.oracle_strength = OracleStrength::Strong;
            row.miss = None;
            row.miss_support = None;
            row.role = RelatedTestRole::Contributing;
        };
        if let Some(row) = self
            .related_tests
            .iter_mut()
            .find(|row| matches_test(row) && row.oracle.as_deref() == Some(assertion))
        {
            mark(row);
        } else if let Some(mut row) = self
            .related_tests
            .iter()
            .find(|row| matches_test(row))
            .cloned()
        {
            mark(&mut row);
            let shown = self.related_tests.len();
            let full = shown >= crate::analysis::classify::RELATED_TESTS_RENDER_CAP
                || self.related_tests_matched_total > shown;
            match self.related_tests.iter().rposition(matches_test) {
                Some(last) if full => self.related_tests[last] = row,
                _ => {
                    self.related_tests.push(row);
                    self.related_tests_matched_total += 1;
                }
            }
        }
        if let Some(row) = self.direct_rows.iter_mut().find(|row| matches_test(row)) {
            mark(row);
        }
        self.ripr = RiprEvidence {
            reach: self.reach.clone(),
            infect: self.infect.clone(),
            propagate: self.propagate.clone(),
            reveal: RevealEvidence {
                observe: self.observe.clone(),
                discriminate: self.discriminate.clone(),
            },
        };
        self.evidence = evidence_summaries([
            &self.reach,
            &self.infect,
            &self.propagate,
            &self.observe,
            &self.discriminate,
        ]);
        self.assertion_refusal = None;
        ExposureClass::Exposed
    }

    /// #5334: replace the stage evidence of a changed `Display` text with the
    /// assertion that pins it whole.
    pub(in crate::analysis) fn apply_display_text_flow(
        &mut self,
        flow: &crate::analysis::classify::DisplayTextFlow,
    ) -> ExposureClass {
        let stage =
            |summary: String| StageEvidence::new(StageState::Yes, Confidence::Medium, summary);
        self.reach = stage(if flow.built {
            format!(
                "`{}` formats a `{}`, built as `{}`",
                flow.test, flow.type_name, flow.producer
            )
        } else {
            format!(
                "`{}` formats the `{}` that `{}` returns",
                flow.test, flow.type_name, flow.producer
            )
        });
        self.infect = stage(if flow.expects_new {
            format!("Only the changed line can write {:?}", flow.text)
        } else {
            format!("Only the replaced line could write {:?}", flow.text)
        });
        self.propagate = stage("`Display` output is the whole text the test reads".to_string());
        self.observe = stage(format!("`{}` compares the whole text", flow.assertion));
        self.discriminate = stage(format!(
            "`{}` {}",
            flow.assertion,
            if flow.expects_new {
                "fails with the old text"
            } else {
                "fails with the new text"
            }
        ));
        self.finish_exact_pin(&flow.test, &flow.file, flow.line, &flow.assertion)
    }

    /// #5334: replace the stage evidence of a changed `from_str` arm with the
    /// assertion that notices it.
    pub(in crate::analysis) fn apply_from_str_flow(
        &mut self,
        flow: &crate::analysis::classify::FromStrFlow,
    ) -> ExposureClass {
        let stage =
            |summary: String| StageEvidence::new(StageState::Yes, Confidence::Medium, summary);
        self.reach = stage(format!(
            "`{}` parses {:?} as a `{}`",
            flow.test, flow.input, flow.type_name
        ));
        self.infect = stage(format!("{:?} takes the changed arm", flow.input));
        self.propagate = stage("The arm's value is what `from_str` returns".to_string());
        self.observe = stage(format!(
            "`{}` compares the parsed value exactly",
            flow.assertion
        ));
        self.discriminate = stage(format!("`{}` fails without the change", flow.assertion));
        self.finish_exact_pin(&flow.test, &flow.file, flow.line, &flow.assertion)
    }

    /// Cite `assertion` as the exact check that every stage above names.
    fn finish_exact_pin(
        &mut self,
        test: &str,
        file: &std::path::Path,
        line: usize,
        assertion: &str,
    ) -> ExposureClass {
        for row in self
            .related_tests
            .iter_mut()
            .chain(self.direct_rows.iter_mut())
            .filter(|row| row.name == test && row.file == file && row.line == line)
        {
            if row
                .oracle
                .as_deref()
                .is_none_or(|oracle| oracle == assertion)
            {
                row.oracle = Some(assertion.to_string());
                row.oracle_kind = OracleKind::ExactValue;
                row.oracle_strength = OracleStrength::Strong;
                row.miss = None;
                row.miss_support = None;
                row.role = RelatedTestRole::Contributing;
            }
        }
        self.ripr = RiprEvidence {
            reach: self.reach.clone(),
            infect: self.infect.clone(),
            propagate: self.propagate.clone(),
            reveal: RevealEvidence {
                observe: self.observe.clone(),
                discriminate: self.discriminate.clone(),
            },
        };
        self.evidence = evidence_summaries([
            &self.reach,
            &self.infect,
            &self.propagate,
            &self.observe,
            &self.discriminate,
        ]);
        self.assertion_refusal = None;
        ExposureClass::Exposed
    }

    pub(in crate::analysis) fn gather(
        context: &ProbeContext<'_>,
        reveal_expression: &str,
        proximity_reach: &TransitiveReachIndex<'_>,
    ) -> Self {
        let test_summaries = context.related_test_summaries();
        let fallback_pin_syntax = OwnerPinSyntax::default();
        let pin_syntax = context.owner_pin_syntax.unwrap_or(&fallback_pin_syntax);
        let fallible_checks = context
            .owner_fn
            .map(|owner| {
                context
                    .related_tests
                    .iter()
                    .filter_map(|(test, _)| {
                        fallible_check_receipt(
                            context.probe,
                            owner,
                            test,
                            context.index,
                            pin_syntax,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        // Without a resolved owner (a line in a `macro_rules!` template, an
        // impl the index did not attribute) there is no name to search for,
        // so nothing rules reach out.
        // A literal built-in (`cfg!`) or listed test macro in a proximity
        // test is transparent only where the workspace does not rebind it
        // (#20861).
        let rebound =
            |name: &str| crate::analysis::classify::macro_names_rebound(context.index, &[name]);
        let reach = crate::analysis::classify::reach_evidence_reading_macros(
            &context.related_tests,
            context.owner_fn,
            context.diff_touched,
            crate::analysis::classify::ProximityMacros(&rebound, Some(context.index)),
            || {
                context
                    .owner_fn
                    .is_none_or(|owner| context.owner_may_be_reached_unseen(owner))
            },
        );
        // A method of a foreign trait (`Display::fmt`, `Add::add`) runs
        // through formatting, operators and generic helpers that never spell
        // its name, so no related test is not a ruled-out path: reach is
        // undecided, as it already is when a proximity test is related.
        let reach = match context.owner_fn {
            Some(owner)
                if reach.state == StageState::No
                    && context.related_tests.is_empty()
                    && context.owner_runs_through_language_dispatch(owner) =>
            {
                StageEvidence::new(
                    StageState::Weak,
                    Confidence::Low,
                    format!(
                        "No test is seen calling {}; a trait method can run through formatting, operators or generic code",
                        owner.name
                    ),
                )
            }
            // The same holds one hop up (#18342, heck): `transform`
            // runs only inside `impl Display for AsKebabCase { fn fmt }`,
            // which `"x".to_kebab_case()` reaches through `.to_string()`.
            // The helper chain stops at `fmt`, which nothing names, so a
            // chain caller that is such a trait method leaves reach
            // undecided rather than ruled out.
            Some(owner) if reach.state == StageState::No && context.related_tests.is_empty() => {
                // #20999: the chain may stop before any hop because it could
                // not bind the call (a local receiver, two callers), or climb
                // through an ordinary caller beside the trait method. Neither
                // means that no trait method calls the owner.
                let caller = context
                    .helper_chain
                    .as_ref()
                    .and_then(|chain| {
                        crate::analysis::classify::chain_language_dispatch_caller(
                            chain,
                            context.index,
                        )
                    })
                    .or_else(|| {
                        crate::analysis::classify::unchained_language_dispatch_caller(
                            owner,
                            context.index,
                        )
                    });
                match caller {
                    Some(caller) => StageEvidence::new(
                        StageState::Weak,
                        Confidence::Low,
                        format!(
                            "No test is seen calling {}, which calls {}; a trait method can run through formatting, operators or generic code",
                            caller, owner.name
                        ),
                    ),
                    None => reach,
                }
            }
            _ => reach,
        };
        let reach = if context.const_readers.is_empty() {
            reach
        } else {
            const_reader_reach(context)
        };
        let mut flow_sinks = diff_flow_sinks(
            context.probe,
            context.owner_fn,
            context.whole_function_arm.is_some(),
        );
        let variant_compares_leniently =
            crate::analysis::classify::returned_variant_compares_leniently(
                context.probe,
                context.owner_fn,
                context.index,
            );
        if variant_compares_leniently {
            flow_sinks = vec![FlowSinkFact {
                kind: FlowSinkKind::Unknown,
                text:
                    "the returned variant's `==` may not tell it from another; propagation unknown"
                        .to_string(),
                line: context.probe.location.line,
                owner: context.owner_fn.map(|owner| owner.id.clone()),
            }];
        }
        // #10875: std's `Ord::min`/`clamp` pins the returned value to one
        // literal, so the changed condition cannot reach it.
        if let Some(sink) = crate::analysis::classify::absorbing_tail_sink(
            context.probe,
            context.owner_fn,
            context.index,
            context.workspace_complete,
        ) {
            flow_sinks = vec![sink];
        }
        // #14815: the owner's whole tail is the changed `a`/`-a`/`!a`, so the
        // change reaches the owner's return. The tail text carries no cue the
        // text reader takes as a return, so its sink is otherwise unknown.
        if let Some(change) = context.unary_tail.as_ref()
            && flow_sinks
                .iter()
                .all(|sink| sink.kind == FlowSinkKind::Unknown)
        {
            flow_sinks = vec![FlowSinkFact {
                kind: FlowSinkKind::ReturnValue,
                text: change.tail.clone(),
                line: change.line,
                owner: context.owner_fn.map(|owner| owner.id.clone()),
            }];
        }
        // #14852: a returned constant replaced by a different constant
        // reaches the owner's return; its sink carries the raw tail text.
        if flow_sinks
            .iter()
            .all(|sink| sink.kind == FlowSinkKind::Unknown)
            && let (Some(owner), Some(change)) =
                (context.owner_fn, context.constant_tail_change.as_ref())
        {
            flow_sinks = vec![change.return_sink(owner)];
        }
        // #21971: the field an added owner's whole body reads is its return.
        if flow_sinks
            .iter()
            .all(|sink| sink.kind == FlowSinkKind::Unknown)
            && let (Some(owner), Some(tail)) =
                (context.owner_fn, context.added_field_read_tail.as_ref())
        {
            flow_sinks = vec![tail.return_sink(owner)];
        }
        let returned_ledger = match (context.owner_fn, context.helper_chain.as_ref()) {
            (Some(owner), Some(chain)) if helper_only_reach(&context.related_tests) => {
                context.index.files().get(&owner.file).and_then(|file| {
                    crate::analysis::classify::returned_ledger(
                        owner,
                        context.probe,
                        chain,
                        &file.source,
                    )
                })
            }
            _ => None,
        };
        let owned_text_witness = context.owner_fn.and_then(|owner| {
            crate::analysis::classify::owned_text_return_witness(
                context.probe,
                owner,
                context.index,
                &flow_sinks,
            )
            .or_else(|| {
                crate::analysis::classify::error_payload_witness(
                    context.probe,
                    owner,
                    context
                        .index
                        .files()
                        .get(&owner.file)
                        .map(|facts| facts.data().source.as_ref()),
                    &flow_sinks,
                    context.index.macro_scope_crates(),
                    &|krate| {
                        context
                            .index
                            .drop_in_manifests
                            .verified_root(&owner.file, krate)
                    },
                )
            })
        });
        // The text's own words in an assertion say nothing about which exit the
        // call took (`assert_eq!(f(3), "0sec")` beside a changed `f(0)`).
        let owned_text_pin_required = owned_text_witness.is_some();
        let read_witness = current_path_witness_with_operators(
            context.probe,
            &flow_sinks,
            &|path| {
                context.owner_fn.is_some_and(|owner| {
                    crate::analysis::classify::owner_builds_declared_error_variant(
                        path,
                        owner,
                        context.index,
                    )
                })
            },
            &|core| {
                context.owner_fn.is_some_and(|owner| {
                    crate::analysis::classify::offset_core_is_primitive_integer(
                        core,
                        owner,
                        context.index,
                    )
                })
            },
        )
        .filter(|_| !owned_text_pin_required)
        .or(owned_text_witness)
        .or_else(|| {
            fallible_checks
                .iter()
                .find_map(|receipt| fallible_literal_witness(context.probe, &flow_sinks, receipt))
        })
        .or_else(|| {
            context.owner_fn.and_then(|owner| {
                crate::analysis::classify::constant_tail_witness(context.probe, owner, &flow_sinks)
            })
        })
        .or_else(|| {
            context
                .owner_fn
                .zip(context.constant_tail_change.as_ref())
                .and_then(|(owner, change)| {
                    crate::analysis::classify::constant_tail_change_witness(
                        context.probe,
                        owner,
                        &flow_sinks,
                        change,
                    )
                })
        })
        .or_else(|| {
            context
                .owner_fn
                .zip(context.added_field_read_tail.as_ref())
                .and_then(|(owner, tail)| {
                    crate::analysis::classify::field_read_tail_witness(
                        context.probe,
                        owner,
                        &flow_sinks,
                        tail,
                    )
                })
        })
        .or_else(|| {
            context.owner_fn.and_then(|owner| {
                crate::analysis::classify::early_return_literal_witness(
                    context.probe,
                    owner,
                    context.index,
                    &flow_sinks,
                )
            })
        })
        .or_else(|| {
            context.owner_fn.and_then(|owner| {
                crate::analysis::classify::concat_tail_witness(
                    context.probe,
                    owner,
                    context.index,
                    &flow_sinks,
                )
            })
        })
        .or_else(|| {
            context.owner_fn.and_then(|owner| {
                crate::analysis::classify::result_map_witness(
                    context.probe,
                    owner,
                    context.index,
                    &flow_sinks,
                )
            })
        })
        .or_else(|| {
            context.owner_fn.and_then(|owner| {
                crate::analysis::classify::format_tail_witness(
                    context.probe,
                    owner,
                    context
                        .index
                        .files()
                        .get(&owner.file)
                        .map(|facts| facts.data().source.as_ref()),
                    &flow_sinks,
                    context.index.macro_scope_crates(),
                    &|krate| {
                        context
                            .index
                            .drop_in_manifests
                            .verified_root(&owner.file, krate)
                    },
                )
            })
        })
        .or_else(|| {
            returned_ledger.as_ref().and_then(|_| {
                crate::analysis::classify::returned_ledger_witness(context.probe, &flow_sinks)
            })
        });
        // #21380: only where no other reading completes the path, because the
        // pin that rests on this one asks more of the test.
        let entered_exit = match &read_witness {
            Some(witness)
                if witness.completeness
                    == crate::analysis::classify::PathCompleteness::Complete =>
            {
                None
            }
            _ => context.owner_fn.and_then(|owner| {
                crate::analysis::classify::entered_exit_witness(
                    context.probe,
                    owner,
                    context.index,
                    &flow_sinks,
                )
            }),
        };
        let propagation_witness = entered_exit.or(read_witness).map(|mut witness| {
            if let (Some(owner), Some(ledger)) = (context.owner_fn, returned_ledger.as_ref()) {
                crate::analysis::classify::retain_returned_ledger(
                    &mut witness,
                    &owner.id,
                    &ledger.parameter,
                    &ledger.caller,
                    &ledger.local,
                );
                if let Some(helper) = context
                    .index
                    .functions()
                    .iter()
                    .find(|function| function.id == ledger.caller)
                {
                    witness.selected_helper_calls =
                        crate::analysis::classify::selected_inherent_calls(
                            helper,
                            context.index,
                            context.workspace_complete,
                        );
                    witness.semantic_digest = witness.compute_semantic_digest();
                }
            }
            PropagationWitnessDiagnostic::from_witness(witness)
        });
        let field_projection = propagation_witness.as_ref().and_then(|diagnostic| {
            let PropagationWitnessDiagnostic::Valid(witness) = diagnostic else {
                return None;
            };
            crate::analysis::classify::field_projection_receipt(context, pin_syntax, witness)
        });
        let propagation_witness = propagation_witness.map(|diagnostic| match diagnostic {
            PropagationWitnessDiagnostic::Valid(mut witness) => {
                witness.field_projection = field_projection.clone();
                witness.semantic_digest = witness.compute_semantic_digest();
                PropagationWitnessDiagnostic::from_witness(witness)
            }
            other => other,
        });
        // #10980: a related test whose assertion statically contradicts the
        // changed owner's fold on BOTH versions fails everywhere and cannot
        // notice the change, so its activation credit is withheld — the
        // diff-side reading of the whole-test contradiction control the
        // repo-seam activation authority enforces (#6026, #7007, #8610
        // review), made base-relative because here the current body is the
        // candidate under review: a row the candidate breaks is the
        // discriminator itself, not a broken test. The diff surface reads
        // the one owner in
        // `test_grip_evidence::test_fails_on_both_diff_versions`, so
        // identical evidence reaches one verdict on both surfaces. A clean
        // or not-evaluable test keeps today's credit, so the fold can only
        // withhold, and a contradiction whose reading the owner pin refuses
        // is not established (RIPR-SPEC-0240): it counts for neither version,
        // and the refusal's own named-limit reading stands (#21553).
        let activation_credited: Vec<&TestSummary> = context
            .owner_fn
            .map(|owner| {
                test_summaries
                    .iter()
                    .copied()
                    .filter(|test| {
                        !crate::analysis::test_grip_evidence::test_fails_on_both_diff_versions(
                            test,
                            owner,
                            context.probe.before.as_deref(),
                            context.probe.after.as_deref(),
                            context.baseline_owner(),
                            context.index,
                            |assertion| {
                                pin_syntax
                                    .equality_assertion_refusal(
                                        context.probe,
                                        Some(owner),
                                        test,
                                        assertion,
                                        context.index,
                                    )
                                    .is_none()
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_else(|| test_summaries.to_vec());
        let withheld_activation_tests = test_summaries.len() - activation_credited.len();
        // #19595: the activation and infect stages read each related test
        // without the assertions it may never run.
        let reached_views = crate::analysis::classify::reached_test_views(
            &test_summaries,
            pin_syntax,
            context.index,
        );
        let reached_inputs: Vec<&TestSummary> = activation_credited
            .iter()
            .map(|test| {
                crate::analysis::classify::reached_view_of(&test_summaries, &reached_views, test)
            })
            .collect();
        let mut gathered = activation_and_boundary_input(
            context.boundary_probe(),
            context.owner_fn,
            &reached_inputs,
            &flow_sinks,
            context.helper_chain.as_ref(),
            context.index,
            context.workspace_complete,
            context.test_value_facts,
        );
        crate::analysis::classify::drop_receivers_built_by_changed_code(
            context.boundary_probe(),
            context.owner_fn,
            context.owner_file_diff.zip(context.changed_files),
            context.index,
            &mut gathered.activation,
        );
        crate::analysis::classify::refine_slice_boundary(
            context,
            pin_syntax,
            &mut gathered,
            &flow_sinks,
        );
        crate::analysis::classify::refine_literal_length_boundary(
            context,
            pin_syntax,
            &mut gathered,
            &mut flow_sinks,
        );
        crate::analysis::classify::refine_slice_counter_boundary(
            context,
            pin_syntax,
            &mut gathered,
        );
        crate::analysis::classify::refine_text_boundary(context, &mut gathered);
        crate::analysis::classify::refine_changed_guard(context, &mut gathered);
        let mut activation = gathered.activation;
        let byte_peek_assertion = |test: &TestSummary, assertion: &OracleFact| {
            let change = context.byte_peek_change?;
            if !activation_credited
                .iter()
                .any(|credited| std::ptr::eq(*credited, test))
            {
                return None;
            }
            change.assertion_distinguishes(context, pin_syntax, test, assertion)
        };
        let byte_peek_assertions = || {
            context.related_tests.iter().flat_map(|(test, _)| {
                test.assertions
                    .iter()
                    .map(|assertion| byte_peek_assertion(test, assertion))
            })
        };
        let byte_peek_asserted = context.byte_peek_change.is_some()
            && byte_peek_assertions().any(|result| result == Some(true));
        // Only downgrade a legacy strong oracle when every related
        // assertion was read and checked the same result in both versions.
        let byte_peek_missed = context.byte_peek_change.is_some()
            && !byte_peek_asserted
            && byte_peek_assertions().try_fold(false, |_, result| {
                result.map(|distinguishes| !distinguishes)
            }) == Some(true);
        if byte_peek_asserted {
            activation
                .missing_discriminators
                .retain(|fact| fact.value != context.probe.expression);
        }
        // #20308 review: a moved threshold whose branches agree at every
        // input the comparison now decides differently has no input that
        // tells the versions apart, so a missing boundary input would be
        // advice no test can follow.
        if context.moved_threshold_agrees {
            activation.missing_discriminators.clear();
        }
        // #3731 review (F11, G1): the changed owner's package scope, computed
        // once — the cross-package same-name defeats compare each related
        // test's package against it.
        let owner_package = context
            .owner_fn
            .and_then(|owner| package_prefix(&owner.file));
        // RIPR-SPEC-0229: an unselected-arm discriminator (and a
        // RIPR-SPEC-0263 unentered guard) reads each related test's owner
        // calls as inputs to the changed owner. A test whose
        // file imports a foreign same-named function, or whose own package
        // defines one, may be calling that function instead, so the same
        // identity defeats reveal applies withhold the named arm or guard here.
        if let Some(owner) = context.owner_fn
            && activation
                .missing_discriminators
                .iter()
                .any(|fact| is_unselected_input_reason(&fact.reason))
            && test_summaries.iter().any(|test| {
                let imports_foreign = context.index.files().get(&test.file).is_some_and(|facts| {
                    context.test_file_imports_foreign_callee_name(
                        &test.file,
                        &facts.source,
                        &owner.name,
                    )
                });
                let package_defines = package_prefix(&test.file).is_some_and(|test_package| {
                    owner_package
                        .as_deref()
                        .is_some_and(|owner_package| owner_package != test_package)
                        && context.index.functions().iter().any(|function| {
                            function.name == owner.name
                                && package_prefix(&function.file).as_deref()
                                    == Some(test_package.as_str())
                        })
                });
                imports_foreign
                    || (package_defines
                        && !test_calls_the_owner_in_its_dependency(context.index, test, owner))
            })
        {
            activation
                .missing_discriminators
                .retain(|fact| !is_unselected_input_reason(&fact.reason));
        }
        // #7970: a function that is not one of the related tests and
        // calls the owner by name (a wrapper, a helper, a production
        // caller) may feed it inputs the literal call lines do not show.
        // #8462: a production function that holds the owner without a call
        // shape (`let f = owner; f(1, 1)`) or a `macro_rules!` body that
        // expands to a call is invisible to `calls`, so the bare name in
        // either counts as another caller.
        let owner_has_other_callers = context.owner_fn.is_none_or(|owner| {
            let other_function_holds_owner =
                other_function_holds_owner(context.index, owner, &test_summaries);
            // Only the `&&`/`||` operand reading consumes this, so other
            // families skip the per-file macro scan.
            other_function_holds_owner
                || (matches!(
                    context.probe.family,
                    ProbeFamily::Predicate | ProbeFamily::ReturnValue
                ) && context.index.files().values().any(|file| {
                    macro_rules_bodies(&file.source)
                        .iter()
                        .any(|body| mentions_identifier(body, &owner.name))
                }))
        });
        // A rebound assertion can discard its owner call or check a value
        // hidden in its expansion. Only readings that withhold credit follow
        // an unrelated macro-use declaration into an indexed module (#17911).
        let assertion_rebinding = if matches!(
            context.probe.family,
            ProbeFamily::Predicate | ProbeFamily::ReturnValue
        ) {
            pin_syntax.input_assertion_rebinding(context.index, &test_summaries)
        } else {
            Default::default()
        };
        // #18353: the helpers the invisibility fold may evaluate, read only
        // for a return-value probe, the one family that fold serves.
        let fold_helpers = context
            .owner_fn
            .filter(|_| context.probe.family == ProbeFamily::ReturnValue)
            .map(|owner| {
                crate::analysis::test_grip_evidence::FoldHelpers::for_owner(owner, context.index)
                    .with_sole_change(context.owner_sole_change.is_some())
            });
        // #17347: an owner that casts its enum receiver is folded at each
        // asserted variant's declared discriminant.
        let receiver_discriminants = context
            .owner_fn
            .filter(|_| context.probe.family == ProbeFamily::ReturnValue)
            .and_then(|owner| {
                let file = context.index.files().get(&owner.file)?;
                crate::analysis::test_grip_evidence::ReceiverDiscriminants::beside_owner(
                    &file.source,
                    owner,
                )
            });
        // #18865: an owner that reads a tuple-struct receiver's field is
        // folded at a receiver one of the type's own constructors builds.
        let receiver_constructors = context
            .owner_fn
            .filter(|owner| {
                // The index read is left alone unless the owner reads a
                // receiver field at all.
                context.probe.family == ProbeFamily::ReturnValue
                    && owner.body.as_str().contains("self.")
            })
            .and_then(|owner| {
                let file = context.index.files().get(&owner.file)?;
                crate::analysis::test_grip_evidence::ReceiverConstructors::across_change(
                    &file.source,
                    context.owner_file_diff,
                    owner,
                )
            });
        let reached_tests: Vec<&TestSummary> = test_summaries
            .iter()
            .zip(&reached_views)
            .map(|(test, view)| view.as_ref().unwrap_or(*test))
            .collect();
        let infect = infection_evidence_for_owner(
            context.probe,
            &reached_tests,
            &activation,
            gathered.unresolved_boundary.as_deref(),
            OwnerInputs {
                integer_names_rebound: matches!(
                    context.probe.family,
                    ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
                ) && context.owner_fn.is_some_and(|owner| {
                    crate::analysis::classify::owner_uses_rebound_integer_name(owner, context.index)
                }),
                owner: context.owner_fn,
                literal_length_boundary: gathered.literal_length_boundary.as_ref(),
                slice_counter_boundary: gathered.slice_counter_boundary.as_ref(),
                unary_tail: context.unary_tail.as_ref(),
                literal_condition: context.literal_condition.as_ref(),
                fold_helpers: fold_helpers.as_ref(),
                owner_file_source: context
                    .owner_fn
                    .zip(context.owner_file_changed_lines.as_deref())
                    .map(
                        |(owner, changed_lines)| crate::analysis::classify::OwnerFileSource {
                            index: context.index,
                            path: &owner.file,
                            changed_lines,
                        },
                    ),
                receiver_discriminants: receiver_discriminants.as_ref(),
                receiver_constructors: receiver_constructors.as_ref(),
                moved_constant: context.moved_constant.as_ref(),
                index: context.index,
                old_owner: context.whole_old_owner(),
            },
            owner_has_other_callers,
            assertion_rebinding,
        );
        let infect = if context.moved_threshold_agrees {
            StageEvidence::new(
                StageState::No,
                Confidence::Medium,
                "The threshold moved, but both branches return the same value at every input the comparison now decides differently, so no input tells the two versions apart",
            )
        } else if byte_peek_asserted {
            StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "A related assertion uses a byte string that makes the comparison return a different result",
            )
        } else {
            infect
        };
        // #5305: the return an inserted guard holds is `exposed`, so a test
        // tied to its value ran it, and its input made the guard true.
        let infect = if context.guarded_return_exposed && infect.state == StageState::Unknown {
            StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "A related test asserts the error this added guard returns, so its input makes the guard true",
            )
        } else {
            infect
        };
        // #15034: the #8659 invisibility reading declines when another
        // function holds the owner, since that caller may feed other inputs.
        // A pure forwarding wrapper (`pub fn w(a) -> T { owner(a) }`, the
        // owner's only holder and itself held by nothing) feeds exactly its
        // own arguments, so a test's `w(args)` is `owner(args)` and the same
        // fold applies. So does a wrapper of that wrapper, and one that hands
        // the owner fixed arguments (#20135). Withholding only: any other
        // shape keeps the reading.
        let infect = match (context.owner_fn, context.probe.before.as_deref()) {
            (Some(owner), Some(before))
                if owner_has_other_callers
                    && !assertion_rebinding.after_module_resolution
                    && matches!(context.probe.family, ProbeFamily::ReturnValue)
                    && matches!(infect.state, StageState::Yes) =>
            {
                forwarding_wrapper_invisibility(
                    context.index,
                    owner,
                    before,
                    &context.probe.expression,
                    &test_summaries,
                    fold_helpers.as_ref(),
                )
                .unwrap_or(infect)
            }
            _ => infect,
        };
        // #20541: the diff moves the constant the comparison names as well as
        // the comparison, and at every tested input the old pair and the new
        // pair give the same answer.
        let infect = if infect.state == StageState::Yes
            && !owner_has_other_callers
            && let Some(owner) = context.owner_fn
            && context
                .moved_constant
                .as_ref()
                .is_some_and(|moved| moved.no_row_separates(context.probe, owner, &test_summaries))
        {
            StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                format!(
                    "The change also moves the constant that `{}` compares with, and at every related test input the old comparison with the old value and the new comparison with the new value give the same result; activation/infection is unknown",
                    context.probe.expression.trim()
                ),
            )
        } else {
            infect
        };
        // Pure additions and deletions retain their independent push-presence
        // witness. A paired replacement needs both old and new payloads. An
        // unplaced old side keeps the new contents endorsement unavailable.
        let old_push = context.owner_sole_change.as_deref();
        let paired_push = context.probe.family == ProbeFamily::SideEffect
            && context.probe.after.is_some()
            && (old_push.is_some()
                || context.probe.before.is_some()
                || context.owner_removes_unpaired);
        // A literal comparison can observe the whole vector yet receive the
        // same pushed value from both versions at every tested input (#17496).
        let infect = if infect.state == StageState::Yes
            && paired_push
            && context.workspace_complete
            && !owner_has_other_callers
            && let Some(owner) = context.owner_fn
            && crate::analysis::classify::pushed_payload_lacks_separating_input(
                old_push,
                &context.probe.expression,
                owner,
                context.index,
                &test_summaries,
                pin_syntax,
            ) {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "No related call establishes a difference between the pushed payload and its baseline",
            )
        } else {
            infect
        };
        // #18863: wherever the test's vector lives (a same-named local, a
        // field of a local), a paired push that gives one value at every
        // related test's one direct call reaches no difference.
        let infect = if infect.state == StageState::Yes
            && paired_push
            && context.workspace_complete
            && !owner_has_other_callers
            && let Some(owner) = context.owner_fn
            && crate::analysis::classify::pushed_payload_agrees_at_every_call(
                old_push,
                &context.probe.expression,
                owner,
                context.index,
                &test_summaries,
                pin_syntax,
            ) {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "Every related test calls the owner with literal inputs at which the pushed value and its baseline are the same, so no test input reaches a difference",
            )
        } else {
            infect
        };
        // #15272: a credited infection does not survive related tests that
        // assert the owner only where it and its base side return the same
        // value. Withholding only.
        let infect = match (context.owner_fn, context.owner_baseline.as_ref()) {
            // A pin of the removed constant is matched by the owner's name
            // alone, so a test must be seen calling the owner first.
            (Some(_), Some(crate::analysis::classify::OwnerBaseline::RemovedConstant(_)))
                if reach.state != StageState::Yes =>
            {
                infect
            }
            (Some(owner), Some(baseline))
                if (matches!(infect.state, StageState::Yes)
                    && (!assertion_rebinding.after_module_resolution
                        || matches!(
                            baseline,
                            crate::analysis::classify::OwnerBaseline::EquivalentRangeCount
                        )))
                    || (!assertion_rebinding.after_module_resolution
                        && (crate::analysis::classify::is_operator_edit_agreeing_at_equality(
                            &infect,
                        ) || (infect.state == StageState::Unknown
                            // #21839: the exact reading says more than that
                            // the limit is no useful input. Tests at which the
                            // two conditions agree say less: they leave an
                            // input to look for.
                            && !matches!(
                                baseline,
                                crate::analysis::classify::OwnerBaseline::AgreeingCondition(_)
                            )
                            && infect
                                .summary
                                .contains(crate::analysis::classify::SIDES_AGREE_AT_THE_LIMIT)))) =>
            {
                // An identical range is independent of how a related test
                // spells its assertion. Input-based agreement still reads it.
                crate::analysis::classify::agreeing_inputs_infection(
                    owner,
                    baseline,
                    &test_summaries,
                    owner_has_other_callers,
                    context.index,
                    context.owner_file_diff,
                )
                .unwrap_or(infect)
            }
            _ => infect,
        };
        // #18328: a related test linked only by file or name, which never
        // names the owner, cannot run it once no other function or macro
        // body holds the owner, so it cannot block the skip readings below.
        let owner_reaching_tests = owner_reaching_related_tests(
            &context.related_tests,
            context.owner_fn,
            context.index,
            owner_has_other_callers,
        );
        let every_related_test_skips_the_change = |unread| {
            if !context.workspace_complete
                || owner_has_other_callers
                || assertion_rebinding.after_module_resolution
            {
                return None;
            }
            let owner = context.owner_fn?;
            let old = context.owner_sole_change.as_deref()?;
            // #15770: every related call must skip this exact edit. Confirm
            // that replacing the expression did not also move the guard.
            let skips_tuple_branch = context.probe.family == ProbeFamily::ReturnValue
                && !old.contains(['{', '}', ';'])
                && context.probe.before.as_deref().map(str::trim) == Some(old.trim())
                && context
                    .probe
                    .location
                    .line
                    .checked_sub(owner.start_line)
                    .and_then(|line| owner.body.lines().nth(line))
                    .map(str::trim)
                    == Some(context.probe.expression.trim())
                && !owner_reaching_tests.is_empty()
                && owner_reaching_tests.iter().all(|(test, reason)| {
                    *reason == RelationReason::DirectOwnerCall
                        && crate::analysis::test_grip_evidence::tuple_branch_reached(
                            owner,
                            &context.probe.expression,
                            context.probe.location.line,
                            test,
                            context.index,
                            true,
                            unread,
                        ) == Some(false)
                });
            if skips_tuple_branch {
                return Some(
                    "Every related test that can run the owner selects the other branch of the tuple-field guard",
                );
            }
            // #16524: a changed line inside one `if` branch runs only when
            // the call selects that branch. When every related test's owner
            // calls fold every condition on the path away from the line, the
            // test runs the old and the new owner alike, whatever it asserts.
            crate::analysis::test_grip_evidence::skipped_branch_change(
                owner,
                context.probe,
                old,
                &owner_reaching_tests,
                context.index,
                unread,
            )
        };
        let infect = if infect.state == StageState::Yes
            && let Some(reason) =
                every_related_test_skips_the_change(crate::analysis::classify::UnreadItems::Refuse)
        {
            StageEvidence::new(StageState::Weak, Confidence::Medium, reason)
        } else {
            infect
        };
        // #16197: the owner-value pin looks past an unread `include!` or
        // macro call that cannot rebind the test's own assertion, while the
        // readings above stand down for it, since it may run the owner with
        // an input no test shows. That input would not be the related tests',
        // so when each of them skips the change the credit is not theirs.
        let infect = if infect.state == StageState::Yes
            && crate::analysis::classify::unread_expansion_looked_past(
                context.index,
                &test_summaries,
            )
            && (every_related_test_skips_the_change(
                crate::analysis::classify::UnreadItems::LookPast,
            )
            .is_some()
                || crate::analysis::classify::missing_guard_entry_discriminator(
                    context.probe,
                    context.owner_fn,
                    &test_summaries,
                    &flow_sinks,
                    context.index,
                    context.workspace_complete,
                    crate::analysis::classify::UnreadItems::LookPast,
                )
                .is_some())
        {
            StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "Every related test calls the owner with inputs that skip the change, and the workspace holds an `include!` or macro ripr cannot read that may run the owner with other inputs",
            )
        } else {
            infect
        };

        // #10980: when the whole-test contradiction withheld EVERY credited
        // activation path that establishes reach (#7007), the stage
        // discloses the withholding instead of reading the withheld tests'
        // literals as if they still ran. Credited reach, not credited count,
        // is the gate (#12412): proximity-only mates (`SameTestFile` and
        // friends) keep the credited set non-empty but never run the owner,
        // so composing unrelated same-file tests beside the contradicted
        // test must not restore the infection stage's default yes — credit
        // by count would promote a finding whose every reaching test fails
        // at baseline. A credited test that establishes reach
        // (`RelationReason::establishes_reach`, the one rule the reach stage
        // and the advice selection read) keeps its normal infection reading
        // even when it passes no comparable values (a zero-argument owner),
        // so this never fires on empty observed values.
        let activation_credited_establishes_reach = activation_credited.iter().any(|credited| {
            context.related_tests.iter().any(|(test, reason)| {
                std::ptr::eq(*test, *credited)
                    && reason.establishes_reach(context.owner_fn.is_some())
            })
        });
        let infect = if withheld_activation_tests > 0 && !activation_credited_establishes_reach {
            StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                format!(
                    "Activation credit withheld from {withheld_activation_tests} related test(s): an assertion statically contradicts the changed owner's folded behavior, so that test fails at baseline and cannot credit activation"
                ),
            )
        } else {
            infect
        };
        // #6796's computed-argument discipline, wrapper edition (#6672,
        // #6694): when the tests reach the owner only through the helper
        // chain and a chain entry argument is a computed expression
        // (`base + 1`), whether the changed boundary is activated at all is
        // unreadable. The predicate lens abstains through activation's
        // unresolved-boundary reason; a non-predicate lens on the same owner
        // reads infection off the same tests' reach, so without this guard it
        // grades the finding as a gap ("tests miss the boundary") that the
        // computed argument makes unreadable — a claim this seam must not
        // make. Infection abstains with the same reason.
        let chain_tests = context
            .related_tests
            .iter()
            .map(|(test, _)| *test)
            .collect::<Vec<_>>();
        let chain_computed_inputs = match (context.owner_fn, context.helper_chain.as_ref()) {
            (Some(owner), Some(chain)) => !crate::analysis::classify::computed_input_parameters(
                owner,
                &owner_parameter_names(owner),
                &chain_tests,
                Some(chain),
                context.index,
            )
            .is_empty(),
            _ => false,
        };
        // #9889: a chain-edge argument that is no literal or caller
        // parameter (`wide_x(input.trim())`) stops row transfer even when it
        // is no arithmetic. What the owner receives is unreadable, so
        // observation through the chain can be neither confirmed nor
        // refuted, the same as for a computed argument above.
        let chain_row_stop = match (context.owner_fn, context.helper_chain.as_ref()) {
            (Some(owner), Some(chain))
                if !chain_computed_inputs
                    && !matches!(context.probe.family, ProbeFamily::Predicate)
                    && matches!(infect.state, StageState::Yes | StageState::Weak)
                    && helper_only_reach(&context.related_tests) =>
            {
                crate::analysis::classify::chain_row_transfer_stop(
                    owner,
                    &chain_tests,
                    chain,
                    context.index,
                )
            }
            _ => None,
        };
        // #18002: an entry call whose rstest case-by-table expansion passed
        // the row budget contributes no rows, so the two guards above cannot
        // see its arguments. What the owner receives is unread, the same as
        // above.
        let chain_budget_exhausted = match (context.owner_fn, context.helper_chain.as_ref()) {
            (Some(owner), Some(chain))
                if !chain_computed_inputs
                    && chain_row_stop.is_none()
                    && !matches!(context.probe.family, ProbeFamily::Predicate)
                    && matches!(infect.state, StageState::Yes | StageState::Weak)
                    && helper_only_reach(&context.related_tests) =>
            {
                crate::analysis::classify::case_table_budget_exhausted(
                    owner,
                    &chain_tests,
                    Some(chain),
                    context.index,
                )
            }
            _ => false,
        };
        let infect_before_chain = infect.clone();
        let infect = match (context.owner_fn, context.helper_chain.as_ref()) {
            (Some(_), Some(_)) if chain_budget_exhausted => StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                format!(
                    "Infection unknown: {}",
                    crate::analysis::classify::case_table_budget_reason()
                ),
            ),
            (Some(owner), Some(_))
                if !matches!(context.probe.family, ProbeFamily::Predicate)
                    && (chain_computed_inputs || chain_row_stop.is_some())
                    && helper_only_reach(&context.related_tests)
                    && matches!(infect.state, StageState::Yes | StageState::Weak) =>
            {
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    match &chain_row_stop {
                        Some(argument) => format!(
                            "Infection unknown: the call chain hands `{}` the argument `{argument}`, which is not an exact input value, so ripr cannot tell whether the changed behavior is activated",
                            owner.name
                        ),
                        None => format!(
                            "Infection unknown: a related test passes a computed argument for `{}`, so ripr cannot tell whether the changed boundary is activated",
                            owner_parameter_names(owner)
                                .first()
                                .cloned()
                                .unwrap_or_else(|| "the changed input".to_string())
                        ),
                    },
                )
            }
            _ => infect,
        };
        // RIPR-SPEC-0353: an all-bool `&&`/`||` owner body has no digit, call
        // or arithmetic to mark its tail a returned value, so the sink reads
        // unknown. When the related tests' literal rows tell the chain from
        // every one-step mutation, the tail is the owner's return and the
        // direct-return witness may complete.
        let (flow_sinks, propagation_witness) = match context.owner_fn.and_then(|owner| {
            crate::analysis::classify::exercised_bool_chain_return_sink(
                context.probe,
                &activation,
                &test_summaries,
                owner,
                owner_has_other_callers,
                assertion_rebinding.possible,
            )
            .map(|sink| (owner, sink))
        }) {
            Some((owner, sink)) => {
                let sinks = vec![sink];
                let witness =
                    crate::analysis::classify::constant_tail_witness(context.probe, owner, &sinks)
                        .map(PropagationWitnessDiagnostic::from_witness);
                (sinks, witness.or(propagation_witness))
            }
            None => (flow_sinks, propagation_witness),
        };
        // #15104: the changed whole-body constant tail is the owner's return,
        // but a `cfg` gate may compile this owner out for a twin the tests
        // run instead (the shared owner's gate decision). No direct-return
        // edge on it completes, whichever witness proposed one. #15198: the
        // same gate covers sibling whole-body direct-return tails (`format!`,
        // `concat!`, `Ok(..)`, admitted `Result::map`, scalar early returns).
        // #13037: the bare-name tail sink reads only the new-side owner too,
        // so its direct return does not complete when the diff removes more
        // of the owner than the tail line; an old owner that held more (a
        // deleted early return) may have returned the same value.
        let bare_tail_unpaired = context.bare_name_tail_unpaired;
        // #20644: the same holds for a whole-body tail of any shape.
        let whole_tail_unpaired = context.whole_body_tail_unpaired;
        let propagation_witness = propagation_witness.filter(|_| {
            !context.owner_may_be_swapped && !bare_tail_unpaired && !whole_tail_unpaired
        });
        let valid_witness = propagation_witness
            .as_ref()
            .and_then(|diagnostic| match diagnostic {
                PropagationWitnessDiagnostic::Valid(witness) => Some(witness),
                PropagationWitnessDiagnostic::InvalidDigest(_) => None,
            });
        let propagate =
            propagation_evidence_with_witness(context.probe, &flow_sinks, valid_witness);
        // #6780 review B2: when the owner is reached only through the
        // RIPR-SPEC-0159 chain (no related test calls it directly), the
        // tests observe a hop caller's result, not the owner's. Unless every
        // hop up to the highest one a test calls directly hands the call's
        // result to its caller's return, the owner's
        // change is not shown to reach that result: propagation is unknown
        // (an abstention), never credit or an actionable gap.
        // #6780 Devin review and round 5: a side effect or deleted call acts
        // on state, not on a returned value. It keeps its owner-local
        // effect-sink propagation only when every observed hop passes the
        // effect's target through from its own parameter (`wrapper(out) {
        // record(out) }`), so the test's caller-owned state is what changes.
        // A fresh temporary or a wrapper-local target is invisible to the
        // test: those abstain like a dropped result (fail closed).
        let effect_family = matches!(
            context.probe.family,
            ProbeFamily::SideEffect | ProbeFamily::CallDeletion
        );
        // The free-call chain's identity is one answer per probe.
        let free_chain_identity = std::cell::OnceCell::new();
        let propagate_before_chain = propagate.clone();
        let propagate = match (context.owner_fn, context.helper_chain.as_ref()) {
            // An already-unknown stage keeps its own reason.
            (Some(owner), Some(chain))
                if matches!(propagate.state, StageState::Yes | StageState::Weak)
                    && helper_only_reach(&context.related_tests)
                    // #6614, #7549: when every oracle on a caller's result
                    // is weak on its own terms, its gap is established
                    // without pairing the caller to the owner; only an
                    // oracle that might pin the owner abstains.
                    && !crate::analysis::classify::hop_reach_keeps_weak_oracle_gap(
                        owner,
                        chain,
                        &context.related_tests,
                        effect_family,
                        context.index,
                    )
                    && if effect_family {
                        !chain_passes_effect_target_to_observed_hops(
                            owner,
                            &context.probe.expression,
                            chain,
                            &context.related_tests,
                        )
                    } else {
                        let forwards = if matches!(context.probe.family, ProbeFamily::ReturnValue) {
                            crate::analysis::classify::chain_forwards_return_to_observed_hops(
                                &owner.name,
                                chain,
                                &context.related_tests,
                                context.index,
                                &free_chain_identity,
                            )
                        } else {
                            chain_forwards_to_observed_hops(
                                &owner.name,
                                chain,
                                &context.related_tests,
                                context.index,
                            )
                        };
                        !forwards
                            && field_projection.is_none()
                    } =>
            {
                if let Some(ledger) = returned_ledger.as_ref().filter(|ledger| {
                    crate::analysis::classify::returned_ledger_caller_is_observed(
                        ledger,
                        chain,
                        &context.related_tests,
                    )
                }) {
                    return_ledger_limit(&owner.name, ledger)
                } else {
                    let stop = if effect_family {
                        "a caller that does not pass the changed state through from its own parameter"
                    } else {
                        "a caller that does not forward its result unchanged"
                    };
                    StageEvidence::new(
                        StageState::Unknown,
                        Confidence::Low,
                        format!(
                            "Propagation unknown: the related tests reach `{}` only through {stop} ({HELPER_RESULT_NOT_FORWARDED})",
                            owner.name
                        ),
                    )
                }
            }
            _ => propagate,
        };
        let kept_gap = reach_only_chain::KeptGap::new(
            context,
            (&infect_before_chain, &propagate_before_chain),
            (&infect, &propagate),
        );
        // #16041: the related tests reach the owner only through a generic
        // entry's trait dispatch, whose hops are not shown to hand the
        // owner's result to the value they assert (fail closed).
        let propagate = match context.owner_fn {
            Some(owner)
                if context.generic_dispatch_only_reach
                    && helper_only_reach(&context.related_tests)
                    && matches!(propagate.state, StageState::Yes | StageState::Weak) =>
            {
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    format!(
                        "Propagation unknown: the related tests reach `{}` only through a generic entry's trait dispatch, which is not shown to forward its result ({HELPER_RESULT_NOT_FORWARDED})",
                        owner.name
                    ),
                )
            }
            _ => propagate,
        };
        // #5330: nor through a method named like the owner (fail closed).
        let propagate = match context.owner_fn {
            Some(owner)
                if context.namesake_delegation_only_reach
                    && matches!(propagate.state, StageState::Yes | StageState::Weak) =>
            {
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    format!(
                        "Propagation unknown: the related tests reach `{}` only through the method of its own name, which is not shown to forward its result ({HELPER_RESULT_NOT_FORWARDED})",
                        owner.name
                    ),
                )
            }
            _ => propagate,
        };
        // #15104: nor may the sinks alone credit it (fail closed).
        let propagate = match context.owner_fn {
            Some(owner)
                if context.owner_may_be_swapped
                    && matches!(propagate.state, StageState::Yes | StageState::Weak) =>
            {
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    format!(
                        "Propagation unknown: a `cfg` gate may compile `{}` out for a twin the related tests run instead (cfg_gated_owner)",
                        owner.name
                    ),
                )
            }
            Some(owner)
                if bare_tail_unpaired
                    && matches!(propagate.state, StageState::Yes | StageState::Weak) =>
            {
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    format!(
                        "Propagation unknown: the diff changes more of `{}` than the returned name's line, so the old owner's return is not established (bare_name_tail_unpaired)",
                        owner.name
                    ),
                )
            }
            Some(owner)
                if whole_tail_unpaired
                    && matches!(propagate.state, StageState::Yes | StageState::Weak) =>
            {
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    format!(
                        "Propagation unknown: the diff removes more of `{}` than its returned tail, so the old owner's return is not established (whole_body_tail_unpaired)",
                        owner.name
                    ),
                )
            }
            _ => propagate,
        };
        // Both defeats below depend only on the test's file (and the probe's
        // constant owner callee), never on the individual test. A
        // high-traffic owner relates to thousands of tests spread over a
        // few files; without memoization every test re-masked and
        // re-scanned its whole file source (profiled: ~80% of a 60 s
        // `ripr check` on a 505-line diff of this repository). The package
        // defeat is memoized per probe because it also depends on the
        // owner's package; the import scan does not, so it uses the
        // run-scoped per-file memo on the context.
        // #4478: the owner-side half of the owner-return pin, established
        // once per probe; `None` keeps every assertion on the token rule.
        // Every diff-classifier consumer of a covered equality uses this same
        // decision. Keep the original TestSummary and assertion cardinality;
        // filtering a clone would manufacture singleton matching fallbacks.
        let standard_equality = |test: &TestSummary, assertion: &OracleFact| {
            pin_syntax.admits_equality_macros(test, assertion, context.index)
        };
        let sibling_exclusion_admitted = |test: &TestSummary, assertion: &OracleFact| {
            pin_syntax.admits_assertion_context(test, assertion, context.index)
        };
        // #21408: `assert!(call == v)` under the plain macros, or its guard twin
        // where `Err` keeps its meaning (RIPR-SPEC-0197, lone-equality pins).
        let equality_twin = |test: &TestSummary, assertion: &OracleFact| {
            if context.probe.family != ProbeFamily::Predicate
                || !sibling_exclusion_admitted(test, assertion)
            {
                return None;
            }
            let graded = crate::analysis::classify::equality_twin::graded_as_assert_eq(assertion)?;
            if crate::analysis::classify::equality_twin::names_a_local_of_two_blocks(
                assertion, &test.body,
            ) {
                return None;
            }
            // Only for a test whose call is known to tell the versions apart.
            // Where the condition is not read (`x > 0.5`), an `assert_eq!` may be
            // credited for a call that shows nothing, and this form is not. New
            // code has no old version to pass on.
            if let Some(before) = context.probe.before.as_deref() {
                crate::analysis::test_grip_evidence::call_that_separates_the_edit(
                    context.owner_fn?,
                    (before.trim(), context.probe.expression.trim()),
                    &[test],
                    Some(context.index),
                    &|name| {
                        crate::analysis::classify::constant_of_owner(
                            context.index,
                            context.owner_fn?,
                            name,
                        )
                    },
                )?;
            }
            let guard = crate::analysis::extract::err_return_guard_twin(&assertion.text).is_some();
            let facts = context.index.files().get(&test.file)?;
            (!guard || !crate::analysis::syntax::source_binds_value_name(&facts.source, "Err"))
                .then_some(graded)
        };
        let resolved_owner = context.owner_fn.or_else(|| {
            super::owner::resolve_owner_function_by_enclosing_line(context.probe, context.index)
        });
        let tuple_rule6_withhold_pin = resolved_owner.and_then(|owner| {
            OwnerReturnPin::establish_tuple_rule6_token_withhold(
                context.probe,
                owner,
                context.index,
                context.owner_file_changed_lines.as_deref(),
                context.owner_old_body.as_deref(),
            )
        });
        // #21380: this witness says only that the line leaves the owner. The
        // pin must then run both versions on its call, and no other reading of
        // an assertion stands in for that pin.
        let rests_on_both_versions = propagation_witness.as_ref().is_some_and(|found| {
            found
                .witness()
                .limitations
                .iter()
                .any(|limit| limit == crate::analysis::classify::ENTERED_EXIT_LIMITATION)
        });
        let owner_return_pin = context
            .owner_fn
            .and_then(|owner| {
                use crate::analysis::probes::WholeFunctionArm;
                // A repeated arm value is placed by the parser's arm column
                // (#17463), so it takes main's ordinary pin path; only a
                // unique value binds the paired old line here.
                let old = match context.whole_function_arm {
                    Some(WholeFunctionArm::UniqueValue) => {
                        Some(context.owner_sole_change.as_deref()?)
                    }
                    Some(WholeFunctionArm::RepeatedValue) | None => None,
                };
                let pin = OwnerReturnPin::establish_for_diff(
                    context.probe,
                    owner,
                    context.index,
                    old,
                    context.owner_file_changed_lines.as_deref(),
                    crate::analysis::classify::OldOwner {
                        up_to_the_change: context.owner_old_body.as_deref(),
                        whole: context.whole_old_owner(),
                    },
                )?;
                let pin = if rests_on_both_versions {
                    pin.running_both_versions(owner, context.probe, context.index)?
                } else {
                    pin
                }
                .with_float_tail_sole_change(
                    context
                        .owner_sole_change
                        .as_deref()
                        .filter(|_| context.owner_file_attributes_inert),
                );
                // #14387: a closed guard-return pin needs the actual old owner.
                // A single paired replacement reconstructs it from the diff.
                pin.with_closed_guard_old_owner(
                    context.owner_sole_change.as_deref(),
                    owner,
                    context.probe.location.line,
                    context.index,
                    // The line counts are there only for a diff read in full.
                    context
                        .changed_files
                        .filter(|_| context.changed_line_counts.is_some()),
                )
            })
            // #21004: a test this diff edits keeps its pin on a constant body.
            .map(|pin| {
                let Some((touched, owner)) = context.diff_touched.zip(context.owner_fn) else {
                    return pin;
                };
                pin.keeping_edited_tests(
                    context.related_tests.iter().map(|(test, _)| *test),
                    &|test| touched.touches_test_or_helper(test, &owner.name),
                )
            })
            .map(|pin| {
                pin.of_added_owner(context.owner_is_added)
                    .of_unit_success(context.owner_is_added, context.owner_sole_change.as_deref())
            })
            // #19190: a whole-value field pin's old reading takes the owner's
            // earlier statements from the old owner, not the new one.
            .map(|pin| {
                pin.reading_old_owner(
                    context.owner_sole_change.is_some(),
                    context.owner_old_body.as_deref(),
                    context.owner_suffix_unchanged,
                )
            })
            // A bare-call closed reading takes the owner's other lines from
            // the old owner, not the new one.
            .map(|pin| match context.owner_fn {
                Some(owner) => pin.reading_closed_old_owner(
                    context.owner_sole_change.is_some(),
                    context.owner_old_whole_body.as_deref(),
                    context.probe.before.is_some(),
                    owner,
                    context.index,
                ),
                None => pin,
            })
            // #18826: a Display rendering reads the same swapped-back owner.
            .map(|pin| {
                pin.confirm_display_sole_change(
                    context.owner_sole_change.is_some(),
                    context
                        .owner_fn
                        .map_or(std::path::Path::new(""), |owner| owner.file.as_path()),
                    context.changed_line_counts,
                )
            })
            .and_then(|pin| {
                // #17305: the old text and position of the owner's only changed line.
                let sole_change = context
                    .owner_sole_change
                    .as_deref()
                    .zip(context.owner_fn)
                    .and_then(|(old, owner)| {
                        let line = context.probe.location.line.checked_sub(owner.start_line)?;
                        Some((owner, line, old))
                    });
                pin.with_err_variant_old_owner(
                    context.owner_removes_unpaired,
                    sole_change,
                    context.index,
                )
            });
        // RIPR-SPEC-0229: which owner-call input selects a changed arm.
        // A same-named function elsewhere (a trait method on another enum
        // with the same variant names) makes a direct call ambiguous; a
        // partial index cannot show the name is unique.
        // #12110: an `error_path` probe on a whole match arm reads the same
        // selector through its arm view, so a pin of the variant the change
        // removed can be tied to an input that reaches this arm.
        let selector_probe = match context.probe.family {
            ProbeFamily::MatchArm => Some(context.probe.clone()),
            ProbeFamily::ErrorPath => context.owner_fn.and_then(|owner| {
                let removed_line = context.owner_file_diff.and_then(|changed| {
                    changed.replaced_line_counterpart(context.probe.location.line)
                });
                error_path_selector_probe(
                    context.probe,
                    owner,
                    removed_line,
                    context.owner_file_diff,
                )
            }),
            _ => None,
        };
        let arm_selector = context
            .owner_fn
            .filter(|owner| {
                if selector_probe.is_none() {
                    return false;
                }
                if matches!(context.probe.family, ProbeFamily::ErrorPath) {
                    return true;
                }
                context.workspace_complete
                    && crate::analysis::classify::owner_is_unique_beside_tests(owner, context.index)
            })
            .and_then(|owner| {
                ArmSelector::establish_with_diff(
                    selector_probe.as_ref()?,
                    owner,
                    if matches!(context.probe.family, ProbeFamily::ErrorPath) {
                        context.owner_file_diff
                    } else {
                        None
                    },
                )
            })
            .map(|selector| {
                selector
                    .in_workspace(
                        context.index,
                        context
                            .related_tests
                            .iter()
                            .map(|(test, _)| test.file.as_path()),
                    )
                    // RIPR-SPEC-0229 (#6616): exact pattern pins through a verified
                    // local `assert_matches!`, read once per file per run.
                    .with_pattern_pins(
                        context.related_tests.iter().map(|(test, _)| *test),
                        |test, assertion| {
                            pin_syntax.exact_pattern_pin_value(test, assertion, context.index)
                        },
                    )
                    // RIPR-SPEC-0229 decision 5: a check helper's borrowed
                    // assertion (#6482) under the owner pin's helper
                    // identity gates, as boundary pairing reads it.
                    .with_helper_loans(
                        context.related_tests.iter().map(|(test, _)| *test),
                        pin_syntax,
                        context.index,
                    )
                    // RIPR-SPEC-0229 decision 7: a constant-row table's cells (#5328).
                    .with_table_rows(context.related_tests.iter().map(|(test, _)| *test))
                    // #17419: `let`-bound tuple arguments of a projected
                    // tuple scrutinee, the shape `ripr agent stub` prints.
                    .with_let_bound_inputs(context.related_tests.iter().map(|(test, _)| *test))
                    // #21775: the call or its input held in a plain local.
                    .with_test_locals(
                        context.related_tests.iter().map(|(test, _)| *test),
                        pin_syntax,
                        context.index,
                        context.owner_fn,
                    )
            });
        let field_oracle_needs_admission = arm_selector
            .as_ref()
            .filter(|_| matches!(context.probe.family, ProbeFamily::MatchArm))
            .is_some_and(ArmSelector::field_oracle_needs_admission);
        // RIPR-SPEC-0297 / #9836: an unsafe Display write edit needs its
        // admitted owner pin; generic token overlap cannot establish that
        // the changed format output is discriminated.
        let fmt_write_tail = context
            .owner_fn
            .is_some_and(crate::analysis::classify::is_display_fmt_owner)
            && matches!(
                &propagation_witness,
                Some(PropagationWitnessDiagnostic::Valid(witness))
                    if witness.limitations.iter().any(|limit| limit == "fmt_write_owner_tail")
            );
        let fmt_literal_edit = fmt_write_tail
            && crate::analysis::classify::changes_only_string_literals(
                context.probe.before.as_deref(),
                context.probe.after.as_deref(),
            );
        let fmt_display_assertion = |test: &TestSummary, assertion: &OracleFact| {
            fmt_write_tail
                && context.owner_fn.is_some_and(|owner| {
                    crate::analysis::classify::assertion_pins_display_string(
                        test,
                        assertion,
                        owner,
                        context.index,
                    )
                })
        };
        let fmt_display_pin = |test: &TestSummary, assertion: &OracleFact| {
            fmt_literal_edit && fmt_display_assertion(test, assertion)
        };
        let assertion_admitted = |test: &TestSummary, assertion: &OracleFact| {
            pin_syntax.admits_equality_assertion(
                context.probe,
                context.owner_fn,
                test,
                assertion,
                context.index,
            ) && (!field_oracle_needs_admission
                || pin_syntax.admits(test, assertion, context.index))
        };
        // RIPR-SPEC-0094 Part D: the state a deleted `self.callee(..)` writes,
        // established once per probe; `None` keeps the Part C reading.
        let effect_carrier = context.owner_fn.and_then(|owner| {
            EffectStateCarrier::establish_with_methods(
                context.probe,
                owner,
                context.index,
                context.workspace_complete,
                &proximity_reach.effect_methods,
            )
            .or_else(|| {
                EffectStateCarrier::unbounded_receiver_effect(
                    context.probe,
                    owner,
                    context.index,
                    context.workspace_complete,
                    &proximity_reach.effect_methods,
                )
            })
        });
        let directly_written_field = context.owner_fn.and_then(|owner| {
            EffectStateCarrier::directly_written_field(
                context.probe,
                owner,
                context.index,
                context.workspace_complete,
                &proximity_reach.effect_methods,
            )
        });
        let package_defeats_by_file = FileDefeatMemo::default();
        // The run-level graph is lazy and shared with reach-limit disclosure
        // (#6778). Keep this owner walk local to the probe; unused proximity
        // gates still do not build the graph.
        let owner_reach = std::cell::OnceCell::new();
        // #23280: the old value that a changed `fetch_add(n)` hands back does
        // not show the change either; the walk answers that with #17875.
        if let Some(owner) = context.owner_fn
            && let Some(returned) =
                crate::analysis::classify::OldValueReturned::of(context.probe, owner, context.index)
        {
            owner_reach.get_or_init(|| {
                proximity_reach
                    .owner_reach(&owner.name)
                    .handing_back_the_old_value(returned)
            });
        }

        // #17875: an assertion whose every owner-named call runs another
        // type's own method. #21039: it also cannot pair a boundary input
        // with the oracle. Both ask about the same assertions, and one answer
        // types every receiver in the text: keep it.
        let other_receiver_reads = std::cell::RefCell::new(BTreeMap::new());
        let reads_other_receiver = |test: &TestSummary, assertion: &OracleFact| {
            let Some(owner) = context.owner_fn else {
                return false;
            };
            let key = (
                test.file.clone(),
                test.start_line,
                assertion.line,
                assertion.text.to_string(),
            );
            if let Some(known) = other_receiver_reads.borrow().get(&key) {
                return *known;
            }
            let text =
                assertion_text_with_local_initializers(context.index, test, &assertion.text, owner);
            let read = owner_reach
                .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                .assertion_reads_other_receiver_method(owner, test, assertion, &text);
            other_receiver_reads.borrow_mut().insert(key, read);
            read
        };
        // Such an assertion still pairs when it may compare that method's result
        // with the owner's.
        let compares_owner_result = |test: &TestSummary, assertion: &OracleFact| {
            context.owner_fn.is_none_or(|owner| {
                owner_reach
                    .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                    .owner_result_may_reach_assertion(owner, test, assertion)
            })
        };
        let pushed_path = std::cell::OnceCell::<Option<String>>::new();
        let assigned_path = std::cell::OnceCell::<Option<String>>::new();
        let written_field = std::cell::OnceCell::new();
        let owner_locals = context
            .owner_fn
            .map(owner_local_binding_names)
            .unwrap_or_default();
        let owner_parameters = context
            .owner_fn
            .map(owner_parameter_names)
            .unwrap_or_default();
        // #20413: result-side variants of a changed arm the owner also
        // yields elsewhere confirm nothing by name.
        let arm_result_variants_shared = context
            .owner_fn
            .map(|owner| crate::analysis::classify::shared_result_variants(context.probe, owner))
            .unwrap_or_default();
        // RIPR-SPEC-0228 keyed reads: only a map insert reads these names,
        // and only one at the owner's top level (not under a branch, loop or
        // closure), in an owner that touches that map nowhere else but to
        // read it. An earlier `return` can still skip it; the reveal side's
        // consumed-result and empty-start rules cover that. A
        // parameter the owner rebinds in its body (`let sku = "LAST"`) may
        // not be what a later use of its name holds, so it keys nothing.
        let free_fn_owner = std::cell::OnceCell::<bool>::new();
        let constructor_memo: RefCell<BTreeMap<(String, String, String), bool>> =
            RefCell::new(BTreeMap::new());
        let owner_argument_names: Vec<String> = context
            .owner_fn
            .filter(|function| {
                unconditional_owner_insert_field(
                    function.body.as_str(),
                    function.start_line,
                    context.probe.location.line,
                )
                .is_some_and(|field| {
                    owner_touches_field_only_at(
                        context.index,
                        &function.id.0,
                        function.body.as_str(),
                        function.start_line,
                        context.probe.location.line,
                        &field,
                    )
                })
            })
            .map(|function| {
                call_parameter_names(function)
                    .into_iter()
                    .map(|name| {
                        if name.is_empty() || parameter_rebound(function.body.as_str(), &name) {
                            String::new()
                        } else {
                            name
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        // #5830/#7024: names of functions that transitively call the owner,
        // computed once per owner per run through the attached memo, when an
        // assertion asks or when the related-test window is ordered (#15026). The memo answers under its borrow without
        // cloning; unit-test contexts without a memo keep the per-probe cell.
        let owner_callers = std::cell::OnceCell::new();
        // #21140: only a condition is credited by an assertion on the test's
        // own values; every other family already refuses it, and its next step
        // reads the assertion's own strength.
        let reads_a_condition = context.probe.family == ProbeFamily::Predicate;
        // Whether such an assertion was refused, so the same-test pairing
        // below can still name the missing pairing as the reason.
        let own_values_refused = std::cell::Cell::new(false);
        let cleaned_argument = crate::analysis::classify::CleanedArgument::of(context);
        // #20444, #20854: whether the assertion reads the
        // same on both versions.
        let reads_the_same = |test: &TestSummary, assertion: &str| {
            cleaned_argument
                .as_ref()
                .is_some_and(|cleaned| cleaned.leaves(test, assertion))
                || context
                    .moved_expectations
                    .zip(context.owner_fn)
                    .is_some_and(|(moved, owner)| {
                        moved.expected_side_moves(
                            context.index,
                            test,
                            assertion,
                            owner,
                            crate::analysis::classify::OwnerGuardChange {
                                sole_line: context.owner_sole_change.as_deref(),
                                line: context.probe.location.line,
                                old_body: context.owner_old_body.as_deref(),
                            },
                        )
                    })
        };
        let expected_reaches_owner = |ty: Option<&str>, name: &str| {
            context.owner_fn.is_some_and(|owner| {
                if let Some(memo) = context.owner_caller_names {
                    return memo.caller_reaches(context.index, owner, ty, name);
                }
                owner_callers
                    .get_or_init(|| transitive_caller_names(owner, context.index))
                    .iter()
                    .any(|(caller_type, caller)| {
                        caller == name && ty.is_none_or(|ty| caller_type.as_deref() == Some(ty))
                    })
            })
        };
        // #3731 review (F11): the related test's file source is reachable
        // here, so the caller computes the same-name-import defeat per test
        // instead of restructuring the reveal inputs.
        let import_defeats = |test: &TestSummary, callee: &str| {
            context.index.files().get(&test.file).is_some_and(|facts| {
                context.test_file_imports_foreign_callee_name(&test.file, &facts.source, callee)
                    // #22716: `use facade::owner;` names the owner when the
                    // workspace crate `facade` re-exports it.
                    && !context.owner_fn.is_some_and(|owner| {
                        owner.name == callee
                            && written_imports_reach_owner(test, owner, context.index, pin_syntax)
                    })
            })
        };
        // #3731 review (G1): the test's OWN package defining a same-named
        // function defeats the bare-scrutinee binding the same way a foreign
        // import does — the bare call in that test may bind the local
        // definition while the changed owner lives in another package.
        // Index-backed, not a new lexical scan: package scopes come from the
        // shared `package_prefix` authority and the same-named definition
        // from the workspace's indexed functions. Both package scopes must
        // resolve; an unscopable side (single-crate relative paths, absolute
        // paths) keeps today's behavior.
        let cross_package_name_defeats = |test: &TestSummary, callee: &str| {
            memoized_file_defeat(&package_defeats_by_file, &test.file, callee, || {
                let Some(test_package) = package_prefix(&test.file) else {
                    return false;
                };
                let Some(owner_package) = owner_package.as_deref() else {
                    return false;
                };
                if test_package == owner_package {
                    return false;
                }
                context.index.functions().iter().any(|function| {
                    function.name == callee
                        && package_prefix(&function.file).as_deref() == Some(test_package.as_str())
                })
            })
        };
        // #8116 (review 5817339252): the structural lookup above is shared per
        // (file, callee), but the SCIP lift reads this test's own calls, so it
        // is evaluated per test and never enters the file memo.
        let cross_package_defeats = |test: &TestSummary, callee: &str| {
            if !cross_package_name_defeats(test, callee) {
                return false;
            }
            // #22638: the test's scopes may bind every such call to the
            // owner's crate (`use dependency::owner;`), whatever its own
            // package names the same.
            if context.owner_fn.is_some_and(|owner| {
                owner.name == callee
                    && test_calls_the_owner_in_its_dependency(context.index, test, owner)
            }) {
                return false;
            }
            // #8116 (review 5783736897): the defeat lifts only when every
            // same-named call in the test resolves to the owner, matching
            // `scip_reference_admits_owner_call`. One call that binds a
            // local function keeps the defeat, whatever order it appears.
            if let (Some(bindings), Some(root), Some(owner)) = (
                context.scip_bindings,
                context.workspace_root,
                context.owner_fn,
            ) && test.calls.iter().any(|call| call.name == callee)
                && test
                    .calls
                    .iter()
                    .filter(|call| call.name == callee)
                    .all(|call| {
                        let Some(owner_range) = context
                            .index
                            .files()
                            .get(&owner.file)
                            .and_then(|facts| owner.body.range_in(&facts.data().source))
                        else {
                            return false;
                        };
                        let Some(source_line) =
                            context.index.files().get(&test.file).and_then(|facts| {
                                call.line
                                    .checked_sub(1)
                                    .and_then(|line| facts.data().source.lines().nth(line))
                            })
                        else {
                            return false;
                        };
                        let same_line_count = test
                            .calls
                            .iter()
                            .filter(|other| other.name == callee && other.line == call.line)
                            .count();
                        bindings.call_resolves_to_owner(
                            root,
                            &test.file,
                            call.line,
                            source_line,
                            callee,
                            &owner.file,
                            &owner.name,
                            owner_range,
                            same_line_count,
                        )
                    })
            {
                return false;
            }
            true
        };
        // #15274: a value arm of a one-line tail `if` sits on its condition's
        // line, where the branch-selection readers (tuple guard, agreeing
        // inputs) that hold an own-line arm to the branch its tests take do
        // not read it. Only the owner-return pin, which evaluates the old and
        // new owner on the test's inputs, may confirm such an arm.
        let inline_tail_if_arm_pin_required = context.probe.family == ProbeFamily::ReturnValue
            && context.owner_fn.is_some_and(|owner| {
                context
                    .probe
                    .location
                    .line
                    .checked_sub(owner.start_line)
                    .and_then(|line| owner.body.lines().nth(line))
                    .is_some_and(|line| {
                        line.trim() != context.probe.expression.trim()
                            && crate::analysis::classify::inline_tail_if_has_arm(
                                line,
                                &context.probe.expression,
                            )
                    })
            });
        // #20273: an early `return Err(..);` is the only source of the
        // pinned error only when the owner's other exits cannot build it
        // (RIPR-SPEC-0197's early `Err` gates). An assertion that names the
        // variant does not show that: the tail `s.parse().map_err(|_| E::V)`
        // returns the same `Err(E::V)`, so the pin passes on both versions.
        // Where the gates hold, the earlier reading stays.
        let early_err_pin_required = context.owner_fn.is_some_and(|owner| {
            crate::analysis::classify::early_err_may_share_its_value(
                context.probe,
                owner,
                &context.related_tests,
                context.index,
                context.owner_file_changed_lines.as_deref(),
            )
        });
        let map_callback_pin_required = context.whole_function_arm.is_some()
            || rests_on_both_versions
            || inline_tail_if_arm_pin_required
            || matches!(
                &propagation_witness,
                Some(PropagationWitnessDiagnostic::Valid(witness))
                    if witness.limitations.iter().any(|limit| limit == "result_map_callback_payload")
            );
        // #17829: a loop over a literal range runs, but a call that reads its
        // variable observes the change only where the two versions differ.
        let range_input_baseline = std::cell::OnceCell::new();
        let range_input_may_pin = |test: &TestSummary, assertion: &OracleFact| {
            let baseline = range_input_baseline.get_or_init(|| {
                let old = context.owner_sole_change.as_deref()?;
                let owner = context.owner_fn?;
                let changed = context.probe.location.line.checked_sub(owner.start_line)?;
                let mut lines: Vec<&str> = owner.body.lines().collect();
                *lines.get_mut(changed)? = old;
                Some(lines.join("\n"))
            });
            crate::analysis::test_grip_evidence::literal_range_call_may_pin(
                context.owner_fn,
                baseline.as_deref(),
                test,
                assertion,
            )
        };
        // #22209: a call that takes another exit cannot notice the changed
        // `Err(..)`, even when both exits return the same variant.
        let skipped_error_return = context
            .owner_fn
            .filter(|_| {
                matches!(
                    context.probe.family,
                    ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
                )
            })
            .and_then(|owner| {
                crate::analysis::classify::SkippedErrorReturn::read(
                    owner,
                    context.probe.location.line.checked_sub(owner.start_line)?,
                    context.helper_chain.as_ref(),
                )
            });
        let skips_changed_error = |assertion: &OracleFact| {
            skipped_error_return
                .as_ref()
                .is_some_and(|skipped| skipped.skipped_by(assertion))
        };
        let direct_owner_pin_admits = |test: &TestSummary, assertion: &OracleFact| {
            if skips_changed_error(assertion) {
                return false;
            }
            if !range_input_may_pin(test, assertion) {
                return false;
            }
            owner_return_pin.as_ref().is_some_and(|pin| {
                pin.admits(
                    test,
                    assertion,
                    context.index,
                    &|file, name| {
                        context.index.files().get(file).is_some_and(|facts| {
                            context.test_file_imports_foreign_callee_name(file, &facts.source, name)
                        })
                    },
                    pin_syntax,
                ) || pin.admits_claims_payload_eq(
                    test,
                    assertion,
                    context.index,
                    &|file, name| {
                        context.index.files().get(file).is_some_and(|facts| {
                            context.test_file_imports_foreign_callee_name(file, &facts.source, name)
                        })
                    },
                    pin_syntax,
                ) || pin.admits_tolerance_macro(
                    test,
                    assertion,
                    context.index,
                    &|file, name| {
                        context.index.files().get(file).is_some_and(|facts| {
                            context.test_file_imports_foreign_callee_name(file, &facts.source, name)
                        })
                    },
                    pin_syntax,
                )
            })
        };
        // #22844: `assert!(check(x).is_ok())` compares the whole of `Ok(())`,
        // so it is graded as the exact pin it is read as.
        let unit_success_pins = |test: &TestSummary| -> Vec<OracleFact> {
            let Some(pin) = owner_return_pin.as_ref() else {
                return Vec::new();
            };
            test.assertions
                .iter()
                .filter(|fact| {
                    pin.admits_unit_success(
                        test,
                        fact,
                        context.index,
                        &|file, name| {
                            context.index.files().get(file).is_some_and(|facts| {
                                context.test_file_imports_foreign_callee_name(
                                    file,
                                    &facts.source,
                                    name,
                                )
                            })
                        },
                        pin_syntax,
                    )
                })
                .map(|fact| OracleFact {
                    kind: OracleKind::ExactValue,
                    strength: OracleStrength::Strong,
                    ..fact.clone()
                })
                .collect()
        };
        // RIPR-SPEC-0197 (#19534): the same-file tolerance macro calls the
        // pin admits, graded as the exact pin they are read as. Extraction
        // lists no oracle for them, so nothing else sees one.
        let tolerance_pins = |test: &TestSummary| -> Vec<OracleFact> {
            if owner_return_pin.is_none() {
                return Vec::new();
            }
            pin_syntax
                .tolerance_candidates(test, context.index)
                .into_iter()
                .filter(|fact| direct_owner_pin_admits(test, fact))
                .map(|fact| OracleFact {
                    kind: OracleKind::ExactValue,
                    strength: OracleStrength::Strong,
                    ..fact
                })
                .chain(unit_success_pins(test))
                .collect()
        };
        let owner_pin_admits = |test: &TestSummary, assertion: &OracleFact| {
            if !range_input_may_pin(test, assertion) {
                return false;
            }
            // Refuses every owner-pin route, not only token overlap: none of them
            // observes the written output without an admitted display pin.
            if fmt_write_tail && !fmt_literal_edit {
                return false;
            }
            if map_callback_pin_required {
                return direct_owner_pin_admits(test, assertion);
            }
            // #5352: an exact assertion on the helper chain's entry pins
            // the owner's returned value when every observed hop
            // forwards it (the entry form of the owner-return pin).
            let entry_pinned = matches!(context.probe.family, ProbeFamily::ReturnValue)
                && context.owner_fn.is_some_and(|owner| {
                    context.helper_chain.as_ref().is_some_and(|chain| {
                        chain_entry_pin_admits(
                            &owner.name,
                            &context.probe.expression,
                            chain,
                            &context.related_tests,
                            context.index,
                            (test, assertion),
                            &free_chain_identity,
                        )
                    })
                });
            entry_pinned
                || byte_peek_assertion(test, assertion) == Some(true)
                || fmt_display_pin(test, assertion)
                || field_projection.as_ref().is_some_and(|receipt| {
                    receipt.valid_for(context.probe) && receipt.admits(test, assertion)
                })
                || fallible_checks.iter().any(|receipt| {
                    receipt.valid_for(context.probe) && receipt.admits(test, assertion)
                })
                || direct_owner_pin_admits(test, assertion)
        };
        // #9766: the per-assertion fact that the fixture-receiver owner gate
        // itself admitted this assertion. Another owner-pin route (chain
        // entry, display, projection or fallible-check receipt) credits the
        // pin without reading any literal fixture data.
        let fixture_receiver_pin_admits = |test: &TestSummary, assertion: &OracleFact| {
            owner_return_pin
                .as_ref()
                .is_some_and(OwnerReturnPin::reads_literal_fixture_receiver)
                && owner_pin_admits(test, assertion)
                && direct_owner_pin_admits(test, assertion)
        };
        let recording_double = context.owner_fn.and_then(|owner| {
            EffectStateCarrier::recording_double(
                context.probe,
                owner,
                context.index,
                context.workspace_complete,
            )
        });
        let fallback_expansion = crate::analysis::classify::ImplicitExpansionMemo::default();
        let expansion = crate::analysis::classify::ImplicitExpansionContext::new(
            context.index,
            context.implicit_expansion.unwrap_or(&fallback_expansion),
        );
        // #9849: only an established unconditional bool whole-return may
        // borrow the existing predicate boundary authority through a wrapper.
        // This view supplies activation facts, never a second classification.
        let wrapper_boundary_probe = (matches!(context.probe.family, ProbeFamily::ReturnValue)
            && helper_only_reach(&context.related_tests)
            && owner_return_pin
                .as_ref()
                .is_some_and(OwnerReturnPin::is_unconditional_boolean_tail))
        .then(|| {
            let mut predicate = context.probe.clone();
            predicate.family = ProbeFamily::Predicate;
            predicate
        });
        // Reveal asks once per assertion. Compute the whole-test activation
        // only once per original test, and borrow its rows instead of copying
        // them for each assertion. File/name/coordinate retain provenance.
        let wrapper_activations = RefCell::new(BTreeMap::new());
        // #14562, #14701: the owner's source line at a predicate or
        // field_construction probe, so reveal can tell a change that sets one
        // field of a returned record.
        let record_field_line = matches!(
            context.probe.family,
            ProbeFamily::Predicate | ProbeFamily::FieldConstruction
        )
        .then(|| {
            let function = context
                .owner_fn
                .filter(|function| owner_returns_record(function.body.as_str()))?;
            let offset = context
                .probe
                .location
                .line
                .checked_sub(function.start_line)?;
            function
                .body
                .as_str()
                .lines()
                .nth(offset)
                .map(str::to_string)
        })
        .flatten();
        // #14701: the shared execution and macro-binding admission for a
        // bare `assert!` field pin, which the family gate skips for these
        // probe families.
        // A `use` in the test's file may bind the owner's bare name to
        // another function of the same crate (`use crate::rival::opts;`),
        // which the foreign-import defeat does not see.
        let bool_field_pin_admitted = |test: &TestSummary, assertion: &OracleFact| {
            !test.attrs.iter().any(|attr| attr.contains("should_panic"))
                && pin_syntax.admits(test, assertion, context.index)
                && context
                    .owner_fn
                    .is_some_and(|owner| !use_may_rebind_owner(&test.file, owner, context.index))
        };
        // #14701: the record field a predicate probe sets, for the same-test
        // pairing's bool-field pin.
        let pairing_bool_field = record_field_line
            .as_deref()
            .filter(|_| matches!(context.probe.family, ProbeFamily::Predicate))
            .and_then(|line| predicate_initialized_field(line, &context.probe.expression));
        let pairing_returned_tuple = matches!(context.probe.family, ProbeFamily::Predicate)
            .then(|| returned_tuple_holding_predicate(context.probe, context.owner_fn))
            .flatten();
        // #13037: an exact pin of a bare owner call whose literal arguments
        // statically run the owner into the branch returning the changed
        // expression observes that expression's value. Same execution,
        // macro-binding and `use` admission as the bool field pin; reveal adds
        // the import and cross-package defeats. The owner's name must also be
        // unique in a complete index, so a bare call cannot reach a same-named
        // free function, test stub or associated function instead (#8059).
        let owner_constants = context.owner_fn.and_then(|owner| {
            context
                .index
                .files()
                .get(&owner.file)
                .map(|facts| facts.source.to_string())
        });
        let owner_name_unique = context.workspace_complete
            && context
                .owner_fn
                .is_some_and(|owner| callee_is_unique(&owner.name, context.index));
        // Only a top-level owner reads the file's top-level constants by bare
        // name; a nested module resolves the name through its own imports
        // (#14950 review).
        let owner_constant = |name: &str| {
            owner_constants
                .as_deref()
                .filter(|source| {
                    context
                        .owner_fn
                        .and_then(|owner| owner.start_line.checked_sub(1))
                        .and_then(|index| source.lines().nth(index))
                        .is_some_and(|line| !line.starts_with(char::is_whitespace))
                })
                .and_then(|source| top_level_constant(source, name))
        };
        // A file that rebinds a primitive type name (`type i32 = u8;`, or a
        // `use` naming one) can change the width a primitive-spelled type in
        // the owner has, which the fold cannot see (#14950 review).
        // The scan reads the whole file, so it runs at most once per probe
        // and only for a probe the pin can admit: asked eagerly, every
        // probe of a file read the file again (#15621).
        let owner_types_are_primitive = std::cell::OnceCell::new();
        let owner_types_are_primitive = || {
            *owner_types_are_primitive.get_or_init(|| {
                context.owner_fn.is_some_and(|owner| {
                    owner_constants.as_deref().is_some_and(|source| {
                        owner
                            .start_line
                            .checked_sub(1)
                            .and_then(|index| source.lines().nth(index))
                            .is_some_and(|line| !line.starts_with(char::is_whitespace))
                            && !file_may_rebind_primitive_type(source)
                    })
                })
            })
        };
        // #20277 review: whether some related assertion's owner call is not
        // shown to leave before the probe's line, read once per finding.
        let some_owner_pin_may_reach = std::cell::OnceCell::new();
        let reached_tail_pin = |test: &TestSummary, assertion: &OracleFact| {
            let tuple_text = pairing_returned_tuple
                .as_ref()
                .filter(|returned| returned.may_be_bypassed)
                .map(|returned| returned.text.as_str());
            (matches!(context.probe.family, ProbeFamily::ReturnValue) || tuple_text.is_some())
                && owner_name_unique
                && owner_types_are_primitive()
                && bool_field_pin_admitted(test, assertion)
                && context.owner_fn.is_some_and(|owner| {
                    // An integration test may pin the owner through its own
                    // library path with no `use` (`pkg::owner(..)`). The fold
                    // reads a bare owner call only, so the established path
                    // is read as that call; any other qualified spelling
                    // stays unevaluated.
                    let qualified_owner_path =
                        crate::analysis::classify::own_crate_qualified_owner_path(
                            context.index,
                            test,
                            owner,
                        );
                    // #16006: a returned tuple a call may bypass is read by
                    // the tuple reader; every other seam is one branch of an
                    // `if` tail.
                    match tuple_text {
                        Some(text) => {
                            crate::analysis::test_grip_evidence::returned_tuple_tail_reached_by_call(
                                owner,
                                text,
                                context.probe.location.line,
                                &assertion.text,
                                qualified_owner_path.as_deref(),
                                test,
                                &owner_constant,
                            )
                        }
                        None => {
                            crate::analysis::test_grip_evidence::return_seam_tail_reached_by_call(
                                owner,
                                &context.probe.expression,
                                context.probe.location.line,
                                &assertion.text,
                                qualified_owner_path.as_deref(),
                                test,
                                &owner_constant,
                            )
                        }
                    }
                })
        };
        // #16968: an integration test pins the owner through the package's
        // own library path (`pkg::owner(50)`), which the owner pin reads
        // only as a bare call, so a value arm of a one-line tail `if`
        // (`if n > 9 { 2 } else { 1 }`), which only the owner pin may
        // confirm, read `weakly_exposed` while the same arm on a line of its
        // own was credited by the reached-tail pin. Here the reached-tail pin
        // establishes the spelling, the call's identity and the assertion's
        // admission and runs the owner into the changed arm, and the owner
        // pin's closed reader must still show that the pinned value is one
        // of the two versions' results there. The route is scoped to the
        // crate-qualified spelling (a bare call keeps the owner pin's own
        // identity checks) and, like the reached-tail credit, refuses a test
        // body that rebinds the owner's name: fail closed, not a reader of
        // which binding a call resolves to.
        // #15274: a changed guard `return <lit>;` is not the tail, so the
        // reached-tail reader cannot run the owner into it. The closed
        // reader below needs no such run: it credits the pin only when the
        // two versions return different values for the call's literal
        // arguments, which already means the call takes the changed exit.
        // The guard route keeps the reached-tail pin's admission (an
        // `assert_eq!` equality, a unique primitive owner, execution and
        // `use` admission) and the same qualified spelling, identity and
        // shadowing checks.
        let guard_return_qualified_pin = |test: &TestSummary, assertion: &OracleFact| {
            context.probe.family == ProbeFamily::ReturnValue
                && context.probe.expression.trim_start().starts_with("return ")
                && assertion.text.trim_start().starts_with("assert_eq!")
                && owner_name_unique
                && owner_types_are_primitive()
                && bool_field_pin_admitted(test, assertion)
        };
        let inline_arm_reached_pin = |test: &TestSummary, assertion: &OracleFact| {
            (inline_tail_if_arm_pin_required && reached_tail_pin(test, assertion)
                || guard_return_qualified_pin(test, assertion))
                && context
                    .owner_fn
                    .zip(owner_return_pin.as_ref())
                    .is_some_and(|(owner, pin)| {
                        if crate::analysis::classify::test_shadows_owner(test, &owner.name) {
                            return false;
                        }
                        let Some(qualified_owner_path) =
                            crate::analysis::classify::own_crate_qualified_owner_path(
                                context.index,
                                test,
                                owner,
                            )
                        else {
                            return false;
                        };
                        crate::analysis::test_grip_evidence::reached_tail_pin_operands(
                            owner,
                            &assertion.text,
                            Some(qualified_owner_path.as_str()),
                            test,
                        )
                        .is_some_and(|(call, expected)| {
                            pin.closed_guard_pin_discriminates(&call, &expected)
                        })
                    })
        };
        // #20467, #21796: the changed line returns one closed value in both
        // versions, and the test's own literal arguments run the owner onto
        // that line. Admission and identity are those of the reached-tail pin.
        let returned_value_change = context
            .owner_fn
            .zip(context.owner_sole_change.as_deref())
            .filter(|_| {
                matches!(context.probe.family, ProbeFamily::ReturnValue)
                    && context.owner_file_attributes_inert
                    && owner_name_unique
            })
            .and_then(|(owner, old_line)| {
                crate::analysis::test_grip_evidence::ReturnedValueChange::read(
                    owner,
                    &context.probe.expression,
                    context.probe.location.line,
                    old_line,
                    context.index,
                )
            });
        let returned_value_pinned = |test: &TestSummary, assertion: &OracleFact| {
            context
                .owner_fn
                .zip(returned_value_change.as_ref())
                .is_some_and(|(owner, change)| {
                    owner_types_are_primitive()
                        && bool_field_pin_admitted(test, assertion)
                        && !crate::analysis::classify::test_shadows_owner(test, &owner.name)
                        && change.pinned_by(
                            owner,
                            &assertion.text,
                            crate::analysis::classify::own_crate_qualified_owner_path(
                                context.index,
                                test,
                                owner,
                            )
                            .as_deref(),
                            test,
                            &owner_constant,
                        )
                })
        };
        let owner_return_pin_admits = |test: &TestSummary, assertion: &OracleFact| {
            if skips_changed_error(assertion) {
                return false;
            }
            owner_pin_admits(test, assertion)
                || returned_value_pinned(test, assertion)
                || range_input_may_pin(test, assertion) && inline_arm_reached_pin(test, assertion)
        };
        let agreeing_tuple_token_withhold = |test: &TestSummary, assertion: &OracleFact| {
            skips_changed_error(assertion)
                || [owner_return_pin.as_ref(), tuple_rule6_withhold_pin.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|pin| {
                        pin.agreeing_tuple_rule6_withholds_token(
                            test,
                            assertion,
                            context.index,
                            pin_syntax,
                        )
                    })
        };
        let returned_value_missed = |test: &TestSummary, assertion: &OracleFact| {
            context
                .owner_fn
                .zip(returned_value_change.as_ref())
                .is_some_and(|(owner, change)| {
                    owner_types_are_primitive()
                        && !crate::analysis::classify::test_shadows_owner(test, &owner.name)
                        && change.missed_by(
                            owner,
                            &assertion.text,
                            crate::analysis::classify::own_crate_qualified_owner_path(
                                context.index,
                                test,
                                owner,
                            )
                            .as_deref(),
                            test,
                            &owner_constant,
                        )
                })
        };
        // #21796: the return sink of a changed variant is known however the
        // owner gets there. Only a call that came from the changed line, by
        // the fold above or because no other exit gives the expected variant,
        // reads it.
        // A sink that a hand-written `==` leaves unknown stays as it is.
        let changed_variant = (!variant_compares_leniently)
            .then(|| {
                crate::analysis::classify::changed_returned_variant(context.probe, context.owner_fn)
            })
            .flatten();
        let sole_variant_exit = changed_variant.as_ref().zip(context.owner_fn).and_then(
            |((after, self_type), owner)| {
                crate::analysis::test_grip_evidence::SoleVariantExit::read(
                    owner,
                    self_type.as_deref(),
                    context.probe.location.line,
                    context.probe.before.as_deref(),
                    after,
                    context.index,
                )
            },
        );
        let returned_variant_unplaced = |test: &TestSummary, assertion: &OracleFact| {
            changed_variant.is_some()
                && matches!(assertion.strength, OracleStrength::Strong)
                && !returned_value_pinned(test, assertion)
                && !context
                    .owner_fn
                    .zip(sole_variant_exit.as_ref())
                    .is_some_and(|(owner, exit)| exit.pinned_by(&owner.name, &assertion.text, test))
        };
        let agreeing_tuple_token_withhold = |test: &TestSummary, assertion: &OracleFact| {
            returned_value_missed(test, assertion)
                || returned_variant_unplaced(test, assertion)
                || agreeing_tuple_token_withhold(test, assertion)
        };
        // #18663: only a workspace the index read completely, and an owner
        // whose sole change is a plain `return Err(..)` line, can name the
        // guard whose entry makes a pin of the removed variant observe it.
        let removed_exit_guard = context
            .owner_fn
            .zip(context.owner_sole_change.as_deref())
            .filter(|_| {
                context.workspace_complete
                    && matches!(
                        context.probe.family,
                        ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
                    )
            })
            .and_then(|(owner, old_line)| {
                removed_exit_guard(context.probe, owner, old_line, context.index)
            });
        let self_copy_authority = context.owner_fn.and_then(|owner| {
            crate::analysis::classify::SelfCopyComparisonAuthority::establish(
                context.probe,
                owner,
                context.index,
            )
        });
        // #21004: beside a body that became one constant, only the pin tells
        // whether the test noticed.
        let map_callback_pin_required = map_callback_pin_required
            || owner_return_pin
                .as_ref()
                .is_some_and(OwnerReturnPin::constant_body_needs_the_pin)
            || context.owner_fn.is_some_and(|owner| {
                crate::analysis::classify::returned_call_became_a_constant(context.probe, owner)
            });
        // #5334: tests that only a helper-built value connects to the change.
        let is_helper_value_only = |test: &TestSummary| {
            context
                .helper_value_only
                .iter()
                .any(|only| std::ptr::eq(*only, test))
        };
        // #20124: read only where the probe's line is the owner's sole change.
        let arm_float_change = context
            .owner_fn
            .zip(context.owner_sole_change.as_deref())
            .filter(|_| context.owner_file_attributes_inert)
            .and_then(|(owner, old_line)| {
                crate::analysis::classify::ArmFloatChange::read(context.probe, owner, old_line)
            });
        let old_owner = old_owner_text(context);
        // Another changed line of the owner may be the one a test notices.
        let returned_parts = context
            .owner_fn
            .filter(|_| context.owner_sole_change.is_some())
            .and_then(|owner| {
                crate::analysis::classify::ReturnedParts::read(context.probe, owner, context.index)
            });
        let helper_ignores_argument = |test: &TestSummary, name: &str| {
            context.index.files().get(&test.file).is_some_and(|facts| {
                crate::analysis::classify::helper_ignores_its_argument(
                    facts.data().source.as_ref(),
                    name,
                )
            })
        };
        // Only from here on: the chain entry's own pin above still counts for an
        // owned text return, as it does for a literal one.
        let map_callback_pin_required = map_callback_pin_required || owned_text_pin_required;
        let chain_entry_calless: Vec<_> = context
            .helper_chain
            .as_ref()
            .zip(context.owner_fn)
            .map(|(chain, owner)| {
                chain
                    .hops
                    .iter()
                    .filter(|hop| {
                        hop.caller.name != owner.name
                            || hop.caller.file != owner.file
                            || hop.caller.start_line != owner.start_line
                    })
                    .map(|hop| crate::analysis::classify::callee_for_function(&hop.caller))
                    .collect()
            })
            .unwrap_or_default();
        let reveal = reveal_outcome(
            context.probe,
            reveal_expression,
            &context.related_tests,
            &owner_locals,
            &import_defeats,
            &cross_package_defeats,
            &ReturnOracleAdmission {
                recording_double_observed: &|test, assertion| {
                    recording_double.as_ref().is_some_and(|carrier| {
                        carrier.admits(test, assertion, context.index, pin_syntax)
                    })
                },
                returned_closure_pin_required: (fmt_write_tail && !fmt_literal_edit)
                    || context.owner_fn.is_some_and(|owner| {
                        crate::analysis::classify::returned_closure_pin_required(
                            context.probe,
                            owner,
                        )
                    }),
                owner_is_free_function: context.owner_fn.is_some_and(|owner| {
                    owner.impl_context == crate::analysis::facts::FunctionImplContext::Free
                }),
                changed_line_reach: context.owner_fn.map_or(
                    crate::analysis::classify::LineReach::Always,
                    |owner| {
                        crate::analysis::classify::line_reach(
                            &owner.body,
                            context.probe.location.line.saturating_sub(owner.start_line),
                        )
                    },
                ),
                chain_entry_calless: &chain_entry_calless,
                owner_return_pin: &owner_return_pin_admits,
                agreeing_tuple_token_withhold: &agreeing_tuple_token_withhold,
                tolerance_pins: &tolerance_pins,
                fixture_receiver_pin: &fixture_receiver_pin_admits,
                owner_return_pin_required: map_callback_pin_required || early_err_pin_required,
                wrapper_return_pin: &|test, assertion| {
                    wrapper_boundary_probe.is_some()
                        && context.related_tests.iter().any(|(related, reason)| {
                            *reason == RelationReason::HelperOwnerCall
                                && related.file == test.file
                                && related.start_line == test.start_line
                                && related.name == test.name
                        })
                        && context
                            .owner_fn
                            .zip(context.helper_chain.as_ref())
                            .is_some_and(|(owner, chain)| {
                                let mut cached = wrapper_activations.borrow_mut();
                                let activation = cached
                                    .entry((test.file.clone(), test.start_line, test.name.clone()))
                                    .or_insert_with(|| {
                                        activation_and_boundary_input(
                                            wrapper_boundary_probe
                                                .as_ref()
                                                .unwrap_or(context.probe),
                                            context.owner_fn,
                                            &[test],
                                            &flow_sinks,
                                            context.helper_chain.as_ref(),
                                            context.index,
                                            context.workspace_complete,
                                            context.test_value_facts,
                                        )
                                        .activation
                                    });
                                wrapper_return_boundary_pinned(
                                    owner,
                                    assertion,
                                    chain,
                                    activation,
                                    test,
                                    context.index,
                                )
                            })
                },
                reached_tail_pin: &reached_tail_pin,
                call_leaves_before_probe: &|test, assertion| {
                    context.owner_fn.is_some_and(|owner| {
                        let leaves = |test: &TestSummary, text: &str| {
                            crate::analysis::classify::assertion_call_leaves_before_line(
                                owner,
                                context.probe.location.line,
                                test,
                                text,
                                context.index,
                            )
                        };
                        // #20277 review: an assertion whose call leaves early
                        // withholds only when no related strong assertion
                        // calls the owner in a way not shown to leave. A sibling pin
                        // that enters the changed guard still sees the change
                        // (`discount(2_000_000, 1)` beside `discount(-1, 1)`).
                        leaves(test, &assertion.text)
                            && !*some_owner_pin_may_reach.get_or_init(|| {
                                let call = format!("{}(", owner.name);
                                context.related_tests.iter().any(|(related, _)| {
                                    related.assertions.iter().any(|other| {
                                        other.strength == crate::domain::OracleStrength::Strong
                                            && other.text.contains(&call)
                                            && !leaves(related, &other.text)
                                    })
                                })
                            })
                    })
                },
                assertion_admitted: &assertion_admitted,
                assertion_has_known_implicit_observer: &|test, assertion| {
                    if !matches!(
                        context.probe.family,
                        ProbeFamily::SideEffect | ProbeFamily::CallDeletion
                    ) {
                        return None;
                    }
                    let owner = context.owner_fn?;
                    // A destructor runs at scope end, which the shared-sink
                    // authority below has no reading for. Only the scope-end
                    // carrier confirms one (#10814); any other test stays
                    // unconfirmed.
                    if is_drop_destructor(owner, context.index) {
                        return Some(context.index.files().get(&test.file).is_some_and(|facts| {
                            assertion_observes_scope_end(
                                owner,
                                &context.probe.expression,
                                test,
                                assertion,
                                &facts.source,
                                &expansion,
                            )
                        }));
                    }
                    let reach =
                        owner_reach.get_or_init(|| proximity_reach.owner_reach(&owner.name));
                    reach
                        .test_has_known_implicit_dispatch(owner, test)
                        .then(|| {
                            context.index.files().get(&test.file).is_some_and(|facts| {
                                reach.assertion_has_known_implicit_observer(
                                    owner,
                                    test,
                                    assertion,
                                    &context.probe.expression,
                                    &facts.source,
                                    &expansion,
                                )
                            })
                        })
                },
                sibling_exclusion_admitted: &sibling_exclusion_admitted,
                equality_twin: &equality_twin,
                proximity_may_reach_owner: &|test| {
                    context.owner_fn.is_none_or(|owner| {
                        let reach =
                            owner_reach.get_or_init(|| proximity_reach.owner_reach(&owner.name));
                        reach.test_may_reach(test)
                            && !(owner.file == test.file
                                && crate::analysis::classify::field_assignment_target(
                                    &context.probe.expression,
                                )
                                .is_some()
                                && reach.only_other_tests_use_owner(test))
                    })
                },
                proximity_calls_owner_reaching: &|test| {
                    context.owner_fn.is_none_or(|owner| {
                        owner_reach
                            .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                            .test_calls_owner_reaching(test)
                    })
                },
                assertion_pins_other_function: &|test, assertion| {
                    context.owner_fn.is_some_and(|owner| {
                        // #12056: a local the assertion reads is the function
                        // that bound it, so its initializer joins the text.
                        let text = assertion_text_with_local_initializers(
                            context.index,
                            test,
                            &assertion.text,
                            owner,
                        );
                        owner_reach
                            .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                            .assertion_pins_other_function(owner, test, assertion, &text)
                    })
                },
                parse_result_unobserved: &|test, assertion| {
                    context.owner_fn.is_some_and(|owner| {
                        crate::analysis::classify::assertion_misses_parse_result(
                            context.index,
                            owner,
                            test,
                            assertion.line,
                            &assertion.text,
                            &context.probe.expression,
                        )
                    })
                },
                assertion_reads_other_receiver_method: &reads_other_receiver,
                closed_constant_call: &|test, assertion, path| {
                    context.owner_fn.is_some_and(|owner| {
                        owner_reach
                            .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                            .assertion_calls_closed_constant(owner, test, assertion, path)
                    })
                },
                arm_float_change: arm_float_change
                    .as_ref()
                    .map(|change| (change, &standard_equality as _)),
                owner_parameters: &owner_parameters,
                arm_result_variants_shared: &arm_result_variants_shared,
                owner_value_helper_ignores_argument: &helper_ignores_argument,
                asserted_operand_collapses_change: &|test, assertion| {
                    let Some(owner) = context.owner_fn else {
                        return false;
                    };
                    // #20712: any family, both sides read one owner value.
                    if crate::analysis::classify::both_sides_read_one_owner_value(
                        &assertion.text,
                        owner,
                        context.index,
                    ) {
                        return true;
                    }
                    if !context.tests_agree && context.probe.family != ProbeFamily::Predicate {
                        return false;
                    }
                    let change = probe_change(context, old_owner.as_deref(), context.tests_agree);
                    // The test's file, the owner's and each wrapper's hold the
                    // text the reading evaluates.
                    let rebind_a_read_name = |returned_values: bool| {
                        context
                            .helper_chain
                            .iter()
                            .flat_map(|chain| chain.hops.iter().map(|hop| &hop.caller.file))
                            .chain([&test.file, &owner.file])
                            .any(|file| {
                                context.index.files().get(file).is_none_or(|facts| {
                                    crate::analysis::test_grip_evidence::rebinds_a_read_name(
                                        facts.data().source.as_ref(),
                                        returned_values,
                                    )
                                })
                            })
                    };
                    let files = crate::analysis::test_grip_evidence::OperandFiles {
                        helper_ignores_argument: &|_| false,
                        rebind_a_read_name: &rebind_a_read_name,
                        returned_value_change: context.tests_agree,
                        old_owner: old_owner.as_deref(),
                    };
                    change.is_some_and(|(before, after)| {
                        crate::analysis::test_grip_evidence::asserted_operand_collapses_change(
                            owner,
                            before,
                            after,
                            test,
                            &assertion.text,
                            files,
                        )
                    }) || context.helper_chain.as_ref().is_some_and(|chain| {
                        wrapper_operand::wrapper_result_is_masked(
                            owner,
                            chain,
                            change,
                            (test, assertion),
                            crate::analysis::test_grip_evidence::OperandFiles {
                                helper_ignores_argument: &|name| {
                                    helper_ignores_argument(test, name)
                                },
                                ..files
                            },
                        )
                    }) || context.index.files().get(&test.file).is_some_and(|facts| {
                        // #20329: the assertion reads only the shape of what
                        // the file's own helper builds around the value.
                        crate::analysis::classify::owner_value_masked_by_wrapping_helper(
                            test,
                            assertion,
                            &owner.name,
                            &|name| {
                                crate::analysis::classify::helper_answer(
                                    facts.data().source.as_ref(),
                                    name,
                                )
                            },
                        )
                    })
                },
                asserted_operand_separates_change: &|test, assertion| {
                    context
                        .owner_fn
                        .zip(context.probe.before.as_deref())
                        .is_some_and(|(owner, before)| {
                            crate::analysis::test_grip_evidence::asserted_operand_separates_change(
                                owner,
                                before,
                                &context.probe.expression,
                                test,
                                &assertion.text,
                            )
                        })
                },
                expected_reaches_owner: &expected_reaches_owner,
                equality_may_hold_on_both: &|test, assertion| {
                    // Inputs already read as agreeing hold the change back on
                    // their own, and their advice says so: another input, not
                    // a stronger assertion.
                    if infect.state != StageState::Yes {
                        return false;
                    }
                    let own_values = reads_a_condition
                        && crate::analysis::classify::compares_only_the_tests_own_values(
                            test,
                            &assertion.text,
                        );
                    if own_values {
                        own_values_refused.set(true);
                    }
                    own_values
                        || context.owner_fn.is_some_and(|owner| {
                            crate::analysis::classify::compares_an_unmoved_length(
                                context.probe,
                                &owner.name,
                                &assertion.text,
                                &|name| expected_operand_value(context.index, test, name, owner),
                            )
                        })
                        || reads_the_same(test, &assertion.text)
                            && context.owner_fn.is_some_and(|owner| {
                                // The same test may check the owner elsewhere.
                                crate::analysis::classify::every_use_is_judged(
                                    test,
                                    owner,
                                    &assertion.text,
                                    &|text| reads_the_same(test, text),
                                )
                            })
                },
                expected_operand_value: &|test, operand| {
                    context.owner_fn.and_then(|owner| {
                        expected_operand_value(context.index, test, operand, owner)
                    })
                },
                effect_state_carried: &|test, assertion| {
                    let observation = effect_carrier.as_ref().map_or(
                        crate::analysis::classify::EffectObservation::Possible,
                        |carrier| carrier.observation(test, assertion, context.index, pin_syntax),
                    );
                    let is_absent = || {
                        context.owner_fn.is_some_and(|owner| {
                            crate::analysis::classify::ChangedWrite {
                                probe: context.probe,
                                owner,
                                index: context.index,
                                field: directly_written_field.as_deref(),
                            }
                            .is_absent_from(test, assertion)
                        })
                    };
                    if observation == crate::analysis::classify::EffectObservation::Possible
                        && is_absent()
                    {
                        // #20707, #20713: neither side can show the write.
                        crate::analysis::classify::EffectObservation::Unconfirmed
                    } else {
                        observation
                    }
                },
                reach_only: &is_helper_value_only,
                setter_writes_field: &|impl_type, setter, field| {
                    setter_plainly_writes(context.index, impl_type, setter, field)
                },
                collection_argument_observed: &|test, assertion| {
                    direct_collection_mutation_receiver(&context.probe.expression)
                        .zip(context.owner_fn)
                        .is_some_and(|(receiver, owner)| {
                            // The call that separates the two payloads must itself
                            // feed the contents assertion.
                            if paired_push
                                && crate::analysis::classify::pushed_payload_lacks_separating_input(
                                    old_push,
                                    &context.probe.expression,
                                    owner,
                                    context.index,
                                    &[test],
                                    pin_syntax,
                                )
                            {
                                return false;
                            }
                            assertion_observes_collection_argument(
                                receiver,
                                owner,
                                context.index,
                                test,
                                assertion,
                                pin_syntax,
                                Some(&crate::analysis::classify::VectorPushComparison::diff(context.probe, old_push, context.owner_removes_unpaired)),
                            )
                            // #11402: a count read that pins the single push
                            // into the passed local notices the deleted push,
                            // by the rule the call-presence seam reads too.
                            || (matches!(context.probe.family, ProbeFamily::CallDeletion)
                                && assertion_pins_pushed_collection_count(
                                    receiver,
                                    owner,
                                    context.index,
                                    test,
                                    assertion,
                                    pin_syntax,
                                ))
                        })
                },
                pushed_literal_observed: &|test, assertion| {
                    // The path depends only on the owner and probe, so it is
                    // computed once per probe, not per test and assertion.
                    context.owner_fn.is_some_and(|owner| {
                        pushed_path
                            .get_or_init(|| {
                                pushed_literal_path(owner, context.probe, context.index)
                            })
                            .as_deref()
                            .is_some_and(|path| {
                                assertion_compares_hand_built_field(
                                    &test.body,
                                    &assertion.text,
                                    path,
                                    &owner.name,
                                ) && pushed_collection_compared_whole(
                                    owner,
                                    path,
                                    test,
                                    assertion,
                                    context.index,
                                )
                            })
                    })
                },
                written_field_missed: &|test, assertion| {
                    let written = crate::analysis::classify::field_assignment_target(
                        &context.probe.expression,
                    );
                    context.owner_fn.zip(written).is_some_and(|(owner, path)| {
                        let written = written_field.get_or_init(|| {
                            crate::analysis::classify::WrittenField::of(owner, path, context.index)
                        });
                        crate::analysis::classify::assertion_misses_written_field(
                            test, assertion, written,
                        )
                    })
                },
                assigned_field_observed: &|test, assertion| {
                    // RIPR-SPEC-0228 (#14407): the one exact-read rule for a
                    // changed field assignment, shared with activation and the
                    // repository seam. The path depends only on the owner and
                    // probe, so it is computed once per probe.
                    context.owner_fn.is_some_and(|owner| {
                        assigned_path
                            .get_or_init(|| {
                                crate::analysis::classify::assigned_field_of(
                                    owner,
                                    context.probe,
                                    context.index,
                                )
                            })
                            .as_deref()
                            .is_some_and(|path| {
                                // Only a receiver built by a visible struct
                                // literal, with a literal seed that differs
                                // from the expected literal and no other
                                // pre-call use, has a pre-call field value
                                // reveal can tell apart (#14407).
                                crate::analysis::classify::owner_writes_field_only_at_probe(
                                    &owner.body,
                                    path,
                                ) && crate::analysis::classify::test_binds_owner_type(
                                    owner,
                                    test,
                                    context.index,
                                ) && crate::analysis::classify::assigned_field_seed_is_visible(
                                    test,
                                    &owner.name,
                                    path,
                                    crate::analysis::classify::owner_plain_written_value(
                                        &owner.body,
                                        path,
                                    )
                                    .as_deref(),
                                    assertion,
                                ) && crate::analysis::classify::assigned_field_read_confirms(
                                    owner,
                                    path,
                                    test,
                                    assertion,
                                    context.index,
                                ) && !crate::analysis::classify::workspace_has_visible_non_plain_drop(
                                    context.index,
                                )
                            })
                    })
                },
                out_parameter_read: &|test, assertion| {
                    context.owner_fn.and_then(|owner| {
                        assertion_out_parameter(owner, context.index, test, assertion, pin_syntax)
                    })
                },
                only_untouched_parts_read: &|test, assertion| {
                    context.workspace_complete
                        && returned_parts.as_ref().is_some_and(|parts| {
                            parts.only_untouched_read_by(test, assertion, || {
                                context
                                    .related_tests
                                    .iter()
                                    .map(|(test, _)| *test)
                                    .collect()
                            })
                        })
                },
                getter_reads_field: &|impl_type, getter, field| {
                    getter_plainly_reads(context.index, impl_type, getter, field)
                },
                callee_bodies: &|name| {
                    // `Type::name` selects that type's associated function;
                    // `other::name` selects a module item (#19657).
                    let (impl_type, module, name) = match name.rsplit_once("::") {
                        Some((prefix, name))
                            if prefix.chars().next().is_some_and(char::is_uppercase) =>
                        {
                            (Some(prefix), None, name)
                        }
                        Some((prefix, name)) => (None, Some(prefix), name),
                        None => (None, None, name),
                    };
                    let module_suffix = module.map(|path| format!("::{path}::{name}"));
                    let functions = context.index.functions();
                    // Asked for every name a test calls, so the functions of
                    // that name come from the shared lookup, not a scan.
                    context
                        .index
                        .call_identity_memos
                        .function_positions_named(
                            context.index,
                            name.strip_prefix("r#").unwrap_or(name),
                        )
                        .iter()
                        .filter_map(|&position| functions.get(position))
                        .filter(|function| function.name == name)
                        .filter(|function| {
                            impl_type.is_none_or(|ty| {
                                crate::analysis::classify::impl_self_type_name(&function.id.0)
                                    .as_deref()
                                    == Some(ty)
                            })
                        })
                        .filter(|function| {
                            module_suffix
                                .as_ref()
                                .is_none_or(|suffix| function.id.0.ends_with(suffix))
                        })
                        .map(|function| function.body.as_str().to_string())
                        .collect()
                },
                getter_reads_key: &|impl_type, getter, field| {
                    getter_plainly_reads_key(context.index, impl_type, getter, field)
                },
                owner_argument_names: &owner_argument_names,
                owner_returns_value: context
                    .owner_fn
                    .is_none_or(|function| function_returns_value(function.body.as_str())),
                record_field_line: record_field_line.as_deref().map(|line| RecordFieldLine {
                    line,
                    pin_admitted: &bool_field_pin_admitted,
                }),
                owner_may_exit_before_probe: context.owner_fn.is_some_and(|function| {
                    crate::analysis::classify::owner_may_exit_before_line(
                        function.body.as_str(),
                        function.start_line,
                        context.probe.location.line,
                        &context.probe.expression,
                    )
                }),
                constructor_starts_empty: &|impl_type, ctor, field| {
                    // Memoized per probe: the derived-`Default` check parses
                    // the files declaring the type, once per question.
                    let key = (impl_type.to_string(), ctor.to_string(), field.to_string());
                    if let Some(known) = constructor_memo.borrow().get(&key) {
                        return *known;
                    }
                    let empty = constructor_starts_empty(context.index, impl_type, ctor, field);
                    constructor_memo.borrow_mut().insert(key, empty);
                    empty
                },
                call_cannot_store: &|impl_type, method, field, expected| {
                    method_cannot_store(context.index, impl_type, method, field, expected)
                },
                removed_exit_entered: &|test| {
                    removed_exit_guard
                        .as_ref()
                        .is_some_and(|guard| guard.enters_on_every_call(test))
                },
                captured_log_exact_membership_confirms: &|test, assertion| {
                    let Some(owner_id) = context.probe.owner.as_ref() else {
                        return false;
                    };
                    // Asked for every related assertion with one answer per
                    // probe, so the index is searched once.
                    let is_free_fn = free_fn_owner.get_or_init(|| {
                        context.index.functions().iter().any(|function| {
                            function.id == *owner_id
                                && function.impl_context
                                    == crate::analysis::facts::FunctionImplContext::Free
                        })
                    });
                    if !is_free_fn {
                        return false;
                    }
                    let Some(owner) = owner_id
                        .0
                        .rsplit("::")
                        .next()
                        .filter(|name| !name.is_empty())
                    else {
                        return false;
                    };
                    crate::analysis::classify::assertion_confirms_captured_log_exact_membership(
                        &context.probe.expression,
                        test,
                        assertion,
                        owner,
                        context.index,
                    )
                },
                self_copy_comparison_admitted: &|test, assertion| {
                    let Some(owner) = context.owner_fn else {
                        return false;
                    };
                    self_copy_authority.as_ref().is_some_and(|authority| {
                        authority.admits(test, assertion, owner, context.index, pin_syntax)
                    })
                },
            },
            arm_selector.as_ref(),
            matches!(context.probe.family, ProbeFamily::ErrorPath)
                && arm_selector
                    .as_ref()
                    .is_some_and(ArmSelector::pattern_only_edit_shares_fallback_error),
            context.diff_touched,
            &|test| {
                test.calls
                    .iter()
                    .any(|call| expected_reaches_owner(None, call.name.as_str()))
            },
            &|test, assertion| {
                crate::analysis::classify::compares_fresh_field_projection(
                    context.probe,
                    test,
                    assertion,
                    context.index,
                )
            },
            &|test, assertion, receiver| {
                context.owner_fn.is_some_and(|owner| {
                    crate::analysis::classify::direct_collection_call_reaches_read(
                        test,
                        assertion,
                        receiver,
                        owner,
                        context.index,
                        pin_syntax,
                    )
                })
            },
        );
        let complete_proximity_oracles_only = reveal.complete_proximity_oracles_only;
        let (observe, discriminate, mut related_tests, matched_total) = (
            reveal.observe,
            reveal.discriminate,
            reveal.related,
            reveal.related_total,
        );
        let observe_attribution = reveal.observe_attribution;
        let mut discriminate_attribution = Vec::new();
        let credited_discriminate = discriminate.clone();
        if discriminate.state == StageState::Yes
            && let Some((owner, old_line)) =
                context.owner_fn.zip(context.owner_sole_change.as_deref())
            && let Some(old_body) =
                noticing_row::old_body(owner, context.probe.location.line, old_line)
        {
            discriminate_attribution.extend(noticing_row::noticing_row(
                owner,
                &old_body,
                &test_summaries,
                context.index,
                &reveal.discriminate_candidates,
                |test, assertion| {
                    standard_equality(test, assertion)
                        && sibling_exclusion_admitted(test, assertion)
                        && !import_defeats(test, &owner.name)
                        && !cross_package_defeats(test, &owner.name)
                },
            ));
        }
        // #9766: only the fixture-specific owner gate reads the nonempty
        // literal tuples and their numeric projection through the returned
        // sum. Reveal's credited bit retains all assertion/relation/name
        // defeats; an unreadable or empty fixture cannot supply this flow.
        let literal_fixture_receiver_pinned = reveal.fixture_receiver_credited
            && owner_return_pin
                .as_ref()
                .is_some_and(OwnerReturnPin::reads_literal_fixture_receiver);
        let propagate = if propagate.state == StageState::Weak && literal_fixture_receiver_pinned {
            StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "Literal fixture receiver data reaches the changed tuple projection and returned sum through a credited exact pin",
            )
        } else {
            propagate
        };
        let direct_rows = reveal.direct_rows;
        // #6692: a clone-field pin (`assert_eq!(recv.clone(), recv)` through
        // a derived `PartialEq`) observes the constructed field, so the
        // missing-field fact below no longer stands for this probe. Only an
        // owner pin that reveal credited clears it, after reveal's own
        // gates (a name-only relation next to a reach-bearing test, a
        // foreign same-name import, a cross-package same-name definition);
        // a token match never does.
        // #7858: a field built inside an array the owner returns is observed
        // by a test that pins that element alone, by its literal index or by
        // an `.any(..)` membership no other element can satisfy. The same
        // name defeats as reveal's owner pins apply to the owner call.
        let element_field_pinned = matches!(context.probe.family, ProbeFamily::FieldConstruction)
            && activation.missing_discriminators.iter().any(|fact| {
                fact.flow_sink
                    .as_ref()
                    .is_some_and(|sink| sink.kind == FlowSinkKind::StructField)
            })
            && context.owner_fn.is_some_and(|owner| {
                // The pin matches the owner call by name. A second indexed
                // function of that name (a nested module's `super::rows`, a
                // test file's local `fn rows`) may be the one the test
                // calls, so only a unique name is read (#8059 review).
                context
                    .index
                    .functions()
                    .iter()
                    .filter(|function| function.name == owner.name)
                    .count()
                    == 1
                    && context.related_tests.iter().any(|(test, _)| {
                        !import_defeats(test, &owner.name)
                            && !cross_package_defeats(test, &owner.name)
                            && observes_returned_element_field(
                                context.probe,
                                owner,
                                test,
                                context.index,
                                pin_syntax,
                            )
                    })
            });
        // #12110: an exact pin of the removed variant discriminates the
        // change, so the new variant's missing exact assertion is obsolete.
        // #20036: the same line's `return_value` probe reads the same pin.
        if matches!(
            context.probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        ) && reveal.removed_variant_pin_credited
        {
            activation.missing_discriminators.retain(|fact| {
                fact.flow_sink
                    .as_ref()
                    .is_none_or(|sink| sink.kind != FlowSinkKind::ErrorVariant)
            });
        }
        if matches!(context.probe.family, ProbeFamily::FieldConstruction)
            && (reveal.owner_pin_credited || element_field_pinned)
        {
            activation.missing_discriminators.retain(|fact| {
                fact.flow_sink
                    .as_ref()
                    .is_none_or(|sink| sink.kind != FlowSinkKind::StructField)
            });
        }

        let discriminate =
            tuple_match::discrimination(context, &observe, &discriminate).unwrap_or(discriminate);
        let discriminate =
            side_flip::discrimination(context, &observe, &discriminate).unwrap_or(discriminate);
        // RIPR-SPEC-0227 rule 3 pairs its own oracles: both sides of the
        // guard's edge are asserted in one test, so the #4828 same-test
        // pairing below has nothing left to establish.
        // RIPR-SPEC-0305 pairs the same way: one test calls the owner on
        // both sides of the edge under one mock call count.
        let guard_side_flip = side_flip::guard::discrimination(context, &observe, &discriminate)
            .or_else(|| side_flip::mock_count::discrimination(context, &observe, &discriminate));
        let guard_side_flip_paired = guard_side_flip.is_some();
        let discriminate = guard_side_flip.unwrap_or(discriminate);
        // #4828: a boundary-class probe may not read `exposed` by taking a
        // boundary input from one test and a discriminating oracle from
        // another. Infection and discrimination stay independently scored;
        // only the combined `exposed` path requires same-test pairing on
        // the owner call that sits on the boundary. Pairing reuses
        // activation's `==` facts so named constants and helper hops that
        // already infected stay paired when the same test holds the oracle.
        // The wrapper-entry pairing reads only rows recomputed from the
        // asserting test (#6780 review): a run-wide row names no test.
        let one_test_activation = |test: &TestSummary| {
            activation_and_boundary_input(
                context.boundary_probe(),
                context.owner_fn,
                &[test],
                &flow_sinks,
                context.helper_chain.as_ref(),
                context.index,
                context.workspace_complete,
                context.test_value_facts,
            )
            .activation
        };
        // `v.over(10)` on a `V` that has its own `over` runs no part of
        // `S::over`, so its input and its check pair with nothing (#22672).
        let pairing_admitted = |test: &TestSummary, assertion: &OracleFact| {
            assertion_admitted(test, assertion)
                && (!reads_other_receiver(test, assertion)
                    || compares_owner_result(test, assertion))
        };
        // #9329: the asserting entry's check helper never names the owner,
        // so only the name defeats gate it.
        let entry_loan = |test: &TestSummary, assertion: &OracleFact| {
            context.owner_fn.filter(|owner| {
                !import_defeats(test, &owner.name) && !cross_package_defeats(test, &owner.name)
            })?;
            pin_syntax.helper_loan(test, assertion, context.index)
        };
        // #16114: a `return_value` probe whose changed expression is one bare
        // returned comparison is that comparison's predicate, so it pairs
        // exactly as the predicate does. A whole-return pin on one input
        // (`assert_eq!(gate(100), true)`) cannot tell `>` from `>=`; only a
        // test that also feeds the boundary input to the pinned owner can.
        // Owner pins do not exempt it: they only count as the same-test
        // oracle below.
        let returned_comparison_pairing = matches!(context.probe.family, ProbeFamily::ReturnValue)
            .then(|| returned_comparison_view(context.probe))
            .flatten()
            .map(|mut view| {
                view.family = ProbeFamily::Predicate;
                view
            });
        // #17961: a `return_value` probe on the whole adaptor tail
        // (`v.iter().filter(|x| **x > 18).count()`) is the closure
        // comparison's tail twin, so it pairs exactly as the predicate
        // does: the exact return pin alone cannot tell `>` from `>=`
        // when no pinned element sits on the boundary.
        let adaptor_return_pairing = matches!(context.probe.family, ProbeFamily::ReturnValue)
            .then(|| {
                context
                    .owner_fn
                    .and_then(|owner| adaptor_tail_return_pairing_probe(context.probe, owner))
            })
            .flatten();
        // #19139: a moved threshold pairs at its separating input, not at
        // the new threshold. #19799: the returned-comparison view pairs at
        // the stand-in the classifier built from it.
        let moved_return_view = returned_comparison_pairing
            .as_ref()
            .and(context.moved_threshold_probe.as_ref())
            .and_then(returned_comparison_view)
            .map(|mut view| {
                view.family = ProbeFamily::Predicate;
                view
            });
        let pairing_probe = match &returned_comparison_pairing {
            Some(view) => moved_return_view.as_ref().unwrap_or(view),
            None => adaptor_return_pairing
                .as_ref()
                .unwrap_or(context.boundary_probe()),
        };
        // #20216: `if !thr(100) { panic!(..) }` is the boundary check itself.
        // It is read only where the comparison is the owner's one exit and
        // one changed line, for the `return_value` finding and the predicate
        // finding on the same line alike.
        let panic_guard = || {
            let mut returned = context.probe.clone();
            returned.family = ProbeFamily::ReturnValue;
            context.owner_sole_change.as_ref()?;
            owner_return_pin
                .as_ref()
                .filter(|pin| pin.is_unconditional_boolean_tail())?;
            paired_panic_guard(
                &returned_comparison_view(&returned)?,
                context.owner_fn?,
                &test_summaries,
                context.index,
                pin_syntax,
            )
        };
        let discriminate = if (matches!(context.probe.family, ProbeFamily::Predicate)
            || returned_comparison_pairing.is_some()
            || adaptor_return_pairing.is_some())
            && infect.state == StageState::Yes
            && (discriminate.state == StageState::Yes
                || discriminate.state == StageState::Weak && own_values_refused.get())
            && !guard_side_flip_paired
            && !byte_peek_asserted
            // #5305: the test that pins the guard's own return is the pair:
            // its input makes the guard true and its assertion reads the result.
            && !context.guarded_return_exposed
            && !gathered
                .literal_length_boundary
                .as_ref()
                .is_some_and(|boundary| {
                    context.owner_fn.is_some_and(|owner| {
                        boundary.pairs(
                            context.probe,
                            owner,
                            &test_summaries,
                            context.index,
                            &pairing_admitted,
                            &owner_pin_admits,
                        )
                    })
                })
            && !gathered
                .slice_counter_boundary
                .as_ref()
                .is_some_and(|boundary| {
                    context.owner_fn.is_some_and(|owner| {
                        boundary.pairs(
                            context.probe,
                            owner,
                            &test_summaries,
                            context.index,
                            &pairing_admitted,
                            &owner_pin_admits,
                        )
                    })
                })
            && !context.moved_constant.as_ref().zip(context.owner_fn).is_some_and(
                |(moved, owner)| {
                    moved_constant_oracle_pairs(
                        moved,
                        context.probe,
                        owner,
                        &test_summaries,
                        context.index,
                        |test: &TestSummary, assertion: &OracleFact| {
                            assertion_admitted(test, assertion)
                                && (crate::analysis::classify::assertion_is_discriminating(
                                    assertion,
                                ) || owner_pin_admits(test, assertion))
                                && !import_defeats(test, &owner.name)
                                && !cross_package_defeats(test, &owner.name)
                        },
                        |test: &TestSummary, assertion: &OracleFact| {
                            if !(assertion_admitted(test, assertion)
                                && owner_pin_admits(test, assertion)
                                && !import_defeats(test, &owner.name)
                                && !cross_package_defeats(test, &owner.name))
                            {
                                return None;
                            }
                            match pin_syntax.helper_loan(test, assertion, context.index) {
                                Some(loan) => (!mask_comments_and_strings(&loan.helper)
                                    .contains(&owner.name))
                                .then_some(loan.call_lines),
                                None => (test.start_line..=test.end_line)
                                    .contains(&assertion.line)
                                    .then(|| vec![assertion.line]),
                            }
                        },
                    )
                },
            )
            && !returned_comparison_pairing.as_ref().is_some_and(|view| {
                context.owner_fn.is_some_and(|owner| {
                    threshold_move_oracle_pairs(
                        view,
                        owner,
                        &test_summaries,
                        context.index,
                        |test: &TestSummary, assertion: &OracleFact| {
                            pairing_admitted(test, assertion)
                                && (crate::analysis::classify::assertion_is_discriminating(
                                    assertion,
                                ) || owner_pin_admits(test, assertion))
                                && !import_defeats(test, &owner.name)
                                && !cross_package_defeats(test, &owner.name)
                        },
                        // The sole-call route reads only an owner pin: an
                        // inline one on its own line, or a check helper's on
                        // the test's eager calls of that helper, when the
                        // helper never names the owner (it could pin a far
                        // call of its own).
                        |test: &TestSummary, assertion: &OracleFact| {
                            if !(pairing_admitted(test, assertion)
                                && owner_pin_admits(test, assertion)
                                && !import_defeats(test, &owner.name)
                                && !cross_package_defeats(test, &owner.name))
                            {
                                return None;
                            }
                            match pin_syntax.helper_loan(test, assertion, context.index) {
                                Some(loan) => (!mask_comments_and_strings(&loan.helper)
                                    .contains(&owner.name))
                                .then_some(loan.call_lines),
                                None => (test.start_line..=test.end_line)
                                    .contains(&assertion.line)
                                    .then(|| vec![assertion.line]),
                            }
                        },
                    )
                })
            })
            && !has_same_test_boundary_oracle_pairing(
                pairing_probe,
                context.owner_fn,
                &test_summaries,
                &activation,
                // #14726: a predicate that sets one record field pairs only
                // with an assertion every owner-record read of which is
                // that field or the whole record (#14562).
                // `assert_eq!(opts("--verbose").retries, 3)` feeds the
                // boundary input but reads another field, and
                // `assert_eq!((boundary.retries, opts("-v").verbose), ..)`
                // reads the field only from a call on another input.
                &|test, assertion| {
                    pairing_admitted(test, assertion)
                        && !pairing_bool_field.zip(context.owner_fn).is_some_and(
                            |(field, owner)| {
                                owner_record_read_masked_anywhere(
                                    test,
                                    &assertion.text,
                                    &owner.name,
                                    field,
                                )
                            },
                        )
                        && !pairing_returned_tuple
                            .as_ref()
                            .zip(context.owner_fn)
                            .is_some_and(|(returned, owner)| {
                                owner_tuple_component_read_masked_anywhere(
                                    test,
                                    &assertion.text,
                                    &owner.name,
                                    returned.component_index,
                                    &|helper| {
                                        context.index.files().get(&test.file).is_some_and(
                                            |facts| {
                                                let source = facts.data().source.as_ref();
                                                crate::analysis::classify::helper_ignores_its_argument(
                                                    source, helper,
                                                ) || crate::analysis::classify::helper_tuple_projection_masks_kept_component(
                                                    source,
                                                    helper,
                                                    returned.component_index,
                                                )
                                            },
                                        )
                                    },
                                ) || (returned.may_be_bypassed
                                    && !reached_tail_pin(test, assertion))
                            })
                },
                // The same owner-pin decision and binding defeats reveal
                // applied, so pairing cannot credit a pin reveal refused.
                &|test, assertion| {
                    // #20447: reveal reads a smoke check the owner pin admits
                    // as a `relational_check`. The other two readings below
                    // stay with a check the classifier itself reads so.
                    let relational = matches!(assertion.kind, OracleKind::RelationalCheck);
                    (relational || matches!(assertion.kind, OracleKind::SmokeOnly))
                        && context.owner_fn.is_some_and(|owner| {
                            !import_defeats(test, &owner.name)
                                && !cross_package_defeats(test, &owner.name)
                        })
                        && (owner_pin_admits(test, assertion)
                            // #21408: a lone equality is its `assert_eq!`
                            // twin, as reveal grades it.
                            || equality_twin(test, assertion).is_some()
                            // #18183: a boolean sign test whose both-versions
                            // fold differs pins the boundary call as reveal
                            // reads it.
                            || context
                                .owner_fn
                                .filter(|_| relational)
                                .zip(context.probe.before.as_deref())
                                .is_some_and(|(owner, before)| {
                                    crate::analysis::test_grip_evidence::asserted_operand_separates_change(
                                        owner,
                                        before,
                                        &context.probe.expression,
                                        test,
                                        &assertion.text,
                                    )
                                })
                            // #14701: `assert!(owner(..).field)` on the field
                            // a predicate sets pins it as reveal reads it.
                            || pairing_bool_field
                                .filter(|_| relational)
                                .zip(context.owner_fn)
                                .is_some_and(|(field, owner)| {
                                    bool_field_pin_admitted(test, assertion)
                                        && bool_field_assertion(
                                            test,
                                            &assertion.text,
                                            &owner.name,
                                            field,
                                        )
                                }))
                },
                // #6482: a check helper's borrowed assertion, under the
                // same name defeats as an inline one and the owner pin's
                // helper identity gates: the helper binds the owner's name
                // nowhere and the test never names it.
                &|test, assertion| {
                    let owner = context.owner_fn.filter(|owner| {
                        !import_defeats(test, &owner.name)
                            && !cross_package_defeats(test, &owner.name)
                    })?;
                    pin_syntax
                        .helper_loan(test, assertion, context.index)
                        .filter(|loan| {
                            helper_pins_owner_call(
                                &loan.helper,
                                &mask_comments_and_strings(&test.body),
                                &owner.name,
                            )
                        })
                },
                context
                    .helper_chain
                    .as_ref()
                    .map(|chain| WrapperEntryPairing {
                        chain,
                        test_activation: &one_test_activation,
                        entry_loan: &entry_loan,
                    }),
                context.index,
            ) {
            match panic_guard() {
                Some(guard) => StageEvidence::new(
                    StageState::Yes,
                    Confidence::Medium,
                    panic_guard_summary(&guard),
                ),
                None => StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    same_test_pairing_missing_summary(),
                ),
            }
        } else {
            discriminate
        };
        let discriminate = if byte_peek_missed && discriminate.state == StageState::Yes {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                same_test_pairing_missing_summary(),
            )
        } else {
            discriminate
        };
        let unpaired_gate = |grouped: bool| {
            let owner = context.owner_fn?;
            crate::analysis::classify::unpaired_return_gate(
                grouped,
                context.probe,
                owner,
                &test_summaries,
                context.index,
                |test, assertion| {
                    pairing_admitted(test, assertion)
                        && (crate::analysis::classify::assertion_is_discriminating(assertion)
                            || owner_pin_admits(test, assertion))
                        && !import_defeats(test, &owner.name)
                        && !cross_package_defeats(test, &owner.name)
                },
            )
        };
        let propagate = if matches!(propagate.state, StageState::Yes | StageState::Weak)
            && let Some(reason) = unpaired_gate(false)
        {
            StageEvidence::new(StageState::Unknown, Confidence::Low, reason)
        } else {
            propagate
        };
        // The missing-field fact is the authority on whether an assertion
        // observes the constructed field. A token that merely coincides with
        // the field value (`Box` in `downcast_ref::<Box<dyn E>>()`) must not
        // make the finding `exposed` while that fact says nothing observes it.
        let discriminate = if matches!(context.probe.family, ProbeFamily::FieldConstruction)
            && discriminate.state == StageState::Yes
            && activation.missing_discriminators.iter().any(|fact| {
                fact.flow_sink
                    .as_ref()
                    .is_some_and(|sink| sink.kind == FlowSinkKind::StructField)
            }) {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "Discriminator unconfirmed: no field-value assertion observes the constructed field",
            )
        } else {
            discriminate
        };
        // #7077: an exact pin on the field is no discriminator when every
        // test that pins it also pins a sibling field, bound to one operand,
        // to the same value: the field equals that operand there. Both
        // operands must be established primitive, so the dropped operator cannot
        // be an overloaded call with side effects (#7084 review).
        let outer_imports = context
            .owner_fn
            .filter(|_| {
                matches!(context.probe.family, ProbeFamily::FieldConstruction)
                    && discriminate.state == StageState::Yes
            })
            .and_then(|owner| outer_imported_names(context.index, owner));
        let discriminate = if matches!(context.probe.family, ProbeFamily::FieldConstruction)
            && discriminate.state == StageState::Yes
            && let Some(owner) = context.owner_fn
            && let Some(pin) = operand_only_pin(
                &context.probe.expression,
                owner,
                outer_imports.as_ref(),
                &context.related_tests,
                context.index,
            ) {
            StageEvidence::new(StageState::Weak, Confidence::Medium, pin.summary())
        } else {
            discriminate
        };
        // #9444: an exact pin on a masked integer cast is no discriminator
        // for mask bits that no pinned input sets: a narrower mask returns
        // the same value there.
        let discriminate = if matches!(context.probe.family, ProbeFamily::ReturnValue)
            && discriminate.state == StageState::Yes
            && let Some(owner) = context.owner_fn
            && let Some(mask) = unexercised_mask_bits(
                &context.probe.expression,
                &owner.name,
                owner.body.as_str(),
                &context.related_tests,
                context.index,
            ) {
            StageEvidence::new(StageState::Weak, Confidence::Medium, mask.summary())
        } else {
            discriminate
        };
        // #8480: the generic oracle path credits a whole-object equality
        // assertion on the returned value without consulting the owner
        // return pin, so a returned type whose `Drop` may exit while
        // unwinding from a failed assertion demotes here, at the final
        // semantic owner, exactly as the pin's own refusal does. The same
        // holds for the error-path and predicate families: their credited
        // shapes hold the returned value in the asserting test while it
        // decides, so the same unwind can mask the failure.
        let discriminate = if matches!(
            context.probe.family,
            ProbeFamily::ReturnValue | ProbeFamily::ErrorPath | ProbeFamily::Predicate
        ) && discriminate.state == StageState::Yes
            && context.owner_fn.is_some_and(|owner| {
                !OwnerReturnPin::returned_types_drop_plain(owner, context.index)
            }) {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "Discriminator unconfirmed: a non-plain Drop on the returned type may exit while unwinding from a failed assertion (observation_unverified)",
            )
        } else {
            discriminate
        };
        // #8084: the generic oracle path can credit an indexed field assertion
        // as observing the whole returned array; when any element field or
        // non-record element may exit during construction (blocks, calls, and
        // similar), constructing the array may exit before the test reaches
        // its assertion. Ordinary arithmetic on literals and paths does not
        // demote, mirroring the indexed pin refusal scope in
        // `element_field_pin`.
        let discriminate = if matches!(context.probe.family, ProbeFamily::ReturnValue)
            && discriminate.state == StageState::Yes
            && context
                .owner_fn
                .is_some_and(|owner| !returned_array_construction_plain(owner))
        {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "Discriminator unconfirmed: constructing the returned array may exit before the test reaches its assertion (observation_unverified)",
            )
        } else {
            discriminate
        };
        // #14936: a deleted `if <cond> { return <constant>; }` whose constant
        // is the candidate owner's whole-body constant tail returns the same
        // value on both sides for every input the guard took, so an exact pin
        // on the owner's return does not discriminate the deletion.
        let discriminate = if matches!(context.probe.family, ProbeFamily::ReturnValue)
            && discriminate.state == StageState::Yes
            && let Some(agreement) = context.deleted_guard_agreement.as_ref()
        {
            StageEvidence::new(StageState::Weak, Confidence::Medium, agreement.summary())
        } else {
            discriminate
        };
        // #21007: an assertion on the returned value passes with any panic
        // text, so it does not discriminate an edit of that text alone.
        let discriminate = if context.unread_panic_text
            && matches!(discriminate.state, StageState::Yes | StageState::Weak)
        {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                crate::analysis::classify::PanicTextChange::summary(),
            )
        } else {
            discriminate
        };
        // Tests kept only as suggested locations never run the owner, so
        // they neither activate the change nor observe it.
        let reach_ruled_out = reach.state == StageState::No
            && context
                .owner_fn
                .is_some_and(|owner| !context.owner_may_be_reached_unseen(owner));
        // RIPR-SPEC-0219: a ruled-out owner is one the whole workspace never
        // names (no caller, alias, doctest, macro block or language-dispatch
        // clause can run it unseen), so no test can reach it. Say so on the
        // reach stage; the verdict corpus reads this as a gap, not an
        // abstention.
        // Fail closed for programs a build or subprocess runs without any
        // source naming them (`main`, build scripts, binary targets) and for
        // owners the stricter unreferenced check does not admit.
        let entry_point = context.unmounted_build_script
            || crate::analysis::classify::file_is_a_program_entry(&context.probe.location.file);
        // The claim is workspace-wide, so it needs an index that spans the
        // workspace: a mode that indexed only changed files may have left the
        // caller out.
        let unreferenced = reach_ruled_out
            && context.workspace_complete
            && !entry_point
            && context.owner_fn.is_some_and(|owner| {
                crate::analysis::classify::owner_unreferenced_in_workspace(owner, context.index)
            });
        let reach = if unreferenced {
            StageEvidence::new(
                reach.state,
                reach.confidence,
                format!("{} {UNREFERENCED_IN_WORKSPACE}", reach.summary),
            )
        } else if reach_ruled_out
            && context.workspace_complete
            && !entry_point
            && let Some(chain) = context
                .owner_fn
                .and_then(|owner| context.uncalled_callers(owner))
        {
            StageEvidence::new(
                reach.state,
                reach.confidence,
                format!("{}. {}", reach.summary, chain.sentence()),
            )
        } else {
            reach
        };
        // A weak stage is replaced too: with no reaching test, an
        // unconfirmed oracle (#5830 withholds confirmation from tokens that
        // only coincide with the owner's) is no discriminator at all.
        let unreached = |stage: StageEvidence, verb: &str| {
            if reach_ruled_out && matches!(stage.state, StageState::Yes | StageState::Weak) {
                unreached_stage(verb)
            } else {
                stage
            }
        };
        // #11870: every test that runs the owner, not those related by file
        // or name proximity alone.
        let reaching_tests = || -> Vec<&TestSummary> {
            context
                .related_tests
                .iter()
                .filter(|(_, reason)| reason.establishes_reach(true))
                .map(|(test, _)| *test)
                .collect()
        };
        let assigned_path = context
            .owner_fn
            .filter(|_| matches!(context.probe.family, ProbeFamily::FieldConstruction))
            .and_then(|owner| {
                crate::analysis::classify::assigned_field_of(owner, context.probe, context.index)
                    .map(|path| (owner, path))
            });
        let assigned_field_weakly_read = assigned_path.as_ref().is_some_and(|(owner, path)| {
            crate::analysis::classify::assigned_field_gap_is_placed(
                owner,
                &context.probe.expression,
                path,
                &reaching_tests(),
                context.index,
            )
        });
        // RIPR-SPEC-0228 example 5 and Decision 3 (#6485): when every test
        // that runs the owner observes nothing after the call, no reaching
        // test holds a discriminator, however a file neighbour asserts on
        // other fields. Observe and discriminate read `no`, so the class is
        // `reachable_unrevealed`, not a weak discriminator. "Every test" needs
        // the complete workspace index: a changed-files-only index can omit an
        // untouched test that runs the owner and checks the field.
        let assigned_field_unread = !reach_ruled_out
            && context.workspace_complete
            && !assigned_field_weakly_read
            && assigned_path.as_ref().is_some_and(|(owner, path)| {
                crate::analysis::classify::assigned_field_is_unread(
                    owner,
                    &context.probe.expression,
                    path,
                    &reaching_tests(),
                    context.index,
                )
            });
        let (infect, propagate) = match kept_gap {
            Some(kept) => kept.restore(infect, propagate),
            None => (infect, propagate),
        };
        let infect = unreached(infect, "activate");
        let observe = unreached(observe, "observe");
        let discriminate = unreached(discriminate, "discriminate");
        let propagate = reach_only_chain::withhold_credit_by_name(context, propagate);
        let (observe, discriminate) = if assigned_field_unread {
            (
                StageEvidence::new(
                    StageState::No,
                    Confidence::Medium,
                    "No test that runs the owner checks anything after the call, so nothing observes the written field",
                ),
                StageEvidence::new(
                    StageState::No,
                    Confidence::Medium,
                    "No assertion found on the tests that run the owner",
                ),
            )
        } else {
            (observe, discriminate)
        };

        // #1715: a complete expression identifies the changed `?`, but an
        // equality for another error exit cannot certify that propagation path.
        // Retain the closing-line origin and refuse new token-only promotion
        // until same-test activation of this exact boundary is established.
        let discriminate = if context.propagation_origin.is_some()
            && discriminate.state == StageState::Yes
        {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Low,
                format!(
                    "Complete propagation subject located; activation of the changed `?` exit is unestablished ({PROPAGATION_BOUNDARY_UNVERIFIED})"
                ),
            )
        } else {
            discriminate
        };

        // #9871: a test that calls a reader of the changed constant is related
        // for reach only. Whether its path executes the read is unestablished,
        // so no assertion is credited as observing or discriminating the
        // constant: both stages stay unknown rather than yes/weak.
        let (observe, discriminate) = if context.const_readers.is_empty() {
            (observe, discriminate)
        } else {
            let unknown =
                |summary: &str| StageEvidence::new(StageState::Unknown, Confidence::Low, summary);
            (
                unknown(
                    "Not established: whether a test observes the changed constant; the tests only call a function that reads it",
                ),
                unknown(
                    "Not established: whether a test discriminates the changed constant; the tests only call a function that reads it",
                ),
            )
        };

        // #9981 forwarding residual: a related test whose helper asserts after
        // forwarding its closure to an unresolved call has an assertion; the
        // row reads `assertion_admission_unproven`. When those are the only
        // assertions the related tests hold, the "no assertion" stage
        // summaries are false too, so they defer to the existing
        // refused-context wording (and, through it, its next step). Only the
        // two exact no-assertion summaries are replaced; the states stay `no`.
        let forwarded =
            super::super::classify::name_forwarded_callback_limits(context, &mut related_tests);
        let reports_no_assertion = observe.state == StageState::No
            && observe.summary == NO_OBSERVING_ASSERTION_SUMMARY
            && discriminate.state == StageState::No
            && discriminate.summary == NO_ASSERTION_DISCRIMINATE_SUMMARY;
        let (observe, discriminate) = if reports_no_assertion && forwarded.only_limits {
            (
                StageEvidence::new(
                    StageState::No,
                    observe.confidence.clone(),
                    ASSERTION_CONTEXT_UNESTABLISHED,
                ),
                StageEvidence::new(
                    StageState::No,
                    discriminate.confidence.clone(),
                    ASSERTION_CONTEXT_UNESTABLISHED_DISCRIMINATE_SUMMARY,
                ),
            )
        } else if reports_no_assertion
            && assigned_path.is_some()
            && !assigned_field_weakly_read
            && reach.state == StageState::Yes
        {
            // An assertion-free caller can still observe the write through a
            // later computation. Only the unread-field proof above places it.
            (
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    "Whether the reaching test observes the written field is unestablished",
                ),
                StageEvidence::new(
                    StageState::Unknown,
                    Confidence::Low,
                    "Whether the reaching test discriminates the field write is unestablished",
                ),
            )
        } else {
            (observe, discriminate)
        };

        // #16609: the generic "no assertion" summary is false when a retained
        // related-test row carries assertion text that is not established as
        // observing the change (a name-only link, for example). Only the
        // summary sentence changes; the state, confidence and every row stay.
        let discriminate = if observe.state == StageState::No
            && discriminate.state == StageState::No
            && discriminate.summary == NO_ASSERTION_DISCRIMINATE_SUMMARY
            && related_tests.iter().any(|row| row.oracle.is_some())
        {
            StageEvidence::new(
                StageState::No,
                discriminate.confidence.clone(),
                ASSERTIONS_NOT_OBSERVING_DISCRIMINATE_SUMMARY,
            )
        } else {
            discriminate
        };

        let (mut reach, mut observe, mut discriminate) = (reach, observe, discriminate);
        if matches!(reach.state, StageState::Yes | StageState::Weak) {
            reach.attributed_tests = related_tests
                .iter()
                .filter(|row| row.is_contributing())
                .filter(|row| {
                    row.relation_reason
                        .is_some_and(|reason| reason.establishes_reach(context.owner_fn.is_some()))
                })
                .filter(|row| row.miss != Some(RelatedTestMiss::NoCallPath))
                .map(|row| StageAttributedTestRef {
                    identity: RelatedTestRowIdentity::from_related_test(row),
                    role: StageTestAttributionRole::Establishing,
                })
                .collect();
        }
        observe.attributed_tests = observe_attribution;
        discriminate.attributed_tests = attribution_after_overrides(
            &credited_discriminate,
            &discriminate,
            discriminate_attribution,
        );
        reconcile_stage_test_attributions(&mut reach, &related_tests, |state| {
            matches!(state, StageState::Yes | StageState::Weak)
        });
        reconcile_stage_test_attributions(&mut observe, &related_tests, |state| {
            matches!(state, StageState::Yes | StageState::Weak)
        });
        reconcile_stage_test_attributions(&mut discriminate, &related_tests, |state| {
            state == StageState::Yes
        });

        // #21403: for a comparison in parentheses the same refusal takes back
        // credit only, so it is asked last and of an `exposed` finding alone.
        let propagate = if classify(
            &reach,
            &infect,
            &propagate,
            &observe,
            &discriminate,
            context.probe,
        ) == ExposureClass::Exposed
            && let Some(reason) = unpaired_gate(true)
        {
            StageEvidence::new(StageState::Unknown, Confidence::Low, reason)
        } else {
            propagate
        };

        let ripr = RiprEvidence {
            reach: reach.clone(),
            infect: infect.clone(),
            propagate: propagate.clone(),
            reveal: RevealEvidence {
                observe: observe.clone(),
                discriminate: discriminate.clone(),
            },
        };
        let mut evidence =
            evidence_summaries([&reach, &infect, &propagate, &observe, &discriminate]);
        evidence.extend(forwarded.evidence);
        // #12900: computed last, on the final stages, and only when the shared
        // decision reads `reachable_unrevealed` on weak, proximity-only
        // reach, so the caller walk runs for those alone and the evidence
        // line never sits beside an infection/propagation unknown class.
        let proximity_reach_of_named_owner = reach.state == StageState::Weak
            && observe.state == StageState::No
            && classify(
                &reach,
                &infect,
                &propagate,
                &observe,
                &discriminate,
                context.probe,
            ) == ExposureClass::ReachableUnrevealed
            && !context.related_tests.is_empty()
            && context.related_tests.iter().all(|(_, reason)| {
                *reason != RelationReason::SeamCalleeCall && !reason.establishes_reach(true)
            })
            && context.owner_fn.is_some_and(|owner| {
                !crate::analysis::classify::is_trait_impl_method(owner)
                    && crate::analysis::classify::owner_tested_through_production_caller(
                        owner,
                        context.index,
                    )
            });
        if proximity_reach_of_named_owner {
            evidence.push(PROXIMITY_REACH_OF_TESTED_CALLER_NOTE.to_string());
        }
        // Disclose a refused related assertion whenever the refusal can
        // matter: the reveal is not fully established. See
        // `preferred_refusal_note` for which one.
        let owner_name = context.owner_fn.map_or("", |owner| owner.name.as_str());
        let owner_is_free_function = context.owner_fn.is_some_and(|owner| {
            owner.impl_context == crate::analysis::facts::FunctionImplContext::Free
        });
        let is_limit = |refusal: &AssertionRefusal, test: &TestSummary| {
            super::super::classify::assertion_refusal_counts_as_analyzer_limit(
                context, test, refusal,
            )
        };
        // #9871: a reader-only relation has no owner pin to refuse against, so
        // an owner-name scan would only add a misleading refusal note.
        let mut owner_refusals_are_limits = false;
        let credits = oracle_crediting_relations(&context.related_tests);
        let assertion_refusal = (context.const_readers.is_empty()
            && (observe.summary == ASSERTION_CONTEXT_UNESTABLISHED
                || discriminate.state != StageState::Yes))
            .then(|| {
                let mut notes = Vec::new();
                // Owner-calling refusals in tests that could have credited an
                // oracle, and whether each rests on an analyzer limit.
                let mut crediting_owner_refusals: Vec<bool> = Vec::new();
                for (test, reason) in &context.related_tests {
                    for assertion in &test.assertions {
                        // #6929: an assertion on a namesake of a free owner
                        // cannot stand for the changed function's oracle, so
                        // its refusal is not the note to show.
                        if assertion_calls_only_a_free_function_namesake(
                            &assertion.text,
                            owner_name,
                            owner_is_free_function,
                        ) {
                            continue;
                        }
                        let Some(refusal) = pin_syntax.equality_assertion_refusal(
                            context.probe,
                            context.owner_fn,
                            test,
                            assertion,
                            context.index,
                        ) else {
                            continue;
                        };
                        // #6929: a free-function owner is called only by a bare or
                        // module-qualified spelling; `Other::parse(..)` names an
                        // associated function that merely shares the name.
                        let calls_owner = body_contains_owner_call(&assertion.text, owner_name)
                            && context.owner_fn.is_none_or(|owner| {
                                owner.impl_context
                                    != crate::analysis::facts::FunctionImplContext::Free
                                    || call_text_may_call_free_function(
                                        &assertion.text,
                                        &owner.name,
                                    )
                            });
                        let macro_name = OwnerPinSyntax::assertion_macro_name(&assertion.text)
                            .filter(|name| matches!(name.as_str(), "assert_eq" | "assert"))
                            .unwrap_or_default();
                        // Compound oracles are admitted by their whole context;
                        // their outer macro need not be the assertion being
                        // refused. Keep that identity unknown in disclosure too.
                        let assertion_name = if macro_name.is_empty() {
                            "assertion".to_string()
                        } else {
                            format!("`{macro_name}!`")
                        };
                        let note = AssertionRefusalNote {
                            location: format!(
                                "{} in {} at {}:{}",
                                assertion_name,
                                test.name,
                                crate::analysis::stable_path_text(&test.file),
                                assertion.line
                            ),
                            macro_name,
                            reason: refusal.describe(),
                            calls_owner,
                            is_analyzer_limit: is_limit(&refusal, test),
                            is_always_failing: refusal.is_always_failing_statement(),
                        };
                        if note.calls_owner && credits(*reason) {
                            crediting_owner_refusals.push(note.is_analyzer_limit);
                        }
                        notes.push(note);
                    }
                }
                // #5431: every refusal of an assertion that calls the owner
                // rests on a limit of ripr's own reading.
                owner_refusals_are_limits = !crediting_owner_refusals.is_empty()
                    && crediting_owner_refusals.iter().all(|limit| *limit);
                preferred_refusal_note(notes)
            })
            .flatten();
        // A refused owner-calling assertion beside an admitted weaker one:
        // the refused assertion may be the exact oracle the gap asks for.
        let mixed_refusal_is_analyzer_limit = owner_refusals_are_limits
            && observe.summary != ASSERTION_CONTEXT_UNESTABLISHED
            && [&reach, &infect, &propagate]
                .iter()
                .all(|stage| stage.state == StageState::Yes)
            && discriminate.state != StageState::Yes;
        if let Some(note) = &assertion_refusal {
            evidence.push(format!(
                "{ASSERTION_NOT_CREDITED_PREFIX}{}: {}",
                note.location, note.reason
            ));
        }
        // #14810: an assertion compared with a local the test body binds only
        // to an unfilled placeholder macro pins no expected value. Disclose it
        // where a refusal note goes, so a reader learns why the stub's
        // assertion earns nothing instead of reading "no assertion".
        if assertion_refusal.is_none() && discriminate.state != StageState::Yes {
            for (test, _) in &context.related_tests {
                let scope = PlaceholderScope::from_body(test.body.as_str());
                // #14883: the same read test the lowering uses, so a message
                // word or a string literal naming the placeholder is not a read.
                let Some(assertion) = test.assertions.iter().find(|assertion| {
                    assertion.strength == OracleStrength::Unknown
                        && assertion_reads_placeholder(
                            &assertion.text,
                            &scope.on_line(
                                test.body.as_str(),
                                assertion.line.saturating_sub(test.start_line),
                                &assertion.text,
                            ),
                        )
                }) else {
                    continue;
                };
                let macro_name = OwnerPinSyntax::assertion_macro_name(&assertion.text)
                    .filter(|name| matches!(name.as_str(), "assert_eq" | "assert_ne" | "assert"))
                    .unwrap_or_default();
                let assertion_name = if macro_name.is_empty() {
                    "assertion".to_string()
                } else {
                    format!("`{macro_name}!`")
                };
                evidence.push(format!(
                    "{ASSERTION_NOT_CREDITED_PREFIX}{} in {} at {}:{}: the expected value is an unfilled placeholder macro (`todo!`, `unimplemented!`, `unreachable!` or `panic!`), so the assertion pins no value",
                    assertion_name,
                    test.name,
                    crate::analysis::stable_path_text(&test.file),
                    assertion.line
                ));
                break;
            }
        }
        let refusals_are_analyzer_limits = observe.summary == ASSERTION_CONTEXT_UNESTABLISHED && {
            // Only tests that could have credited an oracle: a refused
            // assertion in a name-only test cannot stand in for the missing
            // oracle of a reach-bearing one.
            let credits = oracle_crediting_relations(&context.related_tests);
            let mut refusals = context
                .related_tests
                .iter()
                .filter(|(_, reason)| credits(*reason))
                .flat_map(|(test, _)| {
                    test.assertions.iter().filter_map(move |assertion| {
                        // #6929: a namesake's refusal neither keeps nor
                        // withholds the changed owner's gap.
                        if assertion_calls_only_a_free_function_namesake(
                            &assertion.text,
                            owner_name,
                            owner_is_free_function,
                        ) {
                            return None;
                        }
                        pin_syntax
                            .equality_assertion_refusal(
                                context.probe,
                                context.owner_fn,
                                test,
                                assertion,
                                context.index,
                            )
                            .map(|refusal| (refusal, test))
                    })
                });
            refusals
                .next()
                .is_some_and(|(first, test)| is_limit(&first, test))
                && refusals.all(|(refusal, test)| is_limit(&refusal, test))
        };

        let implicit_dispatch_tests = match context.owner_fn {
            Some(owner)
                if matches!(
                    context.probe.family,
                    ProbeFamily::SideEffect | ProbeFamily::CallDeletion
                ) =>
            {
                context
                    .related_tests
                    .iter()
                    .filter(|(_, reason)| !reason.establishes_reach(true))
                    .filter(|(test, _)| {
                        owner_reach
                            .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                            .test_has_known_implicit_dispatch(owner, test)
                    })
                    .map(|(test, _)| (test.file.clone(), test.name.clone()))
                    .collect()
            }
            _ => BTreeSet::new(),
        };
        // #8051: the owner pin's own admission, spelled `debug_assert_eq!`.
        // Only a gap reads it, and only as a profile limit.
        let debug_assert_eq_pins: Vec<String> = owner_return_pin
            .as_ref()
            .map(|pin| {
                context
                    .related_tests
                    .iter()
                    .filter(|(test, reason)| {
                        *reason == RelationReason::DirectOwnerCall
                            && test.body.as_str().contains("debug_assert_eq")
                            && !crate::analysis::classify::is_ignored(test)
                    })
                    .filter(|(test, _)| {
                        let Some(facts) = context.index.files().get(&test.file) else {
                            return false;
                        };
                        pin_syntax
                            .debug_assert_eq_calls(
                                &test.file,
                                &facts.source,
                                test.start_line,
                                test.end_line,
                            )
                            .into_iter()
                            .any(|(line, text)| {
                                let assertion = OracleFact {
                                    line,
                                    text,
                                    kind: OracleKind::ExactValue,
                                    strength: OracleStrength::Strong,
                                    observed_tokens: Vec::new(),
                                    ok_value_observed: None,
                                };
                                pin.admits_debug_assert_eq(
                                    test,
                                    &assertion,
                                    context.index,
                                    &|file, name| {
                                        context.index.files().get(file).is_some_and(|facts| {
                                            context.test_file_imports_foreign_callee_name(
                                                file,
                                                &facts.source,
                                                name,
                                            )
                                        })
                                    },
                                    pin_syntax,
                                )
                            })
                    })
                    .map(|(test, _)| {
                        format!(
                            "`{}` ({}:{})",
                            test.name,
                            test.file.display().to_string().replace('\\', "/"),
                            test.start_line
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let related_call_budget_saturated = context
            .related_tests
            .iter()
            .any(|(test, _)| crate::analysis::extract::has_saturated_line(test.calls.iter()));

        // A file, module or name-token link can hide a real call through an
        // entry point. Report only that reach was not established for this
        // assertion-free row (#18012): `has no assertion` would name a test
        // that never reaches the owner as the one to inspect, beside reach
        // text saying no test is seen calling it. Later NoAssertion-keyed
        // passes (refusal_miss forwarded callback, oracles unread assertion
        // macro) intentionally skip these rows, matching SameTestFile and
        // SameModule.
        for test in &mut related_tests {
            if test.miss == Some(RelatedTestMiss::NoAssertion)
                && matches!(
                    test.relation_reason,
                    Some(
                        RelationReason::SameTestFile
                            | RelationReason::SameModule
                            | RelationReason::OwnerNamedTest
                            | RelationReason::WeakTokenSubstring
                    )
                )
                && !implicit_dispatch_tests.contains(&(test.file.clone(), test.name.clone()))
            {
                test.miss = Some(RelatedTestMiss::NoCallPath);
            }
        }
        super::super::classify::split_assertion_not_credited_misses(
            context,
            pin_syntax,
            &mut related_tests,
        );
        Self {
            ripr,
            evidence,
            flow_sinks,
            propagation_witness,
            activation,
            related_tests,
            related_tests_matched_total: matched_total,
            complete_proximity_oracles_only,
            direct_rows,
            reach,
            infect,
            propagate,
            literal_fixture_receiver_pinned,
            owner_pin_credited: reveal.owner_pin_credited,
            observe,
            discriminate,
            reach_ruled_out,
            proximity_reach_of_named_owner,
            assigned_field_weakly_read,
            assertion_refusal,
            refusals_are_analyzer_limits,
            mixed_refusal_is_analyzer_limit,
            implicit_dispatch_tests,
            debug_assert_eq_pins,
            related_call_budget_saturated,
        }
    }

    /// RIPR-SPEC-0048: replace the stage evidence of a changed constant with
    /// what evaluating it showed, and name the class that follows. Only
    /// called with a flow the evaluator fully decided.
    pub(in crate::analysis) fn apply_const_flow(&mut self, flow: &ConstFlow) -> ExposureClass {
        let (detail, discriminated) = match flow {
            ConstFlow::Discriminated(detail) => (detail, true),
            ConstFlow::Indistinguishable(detail) => (detail, false),
        };
        let stage = |state, summary: String| StageEvidence::new(state, Confidence::Medium, summary);
        let call = format!("`{}`", detail.assertion);
        self.reach = stage(
            StageState::Yes,
            format!(
                "`{}` calls `{}`, which reads the changed constant `{}`: {}",
                detail.test, detail.reader, detail.constant, call
            ),
        );
        self.infect = stage(
            StageState::Yes,
            if detail.rewrite {
                format!(
                    "`{}` keeps the value {}; evaluated with the neighbouring value(s) {}",
                    detail.constant, detail.old_value, detail.new_value
                )
            } else {
                format!(
                    "`{}` changes from {} to {}",
                    detail.constant, detail.old_value, detail.new_value
                )
            },
        );
        self.observe = stage(
            StageState::Yes,
            format!(
                "{} compares the result of `{}` to a literal",
                call, detail.reader
            ),
        );
        if discriminated {
            self.propagate = stage(
                StageState::Yes,
                format!(
                    "`{}` returns {} instead of {} when `{}` is {}",
                    detail.reader,
                    detail.new_result,
                    detail.old_result,
                    detail.constant,
                    detail.new_result_at
                ),
            );
            self.discriminate = stage(
                StageState::Yes,
                if detail.rewrite {
                    format!(
                        "{} holds with {} = {}; every neighbour is noticed by a related assertion: {}",
                        call,
                        detail.constant,
                        detail.old_value,
                        detail.neighbour_breaks.join("; ")
                    )
                } else {
                    let (holds_with, fails_with) = if detail.holds_on_new {
                        (&detail.new_value, &detail.old_value)
                    } else {
                        (&detail.old_value, &detail.new_value)
                    };
                    format!(
                        "{} holds with {} = {} and fails with {}",
                        call, detail.constant, holds_with, fails_with
                    )
                },
            );
        } else {
            self.propagate = stage(
                StageState::Weak,
                format!(
                    "Each of the {} related test(s) gives the same assertion outcome under both values; for the cited assertion `{}` returns {} before and {} after",
                    detail.tests_evaluated, detail.reader, detail.old_result, detail.new_result
                ),
            );
            self.discriminate = stage(
                StageState::No,
                format!(
                    "No related assertion fails when `{}` changes from {} to {}",
                    detail.constant, detail.old_value, detail.new_value
                ),
            );
        }
        self.ripr = RiprEvidence {
            reach: self.reach.clone(),
            infect: self.infect.clone(),
            propagate: self.propagate.clone(),
            reveal: RevealEvidence {
                observe: self.observe.clone(),
                discriminate: self.discriminate.clone(),
            },
        };
        self.evidence = evidence_summaries([
            &self.reach,
            &self.infect,
            &self.propagate,
            &self.observe,
            &self.discriminate,
        ]);
        self.assertion_refusal = None;
        if discriminated {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        }
    }

    /// RIPR-SPEC-0096: replace the stage evidence of a changed `let` returned
    /// unmodified with what evaluating it showed. Only called with a flow the
    /// evaluator fully decided.
    pub(in crate::analysis) fn apply_binding_return_flow(
        &mut self,
        flow: &BindingReturnFlow,
    ) -> ExposureClass {
        let (detail, discriminated) = match flow {
            BindingReturnFlow::Discriminated(detail) => (detail, true),
            BindingReturnFlow::Indistinguishable(detail) => (detail, false),
        };
        let stage = |state, summary: String| StageEvidence::new(state, Confidence::Medium, summary);
        let call = format!("`{}`", detail.assertion);
        self.reach = stage(
            StageState::Yes,
            format!(
                "`{}` calls `{}`, which returns the changed binding `{}`{}: {}",
                detail.test,
                detail.owner,
                detail.binding,
                if detail.tuple_element {
                    " as a tuple element"
                } else if detail.struct_field {
                    " as a struct field"
                } else {
                    ""
                },
                call
            ),
        );
        self.infect = stage(
            StageState::Yes,
            format!(
                "`{}` initializer changes from `{}` to `{}`",
                detail.binding, detail.old_init, detail.new_init
            ),
        );
        self.observe = stage(
            StageState::Yes,
            format!(
                "{} compares the result of `{}` to a literal",
                call, detail.owner
            ),
        );
        if discriminated {
            self.propagate = stage(
                StageState::Yes,
                format!(
                    "`{}` returns {} instead of {} when `{}` is `{}`",
                    detail.owner,
                    detail.new_result,
                    detail.old_result,
                    detail.binding,
                    detail.new_init
                ),
            );
            self.discriminate = stage(
                StageState::Yes,
                format!(
                    "{} holds with `{}` = `{}` and fails with `{}`",
                    call, detail.binding, detail.old_init, detail.new_init
                ),
            );
        } else {
            self.propagate = stage(
                StageState::Weak,
                format!(
                    "Each of the {} related test(s) gives the same assertion outcome under both initializers; for the cited assertion `{}` returns {} before and {} after",
                    detail.tests_evaluated, detail.owner, detail.old_result, detail.new_result
                ),
            );
            self.discriminate = stage(
                StageState::No,
                format!(
                    "No related assertion fails when `{}` changes from `{}` to `{}`",
                    detail.binding, detail.old_init, detail.new_init
                ),
            );
        }
        self.ripr = RiprEvidence {
            reach: self.reach.clone(),
            infect: self.infect.clone(),
            propagate: self.propagate.clone(),
            reveal: RevealEvidence {
                observe: self.observe.clone(),
                discriminate: self.discriminate.clone(),
            },
        };
        self.evidence = evidence_summaries([
            &self.reach,
            &self.infect,
            &self.propagate,
            &self.observe,
            &self.discriminate,
        ]);
        self.assertion_refusal = None;
        if discriminated {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        }
    }

    pub(in crate::analysis) fn classify(&self, probe: &Probe) -> ExposureClass {
        // A changed line inside a function no test reaches has no static path
        // whatever its shape: "cannot classify, escalate" would send the
        // reader after mutation testing when the plain gap is a missing test.
        if self.reach_ruled_out {
            return ExposureClass::NoStaticPath;
        }
        let class = classify(
            &self.reach,
            &self.infect,
            &self.propagate,
            &self.observe,
            &self.discriminate,
            probe,
        );
        // #12900: a "reached but not noticed" claim needs a test shown to run
        // the owner. When only proximity guesses are related and something
        // else names the owner, the missing assertion was read on tests that
        // may never call it, so the gap is unconfirmed, not revealed.
        // Converted in place, not returned, so the field-assignment guard
        // below still abstains when no field read is established.
        let class =
            if class == ExposureClass::ReachableUnrevealed && self.proximity_reach_of_named_owner {
                ExposureClass::WeaklyExposed
            } else {
                class
            };
        // RIPR-SPEC-0228: a field assignment is credited only through a
        // confirmed read of that field after the owner call. A weak reading
        // there means ripr could not tell whether a related assertion reads
        // the field (a helper, a projection, a getter it cannot resolve), so
        // it abstains as before instead of claiming a gap. A weak relational
        // read of the field, or reads of only other fields (examples 3, 4 and
        // 6), placed by `assigned_field_gap_is_placed`, keep the class.
        if class == ExposureClass::WeaklyExposed
            && matches!(probe.family, ProbeFamily::FieldConstruction)
            && crate::analysis::classify::field_assignment_target(&probe.expression).is_some()
            && !self.assigned_field_weakly_read
        {
            return ExposureClass::StaticUnknown;
        }
        class
    }

    pub(in crate::analysis) fn confidence(&self, class: &ExposureClass) -> f32 {
        confidence_score(
            &self.reach,
            &self.infect,
            &self.propagate,
            &self.observe,
            &self.discriminate,
            class,
        )
    }

    pub(in crate::analysis) fn propagation_witness(&self) -> Option<&PropagationWitnessDiagnostic> {
        self.propagation_witness.as_ref()
    }
}

pub(in crate::analysis) enum PropagationWitnessDiagnostic {
    Valid(PropagationWitnessV1),
    InvalidDigest(PropagationWitnessV1),
}

impl PropagationWitnessDiagnostic {
    fn from_witness(witness: PropagationWitnessV1) -> Self {
        if witness.digest_matches() {
            Self::Valid(witness)
        } else {
            Self::InvalidDigest(witness)
        }
    }

    pub(in crate::analysis) fn witness(&self) -> &PropagationWitnessV1 {
        match self {
            Self::Valid(witness) | Self::InvalidDigest(witness) => witness,
        }
    }

    pub(in crate::analysis) fn is_invalid(&self) -> bool {
        matches!(self, Self::InvalidDigest(_))
    }
}

/// Reach-summary suffix for an owner no source, test or doc in the workspace
/// names (RIPR-SPEC-0219). The verdict corpus keys on this wording; the
/// domain owns it so `Finding::is_unreferenced_no_static_path` reads the
/// same text the producer writes (#14820).
pub(in crate::analysis) use crate::domain::UNREFERENCED_IN_WORKSPACE;

/// The tests named for the reading reveal credited, or none when a later step
/// replaced that reading (#13453): the names belong to the reading they were
/// recorded for.
fn attribution_after_overrides(
    credited: &StageEvidence,
    last: &StageEvidence,
    attribution: Vec<StageAttributedTestRef>,
) -> Vec<StageAttributedTestRef> {
    if credited.state == last.state
        && credited.confidence == last.confidence
        && credited.summary == last.summary
        && credited.static_limit_kind == last.static_limit_kind
    {
        attribution
    } else {
        Vec::new()
    }
}

/// Keep or drop producer-backed stage rows to match the final credited reading (#13453).
fn reconcile_stage_test_attributions(
    stage: &mut StageEvidence,
    related_tests: &[RelatedTest],
    credits: impl FnOnce(StageState) -> bool,
) {
    if !credits(stage.state.clone()) {
        stage.clear_attributed_tests();
        return;
    }
    stage.attributed_tests.retain(|entry| {
        let Some(row) = related_tests
            .iter()
            .find(|row| entry.identity.matches_related_test(row))
        else {
            return true;
        };
        entry.role != StageTestAttributionRole::Establishing
            || row.miss != Some(RelatedTestMiss::NoCallPath)
    });
}

fn unreached_stage(stage: &str) -> StageEvidence {
    StageEvidence::new(
        StageState::No,
        Confidence::Medium,
        format!("No test reaches the changed owner, so no test can {stage} this change"),
    )
}

fn evidence_summaries<'e>(stages: impl IntoIterator<Item = &'e StageEvidence>) -> Vec<String> {
    let mut summaries = stages
        .into_iter()
        .filter_map(|stage| (!stage.summary.is_empty()).then_some(stage.summary.clone()))
        .collect::<Vec<_>>();
    summaries.sort();
    summaries.dedup();
    summaries
}

/// Names the owner binds with `let` that are not also named in its
/// signature. Such a binding exists only inside the owner, so a test's
/// same-named local can never be it. A `let` that rebinds a parameter
/// (`let cache = cache;`) keeps the parameter's name out of this list.
/// Parser-backed facts only; a lexically indexed owner yields none.
fn owner_local_binding_names(owner: &FunctionSummary) -> Vec<String> {
    let signature = owner
        .body
        .split_once('{')
        .map_or(owner.body.as_str(), |(head, _)| head);
    let mut names = owner
        .let_bindings
        .iter()
        .map(|binding| binding.name.clone())
        .filter(|name| !contains_as_whole_word(signature, name))
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

/// Names the owner's signature binds as parameters, without `mut` or `ref`.
pub(in crate::analysis) fn owner_parameter_names(owner: &FunctionSummary) -> Vec<String> {
    let mut names = signature_parameters(owner)
        .into_iter()
        .map(|name| {
            name.trim_start_matches("ref ")
                .trim_start_matches("mut ")
                .trim()
                .to_string()
        })
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

/// Bound on the caller walk: deeper chains keep the assertion's credit.
const MAX_CALLER_DEPTH: usize = 6;

/// Indexed functions whose calls reach `owner` within `MAX_CALLER_DEPTH`
/// hops, as (impl type, name). A call counts only when its own syntax can
/// name the callee (see `call_names_function`), so `String::new()` or
/// `values.len()` never reaches an owner `Rect::new` or `Stack::len`. A
/// type-qualified expected-side call (`Money::new(8)`) matches only a
/// caller in that type's impl; any other call matches by name alone, so a
/// same-named function elsewhere can only withhold credit.
fn transitive_caller_names(
    owner: &FunctionSummary,
    index: &crate::analysis::facts::RustIndex,
) -> std::collections::BTreeSet<(Option<String>, String)> {
    transitive_caller_names_with(owner, index, &callers_by_call_name(index))
}

/// Positions in `index.functions()` of the functions holding a call fact of
/// each name, ascending. `call_names_function` is false unless the call's
/// name equals the callee's, so only these functions can reach a callee of
/// that name. Built once per index and shared by every owner's walk (#13754).
type CallersByCallName = std::collections::HashMap<String, Vec<usize>>;

fn callers_by_call_name(index: &RustIndex) -> CallersByCallName {
    let mut by_name = CallersByCallName::new();
    for (position, function) in index.functions().iter().enumerate() {
        for call in &function.calls {
            let positions = by_name.entry(call.name.clone()).or_default();
            if positions.last() != Some(&position) {
                positions.push(position);
            }
        }
    }
    by_name
}

/// [`transitive_caller_names`] over a prebuilt [`callers_by_call_name`] of
/// the same `index`. Each depth visits only functions that hold a call
/// named like a frontier function, in index order, so the callers and the
/// order they are found in match a scan of every function.
fn transitive_caller_names_with(
    owner: &FunctionSummary,
    index: &RustIndex,
    by_call_name: &CallersByCallName,
) -> std::collections::BTreeSet<(Option<String>, String)> {
    let functions = index.functions();
    let mut callers = std::collections::BTreeSet::new();
    let mut visited = std::collections::HashSet::from([&owner.id]);
    let mut frontier = vec![owner];
    for _ in 0..MAX_CALLER_DEPTH {
        // `call_names_function` is false unless the call's name equals the
        // callee's, so only same-named frontier functions are tried. Keying
        // the frontier by name keeps the result identical while each call
        // costs one lookup instead of a scan of the whole frontier (#13754).
        let mut frontier_by_name: std::collections::HashMap<&str, Vec<&FunctionSummary>> =
            std::collections::HashMap::new();
        for callee in &frontier {
            frontier_by_name
                .entry(callee.name.as_str())
                .or_default()
                .push(callee);
        }
        let mut candidates = frontier_by_name
            .keys()
            .filter_map(|name| by_call_name.get(*name))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        candidates.sort_unstable();
        candidates.dedup();
        let mut next = Vec::new();
        for function in candidates
            .into_iter()
            .filter_map(|position| functions.get(position))
        {
            if visited.contains(&function.id) {
                continue;
            }
            let reaches = function.calls.iter().any(|call| {
                frontier_by_name
                    .get(call.name.as_str())
                    .is_some_and(|callees| {
                        callees
                            .iter()
                            .any(|callee| call_names_function(call, callee, function))
                    })
            });
            if reaches {
                visited.insert(&function.id);
                callers.insert((
                    crate::analysis::classify::impl_self_type_name(&function.id.0),
                    function.name.clone(),
                ));
                next.push(function);
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    callers
}

/// Run-scoped memo for #5830 transitive caller walks (#7024), mirroring
/// `TestValueFacts`. Entries are keyed by the owner's slot in the index the
/// memo was first queried with; an owner that is not an element of that
/// index, or a query against another index, is computed fresh and never
/// cached, so a key can only ever name the same caller set.
/// Caller sets by owner slot — the memo payload for `OwnerCallerNames`.
type OwnerCallerSets = BTreeMap<usize, Arc<CallersByName>>;

/// One owner's transitive callers: the impl types each caller name was found
/// under. Every related test's every call asks for one name, and an owner in
/// a large workspace has thousands of callers, so a query must not scan the
/// set (#19968: that scan ran for an hour on one large code move).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::analysis) struct CallersByName(BTreeMap<String, BTreeSet<Option<String>>>);

impl CallersByName {
    fn from_set(callers: BTreeSet<(Option<String>, String)>) -> Self {
        let mut by_name: BTreeMap<String, BTreeSet<Option<String>>> = BTreeMap::new();
        for (ty, name) in callers {
            by_name.entry(name).or_default().insert(ty);
        }
        Self(by_name)
    }

    /// Whether a caller named `name`, of type `ty` when one is given, is held.
    fn contains(&self, ty: Option<&str>, name: &str) -> bool {
        self.0.get(name).is_some_and(|types| {
            ty.is_none_or(|ty| types.iter().any(|held| held.as_deref() == Some(ty)))
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct OwnerCallerNames {
    index_identity: SyncMemo<Option<(usize, usize, u64)>>,
    by_owner_slot: SyncMemo<OwnerCallerSets>,
    /// [`callers_by_call_name`] of the bound index, built on the first walk
    /// and shared by every later walk against that index (#13754).
    by_call_name: SyncMemo<Option<std::sync::Arc<CallersByCallName>>>,
    /// Walks the memo ran, so a test can tell a hit from a recompute.
    #[cfg(test)]
    walks: SyncMemo<usize>,
}

impl OwnerCallerNames {
    /// Whether a caller named `name` (optionally of type `ty`) reaches
    /// `owner`. A hit is one name lookup, made outside the lock so workers
    /// asking about the same owner do not wait for each other.
    pub(in crate::analysis) fn caller_reaches(
        &self,
        index: &RustIndex,
        owner: &FunctionSummary,
        ty: Option<&str>,
        name: &str,
    ) -> bool {
        let Some(slot) = self.slot_key(index, owner) else {
            return CallersByName::from_set(transitive_caller_names(owner, index))
                .contains(ty, name);
        };
        self.callers_at(slot, owner, index).contains(ty, name)
    }

    fn callers_at(
        &self,
        slot: usize,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> Arc<CallersByName> {
        self.by_owner_slot
            .get_or_build(&slot, || CallersByName::from_set(self.walk(owner, index)))
    }

    /// `transitive_caller_names(owner, index)`, computed once per owner per run.
    #[cfg(test)]
    pub(in crate::analysis) fn callers_for(
        &self,
        index: &RustIndex,
        owner: &FunctionSummary,
    ) -> BTreeSet<(Option<String>, String)> {
        let Some(slot) = self.slot_key(index, owner) else {
            return transitive_caller_names(owner, index);
        };
        self.callers_at(slot, owner, index)
            .0
            .iter()
            .flat_map(|(name, types)| types.iter().map(move |ty| (ty.clone(), name.clone())))
            .collect()
    }

    /// The cache cells, so tests can inspect them between queries. A guard
    /// must not be held across a query: the memo is a lock, and re-entry
    /// panics in test builds.
    #[cfg(test)]
    pub(in crate::analysis) fn slots_for_test(&self) -> &SyncMemo<OwnerCallerSets> {
        &self.by_owner_slot
    }

    fn walk(
        &self,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> BTreeSet<(Option<String>, String)> {
        #[cfg(test)]
        {
            *self.walks.borrow_mut() += 1;
        }
        // Only reached after `slot_key` bound this memo to `index`, so the
        // shared reverse map always describes the index being walked.
        let cached = self.by_call_name.borrow().clone();
        let by_call_name = match cached {
            Some(by_call_name) => by_call_name,
            None => {
                let built = std::sync::Arc::new(callers_by_call_name(index));
                self.by_call_name
                    .borrow_mut()
                    .get_or_insert_with(|| std::sync::Arc::clone(&built))
                    .clone()
            }
        };
        transitive_caller_names_with(owner, index, &by_call_name)
    }

    /// How many times the memo walked callers instead of serving a hit.
    #[cfg(test)]
    pub(in crate::analysis) fn walks_for_test(&self) -> usize {
        *self.walks.borrow()
    }

    fn slot_key(&self, index: &RustIndex, owner: &FunctionSummary) -> Option<usize> {
        let identity = index.storage_identity();
        {
            let mut bound = self.index_identity.borrow_mut();
            match *bound {
                None => *bound = Some(identity),
                Some(bound) if bound != identity => return None,
                Some(_) => {}
            }
        }
        index.function_slot(owner)
    }
}

/// Roots whose paths never name a workspace function.
const FOREIGN_PATH_ROOTS: [&str; 3] = ["std", "core", "alloc"];

/// Whether `call`, written inside `caller`, can name `callee` by syntax alone.
///
/// A free function is named by a bare call or a lowercase module path that
/// does not start at `std`/`core`/`alloc`. An associated function is named
/// by `<Type>::name`, by `Self::name` inside an impl of the same type, or by
/// `self.name(` inside such an impl. Any other method call (`values.len()`)
/// or type-qualified call (`String::new()`) is unresolved and does not count.
fn call_names_function(
    call: &crate::analysis::facts::CallFact,
    callee: &FunctionSummary,
    caller: &FunctionSummary,
) -> bool {
    if call.name != callee.name {
        return false;
    }
    let callee_type = crate::analysis::classify::impl_self_type_name(&callee.id.0);
    let same_impl = || {
        callee_type.is_some()
            && crate::analysis::classify::impl_self_type_name(&caller.id.0) == callee_type
    };
    // Call facts keep the raw source line; a name inside a comment or
    // string on that line is not a call (#6970 review).
    let text = crate::analysis::extract::mask_comments_and_strings(&call.text);
    call_name_prefixes(&text, &call.name).any(|prefix| {
        if let Some(receiver) = prefix.strip_suffix('.') {
            return receiver_is_self(receiver) && same_impl();
        }
        let Some(path) = prefix.strip_suffix("::") else {
            // A bare call may follow a keyword (`return tax(v)`), a field
            // label or any operator; only the declaration `fn tax(` is not
            // a call.
            return callee_type.is_none() && !ends_with_word(prefix, "fn");
        };
        let segments = trailing_path_segments(path);
        match (&callee_type, segments.last()) {
            (Some(ty), Some(last)) => *last == ty.as_str() || (*last == "Self" && same_impl()),
            (None, Some(last)) => {
                last.starts_with(crate::analysis::starts_value_name)
                    && segments
                        .first()
                        .is_some_and(|root| !FOREIGN_PATH_ROOTS.contains(root))
            }
            (_, None) => false,
        }
    })
}

/// The text before each whole-word `name` that is followed by `(` or `::<`.
fn call_name_prefixes<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    text.match_indices(name).filter_map(move |(at, _)| {
        let before = &text[..at];
        let after = text[at + name.len()..].trim_start();
        let word_start =
            !before.ends_with(|c: char| crate::analysis::is_name_letter(c) || c == '_');
        let called = after.starts_with('(') || after.starts_with("::<");
        (word_start && called).then(|| before.trim_end())
    })
}

fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word).is_some_and(|rest| {
        !rest.ends_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
    })
}

fn receiver_is_self(receiver: &str) -> bool {
    receiver
        .trim_end()
        .strip_suffix("self")
        .is_some_and(|rest| {
            !rest.ends_with(|c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '.')
        })
}

/// The `::`-separated identifier segments ending at the end of `path`, with
/// a trailing turbofish or generic list (`Stack::<u32>`) dropped.
fn trailing_path_segments(path: &str) -> Vec<&str> {
    let path = path.trim_end();
    let path = match path.strip_suffix('>') {
        Some(_) => path
            .rfind('<')
            .map_or("", |open| path[..open].trim_end_matches("::")),
        None => path,
    };
    let start = path
        .char_indices()
        .rev()
        .find(|(_, c)| !(crate::analysis::is_name_letter(c) || *c == '_' || *c == ':'))
        .map_or(0, |(at, c)| at + c.len_utf8());
    path[start..]
        .split("::")
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Per-file defeat results for one probe, keyed by test file then callee.
type FileDefeatMemo = RefCell<BTreeMap<PathBuf, BTreeMap<String, bool>>>;

/// Returns the cached defeat for `(file, callee)`, computing it once.
fn memoized_file_defeat(
    memo: &FileDefeatMemo,
    file: &Path,
    callee: &str,
    compute: impl FnOnce() -> bool,
) -> bool {
    if let Some(cached) = memo
        .borrow()
        .get(file)
        .and_then(|by_callee| by_callee.get(callee))
    {
        return *cached;
    }
    let defeats = compute();
    memo.borrow_mut()
        .entry(file.to_path_buf())
        .or_default()
        .insert(callee.to_string(), defeats);
    defeats
}

/// The refused `assert_eq!` to disclose. One whose text calls the changed
/// owner comes first, since an unrelated refused assertion
/// (`if flag { assert_eq!(1, 1) }`) could not observe the change even if it
/// were credited. Among those, a refusal that is not an analyzer limit comes
/// first (#6903): it is what keeps the gap, so the next step must not offer
/// the static-limit reading a limit refusal earns.
fn preferred_refusal_note(notes: Vec<AssertionRefusalNote>) -> Option<AssertionRefusalNote> {
    let rank = |note: &AssertionRefusalNote| match (note.calls_owner, note.is_analyzer_limit) {
        (true, false) => 0,
        (true, true) => 1,
        (false, _) => 2,
    };
    // `min_by_key` keeps the first of equal ranks, so test order still
    // decides within a rank.
    notes.into_iter().min_by_key(rank)
}

#[cfg(test)]
thread_local! {
    /// Test witness: related-test membership checks that
    /// [`other_function_holds_owner`] paid on this thread.
    static MEMBERSHIP_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether a function other than `owner` that is not one of the related tests
/// calls or names `owner`. The mention test is cheap and selective and the
/// related-test membership test compares two paths per related test, so the
/// mention test runs first and only the few functions that name the owner pay
/// for membership (#13577); both are pure, so the answer is unchanged.
fn other_function_holds_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test_summaries: &[&TestSummary],
) -> bool {
    index.functions().iter().any(|function| {
        function.id != owner.id
            && (function.calls.iter().any(|call| call.name == owner.name)
                || mentions_identifier(function.body.as_str(), &owner.name))
            && {
                #[cfg(test)]
                MEMBERSHIP_CHECKS.with(|checks| checks.set(checks.get() + 1));
                !test_summaries
                    .iter()
                    .any(|test| test.file == function.file && test.name == function.name)
            }
    })
}

/// #15034: the weak infection reading for an owner reached only through pure
/// forwarding wrappers, when no call a related test makes can tell the owner's
/// change from its baseline. `None` keeps the caller's reading.
///
/// #20135: a wrapper that hands the owner fixed arguments (`weight(0)`) gives
/// it one input whatever the tests write, and a wrapper of a wrapper is read
/// one hop at a time.
fn forwarding_wrapper_invisibility(
    index: &RustIndex,
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    test_summaries: &[&TestSummary],
    fold_helpers: Option<&crate::analysis::test_grip_evidence::FoldHelpers>,
) -> Option<StageEvidence> {
    let chain = forwarding_wrappers(index, owner, test_summaries)?;
    let (outermost, inner) = chain.split_last()?;
    if chain
        .iter()
        .map(|link| link.wrapper)
        .chain([owner])
        .any(|function| crate::analysis::classify::owner_uses_rebound_integer_name(function, index))
    {
        return None;
    }
    // None of the related tests may name the owner or a wrapper inside the
    // outermost one: the fold reads only the outermost wrapper's calls, so
    // another call would go unread.
    let inside = || {
        inner
            .iter()
            .map(|link| link.wrapper.name.as_str())
            .chain([owner.name.as_str()])
    };
    if test_summaries
        .iter()
        .any(|test| inside().any(|name| mentions_identifier(&test.body, name)))
    {
        return None;
    }
    // A change no input shows is an equivalent rewrite, not a gap (#8659). A
    // wrapper can hide a real change at every input of its own, so the owner
    // itself is asked too.
    let owner_separates = crate::analysis::test_grip_evidence::versions_differ_somewhere(
        owner,
        before,
        after,
        fold_helpers,
        index,
    );
    let mut stand_in = owner.clone();
    let mut before = before.to_string();
    let mut after = after.to_string();
    let mut computed = false;
    for link in inner {
        computed |= inlined_owner(&stand_in, link.wrapper, &link.arguments).is_some();
        (stand_in, before, after) =
            seen_from_wrapper(&stand_in, link.wrapper, &link.arguments, &before, &after)?;
        if composition_outgrew_reader(owner, &stand_in) {
            return Some(composition_too_long_to_read(outermost.wrapper));
        }
    }
    if outermost.fixed {
        return (owner_separates
            && crate::analysis::test_grip_evidence::versions_agree_at_arguments(
                &stand_in,
                &before,
                &after,
                &outermost.arguments,
                fold_helpers,
                index,
            ))
        .then(|| {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                format!(
                    "Every related test reaches the owner through `{}`, which always calls `{}({})`; there the changed expression and its baseline evaluate to the same value, so no test input reaches a difference",
                    outermost.wrapper.name,
                    stand_in.name,
                    outermost.arguments.join(", ")
                ),
            )
        });
    }
    // Every related test must call the outermost wrapper.
    if test_summaries
        .iter()
        .any(|test| !mentions_identifier(&test.body, &outermost.wrapper.name))
    {
        return None;
    }
    computed |= inlined_owner(&stand_in, outermost.wrapper, &outermost.arguments).is_some();
    let hands = if computed {
        "which computes the owner's arguments from its own"
    } else {
        "which passes its arguments straight to the owner"
    };
    let (stand_in, before, after) = seen_from_wrapper(
        &stand_in,
        outermost.wrapper,
        &outermost.arguments,
        &before,
        &after,
    )?;
    if composition_outgrew_reader(owner, &stand_in) {
        return Some(composition_too_long_to_read(outermost.wrapper));
    }
    match crate::analysis::test_grip_evidence::change_is_invisible_through_wrapper(
        &stand_in,
        &before,
        &after,
        test_summaries,
        (owner, owner_separates),
        fold_helpers,
        Some(index),
    )? {
        crate::analysis::test_grip_evidence::InvisibilityReason::SameValueAtEveryAssertedInput => {
            Some(StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                format!(
                    "Every related test calls `{}`, {hands}, with literal inputs at which the changed expression and its baseline evaluate to the same value, so no test input reaches a difference",
                    outermost.wrapper.name
                ),
            ))
        }
        crate::analysis::test_grip_evidence::InvisibilityReason::BoundMultiplierInput {
            every_input_zero,
        } => Some(
            crate::analysis::test_grip_evidence::InvisibilityReason::bound_multiplier_stage(
                every_input_zero,
            ),
        ),
        crate::analysis::test_grip_evidence::InvisibilityReason::RelationalTruthUnchanged => {
            Some(StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                format!(
                    "Every related test's assertions on `{}`, {hands}, hold with the same truth value on the baseline and the change, so no assertion tells the versions apart",
                    outermost.wrapper.name
                ),
            ))
        }
    }
}

/// How many bytes the wrappers may add to the owner's body before the
/// composition is left unread.
const COMPOSITION_GROWTH_LIMIT: usize = 16 * 1024;

/// #22021: whether the wrappers' arguments made the composed body too long to
/// read. A wrapper that passes one parameter twice (`h1(n + n)`) doubles the
/// text, so a chain of them grows it exponentially.
fn composition_outgrew_reader(owner: &FunctionSummary, composed: &FunctionSummary) -> bool {
    composed.body.len() > owner.body.len() + COMPOSITION_GROWTH_LIMIT
}

/// The reading for such a chain. The tests' inputs are not evaluated, so
/// neither "the versions agree there" nor "they differ" is known.
fn composition_too_long_to_read(outermost: &FunctionSummary) -> StageEvidence {
    StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        format!(
            "Every related test reaches the owner through `{}` and a chain of wrappers whose arguments are too long to evaluate; whether a test input reaches a difference is unknown",
            outermost.name
        ),
    )
}

/// `callee`, its change and its baseline seen from the signature of
/// `wrapper`, whose whole body is `callee(arguments)`: the callee renamed when
/// the wrapper passes its parameters straight through, else the callee's body
/// under the wrapper's header with each callee parameter replaced by its
/// argument, so a fold evaluates the composition at the wrapper's inputs.
fn seen_from_wrapper(
    callee: &FunctionSummary,
    wrapper: &FunctionSummary,
    arguments: &[String],
    before: &str,
    after: &str,
) -> Option<(FunctionSummary, String, String)> {
    let Some(substitute) = inlined_owner(callee, wrapper, arguments) else {
        return Some((
            FunctionSummary {
                name: wrapper.name.clone(),
                ..callee.clone()
            },
            before.to_string(),
            after.to_string(),
        ));
    };
    let header = &wrapper.body[..mask_comments_and_strings(&wrapper.body).find('{')?];
    let masked_callee = mask_comments_and_strings(&callee.body);
    let open = masked_callee.find('{')?;
    let close = masked_callee.rfind('}')?;
    let inner = callee.body.get(open + 1..close)?;
    Some((
        FunctionSummary {
            name: wrapper.name.clone(),
            body: format!("{header}{{{}}}", substitute(inner)?).into(),
            ..callee.clone()
        },
        substitute(before)?,
        substitute(after)?,
    ))
}

/// One hop of a forwarding chain: `wrapper`'s whole body is one call of the
/// function before it in the chain, with `arguments`.
struct ForwardingLink<'a> {
    wrapper: &'a FunctionSummary,
    arguments: Vec<String>,
    /// Whether no argument reads a parameter of `wrapper`, so the callee gets
    /// one input whoever calls the wrapper.
    fixed: bool,
}

/// The wrappers that stand between the tests and `owner`, innermost first.
///
/// Each is the one production function other than the related tests that holds
/// the function before it: a free function whose whole body is that call over
/// closed integer expressions of its own plain parameters. The chain ends at a
/// wrapper that nothing else (no function, test-file helper or macro body)
/// holds, or at one that passes fixed arguments, whose own callers cannot
/// change what the owner receives. `None` when a link has any other shape.
fn forwarding_wrappers<'a>(
    index: &'a RustIndex,
    owner: &FunctionSummary,
    test_summaries: &[&TestSummary],
) -> Option<Vec<ForwardingLink<'a>>> {
    use crate::analysis::facts::{FunctionContainer, FunctionSourceRole};
    let functions = index.functions();
    let is_related_test = |function: &FunctionSummary| {
        test_summaries
            .iter()
            .any(|test| test.file == function.file && test.name == function.name)
    };
    let is_free_production = |function: &FunctionSummary| {
        function.item.container == FunctionContainer::Free
            && function.source_role == FunctionSourceRole::Production
    };
    let is_sole_declaration = |name: &str| {
        functions
            .iter()
            .filter(|function| function.name == name)
            .count()
            == 1
    };
    if !is_free_production(owner) || !is_sole_declaration(&owner.name) {
        return None;
    }
    let mut links: Vec<ForwardingLink<'a>> = Vec::new();
    loop {
        let callee = links.last().map_or(owner, |link| link.wrapper);
        let mut holders = functions.iter().filter(|function| {
            function.id != callee.id
                && !is_related_test(function)
                && (function.calls.iter().any(|call| call.name == callee.name)
                    || mentions_identifier(function.body.as_str(), &callee.name))
        });
        let Some(wrapper) = holders.next() else {
            break;
        };
        if holders.next().is_some()
            || !is_free_production(wrapper)
            || !is_sole_declaration(&wrapper.name)
            || wrapper.id == owner.id
            || links.iter().any(|link| link.wrapper.id == wrapper.id)
        {
            return None;
        }
        let link = forwarding_link(callee, wrapper)?;
        let fixed = link.fixed;
        links.push(link);
        if fixed {
            break;
        }
    }
    // Callers of a wrapper that passes fixed arguments cannot reach the owner
    // with another input, so that wrapper's name may be held anywhere.
    let readers: Vec<&FunctionSummary> = links
        .iter()
        .map(|link| link.wrapper)
        .chain([owner])
        .collect();
    let names: Vec<&str> = links
        .iter()
        .filter(|link| !link.fixed)
        .map(|link| link.wrapper.name.as_str())
        .chain([owner.name.as_str()])
        .collect();
    (!links.is_empty()
        && !index.files().values().any(|file| {
            macro_rules_bodies(&file.source)
                .iter()
                .any(|body| names.iter().any(|name| mentions_identifier(body, name)))
        })
        && names_stay_in_their_readers(index, &readers, test_summaries, &names))
    .then_some(links)
}

/// The link from `callee` to `wrapper` when the wrapper's whole body is
/// `callee(e1, .., en)`, each `ei` a closed integer expression over the
/// wrapper's own plain parameters and integer literals.
fn forwarding_link<'a>(
    callee: &FunctionSummary,
    wrapper: &'a FunctionSummary,
) -> Option<ForwardingLink<'a>> {
    let wrapper_parameters = plain_parameter_names(&wrapper.body)?;
    let callee_parameters = plain_parameter_names(&callee.body)?;
    let tail = whole_body_text(&wrapper.body)?;
    let arguments = tail
        .strip_prefix(callee.name.as_str())?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let arguments = split_top_level_commas(arguments)?;
    let closed_integer = |argument: &str| {
        argument.chars().all(|character| {
            crate::analysis::is_name_letter(character)
                || matches!(
                    character,
                    '_' | ' ' | '+' | '-' | '*' | '/' | '%' | '(' | ')'
                )
        }) && identifier_tokens(argument).all(|token| {
            wrapper_parameters
                .iter()
                .any(|parameter| parameter == token)
                || token.chars().all(|character| character.is_ascii_digit())
        })
    };
    if arguments.len() != callee_parameters.len()
        || !arguments.iter().all(|argument| closed_integer(argument))
    {
        return None;
    }
    let reaches = |parameter: &String| {
        arguments
            .iter()
            .any(|argument| identifier_tokens(argument).any(|token| token == parameter))
    };
    let fixed = !wrapper_parameters.iter().any(reaches);
    // A wrapper that drops a parameter still gives the callee only what the
    // tests write. The fold reads integer widths off the declared parameters,
    // so the two signatures must then declare the same set of types.
    let drops_a_parameter = !wrapper_parameters.iter().all(reaches);
    if !fixed
        && drops_a_parameter
        && parameter_types(&wrapper.body)? != parameter_types(&callee.body)?
    {
        return None;
    }
    Some(ForwardingLink {
        wrapper,
        arguments,
        fixed,
    })
}

/// The set of declared parameter types of the function text `function`, whose
/// parameter list [`plain_parameter_names`] reads.
fn parameter_types(function: &str) -> Option<BTreeSet<String>> {
    let masked = mask_comments_and_strings(function);
    let open = masked.find('(')?;
    let close = open + masked[open..].find(')')?;
    masked[open + 1..close]
        .split(',')
        .map(str::trim)
        .filter(|parameter| !parameter.is_empty())
        .map(|parameter| {
            parameter
                .split_once(':')
                .map(|(_, ty)| ty.trim().to_string())
        })
        .collect()
}

/// The identifier-or-number tokens of `text`.
fn identifier_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !crate::analysis::is_name_letter(character) && character != '_')
        .filter(|token| !token.is_empty())
}

/// `text` split at its top-level commas, each part trimmed, or `None` for an
/// unbalanced or empty part.
fn split_top_level_commas(text: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut current = String::new();
    for character in text.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current).trim().to_string());
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    if depth != 0 {
        return None;
    }
    parts.push(current.trim().to_string());
    (!parts.iter().any(String::is_empty)).then_some(parts)
}

/// When the wrapper passes anything other than its own parameters in order,
/// a substitution that replaces each owner parameter by `(argument)` in a
/// piece of the owner's text. `None` when the arguments are the parameters
/// passed straight through. The substitution answers `None` for text it
/// cannot rewrite safely: a `let`, closure, `match`, nested `fn`, path or
/// macro, or a wrapper parameter name the owner's body uses for something
/// other than an owner parameter (it would be captured).
fn inlined_owner<'a>(
    owner: &'a FunctionSummary,
    wrapper: &'a FunctionSummary,
    arguments: &'a [String],
) -> Option<impl Fn(&str) -> Option<String> + 'a> {
    let wrapper_parameters = plain_parameter_names(&wrapper.body)?;
    let owner_parameters = plain_parameter_names(&owner.body)?;
    if *arguments == wrapper_parameters[..] {
        return None;
    }
    Some(move |text: &str| {
        let masked = mask_comments_and_strings(text);
        if masked != text
            || masked.contains("::")
            // A range (`0..n`) puts its bound right after a `.`, which the
            // field-access rule below would leave unsubstituted.
            || masked.contains("..")
            || masked.contains('|')
            || masked.contains('!')
            || identifier_tokens(&masked).any(|token| {
                matches!(
                    token,
                    "let" | "match" | "fn" | "move" | "loop" | "while" | "for"
                ) || (wrapper_parameters
                    .iter()
                    .any(|parameter| parameter == token)
                    && !owner_parameters.iter().any(|parameter| parameter == token))
            })
        {
            return None;
        }
        let mut rewritten = String::with_capacity(text.len());
        let mut token = String::new();
        let mut previous: Option<char> = None;
        let flush = |token: &mut String, rewritten: &mut String, after_dot: bool| {
            match owner_parameters
                .iter()
                .position(|parameter| parameter == token)
            {
                Some(index) if !after_dot => {
                    rewritten.push('(');
                    rewritten.push_str(&arguments[index]);
                    rewritten.push(')');
                }
                _ => rewritten.push_str(token),
            }
            token.clear();
        };
        let mut token_after_dot = false;
        for character in text.chars() {
            if crate::analysis::is_name_letter(character) || character == '_' {
                if token.is_empty() {
                    token_after_dot = previous == Some('.');
                }
                token.push(character);
            } else {
                if !token.is_empty() {
                    flush(&mut token, &mut rewritten, token_after_dot);
                }
                rewritten.push(character);
            }
            previous = Some(character);
        }
        if !token.is_empty() {
            flush(&mut token, &mut rewritten, token_after_dot);
        }
        Some(rewritten)
    })
}

/// Whether every occurrence of one of `names` (the owner's and its wrappers')
/// in the index sits in the text of a reader or a related test, or on a plain
/// unaliased `use` line outside them. Occurrences are counted, not lines, so a
/// `static TOTAL: fn(u32) -> u32 = cash_total;` on the wrapper's own closing
/// line still counts as outside it. Any other mention (a `static`, a `const`,
/// a trait impl or an aliased import) can feed the wrapper or owner an input
/// the fold never reads, so the wrapper reading declines.
fn names_stay_in_their_readers(
    index: &RustIndex,
    readers: &[&FunctionSummary],
    test_summaries: &[&TestSummary],
    names: &[&str],
) -> bool {
    let occurrences = |text: &str| {
        mask_comments_and_strings(text)
            .split(|character: char| {
                !crate::analysis::is_name_letter(character) && character != '_'
            })
            .filter(|token| names.contains(token))
            .count()
    };
    let inside_reader = |path: &Path, line: usize| {
        readers.iter().any(|function| {
            function.file == path && (function.start_line..=function.end_line).contains(&line)
        }) || test_summaries
            .iter()
            .any(|test| test.file == path && (test.start_line..=test.end_line).contains(&line))
    };
    index.files().iter().all(|(path, file)| {
        let source: &str = &file.source;
        if !names.iter().any(|name| source.contains(name)) {
            return true;
        }
        let in_readers: usize = readers
            .iter()
            .filter(|function| function.file == *path)
            .map(|function| occurrences(function.body.as_str()))
            .chain(
                test_summaries
                    .iter()
                    .filter(|test| test.file == *path)
                    .map(|test| occurrences(test.body.as_str())),
            )
            .sum();
        let on_plain_use_lines: usize = mask_comments_and_strings(source)
            .lines()
            .enumerate()
            .filter(|(at, line)| {
                let trimmed = line.trim_start();
                (trimmed.starts_with("use ") || trimmed.starts_with("pub use "))
                    && !trimmed
                        .split(|c: char| !crate::analysis::is_name_letter(c) && c != '_')
                        .any(|t| t == "as")
                    && !trimmed.contains('{')
                    && !trimmed.contains('}')
                    && trimmed.trim_end().ends_with(';')
                    // One declaration only: `use a::b; static T: .. = w;`
                    // would otherwise lend the pointer the `use` allowance.
                    && trimmed.matches(';').count() == 1
                    && !inside_reader(path, at + 1)
            })
            .map(|(_, line)| occurrences(line))
            .sum();
        occurrences(source) == in_readers + on_plain_use_lines
    })
}

/// The plain identifier parameter names of the function text `function`
/// (`fn name(a: T, b: U)`), or `None` for a receiver, a pattern, a generic
/// signature or an unreadable list.
fn plain_parameter_names(function: &str) -> Option<Vec<String>> {
    let masked = mask_comments_and_strings(function);
    let name_end = masked.find("fn ")? + 3;
    let open = name_end + masked[name_end..].find('(')?;
    if masked[name_end..open].contains('<') {
        return None;
    }
    let close = open + masked[open..].find(')')?;
    let inside = &masked[open + 1..close];
    if inside.contains(['(', '<', '[', '{']) {
        return None;
    }
    inside
        .split(',')
        .map(str::trim)
        .filter(|parameter| !parameter.is_empty())
        .map(|parameter| {
            let (pattern, _) = parameter.split_once(':')?;
            let pattern = pattern.trim();
            (!pattern.is_empty()
                && pattern != "self"
                && pattern != "_"
                && pattern
                    .chars()
                    .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                && !pattern.starts_with(|ch: char| ch.is_ascii_digit()))
            .then(|| pattern.to_string())
        })
        .collect()
}

/// The text between the outermost braces of the function text `function`,
/// trimmed, when it holds no statement (no `;`, no nested block) and no
/// comment.
fn whole_body_text(function: &str) -> Option<String> {
    let masked = mask_comments_and_strings(function);
    if masked.len() != function.len() {
        return None;
    }
    let open = masked.find('{')?;
    let close = masked.rfind('}')?;
    let inner = function.get(open + 1..close)?;
    // Masking blanks comments and literals in place, so any difference between
    // the masked and the written body is a comment or a literal: refuse both.
    if masked.get(open + 1..close)? != inner {
        return None;
    }
    let inner = inner.trim();
    (!inner.is_empty() && !inner.contains([';', '{', '}'])).then(|| inner.to_string())
}

/// #18328: the related tests that may run the owner. A test linked only by
/// file or by name (not a direct owner call), whose body and attributes never
/// spell the owner's name, is dropped when the owner has no other holder: no
/// other function names it, and every spelling of the owner outside its own
/// header and plain `use` paths sits in a kept test (the RIPR-SPEC-0263
/// mention rule), so no alias, table, field or macro body can hold it.
/// A spelling in a comment or string keeps the test (fail closed), and a
/// macro-generated test is always kept. Every related test is kept without
/// an owner, for a trait or unestablished owner (implicit dispatch), when
/// another holder exists, when a `#[path]` module may sit outside the index,
/// or when a dropped test calls a helper or unread macro that may reach it.
fn owner_reaching_related_tests<'a>(
    related: &[(&'a TestSummary, RelationReason)],
    owner: Option<&FunctionSummary>,
    index: &RustIndex,
    owner_has_other_callers: bool,
) -> Vec<(&'a TestSummary, RelationReason)> {
    let Some(owner) = owner.filter(|owner| !owner.name.is_empty()) else {
        return related.to_vec();
    };
    let name = owner.name.as_str();
    let spells_owner = |test: &TestSummary| {
        test.generated.is_some()
            || identifier_spellings(test.body.as_str(), name)
                .next()
                .is_some()
            || test
                .attrs
                .iter()
                .any(|attr| identifier_spellings(attr, name).next().is_some())
    };
    let keeps = |(test, reason): &(&TestSummary, RelationReason)| {
        *reason == RelationReason::DirectOwnerCall || spells_owner(test)
    };
    // A trait method runs from calls that never spell it (`+` reaching
    // `add` inside a generic helper, `.into()` reaching `from`, `{}`
    // reaching `fmt`), so only a known non-trait owner drops a test
    // (#18328 review, as in the RIPR-SPEC-0263 reading).
    let non_trait_owner = matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Free
            | crate::analysis::facts::FunctionContainer::Local
            | crate::analysis::facts::FunctionContainer::Inherent { .. }
    );
    if owner_has_other_callers
        || !non_trait_owner
        || related.iter().all(keeps)
        || crate::analysis::classify::mounts_path_module(index)
    {
        return related.to_vec();
    }
    // A dropped test that calls a helper reaching the owner, or invokes a
    // macro whose expansion is not read (`paste!` can build the owner's
    // name), may run it without spelling it: keep every test.
    if crate::analysis::classify::tests_may_reach_owner_unread(
        related
            .iter()
            .filter(|row| !keeps(row))
            .map(|(test, _)| *test),
        name,
        index,
    ) {
        return related.to_vec();
    }
    let kept = related
        .iter()
        .filter(|row| keeps(row))
        .copied()
        .collect::<Vec<_>>();
    // Every spelling of the owner outside its own header and plain `use`
    // paths must sit in a kept test: an alias, a `const`/`static` table or
    // struct field holding it, or a `macro_rules!` body naming it lets a
    // dropped test call it without spelling it (#18328 review).
    let kept_tests = kept.iter().map(|(test, _)| *test).collect::<Vec<_>>();
    if crate::analysis::classify::owner_named_outside_related_tests(
        index,
        name,
        &kept_tests,
        crate::analysis::classify::UnreadItems::Refuse,
    ) {
        return related.to_vec();
    }
    kept
}

/// Byte ranges where `name` occurs in `text` bounded by non-identifier
/// characters (Unicode-aware, so a non-ASCII name is matched whole). Comments
/// and strings are not masked: a spelling there counts, which only keeps
/// more tests (#18328).
fn identifier_spellings<'t>(
    text: &'t str,
    name: &'t str,
) -> impl Iterator<Item = (usize, usize)> + 't {
    let part =
        |ch: Option<char>| ch.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    text.match_indices(name).filter_map(move |(at, _)| {
        let end = at + name.len();
        (!part(text[..at].chars().next_back()) && !part(text[end..].chars().next()))
            .then_some((at, end))
    })
}

/// True when `name` occurs as a whole identifier in the code of `text`,
/// ignoring comments and string contents.
fn mentions_identifier(text: &str, name: &str) -> bool {
    if name.is_empty() || !text.contains(name) {
        return false;
    }
    mask_comments_and_strings(text)
        .split(|character: char| !crate::analysis::is_name_letter(character) && character != '_')
        .any(|token| token == name)
}

/// The brace-delimited bodies of every `macro_rules!` item in `source`.
fn macro_rules_bodies(source: &str) -> Vec<String> {
    if !source.contains("macro_rules!") {
        return Vec::new();
    }
    let masked = mask_comments_and_strings(source);
    let mut bodies = Vec::new();
    let mut from = 0;
    while let Some(found) = masked[from..].find("macro_rules!") {
        let start = from + found;
        let Some(open) = masked[start..]
            .find(['{', '(', '['])
            .map(|offset| start + offset)
        else {
            break;
        };
        let (opener, closer) = match masked.as_bytes().get(open) {
            Some(b'{') => (b'{', b'}'),
            Some(b'(') => (b'(', b')'),
            _ => (b'[', b']'),
        };
        let mut depth = 0usize;
        let mut end = masked.len();
        for (offset, byte) in masked.as_bytes()[open..].iter().enumerate() {
            if *byte == opener {
                depth += 1;
            } else if *byte == closer {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = open + offset + 1;
                    break;
                }
            }
        }
        bodies.push(masked[open..end].to_string());
        from = end;
    }
    bodies
}

/// `assertion` followed by the initializer of each local it reads (#12056).
///
/// `let r = tb.reduce(2500); assert_eq!(r, Reduction::Over(..))` pins what
/// `reduce` returned, but the assertion text holds no call. The reader
/// [`expected_operand_value`] already resolves a test's single immutable
/// `let` (or a workspace constant) to its value text, so the per-assertion
/// "pins another function" decision sees the call the local came from.
/// A local with several bindings, a `mut` one or one the scan cannot read adds
/// nothing, which leaves the assertion unattributed (credit stays as before).
pub(in crate::analysis) fn assertion_text_with_local_initializers(
    index: &RustIndex,
    test: &TestSummary,
    assertion: &str,
    owner: &FunctionSummary,
) -> String {
    // Only the compared operands are read: a trailing diagnostic argument is
    // formatted after the comparison and never observes the local.
    let operands = crate::analysis::extract::assertion_oracle_text(assertion);
    let masked = mask_comments_and_strings(operands.as_deref().unwrap_or(assertion));
    let mut seen = BTreeSet::new();
    let mut text = assertion.to_string();
    let bytes = masked.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !((bytes[start].is_ascii_alphabetic() || !bytes[start].is_ascii())
            || bytes[start] == b'_')
        {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len()
            && ((bytes[end].is_ascii_alphanumeric() || !bytes[end].is_ascii())
                || bytes[end] == b'_')
        {
            end += 1;
        }
        let word = &masked[start..end];
        let after = masked[end..].trim_start();
        let before = masked[..start].trim_end();
        // A call, a path segment, a macro, a field or a method name is not a
        // local read.
        let reads_local = !after.starts_with(['(', '!', ':'])
            && !before.ends_with('.')
            && !before.ends_with("::")
            && word.starts_with(|c: char| c.is_alphabetic() || c == '_');
        if reads_local
            && seen.insert(word.to_string())
            && let Some(value) = expected_operand_value(index, test, word, owner)
        {
            // A new line, so a trailing `// note` on the assertion cannot
            // comment the initializer out.
            text.push('\n');
            text.push_str(&value);
        }
        start = end;
    }
    text
}

/// #13037: whether `source` may give a primitive type name another meaning
/// in a top-level owner: a `type` item named like a primitive, a `use` that
/// names a primitive (an import or an `as` rebinding), a top-level glob
/// `use` that could bring either in, or a macro that could expand to one.
fn file_may_rebind_primitive_type(source: &str) -> bool {
    const PRIMITIVES: [&str; 13] = [
        "bool", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128",
        "isize",
    ];
    // A raw identifier is the same identifier: `type r#i32 = u8;` rebinds
    // `i32` (#14950 review).
    let masked = crate::analysis::extract::mask_comments_and_strings(source).replace("r#", "");
    // A macro can expand to such a `type` or `use` item without spelling it:
    // a `macro_rules!` definition, or a top-level item macro invocation.
    if masked.contains("macro_rules")
        || masked.lines().any(|line| {
            !line.starts_with(char::is_whitespace)
                && line
                    .split(|ch: char| {
                        !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':')
                    })
                    .next()
                    .is_some_and(|head| {
                        !head.is_empty()
                            && line
                                .get(head.len()..)
                                .is_some_and(|rest| rest.trim_start().starts_with('!'))
                    })
        })
    {
        return true;
    }
    let words: Vec<(usize, &str)> = masked
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .scan(0usize, |offset, word| {
            let start = *offset;
            *offset += word.len() + 1;
            Some((start, word))
        })
        .filter(|(_, word)| !word.is_empty())
        .collect();
    words.windows(2).any(|pair| {
        let (start, word) = pair[0];
        match word {
            // `type i32 = u8;`
            "type" => PRIMITIVES.contains(&pair[1].1),
            // Every `use` up to its `;`, across lines: one that names a
            // primitive, or any glob.
            "use" => {
                let Some(rest) = masked.get(start..) else {
                    return true;
                };
                let statement = rest.split(';').next().unwrap_or(rest);
                // A glob changes a top-level owner's scope only from the top
                // level (an indented `use super::*;` in a test module does
                // not), and the owner itself must be top level.
                let line_start = masked
                    .get(..start)
                    .and_then(|before| before.rfind('\n'))
                    .map_or(0, |index| index + 1);
                let top_level = masked
                    .get(line_start..)
                    .is_some_and(|line| !line.starts_with(char::is_whitespace));
                (statement.contains('*') && top_level)
                    || statement
                        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                        .any(|part| PRIMITIVES.contains(&part))
            }
            _ => false,
        }
    })
}

/// #13037: the initializer text and declared type of `name` when the file
/// declares it exactly once, as a top-level (unindented) `const` the owner reads by its
/// bare name, and imports no other binding of that name. A declaration nested
/// in a `mod`, `impl` or fn, or a `use` naming it, could be a different
/// binding from the one the owner sees, so it does not resolve.
fn top_level_constant(source: &str, name: &str) -> Option<(String, String)> {
    let value = crate::analysis::value_resolution::named_constant(source, name)
        .value()?
        .to_string();
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    // A glob import can bring a different binding of the name into the
    // owner's scope without naming it (#14950 review).
    if masked.lines().any(|line| {
        (line.starts_with("use ") || line.starts_with("pub use ")) && line.contains('*')
    }) {
        return None;
    }
    let mut top_level = 0usize;
    let mut declared_type = None;
    for line in masked.lines() {
        let words: Vec<&str> = line
            .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .filter(|word| !word.is_empty())
            .collect();
        if !words.contains(&name) {
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("use ")
            || trimmed.starts_with("pub use ")
            || words.first() == Some(&"use")
        {
            return None;
        }
        let declares = ["const", "static"].iter().any(|keyword| {
            words
                .windows(2)
                .any(|pair| pair[0] == *keyword && pair[1] == name)
        });
        if declares {
            // A `static` (possibly `mut`) can change before the owner reads
            // it, so only a `const` resolves.
            if line.starts_with(char::is_whitespace) || words.contains(&"static") {
                return None;
            }
            top_level += 1;
            let after_name = line.split_once(&format!("{name}:"))?.1;
            declared_type = Some(after_name.split_once('=')?.0.trim().to_string());
        }
    }
    (top_level == 1).then_some((value, declared_type?))
}

#[cfg(test)]
mod tests;
