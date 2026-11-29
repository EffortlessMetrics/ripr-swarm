use crate::analysis::classify::{
    ASSERTION_CONTEXT_UNESTABLISHED, ASSERTION_CONTEXT_UNESTABLISHED_DISCRIMINATE_SUMMARY,
    ArgumentReceiver, ArmSelector, AssertionRefusal, BindingReturnFlow, ConstFlow,
    EffectStateCarrier, HELPER_RESULT_NOT_FORWARDED, NO_ASSERTION_DISCRIMINATE_SUMMARY,
    NO_OBSERVING_ASSERTION_SUMMARY, OwnerInputs, OwnerPinSyntax, OwnerReturnPin, ProbeContext,
    PropagationWitnessV1, RecordFieldLine, ReturnOracleAdmission, TransitiveReachIndex,
    WrapperEntryPairing, activation_and_boundary_input, assertion_compares_hand_built_field,
    assertion_observes_collection_argument, assertion_observes_scope_end, assertion_out_parameter,
    assertion_pins_pushed_collection_count, body_contains_owner_call, bool_field_assertion,
    call_parameter_names, call_text_may_call_free_function, callee_is_unique,
    chain_entry_pin_admits, chain_forwards_to_observed_hops,
    chain_passes_effect_target_to_observed_hops, classify, confidence_score,
    constructor_starts_empty, contains_as_whole_word, current_path_witness_with,
    direct_collection_mutation_receiver, error_path_arm_probe, expected_operand_value,
    fallible_check_receipt, fallible_literal_witness, function_returns_value, getter_plainly_reads,
    getter_plainly_reads_key, has_same_test_boundary_oracle_pairing, helper_only_reach,
    helper_pins_owner_call, infection_evidence_for_owner, is_drop_destructor, local_flow_sinks,
    method_cannot_store, observes_returned_array_value, observes_returned_element_field,
    operand_only_pin, oracle_crediting_relations, outer_imported_names,
    owner_record_read_masked_anywhere, owner_returns_record, owner_touches_field_only_at,
    package_prefix, parameter_rebound, predicate_initialized_field,
    propagation_evidence_with_witness, pushed_collection_compared_whole,
    pushed_collection_compared_whole_with_getter, pushed_literal_path, reach_evidence,
    returned_array_construction_plain, returned_boundary_probe, reveal_outcome,
    same_test_pairing_missing_summary, setter_plainly_writes, signature_parameters,
    unconditional_owner_insert_field, unexercised_mask_bits, use_may_rebind_owner,
    wrapper_return_boundary_pinned,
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

/// Evidence line for a finding kept out of `reachable_unrevealed` because its
/// related tests are proximity guesses and a production caller chain leads to
/// a function tests call (#12900).
const PROXIMITY_REACH_OF_TESTED_CALLER_NOTE: &str = "Related tests share only a file or name token with this function, and a production caller that tests call leads to it; their missing assertion does not show the change goes unnoticed";

mod side_flip;
mod tuple_match;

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
    /// Locally bound independent counter observations whose workspace getter
    /// expansion proof is unavailable. These never grant affirmative identity.
    pub(in crate::analysis) observer_dispatch_refusals:
        Vec<crate::analysis::classify::RefCellObserverDispatchRefusal>,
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
        // Add a verified assertion only when all earlier rows fit and the
        // renderer has a free slot; the classifier checks those preconditions.
        // Keep every existing assertion and its own evidence intact.
        let matches_test = |row: &RelatedTest| {
            row.name == flow.test && row.file == flow.file && row.line == flow.line
        };
        let mark = |row: &mut RelatedTest| {
            row.oracle = Some(flow.assertion.clone());
            row.oracle_kind = OracleKind::ExactValue;
            row.oracle_strength = OracleStrength::Strong;
            row.miss = None;
            row.miss_support = None;
            row.role = RelatedTestRole::Contributing;
        };
        if let Some(row) = self
            .related_tests
            .iter_mut()
            .find(|row| matches_test(row) && row.oracle.as_deref() == Some(flow.assertion.as_str()))
        {
            mark(row);
        } else if let Some(mut row) = self
            .related_tests
            .iter()
            .find(|row| matches_test(row))
            .cloned()
        {
            mark(&mut row);
            self.related_tests.push(row);
            self.related_tests_matched_total += 1;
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
        let reach = reach_evidence(&context.related_tests, context.owner_fn, || {
            context
                .owner_fn
                .is_none_or(|owner| context.owner_may_be_reached_unseen(owner))
        });
        // A method of a foreign trait (`Display::fmt`, `Add::add`) runs
        // through formatting, operators and generic helpers that never spell
        // its name, so no related test is not a ruled-out path: reach is
        // undecided, as it already is when a proximity test is related.
        let reach = match context.owner_fn {
            Some(owner)
                if reach.state == StageState::No
                    && context.related_tests.is_empty()
                    && crate::analysis::classify::owner_runs_through_language_dispatch(
                        owner,
                        context.index,
                    ) =>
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
            _ => reach,
        };
        let reach = if context.const_readers.is_empty() {
            reach
        } else {
            const_reader_reach(context)
        };
        let mut flow_sinks = local_flow_sinks(context.probe, context.owner_fn);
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
        let propagation_witness = current_path_witness_with(context.probe, &flow_sinks, &|path| {
            context.owner_fn.is_some_and(|owner| {
                crate::analysis::classify::owner_builds_declared_error_variant(
                    path,
                    owner,
                    context.index,
                )
            })
        })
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
            context.owner_fn.and_then(|owner| {
                crate::analysis::classify::early_return_literal_witness(
                    context.probe,
                    owner,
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
                )
            })
        })
        .or_else(|| {
            returned_ledger.as_ref().and_then(|_| {
                crate::analysis::classify::returned_ledger_witness(context.probe, &flow_sinks)
            })
        })
        .map(|mut witness| {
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
        // is not established (RIPR-SPEC-0240): such a test keeps its credit
        // and the refusal's own named-limit reading stands.
        let activation_credited: Vec<&TestSummary> = context
            .owner_fn
            .map(|owner| {
                test_summaries
                    .iter()
                    .copied()
                    .filter(|test| {
                        use crate::analysis::test_grip_evidence::{
                            contradicted_assertion_reading_is_established,
                            test_fails_on_both_diff_versions,
                        };
                        !test_fails_on_both_diff_versions(
                            test,
                            owner,
                            context.probe,
                            pin_syntax,
                            context.workspace_complete,
                            context.index,
                        ) || !contradicted_assertion_reading_is_established(
                            test,
                            owner,
                            context.probe,
                            pin_syntax,
                            context.index,
                        )
                    })
                    .collect()
            })
            .unwrap_or_else(|| test_summaries.to_vec());
        let withheld_activation_tests = test_summaries.len() - activation_credited.len();
        let mut gathered = activation_and_boundary_input(
            context.probe,
            context.owner_fn,
            &activation_credited,
            &flow_sinks,
            context.helper_chain.as_ref(),
            context.index,
            context.workspace_complete,
            context.test_value_facts,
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
        if context.probe.family != ProbeFamily::Predicate
            && let Some(reason) =
                super::finding::bounded_error_guard_limitation(context, &flow_sinks, pin_syntax)
        {
            gathered.unresolved_boundary = Some(reason);
        }
        crate::analysis::classify::refine_slice_counter_boundary(
            context,
            pin_syntax,
            &mut gathered,
        );
        let mut activation = gathered.activation;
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
                imports_foreign || package_defines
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
        // The truth-table reading takes `assert_eq!(owner(..), want)` as a
        // comparison by the macro's name, and the invisible-change reading
        // (#8659) reads `assert!`/`debug_assert!` comparison tokens and
        // `assert_eq!`/`assert_ne!` operands the same way; a rebound name
        // compares nothing — or checks an exact value its written tokens
        // never show (#10920 review). Both readings only ever withhold
        // credit, so any Predicate/ReturnValue probe asks the per-file scan
        // once and every consumer refuses when it fires.
        let assertion_macros_rebound = matches!(
            context.probe.family,
            ProbeFamily::Predicate | ProbeFamily::ReturnValue
        ) && crate::analysis::classify::macro_names_rebound(
            context.index,
            // #15414: the invisible-change reading also reads the operands of
            // a nested literal `matches!`, so a rebound `matches` refuses too.
            &[
                "assert",
                "debug_assert",
                "assert_eq",
                "assert_ne",
                "matches",
            ],
        );
        let infect = infection_evidence_for_owner(
            context.probe,
            &test_summaries,
            &activation,
            gathered.unresolved_boundary.as_deref(),
            OwnerInputs {
                owner: context.owner_fn,
                literal_length_boundary: gathered.literal_length_boundary.as_ref(),
                slice_counter_boundary: gathered.slice_counter_boundary.as_ref(),
                unary_tail: context.unary_tail.as_ref(),
                literal_condition: context.literal_condition.as_ref(),
            },
            owner_has_other_callers,
            assertion_macros_rebound,
        );
        // #15034: the #8659 invisibility reading declines when another
        // function holds the owner, since that caller may feed other inputs.
        // A pure forwarding wrapper (`pub fn w(a) -> T { owner(a) }`, the
        // owner's only holder and itself held by nothing) feeds exactly its
        // own arguments, so a test's `w(args)` is `owner(args)` and the same
        // fold applies. Withholding only: any other shape keeps the reading.
        let infect = match (context.owner_fn, context.probe.before.as_deref()) {
            (Some(owner), Some(before))
                if owner_has_other_callers
                    && !assertion_macros_rebound
                    && matches!(context.probe.family, ProbeFamily::ReturnValue)
                    && matches!(infect.state, StageState::Yes) =>
            {
                forwarding_wrapper_invisibility(
                    context.index,
                    owner,
                    before,
                    &context.probe.expression,
                    &test_summaries,
                )
                .unwrap_or(infect)
            }
            _ => infect,
        };
        // #15272: a credited infection does not survive related tests that
        // assert the owner only where it and its base side return the same
        // value. Withholding only.
        let infect = match (context.owner_fn, context.owner_baseline.as_deref()) {
            (Some(owner), Some(baseline))
                if matches!(infect.state, StageState::Yes) && !assertion_macros_rebound =>
            {
                crate::analysis::classify::agreeing_inputs_infection(
                    owner,
                    baseline,
                    &test_summaries,
                    owner_has_other_callers,
                    context.index,
                )
                .unwrap_or(infect)
            }
            _ => infect,
        };
        // #15770: every related call must skip this exact edit. Confirm that
        // replacing the expression did not also move the guard.
        let infect = if infect.state == StageState::Yes
            && context.probe.family == ProbeFamily::ReturnValue
            && context.workspace_complete
            && !owner_has_other_callers
            && !assertion_macros_rebound
            && let Some(owner) = context.owner_fn
            && let Some(old) = context.owner_sole_change.as_deref()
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
            && !context.related_tests.is_empty()
            && context.related_tests.iter().all(|(test, reason)| {
                *reason == RelationReason::DirectOwnerCall
                    && crate::analysis::test_grip_evidence::tuple_branch_reached(
                        owner,
                        &context.probe.expression,
                        context.probe.location.line,
                        test,
                        context.index,
                        true,
                    ) == Some(false)
            }) {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "Every related test selects the other branch of the tuple-field guard",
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
        let infect = match (context.owner_fn, context.helper_chain.as_ref()) {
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
                assertion_macros_rebound,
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
        // edge on it completes, whichever witness proposed one.
        let propagation_witness = propagation_witness.filter(|_| !context.owner_may_be_swapped);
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
        let assertion_wrapper_chain = std::cell::OnceCell::new();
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
        let sibling_exclusion_admitted = |test: &TestSummary, assertion: &OracleFact| {
            pin_syntax.admits_assertion_context(test, assertion, context.index)
        };
        let owner_return_pin = context
            .owner_fn
            .and_then(|owner| OwnerReturnPin::establish(context.probe, owner, context.index))
            // #14387: a guard-return pin reads the old owner as the new one
            // with only the changed line swapped back, which holds only when
            // the diff changes no other line of the owner.
            .filter(|pin| pin.closed_guard_old_line_matches(context.owner_sole_change.as_deref()))
            .filter(|pin| context.workspace_complete || !pin.needs_complete_dispatch_context());
        let async_result_identity = context
            .workspace_complete
            .then(|| {
                context.owner_fn.and_then(|owner| {
                    OwnerReturnPin::establish_async_result_identity(
                        context.probe,
                        owner,
                        context.index,
                    )
                })
            })
            .flatten();
        // RIPR-SPEC-0229: which owner-call input selects a changed arm.
        // A same-named function elsewhere (a trait method on another enum
        // with the same variant names) makes a direct call ambiguous; a
        // partial index cannot show the name is unique.
        // #12110: an `error_path` probe on a whole match arm reads the same
        // selector through its arm view, so a pin of the variant the change
        // removed can be tied to an input that reaches this arm.
        let selector_probe = match context.probe.family {
            ProbeFamily::MatchArm => Some(context.probe.clone()),
            ProbeFamily::ErrorPath => context
                .owner_fn
                .and_then(|owner| error_path_arm_probe(context.probe, owner)),
            _ => None,
        };
        let arm_selector = context
            .owner_fn
            .filter(|owner| {
                selector_probe.is_some()
                    && context.workspace_complete
                    && callee_is_unique(&owner.name, context.index)
            })
            .and_then(|owner| ArmSelector::establish(selector_probe.as_ref()?, owner))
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
                        |test, assertion| {
                            pin_syntax
                                .helper_loan(test, assertion, context.index)
                                .filter(|loan| {
                                    helper_pins_owner_call(
                                        &loan.helper,
                                        &mask_comments_and_strings(&test.body),
                                        context.owner_fn.map_or("", |owner| owner.name.as_str()),
                                    )
                                })
                        },
                    )
                    // RIPR-SPEC-0229 decision 7: a constant-row table's cells (#5328).
                    .with_table_rows(context.related_tests.iter().map(|(test, _)| *test))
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
            EffectStateCarrier::establish_with_names(
                context.probe,
                owner,
                context.index,
                context.workspace_complete,
                &proximity_reach.effect_method_names,
            )
        });
        let effect_argument_receiver = context.owner_fn.and_then(|owner| {
            ArgumentReceiver::establish(
                context.probe,
                owner,
                context.index,
                context.workspace_complete,
            )
        });
        let package_defeats_by_file = FileDefeatMemo::default();
        // The run-level graph is lazy and shared with reach-limit disclosure
        // (#6778). Keep this owner walk local to the probe; unused proximity
        // gates still do not build the graph.
        let owner_reach = std::cell::OnceCell::new();
        let pushed_path = std::cell::OnceCell::<Option<String>>::new();
        let assigned_path = std::cell::OnceCell::<Option<String>>::new();
        let owner_locals = context
            .owner_fn
            .map(owner_local_binding_names)
            .unwrap_or_default();
        let owner_parameters = context
            .owner_fn
            .map(owner_parameter_names)
            .unwrap_or_default();
        // RIPR-SPEC-0228 keyed reads: only a map insert reads these names,
        // and only one at the owner's top level (not under a branch, loop or
        // closure), in an owner that touches that map nowhere else but to
        // read it. An earlier `return` can still skip it; the reveal side's
        // consumed-result and empty-start rules cover that. A
        // parameter the owner rebinds in its body (`let sku = "LAST"`) may
        // not be what a later use of its name holds, so it keys nothing.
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
        let cross_package_defeats = |test: &TestSummary, callee: &str| {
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
        let map_callback_pin_required = inline_tail_if_arm_pin_required
            || matches!(
                &propagation_witness,
                Some(PropagationWitnessDiagnostic::Valid(witness))
                    if witness.limitations.iter().any(|limit| limit == "result_map_callback_payload")
            );
        let direct_owner_pin_admits = |test: &TestSummary, assertion: &OracleFact| {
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
                )
            })
        };
        let guard_return_pin = |test: &TestSummary, assertion: &OracleFact| {
            let guard = context.deleted_guard_return.as_ref()?;
            let owner = context.owner_fn?;
            if !context.workspace_complete
                || !guard.supports_pin(context.index, pin_syntax)
                || !pin_syntax.admits(test, assertion, context.index)
                || import_defeats(test, &owner.name)
                || cross_package_defeats(test, &owner.name)
            {
                return None;
            }
            let (call, old_matches) = guard.compared_call(&owner.name, &assertion.text)?;
            if !OwnerReturnPin::field_call_binds_owner(owner, context.index, test, call, pin_syntax)
            {
                return None;
            }
            if !guard.values_agree() {
                if !guard.straight_comparisons(
                    &owner.name,
                    &test.body,
                    test.assertions.len(),
                    old_matches,
                ) {
                    return None;
                }
                for sibling in &test.assertions {
                    let (call, _) = guard.compared_call(&owner.name, &sibling.text)?;
                    if !pin_syntax.admits(test, sibling, context.index)
                        || !OwnerReturnPin::field_call_binds_owner(
                            owner,
                            context.index,
                            test,
                            call,
                            pin_syntax,
                        )
                    {
                        return None;
                    }
                }
            }
            Some(())
        };
        let owner_pin_admits = |test: &TestSummary, assertion: &OracleFact| {
            if guard_return_pin(test, assertion).is_some() {
                return true;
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
                || (context.workspace_complete
                    && context.owner_fn.is_some_and(|owner| {
                        observes_returned_array_value(
                            context.probe,
                            owner,
                            test,
                            assertion,
                            context.index,
                            pin_syntax,
                        )
                    }))
                || fmt_display_pin(test, assertion)
                || field_projection.as_ref().is_some_and(|receipt| {
                    receipt.valid_for(context.probe) && receipt.admits(test, assertion)
                })
                || fallible_checks.iter().any(|receipt| {
                    receipt.valid_for(context.probe) && receipt.admits(test, assertion)
                })
                || direct_owner_pin_admits(test, assertion)
                || context.owner_fn.is_some_and(|owner| {
                    crate::analysis::classify::selected_unit_error_return(
                        context.probe,
                        owner,
                        test,
                        assertion,
                        context.index,
                        pin_syntax,
                    )
                })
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
        let refcell_counter = context.owner_fn.and_then(|owner| {
            crate::analysis::classify::RefCellCounter::establish(
                context.probe,
                owner,
                context.index,
                context.workspace_complete,
                &expansion,
            )
        });
        let closed_getter_reads_field = |ty: &str, getter: &str, field: &str| {
            crate::analysis::classify::builder_override::getter_dispatch_body(
                context.index,
                ty,
                getter,
                &expansion,
            )
            .is_some()
                && getter_plainly_reads(context.index, ty, getter, field)
        };
        // Returned comparisons retain their boundary-input limits. An independently
        // authenticated whole-result oracle may still pin the return value;
        // predicate credit separately requires the same-call boundary observer.
        let returned_comparison = context.owner_fn.and_then(|owner| {
            returned_boundary_probe(
                context.probe,
                owner,
                context.index,
                owner_return_pin
                    .as_ref()
                    .is_some_and(OwnerReturnPin::can_project_returned_boundary),
            )
        });
        let wrapper_boundary_probe = if matches!(context.probe.family, ProbeFamily::Predicate) {
            Some(context.probe.clone())
        } else {
            returned_comparison.clone().or_else(|| {
                (matches!(context.probe.family, ProbeFamily::ReturnValue)
                    && helper_only_reach(&context.related_tests)
                    && owner_return_pin
                        .as_ref()
                        .is_some_and(OwnerReturnPin::is_unconditional_boolean_tail))
                .then(|| {
                    let mut predicate = context.probe.clone();
                    predicate.family = ProbeFamily::Predicate;
                    predicate
                })
            })
        };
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
                && context.owner_fn.is_some_and(|owner| {
                    context.index.files().get(&test.file).is_some_and(|facts| {
                        !use_may_rebind_owner(
                            &facts.source,
                            &owner.name,
                            &owner.file,
                            owner.start_line,
                            &test.file,
                        )
                    })
                })
        };
        // #14701: the record field a predicate probe sets, for the same-test
        // pairing's bool-field pin.
        let pairing_bool_field = record_field_line
            .as_deref()
            .filter(|_| matches!(context.probe.family, ProbeFamily::Predicate))
            .and_then(|line| predicate_initialized_field(line, &context.probe.expression));
        let projected_boolean = |test: &TestSummary, assertion: &OracleFact| {
            context.workspace_complete
                && matches!(context.probe.family, ProbeFamily::Predicate)
                && context.owner_fn.is_some_and(|owner| {
                    crate::analysis::classify::primitive_bool_projected_result_identity(
                        owner,
                        test,
                        assertion,
                        context.index,
                        pin_syntax,
                        owner_return_pin
                            .as_ref()
                            .is_some_and(OwnerReturnPin::is_unconditional_boolean_tail),
                        context.probe,
                    )
                })
        };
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
        let reached_tail_pin = |test: &TestSummary, assertion: &OracleFact| {
            matches!(context.probe.family, ProbeFamily::ReturnValue)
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
                    crate::analysis::test_grip_evidence::return_seam_tail_reached_by_call(
                        owner,
                        &context.probe.expression,
                        context.probe.location.line,
                        &assertion.text,
                        qualified_owner_path.as_deref(),
                        test,
                        &|name| {
                            // Only a top-level owner reads the file's
                            // top-level constants by bare name; a nested
                            // module resolves the name through its own
                            // imports (#14950 review).
                            owner_constants
                                .as_deref()
                                .filter(|source| {
                                    owner
                                        .start_line
                                        .checked_sub(1)
                                        .and_then(|index| source.lines().nth(index))
                                        .is_some_and(|line| !line.starts_with(char::is_whitespace))
                                })
                                .and_then(|source| top_level_constant(source, name))
                        },
                    )
                })
        };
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
                primitive_bool_projected_result_identity: &projected_boolean,
                owner_return_pin: &owner_pin_admits,
                fixture_receiver_pin: &fixture_receiver_pin_admits,
                owner_return_pin_required: map_callback_pin_required,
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
                proximity_may_reach_owner: &|test| {
                    context.owner_fn.is_none_or(|owner| {
                        owner_reach
                            .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                            .test_may_reach(test)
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
                closed_constant_call: &|test, assertion, path| {
                    context.owner_fn.is_some_and(|owner| {
                        owner_reach
                            .get_or_init(|| proximity_reach.owner_reach(&owner.name))
                            .assertion_calls_closed_constant(owner, test, assertion, path)
                    })
                },
                owner_parameters: &owner_parameters,
                expected_reaches_owner: &expected_reaches_owner,
                expected_operand_value: &|test, operand| {
                    context.owner_fn.and_then(|owner| {
                        expected_operand_value(context.index, test, operand, owner)
                    })
                },
                effect_state_carried: &|test, assertion| {
                    effect_carrier
                        .as_ref()
                        .is_none_or(|carrier| carrier.admits(test, assertion))
                },
                effect_observer_identity: &|test, assertion| {
                    context.owner_fn.zip(refcell_counter.as_ref()).is_some_and(
                        |(owner, counter)| {
                            counter.admits(
                                owner,
                                context.index,
                                test,
                                assertion,
                                (pin_syntax, &expansion),
                            )
                        },
                    ) || effect_carrier
                        .as_ref()
                        .is_some_and(|carrier| carrier.identifies(test, assertion))
                        || context
                            .owner_fn
                            .zip(effect_argument_receiver.as_ref())
                            .is_some_and(|(owner, receiver)| {
                                receiver.admits(owner, context.index, test, assertion, pin_syntax)
                            })
                },
                value_observer_identity: &|test, assertion| {
                    context.workspace_complete
                        && pin_syntax.admits(test, assertion, context.index)
                        && if crate::analysis::classify::assertion_observes_named_add_result(
                            context, test, assertion, pin_syntax,
                        ) {
                            true
                        } else if matches!(context.probe.family, ProbeFamily::MatchArm) {
                            context.owner_fn.is_some_and(|owner| {
                                // This local observer context does not upgrade
                                // the reported relation. The entry producer must
                                // still bind this test's actual whole-call operand
                                // and every forwarding edge before it can admit.
                                let observer = [(test, RelationReason::HelperOwnerCall)];
                                let entry_pins = |chain| {
                                    chain_entry_pin_admits(
                                        &owner.name,
                                        &context.probe.expression,
                                        chain,
                                        &observer,
                                        context.index,
                                        (test, assertion),
                                        &std::cell::OnceCell::new(),
                                    )
                                };
                                // Mixed direct tests can stop the global chain.
                                // The existing wrapper producer independently binds
                                // one same-file production edge; the entry pin still
                                // proves this assertion's operand and forwarded result.
                                context.helper_chain.as_ref().is_some_and(entry_pins)
                                    || entry_pins(assertion_wrapper_chain.get_or_init(|| {
                                        crate::analysis::classify::resolve_repo_boundary_chain(
                                            &owner.name,
                                            context.index,
                                        )
                                    }))
                            })
                        } else if matches!(context.probe.family, ProbeFamily::Predicate) {
                            context.owner_fn.zip(context.helper_chain.as_ref()).is_some_and(
                                |(owner, chain)| {
                                    pin_syntax.helper_loan(test, assertion, context.index).is_some_and(|loan| {
                                        crate::analysis::classify::asserting_entry_result_identity(
                                            &owner.name, chain, test, assertion, &loan, context.index, &expansion,
                                        )
                                    }) || crate::analysis::classify::free_mapped_entry_result_identity(
                                        owner, chain, &context.related_tests, context.index,
                                        (test, assertion), pin_syntax, &free_chain_identity,
                                    ) || crate::analysis::classify::method_entry_result_identity(
                                        &owner.name,
                                        chain,
                                        &context.related_tests,
                                        context.index,
                                        test,
                                        assertion,
                                        &free_chain_identity,
                                    )
                                },
                            ) || (owner_return_pin
                                .as_ref()
                                .is_some_and(OwnerReturnPin::is_unconditional_boolean_tail)
                                && context.owner_fn.is_some_and(|owner| {
                                    crate::analysis::classify::assertion_reads_bound_boundary_bool(
                                        context.probe,
                                        owner,
                                        test,
                                        assertion,
                                        &activation,
                                        context.index,
                                    )
                                }))
                                || async_result_identity.as_ref().is_some_and(|pin| {
                                    pin.admits(
                                        test,
                                        assertion,
                                        context.index,
                                        &|file, name| {
                                            context.index.files().get(file).is_none_or(|facts| {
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
                        } else {
                            crate::analysis::classify::builder_override::owner_field_read_identity(
                                context.probe,
                                context.index,
                                test,
                                assertion,
                                pin_syntax,
                                &expansion,
                            )
                        }
                },
                setter_writes_field: &|impl_type, setter, field| {
                    setter_plainly_writes(context.index, impl_type, setter, field)
                },
                collection_argument_observed: &|test, assertion| {
                    direct_collection_mutation_receiver(&context.probe.expression)
                        .zip(context.owner_fn)
                        .is_some_and(|(receiver, owner)| {
                            assertion_observes_collection_argument(
                                receiver,
                                owner,
                                context.index,
                                test,
                                assertion,
                                pin_syntax,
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
                successful_push_call: &|test, assertion| {
                    context.workspace_complete
                        && context.owner_fn.is_some_and(|owner| {
                            pushed_path
                                .get_or_init(|| {
                                    pushed_literal_path(owner, context.probe, context.index)
                                })
                                .as_deref()
                                .is_some_and(|path| {
                                    crate::analysis::classify::successful_push_call(
                                        owner,
                                        context.probe,
                                        path,
                                        context.index,
                                        test,
                                        assertion,
                                        &expansion,
                                    )
                                })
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
                                // Preserve the existing direct-field hand-built
                                // route. Inline literals and getters additionally
                                // need the shared closed getter-dispatch receipt.
                                (assertion_compares_hand_built_field(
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
                                )) || (crate::analysis::classify::assertion_has_independent_record_collection(
                                    test,
                                    assertion,
                                    context.index,
                                    pin_syntax,
                                ) && pushed_collection_compared_whole_with_getter(
                                    owner,
                                    path,
                                    test,
                                    assertion,
                                    context.index,
                                    &closed_getter_reads_field,
                                ))
                            })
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
                getter_reads_field: &closed_getter_reads_field,
                getter_reads_key: &|impl_type, getter, field| {
                    crate::analysis::classify::builder_override::keyed_getter_dispatch_body(
                        context.index,
                        impl_type,
                        getter,
                        &expansion,
                    )?;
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
                captured_log_exact_membership_confirms: &|test, assertion| {
                    crate::analysis::classify::assertion_confirms_captured_log_exact_membership(
                        &context.probe.expression,
                        test,
                        assertion,
                        || {
                            let owner_id = context.probe.owner.as_ref()?;
                            let free_fn_owner = context.index.functions().iter().any(|function| {
                                function.id == *owner_id
                                    && function.impl_context
                                        == crate::analysis::facts::FunctionImplContext::Free
                            });
                            if !free_fn_owner {
                                return None;
                            }
                            owner_id
                                .0
                                .rsplit("::")
                                .next()
                                .filter(|name| !name.is_empty())
                        },
                        context.index,
                    )
                },
            },
            arm_selector.as_ref(),
            context.diff_touched,
            &|test| {
                test.calls
                    .iter()
                    .any(|call| expected_reaches_owner(None, call.name.as_str()))
            },
        );
        let complete_proximity_oracles_only = reveal.complete_proximity_oracles_only;
        let (observe, discriminate, mut related_tests, matched_total) = (
            reveal.observe,
            reveal.discriminate,
            reveal.related,
            reveal.related_total,
        );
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
        if matches!(context.probe.family, ProbeFamily::ErrorPath)
            && reveal.removed_variant_pin_credited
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
                returned_comparison.as_ref().unwrap_or(context.probe),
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
        // #9329: the asserting entry's check helper never names the owner,
        // so only the name defeats gate it.
        let entry_loan = |test: &TestSummary, assertion: &OracleFact| {
            context.owner_fn.filter(|owner| {
                !import_defeats(test, &owner.name) && !cross_package_defeats(test, &owner.name)
            })?;
            pin_syntax.helper_loan(test, assertion, context.index)
        };
        let entry_pin = std::cell::OnceCell::new();
        let entry_admitted = |test: &TestSummary, assertion: &OracleFact| {
            entry_pin
                .get_or_init(|| {
                    context
                        .helper_chain
                        .as_ref()
                        .and_then(|chain| chain.hops.last())
                        .and_then(|hop| {
                            OwnerReturnPin::establish_forwarding_entry(
                                context.probe,
                                &hop.caller,
                                context.index,
                            )
                        })
                })
                .as_ref()
                .is_some_and(|pin| {
                    pin.admits(
                        test,
                        assertion,
                        context.index,
                        &|file, name| {
                            context.index.files().get(file).is_none_or(|facts| {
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
        };
        let returned_boundary_input = returned_comparison.as_ref().map(|probe| {
            activation_and_boundary_input(
                probe,
                context.owner_fn,
                &test_summaries,
                &flow_sinks,
                context.helper_chain.as_ref(),
                context.index,
                context.workspace_complete,
                context.test_value_facts,
            )
        });
        // Pairing uses this AST-backed comparison even when its old/new
        // operator family or operand order differs. Keep the same view's
        // unresolved input diagnosis: the narrower legacy activation view
        // cannot establish infection in that case. This withholds credit;
        // it never supplies an oracle or combines assertions across tests.
        let infect = returned_comparison
            .as_ref()
            .zip(returned_boundary_input.as_ref())
            .filter(|(_, input)| input.unresolved_boundary.is_some())
            .map_or(infect, |(probe, input)| {
                infection_evidence_for_owner(
                    probe,
                    &test_summaries,
                    &input.activation,
                    input.unresolved_boundary.as_deref(),
                    OwnerInputs {
                        owner: context.owner_fn,
                        literal_length_boundary: input.literal_length_boundary.as_ref(),
                        slice_counter_boundary: input.slice_counter_boundary.as_ref(),
                        unary_tail: None,
                        literal_condition: None,
                    },
                    owner_has_other_callers,
                    assertion_macros_rebound,
                )
            });
        let returned_boundary_activation = returned_boundary_input.map(|input| input.activation);
        let discriminate = if (matches!(context.probe.family, ProbeFamily::Predicate)
            || (returned_comparison.is_some() && !reveal.owner_pin_credited))
            && infect.state == StageState::Yes
            && discriminate.state == StageState::Yes
            && !guard_side_flip_paired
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
                            &assertion_admitted,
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
                            &assertion_admitted,
                            &owner_pin_admits,
                        )
                    })
                })
            && !has_same_test_boundary_oracle_pairing(
                returned_comparison.as_ref().unwrap_or(context.probe),
                context.owner_fn,
                &test_summaries,
                returned_boundary_activation.as_ref().unwrap_or(&activation),
                // #14726: a predicate that sets one record field pairs only
                // with an assertion every owner-record read of which is
                // that field or the whole record (#14562).
                // `assert_eq!(opts("--verbose").retries, 3)` feeds the
                // boundary input but reads another field, and
                // `assert_eq!((boundary.retries, opts("-v").verbose), ..)`
                // reads the field only from a call on another input.
                &|test, assertion| {
                    assertion_admitted(test, assertion)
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
                },
                // The same owner-pin decision and binding defeats reveal
                // applied, so pairing cannot credit a pin reveal refused.
                &|test, assertion| {
                    matches!(assertion.kind, OracleKind::RelationalCheck)
                        && context.owner_fn.is_some_and(|owner| {
                            !import_defeats(test, &owner.name)
                                && !cross_package_defeats(test, &owner.name)
                        })
                        && (owner_pin_admits(test, assertion)
                            // #14701: `assert!(owner(..).field)` on the field
                            // a predicate sets pins it as reveal reads it.
                            || pairing_bool_field.zip(context.owner_fn).is_some_and(
                                |(field, owner)| {
                                    bool_field_pin_admitted(test, assertion)
                                        && bool_field_assertion(
                                            test,
                                            &assertion.text,
                                            &owner.name,
                                            field,
                                        )
                                },
                            ))
                },
                // #6482: a check helper's borrowed assertion, under the
                // same name defeats as an inline one and the owner pin's
                // helper identity gates: the helper binds the owner's name
                // nowhere and the test never names it.
                &|test, assertion| {
                    context.owner_fn.filter(|owner| {
                        !import_defeats(test, &owner.name)
                            && !cross_package_defeats(test, &owner.name)
                    })?;
                    pin_syntax.helper_loan(test, assertion, context.index)
                },
                context
                    .helper_chain
                    .as_ref()
                    .map(|chain| WrapperEntryPairing {
                        chain,
                        test_activation: &one_test_activation,
                        entry_admitted: &entry_admitted,
                        entry_loan: &entry_loan,
                    }),
                context.index,
            )
            // Both fold outcomes belong to the actual arguments inside this
            // same assertion. A fold that agrees across versions cannot pair.
            && !context.owner_fn.is_some_and(|owner| {
                context.related_tests.iter().any(|(test, reason)| {
                    *reason == RelationReason::DirectOwnerCall
                        && activation_credited.iter().any(|credited| std::ptr::eq(*credited, *test))
                        && !test.attrs.iter().any(|attr| attr.contains("should_panic"))
                        && !test.body.contains("should_panic")
                        && !import_defeats(test, &owner.name)
                        && !cross_package_defeats(test, &owner.name)
                        && test.assertions.iter().any(|assertion| {
                            crate::analysis::classify::mapped_boolean_assertion(assertion)
                                && assertion_admitted(test, assertion)
                                && projected_boolean(test, assertion)
                        })
                })
            }) {
            StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                same_test_pairing_missing_summary(),
            )
        } else {
            discriminate
        };
        let propagate = if matches!(propagate.state, StageState::Yes | StageState::Weak)
            && let Some(reason) = context.owner_fn.and_then(|owner| {
                crate::analysis::classify::unpaired_return_gate(
                    context.probe,
                    owner,
                    &test_summaries,
                    context.index,
                    |test, assertion| {
                        assertion_admitted(test, assertion)
                            && (crate::analysis::classify::assertion_is_discriminating(assertion)
                                || owner_pin_admits(test, assertion))
                            && !import_defeats(test, &owner.name)
                            && !cross_package_defeats(test, &owner.name)
                    },
                )
            }) {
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
            && let Some(agreement) = context
                .deleted_guard_return
                .as_ref()
                .filter(|guard| guard.established_agreement())
        {
            StageEvidence::new(StageState::Weak, Confidence::Medium, agreement.summary())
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
            || context
                .probe
                .location
                .file
                .file_name()
                .is_some_and(|name| name == "build.rs")
            || context
                .probe
                .location
                .file
                .components()
                .any(|part| part.as_os_str() == "bin");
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
        let infect = unreached(infect, "activate");
        let observe = unreached(observe, "observe");
        let discriminate = unreached(discriminate, "discriminate");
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

        // A verified arithmetic observer is not an injective field transfer.
        // Keep an independent established discriminator; otherwise name the
        // unresolved distinction instead of prescribing its existing assertion.
        let propagate = if discriminate.state != StageState::Yes
            && matches!(propagate.state, StageState::Yes | StageState::Weak)
        {
            let limit = propagation_witness.as_ref().and_then(|diagnostic| {
                let PropagationWitnessDiagnostic::Valid(witness) = diagnostic else {
                    return None;
                };
                crate::analysis::classify::transformed_field_arithmetic_limitation(
                    context, pin_syntax, witness,
                )
            });
            limit.map_or(propagate, |summary| {
                StageEvidence::new(StageState::Unknown, Confidence::Low, summary)
            })
        } else {
            propagate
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
        let (observe, discriminate) = if forwarded.only_limits
            && observe.state == StageState::No
            && observe.summary == NO_OBSERVING_ASSERTION_SUMMARY
            && discriminate.state == StageState::No
            && discriminate.summary == NO_ASSERTION_DISCRIMINATE_SUMMARY
        {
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
        } else {
            (observe, discriminate)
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

        let observer_admission = (pin_syntax, &expansion);
        let observer_dispatch_refusals = if discriminate.state != StageState::Yes
            && [&reach, &infect, &propagate]
                .iter()
                .all(|stage| stage.state == StageState::Yes)
        {
            context
                .related_tests
                .iter()
                .filter(|(_, reason)| *reason == RelationReason::DirectOwnerCall)
                .flat_map(|(test, _)| {
                    test.assertions.iter().filter_map(move |assertion| {
                        crate::analysis::classify::RefCellCounter::observer_dispatch_refusal(
                            context,
                            test,
                            assertion,
                            observer_admission,
                        )
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        // A file or module link can hide a real call through an entry point.
        // Report only that reach was not established for this assertion-free row.
        for test in &mut related_tests {
            if test.miss == Some(RelatedTestMiss::NoAssertion)
                && matches!(
                    test.relation_reason,
                    Some(RelationReason::SameTestFile | RelationReason::SameModule)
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
            observer_dispatch_refusals,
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
                    format!(
                        "{} holds with {} = {} and fails with {}",
                        call, detail.constant, detail.old_value, detail.new_value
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
                "`{}` calls `{}`, which returns the changed binding `{}`: {}",
                detail.test, detail.owner, detail.binding, call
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
fn owner_parameter_names(owner: &FunctionSummary) -> Vec<String> {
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
    let mut callers = std::collections::BTreeSet::new();
    let mut visited = std::collections::HashSet::from([&owner.id]);
    let mut frontier = vec![owner];
    for _ in 0..MAX_CALLER_DEPTH {
        let mut next = Vec::new();
        for function in index.functions().iter() {
            if visited.contains(&function.id) {
                continue;
            }
            let reaches = function.calls.iter().any(|call| {
                frontier.iter().any(|callee| {
                    call_names_function(call, callee, function)
                        || (call.name == callee.name
                            && typed_method_caller_may_reach(callee, function, index))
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

/// Existing receiver typing can establish a local method edge inside an
/// expected-side helper. The caller graph is a refusal authority only: an
/// unresolved edge never grants result identity. Parse each actual call,
/// rather than asking a deduplicated call-line fact to identify its receiver.
fn typed_method_caller_may_reach(
    callee: &FunctionSummary,
    caller: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    if !matches!(
        callee.item.container,
        crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(&caller.body)
    else {
        return false;
    };
    let synthetic = TestSummary {
        name: caller.name.clone(),
        file: caller.file.clone(),
        start_line: caller.start_line,
        end_line: caller.end_line,
        body: caller.body.clone(),
        calls: caller.calls.clone(),
        assertions: Vec::new(),
        literals: caller.literals.clone(),
        attrs: caller.attrs.clone(),
        nested_fn_names: caller.nested_fn_names.clone(),
        let_bindings: caller.let_bindings.clone(),
        generated: None,
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::MethodCallExpr::cast)
        .any(|call| {
            call.name_ref()
                .is_some_and(|name| name.text() == callee.name)
                && crate::analysis::classify::receivers_are_entry_type(
                    index,
                    &synthetic,
                    callee,
                    &call.syntax().text().to_string(),
                )
        })
}

/// Run-scoped memo for #5830 transitive caller walks (#7024), mirroring
/// `TestValueFacts`. Entries are keyed by the owner's slot in the index the
/// memo was first queried with; an owner that is not an element of that
/// index, or a query against another index, is computed fresh and never
/// cached, so a key can only ever name the same caller set.
/// Caller sets by owner slot — the memo payload for `OwnerCallerNames`.
type OwnerCallerSets = BTreeMap<usize, BTreeSet<(Option<String>, String)>>;

#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct OwnerCallerNames {
    index_identity: SyncMemo<Option<(usize, usize, u64)>>,
    by_owner_slot: SyncMemo<OwnerCallerSets>,
    /// Walks the memo ran, so a test can tell a hit from a recompute.
    #[cfg(test)]
    walks: SyncMemo<usize>,
}

impl OwnerCallerNames {
    /// Whether a caller named `name` (optionally of type `ty`) reaches
    /// `owner`: a cache hit scans the cached set under its borrow and never
    /// clones. Misses walk once, then cache by move.
    pub(in crate::analysis) fn caller_reaches(
        &self,
        index: &RustIndex,
        owner: &FunctionSummary,
        ty: Option<&str>,
        name: &str,
    ) -> bool {
        let matches = |caller: &(Option<String>, String)| {
            caller.1 == name && ty.is_none_or(|ty| caller.0.as_deref() == Some(ty))
        };
        let Some(slot) = self.slot_key(index, owner) else {
            return transitive_caller_names(owner, index).iter().any(matches);
        };
        if let Some(cached) = self.by_owner_slot.borrow().get(&slot) {
            return cached.iter().any(matches);
        }
        let callers = self.walk(owner, index);
        let found = callers.iter().any(matches);
        self.by_owner_slot.borrow_mut().insert(slot, callers);
        found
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
        if let Some(cached) = self.by_owner_slot.borrow().get(&slot) {
            return cached.clone();
        }
        let callers = self.walk(owner, index);
        self.by_owner_slot
            .borrow_mut()
            .insert(slot, callers.clone());
        callers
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
        transitive_caller_names(owner, index)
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
                last.starts_with(|c: char| c.is_ascii_lowercase())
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
        let word_start = !before.ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let called = after.starts_with('(') || after.starts_with("::<");
        (word_start && called).then(|| before.trim_end())
    })
}

fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word)
        .is_some_and(|rest| !rest.ends_with(|c: char| c.is_alphanumeric() || c == '_'))
}

fn receiver_is_self(receiver: &str) -> bool {
    receiver
        .trim_end()
        .strip_suffix("self")
        .is_some_and(|rest| !rest.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.'))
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
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == ':'))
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

/// #15034: the weak infection reading for an owner reached only through one
/// pure forwarding wrapper, when every related test pins the wrapper at
/// literal inputs where the owner's change and its baseline fold to the same
/// value. `None` keeps the caller's reading.
fn forwarding_wrapper_invisibility(
    index: &RustIndex,
    owner: &FunctionSummary,
    before: &str,
    after: &str,
    test_summaries: &[&TestSummary],
) -> Option<StageEvidence> {
    let (wrapper, arguments) = sole_forwarding_wrapper(index, owner, test_summaries)?;
    // Every related test must call the wrapper, and none may name the owner:
    // the fold reads only the wrapper's calls, so an owner call or a test
    // reaching through some other path would go unread.
    if test_summaries.iter().any(|test| {
        mentions_identifier(&test.body, &owner.name)
            || !mentions_identifier(&test.body, &wrapper.name)
    }) {
        return None;
    }
    // The stand-in is the owner seen from the wrapper's signature: when the
    // wrapper passes its parameters straight through it is the owner renamed;
    // when it passes closed integer expressions (`round(cents * 10)`), each
    // owner parameter in the body, the change and its baseline is replaced by
    // its argument, so the fold evaluates the composition at the wrapper's
    // literal inputs.
    let computed = inlined_owner(owner, wrapper, &arguments).is_some();
    let hands = if computed {
        "which computes the owner's arguments from its own"
    } else {
        "which passes its arguments straight to the owner"
    };
    let (stand_in, before, after) = match inlined_owner(owner, wrapper, &arguments) {
        None => (
            FunctionSummary {
                name: wrapper.name.clone(),
                ..owner.clone()
            },
            before.to_string(),
            after.to_string(),
        ),
        Some(substitute) => {
            let header = &wrapper.body[..mask_comments_and_strings(&wrapper.body).find('{')?];
            let masked_owner = mask_comments_and_strings(&owner.body);
            let open = masked_owner.find('{')?;
            let close = masked_owner.rfind('}')?;
            let inner = owner.body.get(open + 1..close)?;
            (
                FunctionSummary {
                    name: wrapper.name.clone(),
                    body: format!("{header}{{{}}}", substitute(inner)?).into(),
                    ..owner.clone()
                },
                substitute(before)?,
                substitute(after)?,
            )
        }
    };
    match crate::analysis::test_grip_evidence::change_is_invisible_to_every_assertion(
        &stand_in,
        &before,
        &after,
        test_summaries,
    )? {
        crate::analysis::test_grip_evidence::InvisibilityReason::SameValueAtEveryAssertedInput => {
            Some(StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                format!(
                    "Every related test calls `{}`, {hands}, with literal inputs at which the changed expression and its baseline evaluate to the same value, so no test input reaches a difference",
                    wrapper.name
                ),
            ))
        }
        crate::analysis::test_grip_evidence::InvisibilityReason::RelationalTruthUnchanged => {
            Some(StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                format!(
                    "Every related test's assertions on `{}`, {hands}, hold with the same truth value on the baseline and the change, so no assertion tells the versions apart",
                    wrapper.name
                ),
            ))
        }
    }
}

/// The one production function other than the related tests that holds
/// `owner`, when it is a free function whose whole body is `owner(p1, .., pn)`
/// over its own plain parameters in declaration order, with the owner taking
/// the same number of parameters, and nothing else (no function, test-file
/// helper or macro body) holds the wrapper itself.
fn sole_forwarding_wrapper<'a>(
    index: &'a RustIndex,
    owner: &FunctionSummary,
    test_summaries: &[&TestSummary],
) -> Option<(&'a FunctionSummary, Vec<String>)> {
    use crate::analysis::facts::{FunctionContainer, FunctionSourceRole};
    let is_related_test = |function: &FunctionSummary| {
        test_summaries
            .iter()
            .any(|test| test.file == function.file && test.name == function.name)
    };
    let holders = |name: &str, except: &FunctionSummary| {
        index
            .functions()
            .iter()
            .filter(|function| {
                function.id != except.id
                    && !is_related_test(function)
                    && (function.calls.iter().any(|call| call.name == name)
                        || mentions_identifier(function.body.as_str(), name))
            })
            .collect::<Vec<_>>()
    };
    let owner_holders = holders(&owner.name, owner);
    let [wrapper] = owner_holders.as_slice() else {
        return None;
    };
    let wrapper = *wrapper;
    if owner.item.container != FunctionContainer::Free
        || owner.source_role != FunctionSourceRole::Production
        || wrapper.item.container != FunctionContainer::Free
        || wrapper.source_role != FunctionSourceRole::Production
        || wrapper.name == owner.name
        || index
            .functions()
            .iter()
            .filter(|function| function.name == wrapper.name || function.name == owner.name)
            .count()
            != 2
        || !holders(&wrapper.name, wrapper).is_empty()
        || index.files().values().any(|file| {
            macro_rules_bodies(&file.source).iter().any(|body| {
                mentions_identifier(body, &wrapper.name) || mentions_identifier(body, &owner.name)
            })
        })
        || !names_stay_in_their_readers(index, &[owner, wrapper], test_summaries, owner, wrapper)
    {
        return None;
    }
    let wrapper_parameters = plain_parameter_names(&wrapper.body)?;
    let owner_parameters = plain_parameter_names(&owner.body)?;
    let tail = whole_body_text(&wrapper.body)?;
    let arguments = tail
        .strip_prefix(owner.name.as_str())?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let arguments = split_top_level_commas(arguments)?;
    // Each argument is the wrapper's parameter itself or a closed integer
    // expression over the wrapper's parameters (`cents * 10 + 2`), and every
    // wrapper parameter reaches the owner.
    let closed_integer = |argument: &str| {
        argument.chars().all(|character| {
            character.is_ascii_alphanumeric()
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
    (arguments.len() == owner_parameters.len()
        && arguments.iter().all(|argument| closed_integer(argument))
        && wrapper_parameters.iter().all(|parameter| {
            arguments
                .iter()
                .any(|argument| identifier_tokens(argument).any(|token| token == parameter))
        }))
    .then_some((wrapper, arguments))
}

/// The identifier-or-number tokens of `text`.
fn identifier_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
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
            if character.is_ascii_alphanumeric() || character == '_' {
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

/// Whether every occurrence of the owner's or the wrapper's name in the index
/// sits in the text of the owner, the wrapper or a related test, or on a plain
/// unaliased `use` line outside them. Occurrences are counted, not lines, so a
/// `static TOTAL: fn(u32) -> u32 = cash_total;` on the wrapper's own closing
/// line still counts as outside it. Any other mention (a `static`, a `const`,
/// a trait impl or an aliased import) can feed the wrapper or owner an input
/// the fold never reads, so the wrapper reading declines.
fn names_stay_in_their_readers(
    index: &RustIndex,
    readers: &[&FunctionSummary],
    test_summaries: &[&TestSummary],
    owner: &FunctionSummary,
    wrapper: &FunctionSummary,
) -> bool {
    let occurrences = |text: &str| {
        mask_comments_and_strings(text)
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .filter(|token| *token == owner.name || *token == wrapper.name)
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
        if !source.contains(owner.name.as_str()) && !source.contains(wrapper.name.as_str()) {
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
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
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
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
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

/// True when `name` occurs as a whole identifier in the code of `text`,
/// ignoring comments and string contents.
fn mentions_identifier(text: &str, name: &str) -> bool {
    if name.is_empty() || !text.contains(name) {
        return false;
    }
    mask_comments_and_strings(text)
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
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
        if !(bytes[start].is_ascii_alphabetic() || bytes[start] == b'_') {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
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
            && word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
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
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == ':'))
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
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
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
                        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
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
            .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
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
mod tests {
    use super::evidence_summaries;
    use super::owner_local_binding_names;
    use super::trailing_path_segments;
    use super::{ClassifiedProbeEvidence, ProbeContext, PropagationWitnessDiagnostic};
    use crate::analysis::classifier::finding::build_finding;
    use crate::analysis::facts::FunctionSourceRole;
    use crate::analysis::facts::LetBindingFact;
    use crate::analysis::facts::{FunctionFact, FunctionSummary, ReturnFact, RustIndex};
    use crate::analysis::rust_index::{OracleFact, TestSummary, extract_identifier_tokens};
    use crate::domain::{
        Confidence, DeltaKind, OracleKind, OracleStrength, Probe, ProbeFamily, ProbeId,
        RelationReason, SourceLocation, StageEvidence, StageState, SymbolId,
    };
    use std::path::PathBuf;

    /// #15034: the wrapper reading needs every related test to call the
    /// wrapper and none to name the owner, and declines when a macro body
    /// names the wrapper.
    #[test]
    fn the_forwarding_wrapper_reading_reads_only_wrapper_only_tests() -> Result<(), String> {
        let read_with = |argument: &str, extra: &str, test_body: &str| -> Result<bool, String> {
            let source = format!(
                "fn round_to_nickel(cents: u32) -> u32 {{\n    (cents + 2) / 5 * 5\n}}\n\npub fn cash_total(cents: u32) -> u32 {{\n    round_to_nickel({argument})\n}}{extra}\n#[test]\nfn stays() {{\n{test_body}\n}}\n"
            );
            let path = PathBuf::from("src/lib.rs");
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
            let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: facts.functions.clone(),
                tests: facts.tests.clone(),
                files: [(path, facts)].into_iter().collect(),
                ..Default::default()
            });
            crate::analysis::facts::compose_fixture_source_roles(
                &mut index,
                std::path::Path::new(""),
            );
            let owner = index
                .functions()
                .iter()
                .find(|function| function.name == "round_to_nickel")
                .ok_or("missing owner")?;
            let test = index
                .tests()
                .iter()
                .find(|test| test.name == "stays")
                .ok_or("missing test")?;
            Ok(super::forwarding_wrapper_invisibility(
                &index,
                owner,
                "cents / 5 * 5",
                "(cents + 2) / 5 * 5",
                &[test],
            )
            .is_some_and(|evidence| evidence.state == StageState::Weak))
        };
        let read = |extra: &str, test_body: &str| read_with("cents", extra, test_body);
        assert!(read("", "    assert_eq!(cash_total(105), 105);")?);
        // A computed argument is inlined: `cents + 1` at 105 hands the owner
        // 106, where both versions give 105; at 103 it hands 104, where they
        // give 100 and 105.
        assert!(read_with(
            "cents + 1",
            "",
            "    assert_eq!(cash_total(105), 105);"
        )?);
        assert!(!read_with(
            "cents + 1",
            "",
            "    assert_eq!(cash_total(103), 105);"
        )?);
        assert!(read_with(
            "cents * 3",
            "",
            "    assert_eq!(cash_total(0), 0);"
        )?);
        // The changed values differ at 103, so the reading declines.
        assert!(!read("", "    assert_eq!(cash_total(103), 105);")?);
        // A test that also names the owner, or never calls the wrapper.
        assert!(!read(
            "",
            "    assert_eq!(cash_total(105), 105);\n    assert_eq!(round_to_nickel(105), 105);"
        )?);
        assert!(!read("", "    assert_eq!(105, 105);")?);
        // A function pointer outside any function body feeds the wrapper an
        // input the fold never reads (Devin review on #15070).
        assert!(!read(
            "\nstatic TOTAL: fn(u32) -> u32 = cash_total;\n",
            "    assert_eq!(cash_total(105), TOTAL(103));"
        )?);
        // The same pointer on the wrapper's closing line is still outside the
        // wrapper (exact-head review on #15070).
        assert!(!read(
            " static TOTAL: fn(u32) -> u32 = cash_total;",
            "    assert_eq!(cash_total(105), TOTAL(103));"
        )?);
        // Nor does a pointer after a `use` on one line.
        assert!(!read(
            "\nuse std::fmt::Debug; static TOTAL: fn(u32) -> u32 = cash_total;",
            "    assert_eq!(cash_total(105), TOTAL(103));"
        )?);
        // A macro body that names the wrapper may feed it other inputs.
        assert!(!read(
            "\nmacro_rules! total {\n    ($c:expr) => { cash_total($c + 1) };\n}\n",
            "    assert_eq!(cash_total(105), 105);"
        )?);
        Ok(())
    }

    /// #15034: only a sole, uniquely named, unheld free wrapper whose body
    /// forwards its own parameters in order is read as the owner.
    #[test]
    fn only_a_sole_pure_forwarding_wrapper_stands_in_for_the_owner() {
        let function = |name: &str, file: &str, body: &str| FunctionFact {
            id: SymbolId(format!("{file}::{name}")),
            name: name.to_string(),
            file: PathBuf::from(file),
            start_line: 1,
            end_line: body.lines().count(),
            body: body.into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: crate::analysis::facts::FunctionItemFact {
                container: crate::analysis::facts::FunctionContainer::Free,
                has_self_param: false,
                has_body: true,
            },
            impl_context: Default::default(),
        };
        let owner = function(
            "round",
            "src/lib.rs",
            "fn round(cents: u32) -> u32 {\n    (cents + 2) / 5 * 5\n}",
        );
        let wrapper = |body: &str| function("total", "src/lib.rs", body);
        let pure = "pub fn total(cents: u32) -> u32 {\n    round(cents)\n}";
        let read = |functions: Vec<FunctionFact>| {
            let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions,
                ..Default::default()
            });
            super::sole_forwarding_wrapper(&index, &owner, &[]).map(|(found, _)| found.name.clone())
        };
        assert_eq!(
            read(vec![owner.clone(), wrapper(pure)]),
            Some("total".to_string())
        );
        // A closed integer expression over the wrapper's parameters is a
        // computed argument the reading inlines.
        assert_eq!(
            read(vec![
                owner.clone(),
                wrapper("pub fn total(cents: u32) -> u32 {\n    round(cents * 10 + 1)\n}")
            ]),
            Some("total".to_string())
        );
        for body in [
            "pub fn total(cents: u32) -> u32 {\n    round(cents.min(3))\n}",
            "pub fn total(cents: u32) -> u32 {\n    round(LIMIT)\n}",
            "pub fn total(cents: u32) -> u32 {\n    round(cents as u32)\n}",
            "pub fn total(cents: u32) -> u32 {\n    round(cents + LIMIT)\n}",
            "pub fn total(a: u32, b: u32) -> u32 {\n    round(b)\n}",
            "pub fn total(cents: u32) -> u32 {\n    return round(cents);\n}",
            "pub fn total<T: Into<u32>>(cents: T) -> u32 {\n    round(cents.into())\n}",
        ] {
            assert_eq!(read(vec![owner.clone(), wrapper(body)]), None, "{body}");
        }
        // The substitution parenthesizes each argument and refuses a range,
        // whose bound follows a `.` and would be left unsubstituted.
        let computed = function(
            "total",
            "src/lib.rs",
            "pub fn total(cents: u32) -> u32 {\n    round(cents * 2)\n}",
        );
        let arguments = vec!["cents * 2".to_string()];
        let substitute = super::inlined_owner(&owner, &computed, &arguments);
        assert_eq!(
            substitute
                .as_ref()
                .and_then(|substitute| substitute("(cents + 2) / 5 * 5")),
            Some("((cents * 2) + 2) / 5 * 5".to_string())
        );
        assert_eq!(
            substitute
                .as_ref()
                .and_then(|substitute| substitute("(0..cents).sum()")),
            None
        );
        // A second holder of the owner, a holder of the wrapper, or a second
        // function named like the wrapper declines.
        let second_owner_holder = function(
            "other",
            "src/lib.rs",
            "pub fn other(c: u32) -> u32 {\n    round(c * 2)\n}",
        );
        let wrapper_holder = function(
            "helper",
            "tests/it.rs",
            "fn helper() -> u32 {\n    total(103)\n}",
        );
        let twin = function(
            "total",
            "src/other.rs",
            "pub fn total(cents: u32) -> u32 {\n    cents\n}",
        );
        for extra in [second_owner_holder, wrapper_holder, twin] {
            assert_eq!(
                read(vec![owner.clone(), wrapper(pure), extra.clone()]),
                None,
                "{}",
                extra.name
            );
        }
    }

    /// #15034: the forwarding-wrapper reader takes only plain identifier
    /// parameters and a body that is one expression.
    #[test]
    fn a_pure_forwarding_wrapper_is_read_by_its_parameters_and_body() {
        assert_eq!(
            super::plain_parameter_names("pub fn cash_total(cents: u32, mode: Mode) -> u32 {"),
            Some(vec!["cents".to_string(), "mode".to_string()])
        );
        for refused in [
            "pub fn f(&self, a: u32) -> u32 {",
            "pub fn f<T>(a: T) -> u32 {",
            "pub fn f((a, b): (u32, u32)) -> u32 {",
            "pub fn f(_: u32) -> u32 {",
            "pub fn f(mut a: u32) -> u32 {",
            "pub fn f(a: [u8; 2]) -> u32 {",
        ] {
            assert_eq!(super::plain_parameter_names(refused), None, "{refused}");
        }
        assert_eq!(
            super::whole_body_text(
                "pub fn cash_total(cents: u32) -> u32 {\n    round_to_nickel(cents)\n}"
            ),
            Some("round_to_nickel(cents)".to_string())
        );
        for refused in [
            "pub fn w(c: u32) -> u32 {\n    let d = c;\n    owner(d)\n}",
            "pub fn w(c: u32) -> u32 {\n    { owner(c) }\n}",
            "pub fn w(c: u32) -> u32 {\n    owner(c) // note\n}",
            "pub fn w(c: u32) -> u32 {\n    owner(c);\n}",
            "pub fn w(c: u32) -> u32 {\n}",
        ] {
            assert_eq!(super::whole_body_text(refused), None, "{refused}");
        }
    }

    // --- #3731 review (G1): the cross-package same-name defeat ---

    /// The guarded-match harness text whose bare scrutinee binds the owner
    /// by name — the confirmation the cross-package gate decides on.
    fn guarded_oracle() -> OracleFact {
        let text = "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }";
        OracleFact {
            line: 3,
            text: text.to_string(),
            kind: OracleKind::GuardedResultMatch,
            strength: OracleStrength::Strong,
            observed_tokens: extract_identifier_tokens(text),
            ok_value_observed: Some(true),
        }
    }

    fn harness_in(file: &str) -> TestSummary {
        TestSummary {
            name: "guards_the_result".to_string(),
            file: PathBuf::from(file),
            start_line: 1,
            end_line: 9,
            body: "match expect_response(&input, \"ready\") { .. }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: vec![guarded_oracle()],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    fn same_named_function(file: &str) -> FunctionFact {
        FunctionFact {
            id: SymbolId(format!("{file}::expect_response")),
            name: "expect_response".to_string(),
            file: PathBuf::from(file),
            start_line: 1,
            end_line: 4,
            body: "fn expect_response() -> Result<u32, ParseError> { Ok(1) }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        }
    }

    /// The changed owner lives in package `alpha`; its guarded harness
    /// shares no changed-line token with the probe, so the reveal-side
    /// confirmation rides solely on the producer-owned bare binding.
    fn owner_harness_context(index: &RustIndex, test: TestSummary) -> ClassifiedProbeEvidence {
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:alpha:expect_response".to_string()),
            location: SourceLocation::new("crates/alpha/src/lib.rs", 10, 2),
            owner: Some(SymbolId(
                "crates/alpha/src/lib.rs::expect_response".to_string(),
            )),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("amount".to_string()),
            after: Some("amount + 1".to_string()),
            // No token of this expression appears in the guarded oracle
            // text, so only the owner binding can confirm.
            expression: "if trimmed != Some(expected_id.trim()).as_str() {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let owner = FunctionSummary {
            id: SymbolId("crates/alpha/src/lib.rs::expect_response".to_string()),
            name: "expect_response".to_string(),
            file: PathBuf::from("crates/alpha/src/lib.rs"),
            start_line: 1,
            end_line: 20,
            body: "fn expect_response() -> Result<u32, ParseError> { Ok(1) }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![ReturnFact {
                line: 14,
                text: "Ok(amount)".to_string(),
            }],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let context = ProbeContext::new(
            &probe,
            Some(&owner),
            vec![(&test, RelationReason::DirectOwnerCall)],
            false,
            index,
            true,
        );
        ClassifiedProbeEvidence::gather(
            &context,
            "if trimmed != Some(expected_id.trim()).as_str() {",
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        )
    }

    /// #8480 residual: the generic oracle path credits a whole-object
    /// equality assertion on the returned value without consulting the
    /// owner return pin, so a returned type whose Drop may exit during
    /// unwind must still demote `return_value` at the final owner.
    #[test]
    fn a_non_plain_drop_on_the_returned_type_keeps_return_value_weakly() -> Result<(), String> {
        use crate::domain::ExposureClass;

        let class_for = |drop_body: &str| -> Result<ExposureClass, String> {
            let source = format!(
                "#[derive(Debug, PartialEq)]\npub struct Cfg {{\n    pub n: u32,\n}}\n\nimpl Drop for Cfg {{\n    fn drop(&mut self) {{{drop_body}\n    }}\n}}\n\npub fn make(x: u32) -> Cfg {{\n    Cfg {{ n: x * 3 }}\n}}\n\n#[test]\nfn makes() {{\n    assert_eq!(make(4), Cfg {{ n: 12 }});\n}}\n"
            );
            let path = PathBuf::from("src/lib.rs");
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
            let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: facts.functions.clone(),
                tests: facts.tests.clone(),
                files: [(path, facts)].into_iter().collect(),
                ..Default::default()
            });
            crate::analysis::facts::compose_fixture_source_roles(
                &mut index,
                std::path::Path::new(""),
            );
            let owner = index
                .functions()
                .iter()
                .find(|function| function.name == "make")
                .ok_or("missing owner")?;
            let test = index
                .tests()
                .iter()
                .find(|test| test.name == "makes")
                .ok_or("missing test")?;
            let probe = Probe {
                before_condition: None,
                id: ProbeId("probe:returned-type-drop".to_string()),
                location: SourceLocation::new("src/lib.rs", 11, 5),
                owner: Some(owner.id.clone()),
                family: ProbeFamily::ReturnValue,
                delta: DeltaKind::Value,
                before: Some("x * 2".to_string()),
                after: Some("x * 3".to_string()),
                expression: "Cfg { n: x * 3 }".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            };
            let context = ProbeContext::new(
                &probe,
                Some(owner),
                vec![(test, RelationReason::DirectOwnerCall)],
                false,
                &index,
                true,
            );
            let evidence = ClassifiedProbeEvidence::gather(
                &context,
                &probe.expression,
                &crate::analysis::classify::TransitiveReachIndex::new(context.index),
            );
            Ok(evidence.classify(&probe))
        };
        assert_eq!(
            class_for("\n        std::process::exit(0);")?,
            ExposureClass::WeaklyExposed
        );
        assert_eq!(class_for("")?, ExposureClass::Exposed);
        Ok(())
    }

    /// #12900: a private helper whose only related test is a same-file guess
    /// reads `weakly_exposed`, with the evidence line, when a production
    /// caller that a test calls leads to it; with no such caller it stays
    /// `reachable_unrevealed` and carries no line.
    #[test]
    fn proximity_tests_beside_a_helper_behind_a_tested_caller_are_not_a_revealed_gap()
    -> Result<(), String> {
        use crate::domain::ExposureClass;

        let run = |test_body: &str| -> Result<(ExposureClass, bool), String> {
            let source = format!(
                "pub fn parse(x: u32) -> u32 {{\n    step(x)\n}}\n\nfn step(x: u32) -> u32 {{\n    x + 1\n}}\n\n#[test]\nfn nearby() {{\n    {test_body}\n}}\n"
            );
            let path = PathBuf::from("src/lib.rs");
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
            let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: facts.functions.clone(),
                tests: facts.tests.clone(),
                files: [(path, facts)].into_iter().collect(),
                ..Default::default()
            });
            crate::analysis::facts::compose_fixture_source_roles(
                &mut index,
                std::path::Path::new(""),
            );
            let owner = index
                .functions()
                .iter()
                .find(|function| function.name == "step")
                .ok_or("missing owner")?;
            let test = index
                .tests()
                .iter()
                .find(|test| test.name == "nearby")
                .ok_or("missing test")?;
            let probe = Probe {
                before_condition: None,
                id: ProbeId("probe:helper-behind-caller".to_string()),
                location: SourceLocation::new("src/lib.rs", 6, 5),
                owner: Some(owner.id.clone()),
                family: ProbeFamily::ReturnValue,
                delta: DeltaKind::Value,
                before: Some("x + 2".to_string()),
                after: Some("x + 1".to_string()),
                expression: "x + 1".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            };
            let context = ProbeContext::new(
                &probe,
                Some(owner),
                vec![(test, RelationReason::SameTestFile)],
                false,
                &index,
                true,
            );
            let evidence = ClassifiedProbeEvidence::gather(
                &context,
                &probe.expression,
                &crate::analysis::classify::TransitiveReachIndex::new(context.index),
            );
            let noted = evidence
                .evidence
                .iter()
                .any(|line| line == super::PROXIMITY_REACH_OF_TESTED_CALLER_NOTE);
            Ok((evidence.classify(&probe), noted))
        };
        assert_eq!(
            run("let _ = parse(2);")?,
            (ExposureClass::WeaklyExposed, true),
            "a test calls `parse`, which calls the helper"
        );
        assert_eq!(
            run("let _ = 2;")?,
            (ExposureClass::ReachableUnrevealed, false),
            "no test calls `parse`, so the gap stays revealed and unannotated"
        );
        Ok(())
    }

    /// #8084: a sibling element field built from a block may exit before the
    /// test reaches its assertion, so `return_value` on the array must not
    /// stay exposed through the generic oracle path.
    #[test]
    fn a_sibling_field_that_may_exit_keeps_return_value_weakly() -> Result<(), String> {
        use crate::domain::ExposureClass;

        struct Workspace(PathBuf);
        impl Drop for Workspace {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let class_for = |array_tail: &str, test_body: &str| -> Result<ExposureClass, String> {
            let source = format!(
                "pub struct Row {{\n    pub total: u32,\n}}\n\npub fn rows(a: u32, b: u32) -> [Row; 2] {{\n    {array_tail}\n}}\n\n#[test]\nfn pins_second_row() {{\n    {test_body}\n}}\n"
            );
            // The element authority requires a real dependency-closed Cargo
            // context, just as the production array controls supply.
            let root = Workspace(crate::analysis::facts::drop_in::temp_workspace(
                "returned-array-evidence",
                &[
                    (
                        "Cargo.toml",
                        "[package]\nname='array_evidence'\nversion='0.0.0'\nedition='2024'\n",
                    ),
                    ("src/lib.rs", &source),
                ],
            )?);
            let path = PathBuf::from("src/lib.rs");
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
            let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: facts.functions.clone(),
                tests: facts.tests.clone(),
                files: [(path, facts)].into_iter().collect(),
                ..Default::default()
            });
            index.member_crates = crate::analysis::facts::member_crates::MemberCrates::new(&root.0);
            crate::analysis::facts::compose_fixture_source_roles(&mut index, &root.0);
            let owner = index
                .functions()
                .iter()
                .find(|function| function.name == "rows")
                .ok_or("missing owner")?;
            let test = index
                .tests()
                .iter()
                .find(|test| test.name == "pins_second_row")
                .ok_or("missing test")?;
            let probe = Probe {
                before_condition: None,
                id: ProbeId("probe:returned-array-exit".to_string()),
                location: SourceLocation::new("src/lib.rs", 6, 5),
                owner: Some(owner.id.clone()),
                family: ProbeFamily::ReturnValue,
                delta: DeltaKind::Value,
                before: Some("[Row { total: 0 }, Row { total: a - b }]".to_string()),
                after: Some(array_tail.to_string()),
                expression: array_tail.to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            };
            let context = ProbeContext::new(
                &probe,
                Some(owner),
                vec![(test, RelationReason::DirectOwnerCall)],
                false,
                &index,
                true,
            );
            let evidence = ClassifiedProbeEvidence::gather(
                &context,
                array_tail,
                &crate::analysis::classify::TransitiveReachIndex::new(context.index),
            );
            Ok(evidence.classify(&probe))
        };
        assert_eq!(
            class_for(
                "[Row { total: { std::process::exit(0) } }, Row { total: a + b }]",
                "let rows = rows(30, 3);\n    assert_eq!(rows[1].total, 33);"
            )?,
            ExposureClass::WeaklyExposed
        );
        assert_eq!(
            class_for(
                "[Row { total: 0 }, Row { total: a + b }]",
                "let rows = rows(30, 3);\n    assert_eq!(rows[1].total, 33);"
            )?,
            ExposureClass::Exposed
        );
        for body in [
            "let rows = rows(30, 3);\n    assert_eq!(rows[0].total, 0);",
            "let mut rows = rows(30, 3);\n    rows[1].total = 33;\n    assert_eq!(rows[1].total, 33);",
            "let _ = rows(30, 3);\n    let rows = [Row { total: 0 }, Row { total: 33 }];\n    assert_eq!(rows[1].total, 33);",
        ] {
            assert_eq!(
                class_for("[Row { total: 0 }, Row { total: a + b }]", body)?,
                ExposureClass::WeaklyExposed
            );
        }
        Ok(())
    }

    /// #8480 exit-position narrowing: a non-plain Drop record built only
    /// as a local guard drops inside the owner, so a return_value finding
    /// for the plain record the owner returns stays exposed. The scalar
    /// form of this shape is covered by the
    /// `rust_returned_type_drop_local_guard` fixture.
    #[test]
    fn a_local_non_plain_drop_guard_keeps_return_value_exposed() -> Result<(), String> {
        use crate::domain::ExposureClass;

        let source = "#[derive(Debug, PartialEq)]\npub struct Cfg {\n    pub n: u32,\n}\n\nimpl Drop for Cfg {\n    fn drop(&mut self) {\n    }\n}\n\npub struct Guard {\n    pub n: u32,\n}\n\nimpl Drop for Guard {\n    fn drop(&mut self) {\n        self.n = self.n.wrapping_add(1);\n    }\n}\n\npub fn make(x: u32) -> Cfg { let _guard = Guard { n: 0 };\n    Cfg { n: x * 3 }\n}\n\n#[test]\nfn makes() {\n    assert_eq!(make(4), Cfg { n: 12 });\n}\n";
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "make")
            .ok_or("missing owner")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "makes")
            .ok_or("missing test")?;
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:local-drop-guard".to_string()),
            location: SourceLocation::new("src/lib.rs", 21, 5),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("x * 2".to_string()),
            after: Some("x * 3".to_string()),
            expression: "Cfg { n: x * 3 }".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(
            &probe,
            Some(owner),
            vec![(test, RelationReason::DirectOwnerCall)],
            false,
            &index,
            true,
        );
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        assert_eq!(evidence.classify(&probe), ExposureClass::Exposed);
        Ok(())
    }

    /// #10980: a test whose boundary assertions statically contradict the
    /// owner's fold (`assert!(is_adult(18)); assert!(!is_adult(18));`)
    /// fails at baseline, so the diff surface withholds its activation
    /// credit — the same whole-test rule the repo-seam activation
    /// authority enforces (#7007, #8610 review) — and reads infection
    /// unknown with that typed limitation instead of `exposed`. The clean
    /// single-assertion spelling keeps its #10792 credit on this surface.
    #[test]
    fn a_whole_test_contradiction_withholds_diff_mode_activation() -> Result<(), String> {
        use crate::domain::ExposureClass;

        let classify_with = |test_body: &str| -> Result<(ExposureClass, String), String> {
            let source = format!(
                "pub fn is_adult(age: u32) -> bool {{\n    age >= 18\n}}\n\n\
                 #[cfg(test)]\nmod tests {{\n    use super::*;\n\
                 #[test]\nfn adult_boundary() {{\n{test_body}\n}}\n}}\n"
            );
            let path = PathBuf::from("src/lib.rs");
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
            let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: facts.functions.clone(),
                tests: facts.tests.clone(),
                files: [(path, facts)].into_iter().collect(),
                ..Default::default()
            });
            crate::analysis::facts::compose_fixture_source_roles(
                &mut index,
                std::path::Path::new(""),
            );
            let owner = index
                .functions()
                .iter()
                .find(|function| function.name == "is_adult")
                .ok_or("missing owner")?;
            let test = index
                .tests()
                .iter()
                .find(|test| test.name == "adult_boundary")
                .ok_or("missing test")?;
            assert!(
                !test.assertions.is_empty(),
                "nonempty subject: the fixture must parse its assertions"
            );
            let probe = Probe {
                before_condition: None,
                id: ProbeId("probe:contradiction".to_string()),
                location: SourceLocation::new("src/lib.rs", 2, 5),
                owner: Some(owner.id.clone()),
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: Some("age > 18".to_string()),
                after: Some("age >= 18".to_string()),
                expression: "age >= 18".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            };
            let context = ProbeContext::new(
                &probe,
                Some(owner),
                vec![(test, RelationReason::DirectOwnerCall)],
                false,
                &index,
                true,
            );
            let evidence = ClassifiedProbeEvidence::gather(
                &context,
                &probe.expression,
                &crate::analysis::classify::TransitiveReachIndex::new(context.index),
            );
            Ok((evidence.classify(&probe), evidence.infect.summary.clone()))
        };

        let (contradicted_class, contradicted_summary) =
            classify_with("assert!(is_adult(18));\nassert!(!is_adult(18));")?;
        assert_eq!(
            contradicted_class,
            ExposureClass::InfectionUnknown,
            "the baseline-failing contradictory test must not credit diff-mode exposure: \
             {contradicted_summary}"
        );
        assert!(
            contradicted_summary.contains("statically contradicts"),
            "the typed limitation must name the contradiction: {contradicted_summary}"
        );

        // Clean sibling control: the natural boolean credit survives on the
        // diff surface; only the contradiction withholds.
        let (clean_class, clean_summary) = classify_with("assert!(is_adult(18));")?;
        assert_eq!(
            clean_class,
            ExposureClass::Exposed,
            "the clean assertion must keep its credit: {clean_summary}"
        );
        Ok(())
    }

    /// #12412: whole-test contradiction withholding survives composition with
    /// unrelated file-mates. The mates carry proximity credit only
    /// (`SameTestFile`), so they keep `activation_credited` non-empty; a
    /// credited-count gate would read that count as recovery and let the
    /// infection stage's generic arm grant its default yes through the
    /// unfiltered rows, promoting the return-value probe to `exposed` on the
    /// strength of the contradicted test's own oracle rows. Credited reach is
    /// the gate: no credited test runs the owner, so the withholding
    /// disclosure fires and the composed shape rejoins the lone shape's
    /// `infection_unknown`. The zero-argument control below pins the other
    /// side: a credited test that DOES reach the owner keeps its normal
    /// reading.
    #[test]
    fn file_mate_composition_cannot_restore_infection_credit_beside_a_withheld_test()
    -> Result<(), String> {
        use crate::domain::ExposureClass;

        let source = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n\n\
             pub fn clamp_to_range(value: i32, low: i32, high: i32) -> i32 {\n    if value < low {\n        low\n    } else if value > high {\n        high\n    } else {\n        value\n    }\n}\n\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n\
             #[test]\nfn adult_boundary() {\nassert!(is_adult(18));\nassert!(!is_adult(18));\n}\n\
             #[test]\nfn clamps_above_high() {\nassert_eq!(clamp_to_range(15, 0, 10), 10);\n}\n\
             #[test]\nfn small_order_pays_full_price() {\nassert_eq!(2 + 2, 4);\n}\n}\n";
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "is_adult")
            .ok_or("missing owner")?;
        let contradict = index
            .tests()
            .iter()
            .find(|test| test.name == "adult_boundary")
            .ok_or("missing contradictory test")?;
        let mate_one = index
            .tests()
            .iter()
            .find(|test| test.name == "clamps_above_high")
            .ok_or("missing first file-mate")?;
        let mate_two = index
            .tests()
            .iter()
            .find(|test| test.name == "small_order_pays_full_price")
            .ok_or("missing second file-mate")?;
        let tests = vec![
            (contradict, RelationReason::DirectOwnerCall),
            (mate_one, RelationReason::SameTestFile),
            (mate_two, RelationReason::SameTestFile),
        ];
        assert_eq!(tests.len(), 3, "nonempty subject: all fixture tests parse");
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:composed-contradiction".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 5),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Control,
            before: Some("age > 18".to_string()),
            after: Some("age >= 18".to_string()),
            expression: "age >= 18".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(&probe, Some(owner), tests, false, &index, true);
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        assert_eq!(
            evidence.classify(&probe),
            ExposureClass::InfectionUnknown,
            "file-mate proximity credit must not restore infection credit the \
             contradiction withheld: {}",
            evidence.infect.summary
        );
        assert!(
            evidence
                .infect
                .summary
                .contains("Activation credit withheld from"),
            "the composed shape must disclose the withholding: {}",
            evidence.infect.summary
        );
        Ok(())
    }

    /// #10980 review control: a credited test keeps its normal infection
    /// reading when a sibling test is withheld, even when the credited test
    /// passes no comparable values (a zero-argument owner whose literal
    /// tail the equality fold reads). The sibling's stale literal
    /// contradicts BOTH the candidate fold (7) and the reconstructed
    /// baseline fold (6), so it is genuinely withheld, and the credited
    /// test's own reach keeps infection `yes` (#12412 keyed the disclosure
    /// on credited reach, not credited count). The literal `7` occurs
    /// exactly once in the owner body, so the `after`→`before`
    /// reconstruction reaches the withheld path.
    #[test]
    fn a_credited_zero_argument_test_keeps_infection_beside_a_withheld_sibling()
    -> Result<(), String> {
        use crate::domain::ExposureClass;

        let source = "pub fn answer() -> i32 {\n    7\n}\n\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n\
             #[test]\nfn pins_new_value() {\nassert_eq!(answer(), 7);\n}\n\
             #[test]\nfn stale_old_value() {\nassert_eq!(answer(), 5);\n}\n}\n";
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "answer")
            .ok_or("missing owner")?;
        let tests = index
            .tests()
            .iter()
            .filter(|test| test.name == "pins_new_value" || test.name == "stale_old_value")
            .map(|test| (test, RelationReason::DirectOwnerCall))
            .collect::<Vec<_>>();
        assert_eq!(tests.len(), 2, "nonempty subject: both fixture tests parse");
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:zero-arg-mixed".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 5),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("6".to_string()),
            after: Some("7".to_string()),
            expression: "7".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(&probe, Some(owner), tests, false, &index, true);
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        assert_eq!(
            evidence.infect.state,
            StageState::Yes,
            "the credited zero-argument test keeps infection credit: {}",
            evidence.infect.summary
        );
        assert_ne!(
            evidence.classify(&probe),
            ExposureClass::InfectionUnknown,
            "the mixed zero-argument case must not read infection unknown"
        );
        Ok(())
    }

    /// The memo computes a defeat once per (file, callee) and keeps
    /// different files and callees apart, so a cached answer never leaks
    /// from one test file to another.
    #[test]
    fn file_defeat_memo_computes_once_per_file_and_callee() {
        use std::cell::Cell;
        use std::path::Path;

        let memo = super::FileDefeatMemo::default();
        let calls = Cell::new(0);
        let lookup = |file: &str, callee: &str, answer: bool| {
            super::memoized_file_defeat(&memo, Path::new(file), callee, || {
                calls.set(calls.get() + 1);
                answer
            })
        };

        assert!(lookup("tests/a.rs", "score", true));
        // Cached: the second compute would answer false but never runs.
        assert!(lookup("tests/a.rs", "score", false));
        assert!(!lookup("tests/b.rs", "score", false));
        assert!(!lookup("tests/a.rs", "total", false));
        assert_eq!(calls.get(), 3);
    }

    /// G1 falsifier: two packages each define `expect_response`; the test
    /// lives in package `beta` and calls bare `expect_response` while the
    /// probe's owner is package `alpha`'s — the bare binding is ambiguous
    /// across packages, so the observation stays unverified. Pre-fix this
    /// confirmed through the bare name.
    #[test]
    fn cross_package_same_name_function_defeats_owner_confirmation() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                same_named_function("crates/alpha/src/lib.rs"),
                same_named_function("crates/beta/src/lib.rs"),
            ],
            ..Default::default()
        });
        let evidence = owner_harness_context(&index, harness_in("crates/beta/tests/protocol.rs"));
        assert_eq!(
            evidence.discriminate.state,
            StageState::Weak,
            "a same-named function in the test's own package must defeat the \
             bare binding: {:#?}",
            evidence.discriminate
        );
        assert!(
            evidence
                .discriminate
                .summary
                .contains("observation_unverified"),
            "the ambiguous binding leaves observation unverified: {:#?}",
            evidence.discriminate
        );
    }

    /// G1 positive control: the same harness in the owner's OWN package
    /// stays confirmed, and an unscopable test path (single-crate
    /// relative form) keeps today's behavior.
    #[test]
    fn same_package_harness_and_unscopable_paths_stay_confirmed() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                same_named_function("crates/alpha/src/lib.rs"),
                same_named_function("crates/beta/src/lib.rs"),
            ],
            ..Default::default()
        });
        let own_package =
            owner_harness_context(&index, harness_in("crates/alpha/tests/protocol.rs"));
        assert_eq!(
            own_package.discriminate.state,
            StageState::Yes,
            "owner and test in the same package keep the confirmation: {:#?}",
            own_package.discriminate
        );
        let unscopable = owner_harness_context(&index, harness_in("tests/protocol.rs"));
        assert_eq!(
            unscopable.discriminate.state,
            StageState::Yes,
            "a test path without a package scope cannot establish the \
             cross-package ambiguity: {:#?}",
            unscopable.discriminate
        );
    }

    #[test]
    fn evidence_summaries_drop_empty_and_deduplicate_in_sorted_order() {
        let stages = [
            StageEvidence::new(StageState::Yes, Confidence::High, "z evidence"),
            StageEvidence::new(StageState::No, Confidence::Low, ""),
            StageEvidence::new(StageState::Weak, Confidence::Medium, "a evidence"),
            StageEvidence::new(StageState::Yes, Confidence::High, "z evidence"),
        ];

        assert_eq!(
            evidence_summaries(stages.iter()),
            vec!["a evidence".to_string(), "z evidence".to_string()]
        );
    }

    #[test]
    fn gather_retains_digest_valid_propagation_witness_for_internal_consumer() -> Result<(), String>
    {
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:fixture:1".to_string()),
            location: SourceLocation::new("src/lib.rs", 10, 2),
            owner: Some(SymbolId("owner:calculate".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("amount".to_string()),
            after: Some("amount + 1".to_string()),
            expression: "amount".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let owner = FunctionSummary {
            id: SymbolId("owner:calculate".to_string()),
            name: "calculate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 20,
            body: "fn calculate(amount: i32) -> Result<i32, Error> { Ok(amount) }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![ReturnFact {
                line: 14,
                text: "Ok(amount)".to_string(),
            }],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let index = RustIndex::default();
        let context = ProbeContext::new(&probe, Some(&owner), Vec::new(), false, &index, true);
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            "amount",
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        let Some(diagnostic) = evidence.propagation_witness() else {
            return Err("gather discarded the producer witness".to_string());
        };
        if diagnostic.is_invalid() || !diagnostic.witness().digest_matches() {
            return Err("gather retained a stale witness digest".to_string());
        }
        Ok(())
    }

    #[test]
    fn corrupt_digest_is_retained_as_rejected_diagnostic_outcome() -> Result<(), String> {
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:fixture:corrupt".to_string()),
            location: SourceLocation::new("src/lib.rs", 10, 2),
            owner: Some(SymbolId("owner:calculate".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("amount".to_string()),
            after: Some("amount + 1".to_string()),
            expression: "amount".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let owner = FunctionSummary {
            id: SymbolId("owner:calculate".to_string()),
            name: "calculate".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 20,
            body: "fn calculate(amount: i32) -> Result<i32, Error> { Ok(amount) }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![ReturnFact {
                line: 14,
                text: "Ok(amount)".to_string(),
            }],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let index = RustIndex::default();
        let context = ProbeContext::new(&probe, Some(&owner), Vec::new(), false, &index, true);
        let mut evidence = ClassifiedProbeEvidence::gather(
            &context,
            "amount",
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        let Some(PropagationWitnessDiagnostic::Valid(witness)) =
            evidence.propagation_witness.as_mut()
        else {
            return Err("expected a valid witness before corruption".to_string());
        };
        witness.semantic_digest = "sha256:corrupt".to_string();
        let finding = build_finding(
            &context,
            crate::domain::ExposureClass::PropagationUnknown,
            evidence,
        );
        if !finding
            .evidence
            .iter()
            .any(|line| line == "propagation witness digest invalid; diagnostic witness withheld")
        {
            return Err("corrupt witness diagnostic was not emitted".to_string());
        }
        Ok(())
    }

    #[test]
    fn owner_local_bindings_exclude_names_the_signature_binds() {
        let binding = |name: &str| LetBindingFact {
            line: 1,
            name: name.to_string(),
        };
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::from_rows".to_string()),
            name: "from_rows".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 6,
            body: "fn from_rows(cache: &mut Cache, rows: Vec<u32>) -> Result<Table, String> {\n    let cache = cache;\n    let table = Table { rows };\n    table.validate()?;\n    Ok(table)\n}".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: vec![binding("cache"), binding("table"), binding("table")].into(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        assert_eq!(owner_local_binding_names(&owner), vec!["table".to_string()]);
    }

    #[test]
    fn preferred_refusal_note_puts_a_non_limit_owner_call_first() {
        use super::{AssertionRefusalNote, preferred_refusal_note};
        let note = |name: &str, calls_owner, is_analyzer_limit| AssertionRefusalNote {
            macro_name: "assert_eq".to_string(),
            location: name.to_string(),
            reason: String::new(),
            calls_owner,
            is_analyzer_limit,
        };
        let pick = |notes: Vec<AssertionRefusalNote>| {
            preferred_refusal_note(notes).map(|note| note.location)
        };
        // #6903: a limit refusal listed first must not front for the
        // `if flag { assert_eq!(owner(..), ..) }` that keeps the gap.
        assert_eq!(
            pick(vec![
                note("unrelated", false, false),
                note("limit", true, true),
                note("branch", true, false),
            ]),
            Some("branch".to_string())
        );
        assert_eq!(
            pick(vec![
                note("unrelated", false, false),
                note("limit", true, true)
            ]),
            Some("limit".to_string())
        );
        // Without an owner call the first refusal in test order is kept.
        assert_eq!(
            pick(vec![
                note("first", false, true),
                note("second", false, false)
            ]),
            Some("first".to_string())
        );
        assert_eq!(pick(Vec::new()), None);
    }

    // --- #5830 review (A1): the caller walk names the owner by syntax ---

    fn caller_names_for(source: &str, owner: &str) -> Result<Vec<String>, String> {
        use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let path = PathBuf::from("src/lib.rs");
        let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
        let functions = facts.functions.clone();
        let mut index = RustIndex::default();
        index.insert_file_only(path, facts);
        index.extend_functions(functions);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with(owner))
            .cloned()
            .ok_or_else(|| format!("owner {owner} indexed"))?;
        Ok(super::transitive_caller_names(&owner, &index)
            .into_iter()
            .map(|(_, name)| name)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect())
    }

    #[test]
    fn caller_walk_follows_qualified_chains_and_skips_foreign_same_names() -> Result<(), String> {
        let source = "pub struct Stack { items: Vec<u32> }\n\
            impl Stack {\n\
                pub fn len(&self) -> usize { self.items.len() }\n\
                pub fn is_empty(&self) -> bool { self.len() == 0 }\n\
                pub fn fresh() -> usize { Self::len(&Stack { items: vec![] }) }\n\
            }\n\
            pub struct Other;\n\
            impl Other { pub fn peek(&self, s: &Stack) -> bool { self.len(s) } fn len(&self, _s: &Stack) -> bool { true } }\n\
            pub fn count_items(values: &[u32]) -> usize { values.len() }\n\
            pub fn std_len(values: &[u32]) -> usize { core::primitive::slice::len(values) }\n\
            pub fn typed(stack: &Stack) -> usize { Stack::len(stack) }\n\
            pub fn depth_two(stack: &Stack) -> usize { typed(stack) + 1 }\n\
            pub fn depth_three(stack: &Stack) -> usize { crate::depth_two(stack) }\n\
            pub fn cycle_a(stack: &Stack) -> usize { cycle_b(stack) + typed(stack) }\n\
            pub fn cycle_b(stack: &Stack) -> usize { cycle_a(stack) }\n";
        assert_eq!(
            caller_names_for(source, "Stack::len")?,
            [
                "cycle_a",
                "cycle_b",
                "depth_three",
                "depth_two",
                "fresh",
                "is_empty",
                "typed"
            ],
            "Stack::len, Self::len and self.len() in Stack reach the owner, chains \
             and cycles close transitively; values.len(), core::...::len and \
             self.len() inside another impl do not"
        );
        Ok(())
    }

    #[test]
    fn caller_walk_follows_cross_module_qualified_calls_to_a_free_owner() -> Result<(), String> {
        // #6296: `crate::m1::f1(x)` and `super::m1::f1(x)` reach the changed
        // owner exactly like an imported bare `f1(x)`.
        let source = "mod m1 { pub fn f1(x: i32) -> i32 { x + 1 } }\n\
            mod m0 {\n\
                use crate::m1::f1;\n\
                pub fn imported(x: i32) -> i32 { f1(x) }\n\
                pub fn via_crate(x: i32) -> i32 { crate::m1::f1(x) }\n\
                pub fn via_super(x: i32) -> i32 { super::m1::f1(x) }\n\
                pub fn foreign_root(x: i32) -> i32 { std::m1::f1(x) }\n\
                pub fn type_qualified(x: i32) -> i32 { Other::f1(x) }\n\
                pub fn unrelated(x: i32) -> i32 { x }\n\
            }\n\
            pub fn api(x: i32) -> i32 { m0::via_crate(x) }\n";
        assert_eq!(
            caller_names_for(source, "f1")?,
            ["api", "imported", "via_crate", "via_super"],
            "module-qualified calls reach the owner like the imported form, and \
             chain on to the public API; a std-rooted path, a type-qualified \
             `Other::f1` and a non-caller do not"
        );
        Ok(())
    }

    #[test]
    fn caller_walk_names_a_free_owner_by_bare_or_module_path_only() -> Result<(), String> {
        let source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n\
            pub fn reference(subtotal: i64) -> i64 { tax(subtotal) }\n\
            pub fn pathed(subtotal: i64) -> i64 { crate::tax(subtotal) }\n\
            pub struct Rate;\n\
            impl Rate { pub fn tax(&self) -> i64 { 0 } pub fn apply(&self) -> i64 { self.tax() } }\n\
            pub fn typed() -> i64 { Rate::tax(&Rate) }\n\
            pub fn std_rooted(v: &mut Vec<i64>) -> i64 { std::mem::take(v).len() as i64 }\n\
            pub fn returned(v: i64) -> i64 { return tax(v) }\n\
            pub fn matched(v: i64) -> i64 { match tax(v) { t => t } }\n\
            pub struct Out { t: i64 }\n\
            pub fn labelled(v: i64) -> Out { Out { t: tax(v) } }\n";
        assert_eq!(
            caller_names_for(source, "src/lib.rs::tax")?,
            ["labelled", "matched", "pathed", "reference", "returned"],
            "a free owner is reached by a bare or crate-path call, never by a \
             method call or a type-qualified call of the same name"
        );
        Ok(())
    }

    #[test]
    fn owner_caller_memo_agrees_with_the_walk_and_never_crosses_indexes() -> Result<(), String> {
        use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        fn indexed_source(source: &str) -> Result<RustIndex, String> {
            let path = PathBuf::from("src/lib.rs");
            let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
            let functions = facts.functions.clone();
            let mut index = RustIndex::default();
            index.insert_file_only(path, facts);
            index.extend_functions(functions);
            Ok(index)
        }
        // Borrowed from the arena, like `resolve_owner_function` in
        // production: a clone is not an arena element, so the memo's
        // pointer-based slot key would never resolve and the test would
        // exercise compute-fresh twice instead of a cache hit.
        fn find_owner<'index>(
            index: &'index RustIndex,
            owner: &str,
        ) -> Result<&'index FunctionSummary, String> {
            index
                .functions()
                .iter()
                .find(|function| function.id.0.ends_with(owner))
                .ok_or_else(|| format!("owner {owner} indexed"))
        }
        let source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n\
            pub fn reference(subtotal: i64) -> i64 { tax(subtotal) }\n";
        let index = indexed_source(source)?;
        let owner = find_owner(&index, "src/lib.rs::tax")?;
        let memo = super::OwnerCallerNames::default();
        let direct = super::transitive_caller_names(owner, &index);
        assert!(!direct.is_empty(), "the fixture owner has callers");
        assert_eq!(
            memo.callers_for(&index, owner),
            direct,
            "the first memo query walks and caches"
        );
        assert_eq!(
            memo.slots_for_test().borrow().len(),
            1,
            "the first query populated the cache"
        );
        // The repeat query must hit: the walk counter does not move.
        assert_eq!(memo.walks_for_test(), 1, "the first query walked once");
        assert_eq!(
            memo.callers_for(&index, owner),
            direct,
            "the repeat query serves the cached set"
        );
        assert_eq!(memo.walks_for_test(), 1, "the repeat query hit the cache");
        // The borrow-scoped predicate agrees with the walked set.
        for (ty, caller) in &direct {
            assert!(
                memo.caller_reaches(&index, owner, ty.as_deref(), caller),
                "the predicate finds walked caller {caller}"
            );
            assert!(
                !memo.caller_reaches(&index, owner, Some("NotTheType"), caller),
                "the predicate honors the type filter for {caller}"
            );
        }
        assert!(
            !memo.caller_reaches(&index, owner, None, "no_such_caller"),
            "the predicate misses a name the walk never found"
        );
        let lonely_source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n";
        let lonely_index = indexed_source(lonely_source)?;
        let lonely_owner = find_owner(&lonely_index, "src/lib.rs::tax")?;
        assert_eq!(
            memo.callers_for(&lonely_index, lonely_owner),
            super::transitive_caller_names(lonely_owner, &lonely_index),
            "a query against another index computes fresh instead of \
             serving the first index's cached set"
        );
        Ok(())
    }

    #[test]
    fn caller_walk_ignores_owner_names_in_comments_and_strings_on_the_call_line()
    -> Result<(), String> {
        let source = "pub struct Stack { items: Vec<u32> }\n\
            impl Stack { pub fn len(&self) -> usize { self.items.len() } }\n\
            pub fn count_items(values: &[u32]) -> usize { values.len() } // Stack::len()\n\
            pub fn labelled(values: &[u32]) -> (usize, &'static str) { (values.len(), \"Stack::len()\") }\n\
            pub fn typed(stack: &Stack) -> usize { Stack::len(stack) }\n";
        assert_eq!(
            caller_names_for(source, "Stack::len")?,
            ["typed"],
            "a `Stack::len()` inside a comment or string on the line of an \
             unrelated `values.len()` call does not reach the owner"
        );
        Ok(())
    }

    #[test]
    fn owner_parameters_are_read_from_a_multiline_signature() -> Result<(), String> {
        use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let source = "pub fn tax(\n    subtotal: i64,\n    mut rate: i64,\n) -> i64 {\n    rate += 0;\n    subtotal * rate / 100\n}\n\
            pub struct Input { pub base: i64, pub fee: i64 }\n\
            pub fn levy<F: Fn(i64) -> i64>(Input { base, fee: charge }: Input, f: F) -> i64 { f(base) + charge }\n";
        let facts = RaRustSyntaxAdapter.summarize_file(&PathBuf::from("src/lib.rs"), source)?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "tax")
            .ok_or("tax indexed")?;
        assert_eq!(
            super::owner_parameter_names(owner),
            ["rate", "subtotal"],
            "parameters on lines after `fn tax(` are owner-scoped tokens"
        );
        let levy = facts
            .functions
            .iter()
            .find(|function| function.name == "levy")
            .ok_or("levy indexed")?;
        assert_eq!(
            super::owner_parameter_names(levy),
            ["base", "charge", "f", "fee"],
            "a destructuring pattern binds its names; generic `Fn(..)` bounds are skipped"
        );
        Ok(())
    }

    #[test]
    fn caller_walk_stops_after_six_hops() -> Result<(), String> {
        let mut source = "pub fn tax(subtotal: i64) -> i64 { subtotal * 8 / 100 }\n".to_string();
        let mut previous = "tax".to_string();
        for hop in 1..=7 {
            source.push_str(&format!(
                "pub fn hop{hop}(v: i64) -> i64 {{ {previous}(v) }}\n"
            ));
            previous = format!("hop{hop}");
        }
        assert_eq!(
            caller_names_for(&source, "src/lib.rs::tax")?,
            ["hop1", "hop2", "hop3", "hop4", "hop5", "hop6"],
            "callers six hops out reach the owner; the seventh hop does not"
        );
        Ok(())
    }
    #[test]
    fn gather_retains_selected_call_identity_without_completing_ledger_path() -> Result<(), String>
    {
        use crate::analysis::classify::resolve_chain;
        use crate::domain::{
            DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation, StageState,
        };
        let source = "struct PolicyError { detail: String }\nstruct Config { errors: Vec<PolicyError> }\nfn record(errors: &mut Vec<PolicyError>) {\n    errors.push(PolicyError { detail: \"diagnostic\".to_owned() });\n}\nfn collect(flag: bool) -> Vec<PolicyError> { let mut errors = Vec::new(); record(&mut errors); errors }\nimpl Config { fn parse(flag: bool) -> Self { let errors = collect(flag); Self { errors } } }\nfn sibling() { let ignored = collect(false); }\n#[test]\nfn direct_test() { let ignored = collect(false); }\n#[test]\nfn observes() { let malformed = Config::parse(true); check_detail(malformed); }\nfn check_detail(config: Config) { if config.errors[0].detail != \"diagnostic\" { std::panic::panic_any(\"wrong detail\"); } }\n";
        let path = PathBuf::from("src/lib.rs");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "record")
            .ok_or("missing owner")?;
        let direct = index
            .tests()
            .iter()
            .find(|test| test.name == "direct_test")
            .ok_or("missing direct test")?;
        let chain = resolve_chain("record", &index, true, &[]);
        assert_eq!(chain.hops.len(), 1);
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:selected-ledger-caller".into()),
            location: SourceLocation::new("src/lib.rs", 4, 1),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::FieldConstruction,
            delta: DeltaKind::Value,
            before: None,
            after: None,
            expression: "detail: \"diagnostic\".to_owned()".into(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let context = ProbeContext::new(
            &probe,
            Some(owner),
            vec![(direct, RelationReason::HelperOwnerCall)],
            false,
            &index,
            true,
        )
        .with_helper_chain(Some(chain));
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            &probe.expression,
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        let diagnostic = evidence
            .propagation_witness()
            .ok_or("missing retained witness")?;
        assert!(!diagnostic.is_invalid());
        let witness = diagnostic.witness();
        assert_eq!(witness.selected_helper_calls.len(), 1);
        assert_eq!(witness.selected_helper_calls[0].test_name, "observes");
        assert_eq!(
            witness.selected_helper_calls[0].callee.0,
            "src/lib.rs::impl Config::parse"
        );
        assert_eq!(
            serde_json::to_value(witness).map_err(|error| error.to_string())?["completeness"],
            "partial"
        );
        assert!(
            serde_json::to_value(witness).map_err(|error| error.to_string())?["edges"]
                .as_array()
                .ok_or("missing edges")?
                .iter()
                .any(|edge| edge["status"] == "candidate")
        );
        assert_eq!(evidence.propagate.state, StageState::Unknown);
        assert!(witness.digest_matches());
        let serialized = serde_json::to_string(witness).map_err(|error| error.to_string())?;
        let round_trip: crate::analysis::classify::PropagationWitnessV1 =
            serde_json::from_str(&serialized).map_err(|error| error.to_string())?;
        assert_eq!(round_trip, *witness);
        let mut forged = witness.clone();
        forged.selected_helper_calls[0].callee = SymbolId("unrelated::parse".into());
        assert!(
            !forged.digest_matches(),
            "callee identity must be bound to semantic digest"
        );
        Ok(())
    }

    // #1429 paired control: a predicate over direct parameters with a
    // genuinely missing equality row keeps the satisfiable bounded
    // repair and carries no static limitation.
    #[test]
    fn parameter_boundary_keeps_repair_prescription() -> Result<(), String> {
        use crate::analysis::facts::CallFact;
        use crate::domain::ExposureClass;

        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:fixture:parameter-boundary".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::discounted_total".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if amount >= discount_threshold {".to_string()),
            expression: "if amount >= discount_threshold {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::discounted_total".to_string()),
            name: "discounted_total".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 7,
            body: "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}"
                .into(),
            calls: Default::default(),
            returns: Vec::new(),
            literals: Default::default(),
            source_role: FunctionSourceRole::Production,
            attrs: Default::default(),
            impl_attrs: Vec::new(),
            nested_fn_names: Default::default(),
            let_bindings: Default::default(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let threshold_test =
            |name: &str, start: usize, line: usize, call: &str, body: &str| TestSummary {
                name: name.to_string(),
                file: PathBuf::from("tests/d.rs"),
                start_line: start,
                end_line: start + 2,
                body: body.into(),
                calls: vec![CallFact {
                    name: "discounted_total".to_string(),
                    line,
                    text: call.to_string().into(),
                }]
                .into(),
                assertions: Vec::new(),
                literals: Default::default(),
                attrs: Default::default(),
                nested_fn_names: Default::default(),
                let_bindings: Default::default(),
                generated: None,
            };
        let above = threshold_test(
            "above_threshold",
            4,
            5,
            "discounted_total(150, 100)",
            "assert_eq!(discounted_total(150, 100), 140);",
        );
        let below = threshold_test(
            "below_threshold",
            8,
            9,
            "discounted_total(50, 100)",
            "assert_eq!(discounted_total(50, 100), 50);",
        );
        let index = RustIndex::default();
        let context = ProbeContext::new(
            &probe,
            Some(&owner),
            vec![
                (&above, RelationReason::DirectOwnerCall),
                (&below, RelationReason::DirectOwnerCall),
            ],
            false,
            &index,
            true,
        );
        let evidence = ClassifiedProbeEvidence::gather(
            &context,
            "amount >= discount_threshold",
            &crate::analysis::classify::TransitiveReachIndex::new(context.index),
        );
        let finding = build_finding(&context, ExposureClass::WeaklyExposed, evidence);

        if finding.recommended_next_step.as_deref()
            != Some(
                "Add boundary tests for below, equal, and above the changed threshold with exact assertions.",
            )
        {
            return Err(format!(
                "the genuine gap must keep its bounded repair, got {:?}",
                finding.recommended_next_step
            ));
        }
        if finding.static_limit_kind.is_some() {
            return Err(format!(
                "no static limitation applies to observed parameters, got {:?}",
                finding.static_limit_kind
            ));
        }
        Ok(())
    }

    #[test]
    fn local_initializers_join_only_compared_operands_and_survive_trailing_comments()
    -> Result<(), String> {
        use crate::analysis::extract::mask_comments_and_strings;
        let root = std::env::temp_dir().join(format!("ripr-12056-locals-{}", std::process::id()));
        let src = root.join("src");
        std::fs::create_dir_all(&src).map_err(|error| error.to_string())?;
        let file = src.join("lib.rs");
        std::fs::write(
            &file,
            "pub fn reduce(t: u64) -> u64 { t }\nconst REDUCED: u64 = reduce(3);\npub fn owner(t: u64) -> u64 { t + 1 }\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn probe() {\n\
             let other = reduce(3);\n        assert_eq!(wrapper(), 4, \"other: {:?}\", other);\n\
             assert_eq!(other, 3); // note\n    }\n}\n",
        )
        .map_err(|error| error.to_string())?;
        let index = crate::analysis::facts::build_index(&root, &[file])?;
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "owner")
            .ok_or("owner indexed")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "probe")
            .ok_or("test indexed")?;
        let diagnostic = super::assertion_text_with_local_initializers(
            &index,
            test,
            "assert_eq!(wrapper(), 4, \"other: {:?}\", other);",
            owner,
        );
        assert!(
            !diagnostic.contains("reduce("),
            "a local read only by the diagnostic is not an observed value: {diagnostic}"
        );
        let commented = super::assertion_text_with_local_initializers(
            &index,
            test,
            "assert_eq!(other, 3); // note",
            owner,
        );
        assert!(
            mask_comments_and_strings(&commented).contains("reduce("),
            "the initializer survives a trailing comment: {commented}"
        );
        let constant = super::assertion_text_with_local_initializers(
            &index,
            test,
            "assert_eq!(REDUCED, 3);",
            owner,
        );
        assert!(
            constant.contains("reduce("),
            "a workspace constant is resolved like a local: {constant}"
        );
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn trailing_path_segments_steps_past_a_multi_byte_separator() {
        assert_eq!(trailing_path_segments("x→Stack::new"), vec!["Stack", "new"]);
    }

    // --- #13577: the other-holder scan names the owner before it pays for
    // related-test membership ---

    fn indexed_lib(source: &str) -> Result<RustIndex, String> {
        use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let path = PathBuf::from("src/lib.rs");
        let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
        let functions = facts.functions.clone();
        let tests = facts.tests.clone();
        let mut index = RustIndex::default();
        index.insert_file_only(path, facts);
        index.extend_functions(functions);
        index.extend_tests(tests);
        Ok(index)
    }

    #[test]
    fn other_holder_scan_pays_membership_only_for_functions_naming_the_owner() -> Result<(), String>
    {
        let mut source = String::from("pub fn tax(x: i64) -> i64 { x * 8 / 100 }\n");
        for number in 0..40 {
            source.push_str(&format!(
                "pub fn filler_{number}(x: i64) -> i64 {{ x + {number} }}\n"
            ));
        }
        source.push_str("#[test]\nfn tax_is_eight() { assert_eq!(tax(100), 8); }\n");
        let index = indexed_lib(&source)?;
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "tax")
            .ok_or("owner tax indexed")?;
        // Independent reference: the functions other than the owner whose
        // own text names `tax(`.
        let naming = index
            .functions()
            .iter()
            .filter(|function| function.id != owner.id && function.body.contains("tax("))
            .count();
        assert_eq!(naming, 1, "only the test names the owner");
        assert!(
            index.functions().len() > 40,
            "the filler functions are indexed"
        );

        let related: Vec<&TestSummary> = index.tests().iter().collect();
        assert_eq!(related.len(), 1, "the one test is a related test");
        super::MEMBERSHIP_CHECKS.with(|checks| checks.set(0));
        assert!(
            !super::other_function_holds_owner(&index, owner, &related),
            "the only other function naming the owner is a related test"
        );
        assert_eq!(
            super::MEMBERSHIP_CHECKS.with(std::cell::Cell::get),
            naming,
            "membership is paid once per function that names the owner, not once per function"
        );

        // Not related: the same function now counts as another holder.
        super::MEMBERSHIP_CHECKS.with(|checks| checks.set(0));
        assert!(super::other_function_holds_owner(&index, owner, &[]));
        assert_eq!(super::MEMBERSHIP_CHECKS.with(std::cell::Cell::get), naming);
        Ok(())
    }
}
