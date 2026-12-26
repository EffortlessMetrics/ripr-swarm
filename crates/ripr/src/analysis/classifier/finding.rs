use super::evidence::{AssertionRefusalNote, ClassifiedProbeEvidence};
use crate::analysis::classify::{
    ASSERTION_CONTEXT_UNESTABLISHED, CallTarget, OwnerPinSyntax, ProbeContext,
    body_contains_owner_call, bool_owner_exact_result_next_step, ensure_unknown_stop_reason,
    exact_error_variant, exact_oracle_gap_next_step, is_free_function_call_at,
    is_partial_eq_method, missing_evidence, oracle_crediting_relations, recommended_next_step,
    recommended_next_step_with_boundary, self_comparison_next_step, shared_owner_call_identity,
    stop_reasons, wrapper_error_seam_expression,
};
use crate::analysis::extract::mask::mask_comments_and_strings;

/// #1579: repair assignment for a changed error return behind a
/// boolean guard the analyzer cannot carry the producing expression
/// through. It must not prescribe a boundary or error-assertion test
/// the suite already contains; the typed limitation names the guard
/// edge static analysis cannot establish, deferring the
/// discrimination verdict to real mutation testing.
pub(in crate::analysis) const ERROR_RETURN_GUARD_UNRESOLVED_NEXT_STEP: &str = "Typed static limitation (rust_value_propagation_unresolved): ripr cannot statically resolve the changed error return's producing expression through the boolean guard, so it does not prescribe a boundary or error-assertion test the suite may already contain. Verify via real mutation testing whether the exact observer discriminates the producing expression.";
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::unraw_identifier;
use crate::domain::*;
use crate::value_origins::LocatedActivationEvidence as ActivationEvidence;
use std::collections::BTreeSet;
use std::path::PathBuf;

// History-sync join: names only the import uses, apart from the lists main edits.
use crate::analysis::classify::unresolved_guard_error_edge;

const STATIC_UNKNOWN_UNREACHED_NEXT_STEP: &str = "No static test path reaches this change; a test may still reach it through paths ripr cannot follow.";
const PROXIMITY_ONLY_INSPECTION_NEXT_STEP: &str = "The indexed related tests do not establish a call to the changed owner. Inspect existing tests, doctests and examples before changing assertions; they may already constrain the changed behavior. Add or strengthen a test only if that inspection finds a gap.";
/// The same inspection step when the finding's own missing-check line says no
/// boundary input was detected (#10978): the step names that missing input
/// instead of leaving the two lines to read as unrelated.
const PROXIMITY_ONLY_BOUNDARY_INSPECTION_NEXT_STEP: &str = "The indexed related tests do not establish a call to the changed owner, and no test input that exercises the changed condition was detected. Inspect existing tests, doctests and examples for a call whose input makes that condition both true and false before changing assertions; add a test only if that inspection finds none.";
const NO_BOUNDARY_INPUT_MISSING: &str = "No detected boundary input for the changed predicate";

/// #10671: whether one related test both supplied an observed boundary value
/// and holds a listed weak oracle row. The value's producer-side file and line
/// name its test. A value with no file or outside every related test, or a
/// line shared by several tests (a macro expansion) where any of them lacks a
/// weak row, does not count.
fn weak_oracle_test_supplies_boundary_input(
    context: &ProbeContext<'_>,
    evidence: &ClassifiedProbeEvidence,
    rows: &[RelatedTest],
) -> bool {
    let holds_weak_row = |test: &TestSummary| {
        rows.iter().any(|row| {
            row.oracle_strength == OracleStrength::Weak
                && row.line == test.start_line
                && row.file == test.file
                && row.name == test.name
        })
    };
    evidence
        .activation
        .observed_values
        .iter()
        // The same `left == right` reading infection `yes` rests on.
        .filter(|fact| fact.value.contains(" == "))
        .any(|fact| {
            let mut supplied_by = context
                .related_tests
                .iter()
                .map(|(test, _)| *test)
                .filter(|test| {
                    fact.file.as_ref() == Some(&test.file)
                        && (test.start_line..=test.end_line).contains(&fact.line)
                })
                .peekable();
            supplied_by.peek().is_some() && supplied_by.all(holds_weak_row)
        })
}

/// #15537 review: whether the asserted call of the owner's name in `row`'s
/// oracle, spelled with `qualifier`, is the owner itself. A row's relation
/// reason is test-level reach, so a test that calls the owner and asserts a
/// same-named rival must not count. With a same-package rival, the shared
/// owner-call identity resolves the spelled call in the row's test. Without
/// one, only a bare call with no other same-named function in the index is
/// unambiguous. Anything else is unsettled and answers `false` (the family
/// template stands).
fn asserted_call_settles_on_owner(
    context: &ProbeContext<'_>,
    row: &RelatedTest,
    qualifier: &[String],
) -> bool {
    let Some(owner) = context.owner_fn else {
        return false;
    };
    let tests: Vec<&TestSummary> = context
        .related_tests
        .iter()
        .map(|(test, _)| *test)
        .filter(|test| test.file == row.file && test.name == row.name)
        .collect();
    if tests.is_empty() {
        return false;
    }
    match shared_owner_call_identity(context.index, owner) {
        Some(identity) => tests
            .iter()
            .all(|test| identity.resolve_call(test, context.index, qualifier) == CallTarget::Owner),
        None => {
            qualifier.is_empty()
                && !context.index.functions().iter().any(|function| {
                    // `fn r#name` is the same identifier as `fn name` (#7021).
                    unraw_identifier(&function.name) == unraw_identifier(&owner.name)
                        && function.id != owner.id
                })
        }
    }
}

#[cfg(test)]
pub(in crate::analysis) fn build_finding(
    context: &ProbeContext<'_>,
    class: ExposureClass,
    evidence: ClassifiedProbeEvidence,
) -> Finding {
    build_finding_with_origins(context, class, evidence, None)
}

pub(in crate::analysis) fn build_finding_with_origins(
    context: &ProbeContext<'_>,
    class: ExposureClass,
    mut evidence: ClassifiedProbeEvidence,
    origins: Option<&std::sync::Mutex<crate::value_origins::ValueOrigins>>,
) -> Finding {
    let arithmetic_transfer_unresolved = evidence.propagate.state == StageState::Unknown
        && evidence
            .propagate
            .summary
            .starts_with(crate::analysis::classify::ARITHMETIC_FIELD_LIMIT_PREFIX);
    if arithmetic_transfer_unresolved {
        // The arithmetic producer has established this field's exact observer.
        // It has not established distinction preservation. Do not export the
        // activation fallback's contrary claim that no field assertion exists.
        let absent_field_assertion = format!(
            "No field-value assertion observes the constructed field: {}",
            context.probe.expression
        );
        evidence.activation.missing_discriminators.retain(|fact| {
            !(fact.value == context.probe.expression
                && fact.reason == absent_field_assertion
                && fact.flow_sink.as_ref().is_some_and(|sink| {
                    sink.kind == FlowSinkKind::StructField
                        && sink.line == context.probe.location.line
                        && sink.text == context.probe.expression
                }))
        });
    }
    let missing = if arithmetic_transfer_unresolved {
        let mut missing = vec!["Preservation of distinct owner-field values through the verified arithmetic observer is unestablished under the actual overflow configuration".to_string()];
        // Retain any different producer-established missing facts.
        missing.extend(
            evidence
                .activation
                .missing_discriminators
                .iter()
                .map(|fact| format!("{MISSING_DISCRIMINATOR_VALUE_PREFIX}{}", fact.value)),
        );
        missing.sort();
        missing.dedup();
        missing
    } else {
        missing_evidence(
            context.probe,
            &class,
            &evidence.infect,
            &evidence.observe,
            &evidence.discriminate,
            &evidence.activation,
        )
    };
    // #8999: for a user `PartialEq::eq`/`ne` owner only, a fixture/builder
    // word in a test that merely shares a file or a name token with the owner
    // says nothing about the inputs that reach it. When some related test
    // establishes reach, only those tests can make the fixture opaque; with
    // none, and for every other owner, every related test is read as before.
    let owner_is_function = context.owner_fn.is_some();
    let narrow_fixture_scan = context
        .owner_fn
        .is_some_and(|owner| is_partial_eq_method(owner, context.index));
    let reaching_summaries: Vec<&TestSummary> = context
        .related_tests
        .iter()
        .filter(|(_, reason)| {
            reason.establishes_reach(owner_is_function)
                || *reason == crate::domain::RelationReason::FixtureOwnerAffinity
        })
        .map(|(test, _)| *test)
        .collect();
    let test_summaries = if !narrow_fixture_scan || reaching_summaries.is_empty() {
        context.related_test_summaries()
    } else {
        reaching_summaries
    };
    let mut stop_reasons = stop_reasons(context.probe, context.owner_fn, &test_summaries);
    if evidence.literal_fixture_receiver_pinned {
        stop_reasons.retain(|reason| *reason != StopReason::FixtureOpaque);
    }
    if context.probe.family == ProbeFamily::ReturnValue
        && context
            .owner_fn
            .and_then(|owner| crate::analysis::classify::concat_literal_tail(owner, context.index))
            .is_some_and(|(line, expression, _)| {
                line == context.probe.location.line && expression == context.probe.expression
            })
    {
        stop_reasons.retain(|reason| *reason != StopReason::ProcMacroOpaque);
    }
    // RIPR-SPEC-0048: a constant decided by evaluation has a reader and tests
    // the evaluation read, so "no changed Rust line" no longer describes it.
    if context.const_flow.is_some() || context.binding_return_flow.is_some() {
        stop_reasons.retain(|reason| reason.as_str() != StopReason::NoChangedRustLine.as_str());
    }
    #[cfg(feature = "lang-rust")]
    if context.tier_flow.is_some() {
        stop_reasons.retain(|reason| reason.as_str() != StopReason::NoChangedRustLine.as_str());
    }
    // #12040: a build-time check constrains this line; a violating edit fails
    // to build. The classifier withholds a ruled-out reach separately.
    // #15933: a line inside a `compile_error!` is build-time code itself.
    if (context.compile_time_guarded || context.in_compile_error)
        && let Some(at) = stop_reasons
            .iter()
            .position(|reason| *reason == StopReason::NoChangedRustLine)
    {
        stop_reasons[at] = StopReason::CompileTimeInvariant;
        stop_reasons.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        stop_reasons.dedup_by(|a, b| a.as_str() == b.as_str());
    }
    ensure_unknown_stop_reason(&class, &mut stop_reasons);
    // RIPR-SPEC-0263: no related test call enters the guard around the
    // changed line, so the repair is an input, not a stronger assertion.
    let unentered_guard = (class == ExposureClass::WeaklyExposed)
        .then(|| {
            input_boundary_fact(
                &evidence.activation.missing_discriminators,
                &context.probe.family,
            )
        })
        .flatten()
        .filter(|fact| fact.reason.starts_with(GUARD_UNENTERED_REASON_PREFIX))
        .map(|fact| fact.value.clone());
    // An exact oracle on another branch does not cover a sink no test enters
    // (#11147), so the rows still get their `missing_input` miss.
    let exact_oracle_covers_direct_sink = evidence.discriminate.state == StageState::Yes
        && unentered_guard.is_none()
        && matches!(
            context.probe.family,
            ProbeFamily::ReturnValue | ProbeFamily::ErrorPath | ProbeFamily::FieldConstruction
        )
        && exact_oracle_aligns_with_sink(
            context.probe,
            context.owner_fn.map(|owner| owner.name.as_str()),
            context.owner_fn.is_some_and(|owner| {
                owner.impl_context == crate::analysis::facts::FunctionImplContext::Free
            }),
            &context.related_tests,
            &evidence,
        );
    let confidence = evidence.confidence(&class);
    // Annotate the miss reasons BEFORE the next-step selection: the #7393
    // exact-oracle step reads which rows actually establish reach to the
    // owner and which assertion is exact, so it must see the same final
    // rows the JSON/human projections render, not the pre-annotation list.
    let discriminate_summary = &evidence.ripr.reveal.discriminate.summary;
    let unconfirmed = if discriminate_summary.contains("(observation_unverified)")
        || discriminate_summary.contains(super::evidence::PROPAGATION_BOUNDARY_UNVERIFIED)
    {
        Unconfirmed::AllRows
    } else if discriminate_summary.contains("(oracle_confirmation_mixed)")
        && evidence.related_tests.len() >= evidence.related_tests_matched_total
    {
        // The strongest rank is read from the listed rows, so it is only
        // reveal's strongest rank when the window dropped nothing; a
        // truncated window could promote a confirming weaker row. Leave the
        // rows unannotated rather than claim an unestablished miss.
        Unconfirmed::StrongestRank
    } else {
        Unconfirmed::Confirmed
    };
    let mut related_tests = std::mem::take(&mut evidence.related_tests);
    if !exact_oracle_covers_direct_sink {
        annotate_related_test_misses(
            &mut related_tests,
            &class,
            context.owner_fn.is_some(),
            &context.probe.family,
            &evidence.activation,
            unconfirmed,
            &evidence.implicit_dispatch_tests,
        );
        if swaps_one_error_variant_for_another(context.probe) {
            mark_ok_only_pins_not_observing(
                &mut related_tests,
                &context.related_tests,
                context.owner_fn.map(|owner| owner.name.as_str()),
            );
        }
    }
    let fallback_pin_syntax = OwnerPinSyntax::default();
    let collection_contents_check_side_effect =
        crate::analysis::repair_route::probe_needs_collection_contents_guidance(
            context.probe,
            context.owner_fn,
            context.index,
            &test_summaries,
            context.owner_pin_syntax.unwrap_or(&fallback_pin_syntax),
        );
    // RIPR-SPEC-0229 / #11024: no related test input selects the changed
    // match arm, so the repair is an input that selects it, not a stronger
    // assertion. The arm pattern is the backticked span of the fact reason.
    let unselected_arm = (class == ExposureClass::WeaklyExposed)
        .then(|| {
            input_boundary_fact(
                &evidence.activation.missing_discriminators,
                &context.probe.family,
            )
        })
        .flatten()
        .filter(|fact| fact.reason.starts_with(ARM_UNSELECTED_REASON_PREFIX))
        .map(|fact| format!("{} =>", fact.value));
    // #1579: a bare-guard predicate over a changed error return an
    // exact observer already covers is unconfirmed, not
    // established-missing. Prescribing a boundary or error-assertion
    // test would instruct the user to add a test the suite already
    // contains, so the typed static limitation replaces the
    // prescription. The class stays `InfectionUnknown`: the gap is
    // still visible, only the impossible repair assignment is withheld.
    let error_guard_unresolved: Option<String> = if class == ExposureClass::InfectionUnknown {
        bounded_error_guard_limitation(
            context,
            &evidence.flow_sinks,
            context.owner_pin_syntax.unwrap_or(&fallback_pin_syntax),
        )
    } else {
        None
    };
    let recommended_next_step = if arithmetic_transfer_unresolved {
        Some("Typed static limitation (rust_value_propagation_unresolved): the existing exact field assertion observes an arithmetic wrapper, but ripr has not proved that distinct owner-field values remain distinct under the actual overflow configuration. Inspect that transfer and verify it with native mutation controls; no assertion repair is prescribed.".to_string())
    } else if let Some(guard) = unentered_guard {
        Some(format!(
            "Add a related test input that enters `{guard}`; no related test call runs the changed line, so no assertion can observe it yet."
        ))
    } else if let Some(arm) = unselected_arm {
        Some(format!(
            "Add a test that calls the changed code with an input that selects the arm `{arm}` and asserts its result."
        ))
    } else if evidence
        .discriminate
        .summary
        .contains(super::evidence::PROPAGATION_BOUNDARY_UNVERIFIED)
    {
        Some("Inspect existing tests for activation of the changed `?` exit and whether their oracle constrains that path; static activation is unestablished.".to_string())
    } else if class == ExposureClass::WeaklyExposed && exact_oracle_covers_direct_sink {
        None
    } else if error_guard_unresolved.is_some() {
        Some(ERROR_RETURN_GUARD_UNRESOLVED_NEXT_STEP.to_string())
    } else if matches!(
        class,
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
    ) && evidence.reach.state == StageState::Weak
        && !context.owner_assertion_shaped
        && !context.related_tests.is_empty()
        && context.related_tests.iter().all(|(test, reason)| {
            // Name or path affinity (`owner_named_test`, `import_path_affinity`,
            // `fixture_owner_affinity`) never runs the owner either (#10053);
            // a seam-callee row keeps its own reading. `AssertionTargetAffinity`
            // for a function owner is not emitted in diff mode (it needs a
            // non-function owner), so it does not reach this arm in practice.
            *reason != crate::domain::RelationReason::SeamCalleeCall
                && !reason.establishes_reach(context.owner_fn.is_some())
                // A row that reaches the owner by known implicit dispatch
                // (`==`, `format!`, an operator) is not an inspection-only
                // pointer, even when its relation reason is proximity-only.
                && !evidence
                    .implicit_dispatch_tests
                    .contains(&(test.file.clone(), test.name.clone()))
        })
        && !wrapper_error_seam_expression(&[context.probe.expression.as_str()])
    {
        // Proximity is an inspection pointer, not a finding that an
        // existing assertion is broad or missing. Unindexed doctests
        // and examples may already constrain this owner (#7593).
        Some(
            if missing.iter().any(|line| line == NO_BOUNDARY_INPUT_MISSING) {
                PROXIMITY_ONLY_BOUNDARY_INSPECTION_NEXT_STEP.to_string()
            } else {
                PROXIMITY_ONLY_INSPECTION_NEXT_STEP.to_string()
            },
        )
    } else if class == ExposureClass::StaticUnknown
        && evidence.reach.state == StageState::No
        && !context.owner_assertion_shaped
    {
        // A new function no test calls yields several unclassifiable lines;
        // "escalate to real mutation" is useless while no test reaches
        // the owner at all. The class stays static_unknown.
        Some(format!(
            "{STATIC_UNKNOWN_UNREACHED_NEXT_STEP} {}",
            recommended_next_step(
                context.probe,
                &class,
                context.owner_assertion_shaped,
                &stop_reasons
            )
            .unwrap_or_default()
        ))
    } else if class == ExposureClass::ReachableUnrevealed
        && evidence.observe.summary == ASSERTION_CONTEXT_UNESTABLISHED
        && !context.owner_assertion_shaped
    {
        Some(refused_assertion_next_step(
            evidence.assertion_refusal.as_ref(),
            if context.probe.family == ProbeFamily::MatchArm {
                "assert"
            } else {
                "assert_eq"
            },
            if matches!(
                context.probe.family,
                ProbeFamily::SideEffect | ProbeFamily::CallDeletion
            ) {
                "changed effect"
            } else {
                "changed returned value"
            },
        ))
    } else if class == ExposureClass::WeaklyExposed
        && !wrapper_error_seam_expression(&[context.probe.expression.as_str()])
        && exact_error_variant(&context.probe.expression).is_none()
        && let Some(step) = exact_oracle_gap_next_step(
            context.probe,
            &class,
            &related_tests,
            &evidence.activation.missing_discriminators,
            context.owner_fn.is_some(),
        )
    {
        // #7393: the family template presumes an assertion shape the
        // related test does not have; the strongest related oracle is
        // already exact, so name the input that is actually missing.
        Some(step)
    } else if class == ExposureClass::WeaklyExposed
        && !context.owner_assertion_shaped
        // Every matched row must be listed: a row the window dropped could
        // carry a genuinely broad assertion.
        && related_tests.len() >= evidence.related_tests_matched_total
        && let Some(step) = bool_owner_exact_result_next_step(
            context.probe,
            &class,
            context.owner_fn,
            &related_tests,
            &|row, qualifier| asserted_call_settles_on_owner(context, row, qualifier),
        )
    {
        // #15149: a `-> bool` owner's `assert!(owner(..))` already checks the
        // exact result, so the broad-assertion template names a rewrite that
        // checks the same values; the missing piece is a deciding input.
        Some(step)
    } else if let Some(step) = self_comparison_next_step(
        context.probe,
        &class,
        &related_tests,
        context.owner_fn.is_some(),
        context.owner_assertion_shaped,
        evidence.related_tests_matched_total,
    ) {
        // #13037 review: the strongest related assertions compare a value
        // with its own copy; "strengthen the assertion" would misstate why.
        Some(step)
    } else if class == ExposureClass::NoStaticPath && context.unmounted_build_script {
        Some(crate::domain::BUILD_SCRIPT_NO_STATIC_PATH_NEXT_STEP.to_string())
    } else {
        recommended_next_step_with_boundary(
            context.probe,
            &class,
            context.owner_assertion_shaped,
            &stop_reasons,
            // #10622: infection `yes` means a related test already supplies
            // the changed boundary input; only the oracle is weak. #10671:
            // the weak oracle must be that test's own, or the step would name
            // another test's assertion.
            boundary_input_observed_with_weak_oracle(
                &class,
                &context.probe.family,
                &evidence.infect,
                &evidence.discriminate,
                &related_tests,
                &stop_reasons,
            ) && weak_oracle_test_supplies_boundary_input(context, &evidence, &related_tests),
            collection_contents_check_side_effect,
        )
    };
    let invalid_propagation_witness = evidence.propagation_witness().is_some_and(|diagnostic| {
        diagnostic.is_invalid() || !diagnostic.witness().digest_matches()
    });
    let mut evidence_lines = evidence.evidence;
    if class == ExposureClass::WeaklyExposed && exact_oracle_covers_direct_sink {
        evidence_lines.push(
            "static limitation: exact oracle established; no assertion repair is indicated"
                .to_string(),
        );
    }
    if let Some(reason) = &error_guard_unresolved {
        evidence_lines.push(format!(
            "Typed static limitation (rust_value_propagation_unresolved): {reason}, so the missing discriminator is unconfirmed and no boundary or error-assertion test is prescribed"
        ));
    }
    // RIPR-SPEC-0240: hand the refusal scope to the gap-admission post-pass,
    // which runs after every producer-named limit and consumes the marker.
    if class == ExposureClass::ReachableUnrevealed
        && evidence.observe.summary == ASSERTION_CONTEXT_UNESTABLISHED
        && evidence.refusals_are_analyzer_limits
    {
        evidence_lines.push(crate::analysis::classify::REFUSALS_ARE_ANALYZER_LIMITS.to_string());
    }
    // #5431: an admitted weak oracle beside a refused owner-calling
    // `assert_eq!` whose refusal is an analyzer limit.
    if class == ExposureClass::WeaklyExposed && evidence.mixed_refusal_is_analyzer_limit {
        evidence_lines.push(crate::analysis::classify::MIXED_REFUSAL_IS_ANALYZER_LIMIT.to_string());
    }
    // #8051: hand the `debug_assert_eq!` pins to the gap-admission post-pass,
    // which consumes the marker.
    if matches!(
        class,
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
    ) {
        evidence_lines.extend(evidence.debug_assert_eq_pins.iter().map(|label| {
            format!(
                "{}{label}",
                crate::analysis::classify::DEBUG_ASSERT_EQ_PIN_PREFIX
            )
        }));
    }
    // #8600: the render cap trims related rows, so the saturation of every
    // matched test is handed to the call-budget post-pass, which consumes it.
    if evidence.related_call_budget_saturated {
        evidence_lines.push(crate::analysis::classify::CALL_BUDGET_SATURATED.to_string());
    }
    if invalid_propagation_witness {
        evidence_lines
            .push("propagation witness digest invalid; diagnostic witness withheld".to_string());
    }
    // RIPR-SPEC-0133: disclose the oracle reframe so JSON/human projections
    // show why the guidance is phrased for an assertion helper.
    if context.owner_assertion_shaped {
        evidence_lines.push(format!(
            "owner_shape: assertion_shaped ({})",
            crate::domain::ASSERTION_SHAPED_OWNER_REASON
        ));
    }

    let (activation, files) = evidence.activation.into_public();
    let mut finding = Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: context.probe.id.0.clone(),
        canonical_gap: None,
        probe: context.probe.clone(),
        class,
        ripr: evidence.ripr,
        confidence,
        evidence: evidence_lines,
        missing,
        flow_sinks: evidence.flow_sinks,
        activation,
        stop_reasons,
        related_tests_matched_total: Some(evidence.related_tests_matched_total),
        related_tests,
        recommended_next_step,
        // Language metadata is populated by the per-language adapter
        // (e.g. `analysis::language::RustAdapter::analyze_diff`) after
        // classification. The classifier itself stays language-neutral.
        language: None,
        language_status: None,
        owner_kind: None,
        // #1579: carry the #3271 named limitation so CLI, ledger, gate,
        // LSP, and packet projections consume the same limitation fact.
        // The language adapter only assigns a limit when none is set,
        // so this producer-assigned kind is never overwritten.
        static_limit_kind: (error_guard_unresolved.is_some() || arithmetic_transfer_unresolved)
            .then_some(StaticLimitKind::RustValuePropagationUnresolved),
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        // Source currentness is resolved by the producer that observed the diff
        // evidence; this constructor has none, so the disposition stays the
        // explicit unknown (#3280).
        source_currentness: crate::domain::SourceCurrentness::UnresolvedSubject,
        base_line: None,
    };
    crate::analysis::classify::withhold_configured_error_projection_gap(&mut finding, context);
    crate::analysis::classify::RefCellCounter::withhold_observer_dispatch_gap(
        &mut finding,
        &evidence.observer_dispatch_refusals,
    );
    let receipt =
        origins.and_then(|_| crate::value_origins::ValueOrigins::prepare(&finding, files));
    if let (Some(origins), Some(receipt)) = (origins, receipt)
        && let Ok(mut origins) = origins.lock()
    {
        origins.insert_receipt(receipt);
    }
    finding
}

/// Which matched rows `reveal` left without a confirmed observation of the
/// changed expression.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unconfirmed {
    /// No downgrade: no row is marked unconfirmed.
    Confirmed,
    /// `observation_unverified`: no assertion names the changed expression.
    AllRows,
    /// `oracle_confirmation_mixed`: a weaker assertion names it, but none at
    /// the strongest rank does (reveal's equal-rank tie-break would have
    /// selected a confirming one). Rows below that rank may be the
    /// confirming ones, so only the strongest rows are unconfirmed.
    StrongestRank,
}

/// Say why each listed test misses, for the classes where ripr reports a gap.
///
/// `reveal` already marks tests that supplied no oracle row. This pass covers
/// tests whose oracle row was matched but cannot carry the finding: under
/// `no_static_path` no related test is tied to the owner by a call; under a
/// gap class a weak or smoke oracle cannot tell the values apart, and an
/// oracle that does observe still misses when no input reaches the predicate
/// boundary value, or when no assertion pins the exact error variant or field
/// value the change alters, and an oracle `reveal` left unconfirmed (see
/// [`Unconfirmed`]) is not established to observe it.
/// `exposed` and the unknown classes name one established miss: a matched
/// oracle row whose relation is proximity-only never calls the owner, so
/// next to a reaching row its identical "uses ... oracle" line would
/// attribute part of the discrimination to a test whose assertion is about
/// different code (#7642). Rows without a matched oracle, and rows with no
/// recorded relation reason, stay unannotated: ripr does not claim a miss
/// it has not established.
fn annotate_related_test_misses(
    related_tests: &mut [RelatedTest],
    class: &ExposureClass,
    owner_is_function: bool,
    family: &ProbeFamily,
    activation: &ActivationEvidence,
    unconfirmed: Unconfirmed,
    implicit_dispatch_tests: &BTreeSet<(PathBuf, String)>,
) {
    // Reach by known implicit dispatch is established even though the
    // row's relation reason is proximity-only.
    let reaches = |test: &RelatedTest| {
        test.relation_reason
            .is_some_and(|reason| reason.establishes_reach(owner_is_function))
            || implicit_dispatch_tests.contains(&(test.file.clone(), test.name.clone()))
    };
    let facts = &activation.missing_discriminators;
    // The facts are finding-wide, but this producer assigns `missing_input` /
    // `missing_exact_assertion` to every oracle-bearing, non-weak row of the
    // finding on that one fact, so it applies to each of those rows. Attach
    // it explicitly to each row it is assigned to (#5564); the renderer never
    // reads the finding-wide list.
    let boundary_fact = input_boundary_fact(facts, family);
    let exact_fact = exact_assertion_fact(facts, family);
    let boundary = boundary_fact.is_some();
    let exact = exact_fact.is_some();
    let strongest_rank = related_tests
        .iter()
        .filter(|test| test.miss.is_none() && test.oracle.is_some())
        .map(|test| strength_rank(&test.oracle_strength))
        .min();
    if matches!(class, ExposureClass::NoStaticPath) {
        // #6580: reach is `No` only when no row establishes reach
        // (`RelationReason::establishes_reach`, the rule `reach_evidence`
        // reads, #7531), so such a row never calls the owner and that is why
        // it misses. An
        // assertion-level reason `reveal` recorded first
        // (`assertion_not_credited`) would point the reader at assertion
        // admission instead of the missing call. An `assertion_not_observing`
        // row keeps its miss: the examined-only row
        // (`RelatedTest::is_examined_only`, the explicit role, #5563) is
        // skipped here, and the no-static-path reach limit and fix-site
        // selection read `oracle_related_tests` through that role.
        for test in related_tests
            .iter_mut()
            .filter(|test| !reaches(test) && test.is_contributing())
        {
            test.miss = Some(RelatedTestMiss::NoCallPath);
        }
    }
    for test in related_tests.iter_mut().filter(|test| test.miss.is_none()) {
        let row_unconfirmed = match unconfirmed {
            Unconfirmed::Confirmed => false,
            Unconfirmed::AllRows => true,
            Unconfirmed::StrongestRank => {
                Some(strength_rank(&test.oracle_strength)) == strongest_rank
            }
        };
        test.miss = match class {
            ExposureClass::NoStaticPath => Some(RelatedTestMiss::NoCallPath),
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed => {
                if test.oracle.is_none() {
                    None
                } else if matches!(
                    test.oracle_strength,
                    OracleStrength::Weak | OracleStrength::Smoke
                ) {
                    Some(RelatedTestMiss::WeakAssertion)
                } else if boundary {
                    test.miss_support = boundary_fact.map(RelatedTestMissSupport::from_fact);
                    Some(RelatedTestMiss::MissingInput)
                } else if exact {
                    test.miss_support = exact_fact.map(RelatedTestMissSupport::from_fact);
                    Some(RelatedTestMiss::MissingExactAssertion)
                } else if row_unconfirmed {
                    Some(RelatedTestMiss::ObservationUnconfirmed)
                } else {
                    None
                }
            }
            _ => {
                // #7642: on `exposed` and the unknown classes a matched row
                // whose relation reason does not establish reach
                // (`establishes_reach`, the rule `reach_evidence` reads,
                // #7531) never invokes the owner, so its oracle cannot
                // discriminate this change no matter how strong the
                // assertion. Annotate the established fact; the verdict is
                // untouched because `miss` is evidence-only. A row without
                // a matched oracle or without a recorded relation reason
                // keeps the unknown: the pass must not claim what the
                // relation layer did not establish.
                if test.oracle.is_some() && test.relation_reason.is_some() && !reaches(test) {
                    Some(RelatedTestMiss::NoCallPath)
                } else {
                    None
                }
            }
        };
    }
}

/// Whether the probe's line only replaces one `Err` variant with a different
/// one (#14454): an `error_path` or `return_value` probe whose base and head
/// lines each hold exactly one `Err` construction, with differing literal
/// variants, and are otherwise identical up to whitespace. A guard, pattern
/// or second return changed on the same line, or unknown base text, fails
/// closed.
fn swaps_one_error_variant_for_another(probe: &Probe) -> bool {
    if !matches!(
        probe.family,
        ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
    ) {
        return false;
    }
    let Some(before_line) = probe.before.as_deref() else {
        return false;
    };
    let one_err = |text: &str| text.matches("Err(").count() + text.matches("Err::<").count() == 1;
    if !one_err(before_line) || !one_err(&probe.expression) {
        return false;
    }
    let (Some(before), Some(after)) = (
        exact_error_variant(before_line),
        exact_error_variant(&probe.expression),
    ) else {
        return false;
    };
    // Whitespace and a trailing `;` or `,` are spelling, not behavior: the
    // probe expression is stored without the statement terminator.
    let squeeze = |text: &str| {
        text.split_whitespace()
            .collect::<String>()
            .trim_end_matches([';', ','])
            .to_string()
    };
    before != after
        && before_line.matches(before.as_str()).count() == 1
        && squeeze(&before_line.replacen(before.as_str(), &after, 1)) == squeeze(&probe.expression)
}

/// #14454: on an `Err`-to-`Err` variant swap, a row the annotation pass
/// marked `missing_exact_assertion` with an equality pin, or `weak_assertion`
/// with a direct owner pattern, whose oracle pins only the `Ok` arm
/// cannot observe the change. If its input reaches the changed branch the
/// pin fails on old and new code alike, and if not the change is never
/// seen. Such a row is `assertion_not_observing`; its role and oracle stay,
/// so no class or gate moves.
fn mark_ok_only_pins_not_observing(
    related_tests: &mut [RelatedTest],
    summaries: &[(&TestSummary, RelationReason)],
    owner: Option<&str>,
) {
    // A panic expectation can inspect the variant printed by unwrap/expect.
    // Keep that test's original annotation without claiming its message matches.
    let panic_tests: BTreeSet<_> = summaries
        .iter()
        .filter(|(test, _)| {
            test.attrs
                .iter()
                .filter(|attr| attr.contains("should_panic"))
                .any(|attr| {
                    let compact: String = attr.split_whitespace().collect();
                    compact == "#[should_panic]"
                        || compact.starts_with("#[should_panic(")
                        || crate::analysis::facts::cfg_predicates::attribute_introduces_bare(
                            attr,
                            "should_panic",
                        )
                })
        })
        .map(|(test, _)| (&test.file, test.start_line, &test.name))
        .collect();
    for test in related_tests.iter_mut() {
        let Some(oracle) = test.oracle.as_deref() else {
            continue;
        };
        let only_ok = match test.miss {
            Some(RelatedTestMiss::MissingExactAssertion) => pins_only_the_ok_arm(oracle),
            Some(RelatedTestMiss::WeakAssertion)
                if test.relation_reason == Some(RelationReason::DirectOwnerCall) =>
            {
                owner
                    .is_some_and(|owner| crate::analysis::classify::matches_owner_ok(oracle, owner))
            }
            _ => false,
        };
        if only_ok && !panic_tests.contains(&(&test.file, test.line, &test.name)) {
            test.miss = Some(RelatedTestMiss::AssertionNotObserving);
            test.miss_support = None;
        }
    }
}

/// Whether an oracle is an `assert_eq!` or `debug_assert_eq!` with an `Ok(..)`
/// value or a direct `.unwrap()` / `.expect(..)` of the call, so it only
/// ever passes on the success arm (#14454). `assert_ne!`, any text naming
/// `Err`, and error accessors (`.err()`, `.unwrap_err()`, `.expect_err(..)`,
/// `.map_err(..)`) are excluded: those can observe an error.
fn pins_only_the_ok_arm(oracle: &str) -> bool {
    let oracle = oracle.trim_start();
    let oracle = oracle.strip_prefix("debug_").unwrap_or(oracle);
    if !oracle.starts_with("assert_eq!")
        || oracle.contains("Err")
        || [".err()", "_err(", "_err::<"]
            .iter()
            .any(|accessor| oracle.contains(accessor))
    {
        return false;
    }
    crate::analysis::classify::assertion_comparison_operands(oracle).is_some_and(|operands| {
        let [left, right] = &operands;
        let (left, right) = (left.trim(), right.trim());
        pins_ok_against(left, right) || pins_ok_against(right, left)
    })
}

/// Whether `side` pins the success arm of the call compared against `other`.
/// Fails closed when the Ok side cannot be the changed call's result: an
/// `Ok(..)` wrapping a call compared with a bare binding (`Ok(f(x))` against
/// `expected`, which may hold an `Err`), or an unwrap of a bare binding
/// compared with a call (`f(x)` against `expected.unwrap()`).
fn pins_ok_against(side: &str, other: &str) -> bool {
    // An argument list marks a call; `()` (a unit value or a no-argument
    // method such as `.to_string()`) does not.
    let has_call = |text: &str| text.replace("()", "").contains('(');
    if let Some(inner) = side.strip_prefix("Ok(") {
        return !has_call(inner) || has_call(other);
    }
    let receiver = side.strip_suffix(".unwrap()").or_else(|| {
        side.rfind(".expect(")
            .filter(|&at| side.ends_with(')') && !side[at..].contains(")."))
            .map(|at| &side[..at])
    });
    receiver.is_some_and(|receiver| has_call(receiver) || !has_call(other))
}

/// Strongest first.
fn strength_rank(strength: &OracleStrength) -> u8 {
    match strength {
        OracleStrength::Strong => 0,
        OracleStrength::Medium => 1,
        OracleStrength::Weak => 2,
        OracleStrength::Smoke => 3,
        OracleStrength::Unknown => 4,
        OracleStrength::None => 5,
    }
}

/// True when a **single** related-test assertion is simultaneously a strong
/// exact oracle and aligned with the changed sink's identity.
///
/// Strength and alignment must come from the same assertion: an unaligned
/// strong oracle in one test must not be combined with a token-matching weak
/// assertion in another to suppress assertion-repair guidance. Token overlap
/// alone is also not sink identity — the asserted value must be bound to the
/// changed owner (the assertion calls the owner, or the test binds the
/// asserted receiver from an owner call), so a coincident `Ok(amount)` on an
/// unrelated receiver cannot claim an exact oracle. When identity cannot be
/// established the check fails closed and repair guidance is retained.
fn exact_oracle_aligns_with_sink(
    probe: &Probe,
    owner_name: Option<&str>,
    free_owner: bool,
    related_tests: &[(&TestSummary, RelationReason)],
    evidence: &ClassifiedProbeEvidence,
) -> bool {
    let Some(sink) = evidence
        .flow_sinks
        .iter()
        .find(|sink| sink_kind_corresponds(&probe.family, &sink.kind))
    else {
        return false;
    };
    // #9175: a row whose relation the reveal pass refused to credit (a
    // name-only relation while another related test reaches the owner) may
    // be retained for display but cannot align an exact oracle either.
    let credits = oracle_crediting_relations(related_tests);
    evidence.related_tests.iter().any(|related| {
        let Some(oracle) = related.oracle.as_deref() else {
            return false;
        };
        if related.oracle_strength != OracleStrength::Strong {
            return false;
        }
        let Some((test, reason)) = related_tests
            .iter()
            .find(|(summary, _)| summary.name == related.name)
        else {
            // Without the test body the asserted value cannot be bound to the
            // changed owner; fail closed instead of crediting token overlap.
            return false;
        };
        if !credits(*reason) {
            return false;
        }
        oracle_text_aligns_with_sink(
            &probe.expression,
            &sink.kind,
            &sink.text,
            oracle,
            owner_name,
            test.body.as_str(),
            free_owner,
        )
    })
}

/// #1726 review: the guard producer accepts a strong assertion in any
/// owner-calling test, so a strong assertion on an unrelated value
/// could take the limitation. The consumer additionally requires the
/// strong assertion to mention an identifier bound from an owner call
/// (the same owner-bound authority `oracle_binds_sink_identity`
/// applies to value sinks), so only an observer of the owner result
/// withholds the prescription. A directly asserted owner call with no
/// `let` binding stays fail-closed and keeps its repair.
pub(super) fn bounded_error_guard_limitation(
    context: &ProbeContext<'_>,
    sinks: &[FlowSinkFact],
    syntax: &OwnerPinSyntax,
) -> Option<String> {
    let owner = context.owner_fn?;
    let free_owner = owner.impl_context == crate::analysis::facts::FunctionImplContext::Free;
    let observes = if context.probe.family == ProbeFamily::Predicate {
        strong_assertion_observes_owner_result(
            &context.related_tests,
            Some(&owner.name),
            free_owner,
        )
    } else {
        context.related_tests.iter().any(|(test, relation)| {
            relation.establishes_reach(true)
                && bound_identifiers_from_owner_calls(&test.body, &owner.name, free_owner)
                    .iter()
                    .any(|binding| {
                        test.assertions.iter().any(|assertion| {
                            assertion.strength == OracleStrength::Strong
                                && contains_identifier(&assertion.text, binding)
                        }) && crate::analysis::classify::current_unwrapped_error_binding(
                            test,
                            binding,
                            owner,
                            context.index,
                            syntax,
                        )
                    })
        })
    };
    observes.then(|| {
        unresolved_guard_error_edge(
            context.probe,
            Some(owner),
            &context.related_test_summaries(),
            sinks,
            context.helper_chain.as_ref(),
            context.index,
        )
    })?
}

fn strong_assertion_observes_owner_result(
    related_tests: &[(&TestSummary, RelationReason)],
    owner_name: Option<&str>,
    free_owner: bool,
) -> bool {
    let Some(owner_name) = owner_name else {
        return false;
    };
    related_tests.iter().any(|(test, _)| {
        let bound = bound_identifiers_from_owner_calls(&test.body, owner_name, free_owner);
        test.assertions.iter().any(|assertion| {
            assertion.strength == OracleStrength::Strong
                && bound
                    .iter()
                    .any(|name| contains_identifier(&assertion.text, name))
        })
    })
}

fn sink_kind_corresponds(family: &ProbeFamily, kind: &FlowSinkKind) -> bool {
    matches!(
        (family, kind),
        (ProbeFamily::ReturnValue, FlowSinkKind::ReturnValue)
            // A return-value companion probe on an `Err(...)` change observes
            // the error-variant sink, not a plain return value; alignment must
            // pin that variant exactly (RIPR-SPEC-0106).
            | (ProbeFamily::ReturnValue, FlowSinkKind::ErrorVariant)
            | (ProbeFamily::ErrorPath, FlowSinkKind::ErrorVariant)
            | (ProbeFamily::FieldConstruction, FlowSinkKind::StructField)
    )
}

fn oracle_text_aligns_with_sink(
    probe_expression: &str,
    sink_kind: &FlowSinkKind,
    sink_text: &str,
    oracle: &str,
    owner_name: Option<&str>,
    test_body: &str,
    free_owner: bool,
) -> bool {
    match sink_kind {
        // Error-variant sinks are aligned when the assertion pins the exact
        // error variant constructed by the changed expression: the variant
        // path is the sink identity, so a shared enum qualifier token alone
        // cannot align.
        FlowSinkKind::ErrorVariant => exact_error_variant(probe_expression)
            .is_some_and(|variant| contains_token_sequence(oracle, &qualified_tokens(&variant))),
        // Value and field sinks have no self-identifying path inside the
        // oracle: token overlap alone accepts `assert_eq!(other, Ok(amount))`
        // for an unrelated `other`. Require the asserted value to be bound to
        // the changed owner before crediting alignment.
        FlowSinkKind::ReturnValue | FlowSinkKind::StructField => {
            let sink_tokens = semantic_tokens(sink_text);
            // A sink with no identifier tokens (a bare literal such as "0")
            // asserts nothing about the changed value; the vacuous `.all`
            // must not credit alignment on an owner-bound literal.
            !sink_tokens.is_empty()
                && sink_tokens
                    .iter()
                    .all(|token| contains_identifier(oracle, token))
                && oracle_binds_sink_identity(oracle, test_body, owner_name, free_owner)
        }
        _ => false,
    }
}

/// Bounded sink-identity binding for value and field sinks.
///
/// A value assertion observes the changed sink only when the asserted value is
/// bound to the changed owner's result. Two bounded signals count:
/// - the assertion text itself calls the owner
///   (`assert_eq!(calculate(5), ...)`); or
/// - the test body binds the asserted identifier from an owner call
///   (`let result = calculate(5); ... assert_eq!(result, ...)`).
///
/// The check fails closed: without an owner name, without a test body, or
/// without such a binding, alignment is not credited and the repair guidance
/// is retained (RIPR-SPEC-0001; AGENTS.md: align on entity identity, not
/// token coincidence).
pub(in crate::analysis) fn oracle_binds_sink_identity(
    oracle: &str,
    test_body: &str,
    owner_name: Option<&str>,
    free_owner: bool,
) -> bool {
    let Some(owner_name) = owner_name else {
        return false;
    };
    if text_calls_owner(oracle, owner_name, free_owner) {
        return true;
    }
    bound_identifiers_from_owner_calls(test_body, owner_name, free_owner)
        .iter()
        .any(|name| contains_identifier(oracle, name))
}

/// True when `text` contains `owner_name` immediately followed by `(` with a
/// non-identifier character before it. Delegates to the shared
/// `body_contains_owner_call` boundary authority so oracle text and test
/// bodies apply the same owner-call rule.
///
/// A free-function owner (`free_owner`) cannot be reached by receiver-call
/// syntax: `other.tax(100)` selects a method or field of another value, so
/// only a bare or module-qualified call counts (#17998). A method owner keeps
/// the receiver-permissive rule, because `ledger.apply(5)` is the only way a
/// test can call `Ledger::apply`.
fn text_calls_owner(text: &str, owner_name: &str, free_owner: bool) -> bool {
    if free_owner {
        return !owner_call_starts(&mask_comments_and_strings(text), owner_name, true).is_empty();
    }
    body_contains_owner_call(text, owner_name)
}

/// Byte offsets in `masked` of calls that can run the owner. With
/// `free_owner` only a call spelled so that it can denote a module-level
/// function counts; otherwise any `name(` at an identifier boundary does.
/// Property-macro internals are not calls the test makes.
fn owner_call_starts(masked: &str, owner_name: &str, free_owner: bool) -> Vec<usize> {
    if owner_name.is_empty() {
        return Vec::new();
    }
    let opaque = crate::analysis::extract::property_macros::opaque_property_macros(masked);
    masked
        .match_indices(owner_name)
        .map(|(at, _)| at)
        .filter(|at| !opaque.iter().any(|item| item.range.contains(at)))
        .filter(|&at| {
            if free_owner {
                return is_free_function_call_at(masked, at, owner_name);
            }
            let before_ok = at == 0
                || !masked
                    .as_bytes()
                    .get(at - 1)
                    .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
            let after = at + owner_name.len();
            before_ok
                && masked
                    .get(after..)
                    .is_some_and(|tail| tail.trim_start().starts_with('('))
        })
        .collect()
}

/// Identifiers bound only to owner results in `body`. A `let <ident> = ...`
/// whose initializer (to the next `;`) calls `owner_name` binds the name; the
/// name is dropped when the body binds it through a covered non-owner form:
/// another `let` of the same name, a destructuring pattern that mentions it,
/// a `for` loop variable, a plain `<ident> = ...` reassignment, a field write
/// (`<ident>.0 = ...`) or a `&mut <ident>` borrow. The scan is
/// position-blind, so each covered rebinding fails closed (RIPR-SPEC-0001): an
/// assertion after `let amount = tax(100); let amount = 0;` is not credited as
/// observing `tax`. Uppercase single-name patterns (`let Some(x) = ...`) and
/// tuple destructuring cannot name an owner result, so they only shadow.
fn bound_identifiers_from_owner_calls(
    body: &str,
    owner_name: &str,
    free_owner: bool,
) -> Vec<String> {
    fn record_pattern_bindings(pattern: &str, events: &mut Vec<(String, bool)>) {
        // In a struct pattern `field: binding` only the name after the colon is
        // bound; the field label is not a shadow. Classify each occurrence by
        // its own position. `let` and `for` share this rule.
        let pattern_bytes = pattern.as_bytes();
        let mut brackets = Vec::new();
        let mut index = 0;
        while index < pattern_bytes.len() {
            if !is_ident_byte(pattern_bytes[index]) {
                match pattern_bytes[index] {
                    b'(' | b'[' | b'{' => brackets.push(pattern_bytes[index]),
                    b')' | b']' | b'}' => {
                        brackets.pop();
                    }
                    _ => {}
                }
                index += 1;
                continue;
            }
            let start = index;
            while index < pattern_bytes.len() && is_ident_byte(pattern_bytes[index]) {
                index += 1;
            }
            let word = &pattern[start..index];
            if matches!(word, "mut" | "ref") {
                continue;
            }
            let after_word = pattern[index..].trim_start();
            let label = brackets.last() == Some(&b'{')
                && after_word.starts_with(':')
                && !after_word.starts_with("::");
            if !label {
                events.push((word.to_string(), false));
            }
        }
    }
    /// The part of `text` that belongs to one statement or match arm: it stops
    /// at `;` or `,` outside brackets, or at an unmatched closing bracket, so
    /// a block-tail `amount = 0 }` does not swallow the code after it.
    fn statement_prefix(text: &str) -> &str {
        let mut depth = 0usize;
        for (index, byte) in text.bytes().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    if depth == 0 {
                        return &text[..index];
                    }
                    depth -= 1;
                }
                b';' | b',' if depth == 0 => return &text[..index],
                _ => {}
            }
        }
        text
    }
    /// End of a wildcard declaration's pattern and optional type, before its
    /// initializer or terminating semicolon. Generic commas and associated
    /// type equalities belong to the type, not to value-binding syntax.
    fn wildcard_pattern_end(text: &str) -> Option<usize> {
        let bytes = text.as_bytes();
        let mut brackets = Vec::new();
        for (index, &byte) in bytes.iter().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => brackets.push(byte),
                b')' | b']' | b'}' => {
                    let open = match byte {
                        b')' => b'(',
                        b']' => b'[',
                        _ => b'{',
                    };
                    if brackets.pop() != Some(open) {
                        return None;
                    }
                }
                // Nested non-angle groups already protect their contents;
                // `<`/`>` inside a const expression need not balance.
                b'<' if brackets.last().is_none_or(|open| *open == b'<') => {
                    brackets.push(byte);
                }
                b'>' if brackets.last() == Some(&b'<')
                    && index.checked_sub(1).and_then(|at| bytes.get(at)) != Some(&b'-') =>
                {
                    brackets.pop();
                }
                b'=' | b';' if brackets.is_empty() => return Some(index),
                _ => {}
            }
        }
        None
    }
    /// Whether an initializer's value is the owner's result. A block whose
    /// statements precede its tail (`{ tax(2); 0 }`, or one cut at its first
    /// `;`) cannot be read as the owner's value, so it fails closed. So do a
    /// control-flow initializer (`match tax(2) { _ => 0 }`) and an owner call
    /// nested in a tuple, array or block (`(tax(2), 0).1`): the bound value is
    /// then a projection, not the owner's result (#17998). Deliberately
    /// dropped missed-credit shapes: `{ tax(2) }` (a block initializer) and
    /// `[tax(2)]` (an array initializer) are no longer read as the owner's
    /// result; a genuine wrapper projection stays `weakly_exposed` rather than
    /// risking a false `exposed`.
    fn value_from_owner(initializer: &str, owner_name: &str, free_owner: bool) -> bool {
        let opens = initializer.matches(['(', '[', '{']).count();
        let closes = initializer.matches([')', ']', '}']).count();
        if opens != closes || initializer.contains(';') {
            return false;
        }
        let head = initializer.trim_start();
        let first_word: String = head
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
            .collect();
        if matches!(
            first_word.as_str(),
            "match" | "if" | "loop" | "while" | "for" | "unsafe" | "async" | "move"
        ) || head.starts_with(['{', '|'])
        {
            return false;
        }
        owner_call_starts(initializer, owner_name, free_owner)
            .into_iter()
            .any(|at| !call_nested_in_projecting_group(initializer, at))
    }
    /// Whether the call at `at` sits inside a tuple, array literal or block,
    /// whose value is not the call's value.
    fn call_nested_in_projecting_group(text: &str, at: usize) -> bool {
        let bytes = text.as_bytes();
        let mut open: Vec<usize> = Vec::new();
        for (index, &byte) in bytes[..at].iter().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => open.push(index),
                b')' | b']' | b'}' => {
                    open.pop();
                }
                _ => {}
            }
        }
        open.into_iter().any(|start| {
            let preceding = text[..start].trim_end().as_bytes().last().copied();
            let after_name_or_macro = preceding.is_some_and(|byte| {
                is_ident_byte(byte) || matches!(byte, b'!' | b'>' | b')' | b']')
            });
            match bytes[start] {
                // A call's argument list or a macro body consumes the value.
                _ if after_name_or_macro && bytes[start] != b'{' => false,
                b'(' => group_has_top_level_comma(&text[start..]),
                _ => true,
            }
        })
    }
    /// Whether the bracket group opening `group` holds a top-level comma.
    fn group_has_top_level_comma(group: &str) -> bool {
        let mut depth = 0usize;
        for byte in group.bytes() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return false;
                    }
                }
                b',' if depth == 1 => return true,
                _ => {}
            }
        }
        false
    }
    // Quoted text and comments are not code: mask them before every scan.
    let masked = crate::analysis::extract::mask::mask_comments_and_strings(body);
    let body = masked.as_str();
    let bytes = body.as_bytes();
    // Every binding event: (name, initializer calls the owner).
    let mut events: Vec<(String, bool)> = Vec::new();
    let mut wildcard_patterns = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = body[cursor..].find("let ") {
        let start = cursor + offset;
        cursor = start + "let ".len();
        if start > 0 && is_ident_byte(bytes[start - 1]) {
            continue;
        }
        // A wildcard binds no value name. Skip it before scanning the type:
        // `let _: amount = ...` must not shadow a local named `amount`, even
        // when an array type's semicolon precedes the initializer delimiter.
        if body[cursor..]
            .trim_start()
            .strip_prefix('_')
            .is_some_and(|tail| tail.trim_start().starts_with(['=', ':', ';']))
        {
            // The later reassignment scan must also ignore type names here,
            // without ignoring writes inside the discarded initializer.
            if let Some(pattern_end) = wildcard_pattern_end(&body[cursor..]) {
                wildcard_patterns.push(cursor..cursor + pattern_end);
            }
            continue;
        }
        let Some(assign) = body[cursor..].find('=') else {
            continue;
        };
        let Some(terminator) = body[cursor..].find(';') else {
            continue;
        };
        if assign >= terminator {
            // A type annotation may contain the first semicolon, for example
            // `[u8; 3]`. The binding still exists even though the initializer
            // delimiter has not appeared yet.
            record_pattern_bindings(&body[cursor..cursor + terminator], &mut events);
            continue;
        }
        let pattern = &body[cursor..cursor + assign];
        let initializer = &body[cursor + assign + 1..cursor + terminator];
        let words: Vec<&str> = pattern
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .filter(|word| !word.is_empty() && !matches!(*word, "mut" | "ref"))
            .collect();
        let simple = words.first().copied().filter(|name| {
            let head = pattern.trim_start();
            let head = head
                .strip_prefix("mut ")
                .or_else(|| head.strip_prefix("ref "))
                .unwrap_or(head)
                .trim_start();
            head.starts_with(name)
                && !name
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_uppercase())
                && !head[name.len()..].trim_start().starts_with(['(', '{', '@'])
                && !head[name.len()..].trim_start().starts_with("::")
        });
        match simple {
            Some(name) => events.push((
                name.to_string(),
                value_from_owner(initializer, owner_name, free_owner),
            )),
            None => record_pattern_bindings(pattern, &mut events),
        }
    }
    // A `for <pattern> in` loop variable and a plain `<ident> = ...`
    // reassignment rebind a name too.
    let mut rest = body;
    while let Some(offset) = rest.find("for ") {
        let after = &rest[offset + "for ".len()..];
        let word_start = offset == 0 || !is_ident_byte(rest.as_bytes()[offset - 1]);
        if word_start && let Some(end) = after.find(" in ") {
            record_pattern_bindings(&after[..end], &mut events);
        }
        rest = after;
    }
    let candidates: Vec<String> = events
        .iter()
        .filter(|(_, from_owner)| *from_owner)
        .map(|(name, _)| name.clone())
        .collect();
    for name in &candidates {
        let mut from = 0;
        while let Some(found) = body[from..].find(name.as_str()) {
            let at = from + found;
            from = at + name.len();
            let before_ok = at == 0 || !is_ident_byte(bytes[at - 1]);
            let after_ok = from >= bytes.len() || !is_ident_byte(bytes[from]);
            if !(before_ok && after_ok) {
                continue;
            }
            if wildcard_patterns
                .iter()
                .any(|pattern| pattern.contains(&at))
            {
                continue;
            }
            let tail = body[from..].trim_start();
            // `&mut name` lets the callee overwrite it, and `name.0 = ..` /
            // `name.field = ..` rewrites part of it: neither is still the
            // owner's result.
            let head = body[..at].trim_end();
            if head.ends_with("&mut") {
                events.push((name.clone(), false));
                continue;
            }
            if at > 0 && bytes[at - 1] == b'.' {
                // `other.name`: a field label, not the local.
                continue;
            }
            let binds_here =
                head.ends_with("let") || head.ends_with("mut") || head.ends_with("ref");
            if !binds_here
                && (closure_parameter_at(body, at, from)
                    || (match_arm_pattern_at(body, from) && !occurrence_in_arm_body(body, at))
                    || destructuring_assignment_at(body, from))
            {
                // A closure parameter, a match-arm binding and a destructuring
                // assignment each rebind the name to something that is not the
                // owner's result (#17998).
                events.push((name.clone(), false));
                continue;
            }
            if tail.starts_with(['.', '[']) {
                // `name.0 = ..`, `name[0] = ..`, `name.a.b -= ..`: walk the
                // field and index path, then look for a plain or compound
                // assignment operator. A mutating method call on the path
                // (`name.clear()`, `name.push(..)`) rewrites the value too.
                let mut after_field = tail;
                let mut segments = 0usize;
                let mut mutated = false;
                loop {
                    if let Some(field) = after_field.strip_prefix('.') {
                        let field_end = field
                            .find(|character: char| {
                                !character.is_ascii_alphanumeric() && character != '_'
                            })
                            .unwrap_or(field.len());
                        if field_end == 0 {
                            break;
                        }
                        let method = &field[..field_end];
                        after_field = field[field_end..].trim_start();
                        if after_field.starts_with('(') && is_mutating_method(method) {
                            mutated = true;
                        }
                    } else if after_field.starts_with('[') {
                        let mut depth = 0usize;
                        let mut close = None;
                        for (index, byte) in after_field.bytes().enumerate() {
                            match byte {
                                b'[' => depth += 1,
                                b']' => {
                                    depth -= 1;
                                    if depth == 0 {
                                        close = Some(index);
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        let Some(close) = close else {
                            break;
                        };
                        after_field = after_field[close + 1..].trim_start();
                    } else {
                        break;
                    }
                    segments += 1;
                }
                const COMPOUND: [&str; 10] =
                    ["+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "<<=", ">>="];
                let plain = after_field.starts_with('=')
                    && !after_field.starts_with("==")
                    && !after_field.starts_with("=>");
                let compound = COMPOUND.iter().any(|op| after_field.starts_with(op));
                if mutated || (segments > 0 && (plain || compound)) {
                    events.push((name.clone(), false));
                }
                continue;
            }
            // `=` or a compound assignment (`+=`, `<<=`, ...); comparisons
            // (`==`, `<=`, `>=`, `!=`) and `=>` are not rebindings.
            let operator = ["<<", ">>"]
                .iter()
                .find(|operator| tail.starts_with(**operator))
                .map_or_else(
                    || usize::from(tail.starts_with(['+', '-', '*', '/', '%', '&', '|', '^'])),
                    |operator| operator.len(),
                );
            let assign = &tail[operator..];
            if !assign.starts_with('=') || assign.starts_with("==") || assign.starts_with("=>") {
                continue;
            }
            if head.ends_with("let") || head.ends_with("mut") || head.ends_with("ref") {
                continue;
            }
            let initializer = statement_prefix(&assign[1..]);
            events.push((
                name.clone(),
                value_from_owner(initializer, owner_name, free_owner),
            ));
        }
    }
    let mut bound: Vec<String> = Vec::new();
    for name in candidates {
        if bound.contains(&name) {
            continue;
        }
        if events
            .iter()
            .all(|(event, from_owner)| *event != name || *from_owner)
        {
            bound.push(name);
        }
    }
    bound
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Method names that mutate their receiver in place. A call on a candidate
/// name through one of these leaves it holding something other than the
/// owner's result (#17998); the list is deliberately closed and any `*_mut`
/// accessor counts.
fn is_mutating_method(method: &str) -> bool {
    method.ends_with("_mut")
        || matches!(
            method,
            "clear"
                | "push"
                | "push_str"
                | "push_back"
                | "push_front"
                | "pop"
                | "pop_back"
                | "pop_front"
                | "insert"
                | "remove"
                | "swap_remove"
                | "truncate"
                | "extend"
                | "extend_from_slice"
                | "append"
                | "drain"
                | "retain"
                | "dedup"
                | "sort"
                | "sort_by"
                | "sort_by_key"
                | "sort_unstable"
                | "reverse"
                | "swap"
                | "take"
                | "replace"
                | "resize"
                | "fill"
                | "split_off"
                | "set"
                | "entry"
                | "get_or_insert"
                | "get_or_insert_with"
                | "insert_str"
                | "extend_from_within"
                | "sort_unstable_by"
                | "sort_unstable_by_key"
                | "dedup_by"
                | "dedup_by_key"
                | "retain_mut"
                | "rotate_left"
                | "rotate_right"
        )
}

/// End of the run of bytes in `text[from..]` that satisfy `allowed`.
fn run_end(text: &str, from: usize, allowed: impl Fn(u8) -> bool) -> usize {
    text.as_bytes()[from..]
        .iter()
        .position(|byte| !allowed(*byte))
        .map_or(text.len(), |offset| from + offset)
}

/// The occurrence at `at..from` is a closure parameter: a `|`-delimited
/// parameter list opens before it and closes after it.
fn closure_parameter_at(text: &str, at: usize, from: usize) -> bool {
    let pattern_byte = |byte: u8| is_ident_byte(byte) || b" \t\r\n,()[]:&".contains(&byte);
    let close = run_end(text, from, pattern_byte);
    if !text[close..].starts_with('|') || text[close..].starts_with("||") {
        return false;
    }
    let mut open = at;
    while open > 0 && pattern_byte(text.as_bytes()[open - 1]) {
        open -= 1;
    }
    if open == 0
        || text.as_bytes()[open - 1] != b'|'
        || (open >= 2 && text.as_bytes()[open - 2] == b'|')
    {
        return false;
    }
    // `a | name | b` is a bitwise or; a parameter list follows an opener.
    let before = text[..open - 1].trim_end();
    before.is_empty()
        || before.ends_with(['(', ',', '=', '{', ';', '['])
        || before.ends_with("move")
        || before.ends_with("async")
}

/// The occurrence at `at` sits in the body of an earlier match arm
/// (`Some(_) => assert_eq!(name, 90), None => ..`), not in an arm head, so a
/// later arm's `=>` says nothing about it (#18365). Scans backward level by
/// level: an arrow reached with no `,` or `}` at its level in between is the
/// arrow of the arm that holds the occurrence. A `,` or `}` first means an arm
/// boundary sits between, so the occurrence is in a head. The scan never
/// leaves the innermost enclosing `{`, so the first arm head of a nested match
/// is not mistaken for the outer arm's body. Anything unproven (no arrow found)
/// is not a body, which keeps the caller's rebinding rule.
fn occurrence_in_arm_body(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    let mut index = at;
    let mut boundary_at_level = false;
    while index > 0 {
        let byte = bytes[index - 1];
        match byte {
            b'>' if index >= 2 && bytes[index - 2] == b'=' => {
                return !boundary_at_level && plain_code_span(text, index - 2, at);
            }
            b')' | b']' | b'}' => {
                if byte == b'}' {
                    boundary_at_level = true;
                }
                let mut depth = 1usize;
                index -= 1;
                while index > 0 && depth > 0 {
                    match bytes[index - 1] {
                        b')' | b']' | b'}' => depth += 1,
                        b'(' | b'[' | b'{' => depth -= 1,
                        _ => {}
                    }
                    index -= 1;
                }
                continue;
            }
            b'(' | b'[' => boundary_at_level = false,
            // An unclosed `{` ends the scan: the occurrence is the start of
            // that block. Only a block arm body (`=> {`) counts as a body; a
            // match block, so the first arm head of a (nested) match, or any
            // other block stays unproven so an outer arm's `=>` is never
            // reached.
            b'{' => {
                return !boundary_at_level
                    && text[..index - 1].trim_end().ends_with("=>")
                    && plain_code_span(text, index - 1, at);
            }
            b',' => boundary_at_level = true,
            _ => {}
        }
        index -= 1;
    }
    false
}

/// The scanned span, from the start of the line holding the arrow or brace at
/// `from` up to the occurrence at `at`, holds no comment, string or char
/// literal, whose `=>` or unbalanced bracket could fake an arm boundary. A span
/// that does is unproven, so the arm-body scan fails closed (#18365 review).
fn plain_code_span(text: &str, from: usize, at: usize) -> bool {
    let line_start = text[..from].rfind('\n').map_or(0, |newline| newline + 1);
    let span = &text[line_start..at];
    !(span.contains("//") || span.contains("/*") || span.contains('"') || span.contains('\''))
}

/// The occurrence ending at `from` sits in a match-arm pattern (`Some(name)
/// =>`, `A | name if guard =>`), which binds the name afresh.
fn match_arm_pattern_at(text: &str, from: usize) -> bool {
    let pattern_byte = |byte: u8| is_ident_byte(byte) || b" \t\r\n,()[]:&|@.".contains(&byte);
    let end = run_end(text, from, pattern_byte);
    if text[end..].starts_with("=>") {
        return true;
    }
    // A guard (`Some(name) if name > 1 =>`) ends the pattern run early; the
    // arrow follows within the same arm head.
    let run = &text[from..end];
    let guarded = run
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .any(|word| word == "if");
    guarded
        && text[from..]
            .find(['{', ';', '='])
            .is_some_and(|stop| text[from + stop..].starts_with("=>"))
}

/// The occurrence ending at `from` is a target of a destructuring assignment
/// (`(name, other) = ..`, `[name, ..] = ..`): a comma or closing bracket
/// separates it from a single `=`.
fn destructuring_assignment_at(text: &str, from: usize) -> bool {
    let pattern_byte = |byte: u8| is_ident_byte(byte) || b" \t\r\n,()[]:&.".contains(&byte);
    let end = run_end(text, from, pattern_byte);
    text[from..end].contains([',', ')', ']'])
        && text[end..].starts_with('=')
        && !text[end..].starts_with("==")
        && !text[end..].starts_with("=>")
}

fn semantic_tokens(text: &str) -> Vec<String> {
    text.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|token| !token.is_empty())
        .filter(|token| {
            token
                .chars()
                .any(|character| character.is_ascii_alphabetic())
        })
        .map(str::to_string)
        .collect()
}

fn contains_identifier(text: &str, token: &str) -> bool {
    text.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .any(|candidate| candidate == token)
}

fn qualified_tokens(text: &str) -> Vec<String> {
    text.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

fn contains_token_sequence(text: &str, expected: &[String]) -> bool {
    if expected.is_empty() {
        return false;
    }
    let actual = qualified_tokens(text);
    actual
        .windows(expected.len())
        .any(|window| window == expected)
}

/// The next step for a gap whose oracle rests on a refused assertion.
fn refused_assertion_next_step(
    note: Option<&AssertionRefusalNote>,
    macro_name: &str,
    subject: &str,
) -> String {
    let macro_name = note.map_or(macro_name, |note| note.macro_name.as_str());
    let standard_macro = if macro_name.is_empty() {
        "the intended standard assertion macro".to_string()
    } else {
        format!("the standard `{macro_name}!`")
    };
    match note {
        // #19186: the test itself cannot pass, whatever the owner returns.
        Some(note) if note.calls_owner && note.is_always_failing => format!(
            "ripr did not credit the {}; the \"not credited\" note says why. Remove or fix the statement that fails on every run so the test can pass when the owner is right.",
            note.location
        ),
        Some(note) if note.calls_owner && note.is_analyzer_limit => {
            if crate::domain::guard_refusal_kind(&note.reason)
                == Some(crate::domain::GuardRefusalKind::ValueGuard)
            {
                format!(
                    "ripr did not credit the {}; the \"not credited\" note says why. If the assertion runs on the executed path, this is a static limit, not a missing test: confirm with a real mutation run. Otherwise move the check onto a path that always runs.",
                    note.location
                )
            } else {
                format!(
                    "ripr did not credit the {}; the \"not credited\" note says why. If that assertion does run as the standard macro, this is a static limit, not a missing test: confirm with a real mutation run. Otherwise move the check onto a path that always runs.",
                    note.location
                )
            }
        }
        // #6903: an ignored, cfg-off, conditional or rebound assertion is
        // not a limit of ripr's reading, so offering a static-limit
        // reading would let the reader dismiss a real gap.
        Some(note) if note.calls_owner => {
            if crate::domain::guard_refusal_kind(&note.reason).is_some() {
                format!(
                    "ripr did not credit the {}; the \"not credited\" note says why. That shape can keep the assertion from checking the change: move the check before the conditional return or onto a path that always runs.",
                    note.location
                )
            } else {
                format!(
                    "ripr did not credit the {}; the \"not credited\" note says why. That shape can keep the assertion from checking the change, so this is not a static limit: make the check run on every default test run, as {standard_macro}, in a test expected to pass.",
                    note.location
                )
            }
        }
        _ => format!(
            "Establish that the test is collected and enabled, that the assertion runs on its executed path, and that it resolves to the intended standard macro, then check the {subject}."
        ),
    }
}

#[cfg(test)]
mod tests;
