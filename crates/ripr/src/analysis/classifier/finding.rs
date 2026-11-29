use super::evidence::{AssertionRefusalNote, ClassifiedProbeEvidence};
use crate::analysis::classify::{
    ASSERTION_CONTEXT_UNESTABLISHED, CallTarget, OwnerPinSyntax, ProbeContext,
    body_contains_owner_call, bool_owner_exact_result_next_step, ensure_unknown_stop_reason,
    exact_error_variant, exact_oracle_gap_next_step, is_partial_eq_method, missing_evidence,
    oracle_crediting_relations, recommended_next_step, recommended_next_step_with_boundary,
    shared_owner_call_identity, stop_reasons, unresolved_guard_error_edge,
    wrapper_error_seam_expression,
};

/// #1579: repair assignment for a changed error return behind a
/// boolean guard the analyzer cannot carry the producing expression
/// through. It must not prescribe a boundary or error-assertion test
/// the suite already contains; the typed limitation names the guard
/// edge static analysis cannot establish, deferring the
/// discrimination verdict to real mutation testing.
pub(in crate::analysis) const ERROR_RETURN_GUARD_UNRESOLVED_NEXT_STEP: &str = "Typed static limitation (rust_value_propagation_unresolved): ripr cannot statically resolve the changed error return's producing expression through the boolean guard, so it does not prescribe a boundary or error-assertion test the suite may already contain. Verify via real mutation testing whether the exact observer discriminates the producing expression.";
use crate::analysis::rust_index::TestSummary;
use crate::domain::*;
use crate::value_origins::LocatedActivationEvidence as ActivationEvidence;
use std::collections::BTreeSet;
use std::path::PathBuf;

const STATIC_UNKNOWN_UNREACHED_NEXT_STEP: &str = "No static test path reaches this change; a test may still reach it through paths ripr cannot follow.";
const PROXIMITY_ONLY_INSPECTION_NEXT_STEP: &str = "The indexed related tests do not establish a call to the changed owner. Inspect existing tests, doctests and examples before changing assertions; they may already constrain the changed behavior. Add or strengthen a test only if that inspection finds a gap.";
/// The same inspection step when the finding's own missing-check line says no
/// boundary input was detected (#10978): the step names that missing input
/// instead of leaving the two lines to read as unrelated.
const PROXIMITY_ONLY_BOUNDARY_INSPECTION_NEXT_STEP: &str = "The indexed related tests do not establish a call to the changed owner, and no test input that exercises the changed condition was detected. Inspect existing tests, doctests and examples for a call whose input makes that condition both true and false before changing assertions; add a test only if that inspection finds none.";
const NO_BOUNDARY_INPUT_MISSING: &str = "No detected boundary input for the changed predicate";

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
                && !context
                    .index
                    .functions()
                    .iter()
                    .any(|function| function.name == owner.name && function.id != owner.id)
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
    } else if class == ExposureClass::NoStaticPath && context.unmounted_build_script {
        Some(crate::domain::BUILD_SCRIPT_NO_STATIC_PATH_NEXT_STEP.to_string())
    } else {
        recommended_next_step_with_boundary(
            context.probe,
            &class,
            context.owner_assertion_shaped,
            &stop_reasons,
            // #10622: infection `yes` means a related test already supplies
            // the changed boundary input; only the oracle is weak.
            boundary_input_observed_with_weak_oracle(
                &class,
                &context.probe.family,
                &evidence.infect,
                &evidence.discriminate,
                &related_tests,
                &stop_reasons,
            ),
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
    let observes = if context.probe.family == ProbeFamily::Predicate {
        strong_assertion_observes_owner_result(&context.related_tests, Some(&owner.name))
    } else {
        context.related_tests.iter().any(|(test, relation)| {
            relation.establishes_reach(true)
                && bound_identifiers_from_owner_calls(&test.body, &owner.name)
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
) -> bool {
    let Some(owner_name) = owner_name else {
        return false;
    };
    related_tests.iter().any(|(test, _)| {
        let bound = bound_identifiers_from_owner_calls(&test.body, owner_name);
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
                && oracle_binds_sink_identity(oracle, test_body, owner_name)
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
) -> bool {
    let Some(owner_name) = owner_name else {
        return false;
    };
    if text_calls_owner(oracle, owner_name) {
        return true;
    }
    bound_identifiers_from_owner_calls(test_body, owner_name)
        .iter()
        .any(|name| contains_identifier(oracle, name))
}

/// True when `text` contains `owner_name` immediately followed by `(` with a
/// non-identifier character before it. Delegates to the shared
/// `body_contains_owner_call` boundary authority so oracle text and test
/// bodies apply the same owner-call rule.
fn text_calls_owner(text: &str, owner_name: &str) -> bool {
    body_contains_owner_call(text, owner_name)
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
fn bound_identifiers_from_owner_calls(body: &str, owner_name: &str) -> Vec<String> {
    fn is_ident_byte(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || byte == b'_'
    }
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
    /// `;`) cannot be read as the owner's value, so it fails closed.
    fn value_from_owner(initializer: &str, owner_name: &str) -> bool {
        let opens = initializer.matches(['(', '[', '{']).count();
        let closes = initializer.matches([')', ']', '}']).count();
        opens == closes && !initializer.contains(';') && text_calls_owner(initializer, owner_name)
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
            Some(name) => {
                events.push((name.to_string(), value_from_owner(initializer, owner_name)))
            }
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
            if tail.starts_with('.') {
                // `name.0 = ..`, `name.a.b -= ..`: walk the field path, then
                // look for a plain or compound assignment operator.
                let mut after_field = tail;
                let mut segments = 0usize;
                while let Some(field) = after_field.strip_prefix('.') {
                    let field_end = field
                        .find(|character: char| {
                            !character.is_ascii_alphanumeric() && character != '_'
                        })
                        .unwrap_or(field.len());
                    if field_end == 0 {
                        break;
                    }
                    after_field = field[field_end..].trim_start();
                    segments += 1;
                }
                const COMPOUND: [&str; 10] =
                    ["+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "<<=", ">>="];
                let plain = after_field.starts_with('=')
                    && !after_field.starts_with("==")
                    && !after_field.starts_with("=>");
                let compound = COMPOUND.iter().any(|op| after_field.starts_with(op));
                if segments > 0 && (plain || compound) {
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
            events.push((name.clone(), value_from_owner(initializer, owner_name)));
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
mod tests {
    use super::{
        ActivationEvidence, Unconfirmed, annotate_related_test_misses,
        bound_identifiers_from_owner_calls, exact_oracle_aligns_with_sink,
        mark_ok_only_pins_not_observing, oracle_binds_sink_identity, oracle_text_aligns_with_sink,
        sink_kind_corresponds, strong_assertion_observes_owner_result,
        swaps_one_error_variant_for_another,
    };
    use crate::analysis::classifier::evidence::ClassifiedProbeEvidence;
    use crate::analysis::rust_index::TestSummary;
    use crate::domain::{
        Confidence, DeltaKind, FlowSinkFact, FlowSinkKind, OracleKind, OracleStrength, Probe,
        ProbeFamily, ProbeId, RelatedTest, RelationReason, RevealEvidence, RiprEvidence,
        SourceLocation, StageEvidence, StageState, SymbolId,
    };
    use std::path::PathBuf;

    fn matched_row(name: &str, strength: OracleStrength) -> RelatedTest {
        RelatedTest {
            name: name.to_string(),
            file: PathBuf::from("tests/effects.rs"),
            line: 4,
            oracle: Some(format!("{name}_assertion")),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: strength,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }
    }

    #[test]
    fn exposed_marks_proximity_only_oracle_rows_as_no_call_path() {
        // #7642: on an exposed finding a matched oracle row linked by
        // proximity only never invokes the owner, so it must not render as
        // an unqualified oracle row next to the reaching test.
        let row = |name: &str, reason: Option<RelationReason>| RelatedTest {
            relation_reason: reason,
            ..matched_row(name, OracleStrength::Strong)
        };
        let mut rows = vec![
            row("reaches_owner", Some(RelationReason::DirectOwnerCall)),
            row(
                "sibling_asserts_elsewhere",
                Some(RelationReason::SameTestFile),
            ),
            row("named_after_owner", Some(RelationReason::OwnerNamedTest)),
            row(
                "assertion_target",
                Some(RelationReason::AssertionTargetAffinity),
            ),
            row("no_relation_recorded", None),
        ];
        annotate_related_test_misses(
            &mut rows,
            &crate::domain::ExposureClass::Exposed,
            true,
            &ProbeFamily::MatchArm,
            &ActivationEvidence::default(),
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        assert_eq!(
            rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
            vec![
                None,
                Some(crate::domain::RelatedTestMiss::NoCallPath),
                Some(crate::domain::RelatedTestMiss::NoCallPath),
                Some(crate::domain::RelatedTestMiss::NoCallPath),
                None,
            ]
        );
        // For an owner without a function, assertion-target affinity is how
        // the owner is observed, so that row keeps no miss; file proximity
        // still does not call the owner.
        let mut module_rows = vec![
            row(
                "sibling_asserts_elsewhere",
                Some(RelationReason::SameTestFile),
            ),
            row(
                "assertion_target",
                Some(RelationReason::AssertionTargetAffinity),
            ),
        ];
        annotate_related_test_misses(
            &mut module_rows,
            &crate::domain::ExposureClass::Exposed,
            false,
            &ProbeFamily::MatchArm,
            &ActivationEvidence::default(),
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        assert_eq!(
            module_rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
            vec![Some(crate::domain::RelatedTestMiss::NoCallPath), None,]
        );
    }

    #[test]
    fn exposed_keeps_unmatched_and_oracle_free_rows_unannotated() {
        // Rows reveal already annotated, and rows with no matched oracle,
        // keep their existing state: the pass annotates matched oracle rows
        // only.
        let mut rows = vec![
            RelatedTest {
                miss: Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
                miss_support: None,
                role: crate::domain::RelatedTestRole::ExaminedOnly,
                relation_reason: Some(RelationReason::SameTestFile),
                ..matched_row("examined_only", OracleStrength::None)
            },
            RelatedTest {
                oracle: None,
                relation_reason: Some(RelationReason::SameTestFile),
                ..matched_row("no_oracle_row", OracleStrength::None)
            },
        ];
        annotate_related_test_misses(
            &mut rows,
            &crate::domain::ExposureClass::StaticUnknown,
            true,
            &ProbeFamily::MatchArm,
            &ActivationEvidence::default(),
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        assert_eq!(
            rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
            vec![
                Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
                None,
            ]
        );
    }

    #[test]
    fn mixed_confirmation_marks_only_the_strongest_rows_unconfirmed() {
        // A strong unconfirmed oracle beside a medium mock that confirms:
        // only the strong row is established as unconfirmed.
        let mut rows = vec![
            matched_row("strong_exact", OracleStrength::Strong),
            matched_row("medium_mock", OracleStrength::Medium),
        ];
        annotate_related_test_misses(
            &mut rows,
            &crate::domain::ExposureClass::WeaklyExposed,
            true,
            &ProbeFamily::CallDeletion,
            &ActivationEvidence::default(),
            Unconfirmed::StrongestRank,
            &Default::default(),
        );
        assert_eq!(
            rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
            vec![
                Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed),
                None
            ]
        );
    }

    #[test]
    fn no_static_path_reports_the_missing_call_before_an_assertion_reason() {
        let row = |name: &str, reason: RelationReason, miss| RelatedTest {
            relation_reason: Some(reason),
            miss,
            // The reveal producer pairs examined-only rows with this miss.
            role: if miss == Some(crate::domain::RelatedTestMiss::AssertionNotObserving) {
                crate::domain::RelatedTestRole::ExaminedOnly
            } else {
                crate::domain::RelatedTestRole::Contributing
            },
            ..matched_row(name, OracleStrength::None)
        };
        let mut rows = vec![
            row(
                "same_file_refused",
                RelationReason::SameTestFile,
                Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
            ),
            row(
                "same_module_no_assertion",
                RelationReason::SameModule,
                Some(crate::domain::RelatedTestMiss::NoAssertion),
            ),
            row(
                "same_file_unmatched",
                RelationReason::SameTestFile,
                Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
            ),
            row(
                "seam_callee_refused",
                RelationReason::SeamCalleeCall,
                Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
            ),
            row(
                "direct_call_refused",
                RelationReason::DirectOwnerCall,
                Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
            ),
            row(
                "owner_named_refused",
                RelationReason::OwnerNamedTest,
                Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
            ),
            row(
                "assertion_target_refused",
                RelationReason::AssertionTargetAffinity,
                Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
            ),
        ];
        let mut module_owner_rows = rows.clone();
        annotate_related_test_misses(
            &mut rows,
            &crate::domain::ExposureClass::NoStaticPath,
            true,
            &ProbeFamily::ReturnValue,
            &ActivationEvidence::default(),
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        assert_eq!(
            rows.iter().map(|row| row.miss).collect::<Vec<_>>(),
            vec![
                Some(crate::domain::RelatedTestMiss::NoCallPath),
                Some(crate::domain::RelatedTestMiss::NoCallPath),
                Some(crate::domain::RelatedTestMiss::AssertionNotObserving),
                Some(crate::domain::RelatedTestMiss::NoCallPath),
                Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
                // #7531: a test named after a function owner, or asserting
                // a token it names, never has to run it (#5335).
                Some(crate::domain::RelatedTestMiss::NoCallPath),
                Some(crate::domain::RelatedTestMiss::NoCallPath),
            ]
        );
        // For an owner without a function, the assertion-target affinity is
        // how the owner is observed, so that row keeps reveal's reason.
        annotate_related_test_misses(
            &mut module_owner_rows,
            &crate::domain::ExposureClass::NoStaticPath,
            false,
            &ProbeFamily::ReturnValue,
            &ActivationEvidence::default(),
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        assert_eq!(
            module_owner_rows.last().and_then(|row| row.miss),
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited)
        );

        let mut gap = vec![row(
            "same_file_refused",
            RelationReason::SameTestFile,
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
        )];
        annotate_related_test_misses(
            &mut gap,
            &crate::domain::ExposureClass::WeaklyExposed,
            true,
            &ProbeFamily::ReturnValue,
            &ActivationEvidence::default(),
            Unconfirmed::Confirmed,
            &Default::default(),
        );
        assert_eq!(
            gap[0].miss,
            Some(crate::domain::RelatedTestMiss::AssertionNotCredited),
            "only no_static_path rewrites a recorded miss"
        );
    }

    /// #14454: on an `Err`-to-`Err` variant swap, a strong row whose only pin
    /// is the `Ok` arm (`assert_eq!(f(..), Ok(..))`, a direct `.unwrap()` or
    /// `.expect(..)`) cannot observe the change, so it is
    /// `assertion_not_observing`, not `missing_exact_assertion`. Controls:
    /// `assert_ne!`, an operand naming `Err`, and `.err().unwrap()` keep
    /// `missing_exact_assertion`; a weak `is_err()` row stays
    /// `weak_assertion`; a guard flip (an `Ok` pin can fail on the new code),
    /// on its own or on the variant's line, an `Ok`-to-`Err` change, two
    /// returns on one line, a new guarded branch, a match-arm probe, an
    /// unknown base and a struct-field sink change nothing.
    #[test]
    fn an_ok_only_pin_does_not_observe_a_changed_error_variant() {
        use crate::domain::{
            DiscriminatorShape, FlowSinkFact, FlowSinkKind, MissingDiscriminatorFact,
            RelatedTestMiss,
        };
        let fact = |kind: FlowSinkKind| MissingDiscriminatorFact {
            value: "NameError::TooLong".to_string(),
            reason: "No exact error variant assertion for NameError::TooLong".to_string(),
            flow_sink: Some(FlowSinkFact {
                kind,
                text: "Result::Err(NameError::TooLong)".to_string(),
                line: 12,
                owner: None,
            }),
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        };
        let row = |name: &str, strength: OracleStrength, oracle: &str| RelatedTest {
            oracle: Some(oracle.to_string()),
            ..matched_row(name, strength)
        };
        let run = |kind: FlowSinkKind, changed: &Probe| {
            let mut rows = vec![
                row(
                    "accepts_short_names",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(\"ada\"), Ok(\"ada\".to_string()));",
                ),
                row(
                    "unwraps_short_names",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(\"ada\").unwrap(), \"ada\");",
                ),
                row(
                    "expects_short_names",
                    OracleStrength::Medium,
                    "assert_eq!(parse_name(\"ada\").expect(\"valid\"), \"ada\");",
                ),
                row(
                    "rejects_long_names",
                    OracleStrength::Weak,
                    "assert!(parse_name(\"abcdefghij\").is_err());",
                ),
                row(
                    "not_an_ok",
                    OracleStrength::Strong,
                    "assert_ne!(parse_name(\"ada\"), Ok(String::new()));",
                ),
                row(
                    "names_err",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(\"abcdefghij\"), Err(NameError::Empty));",
                ),
                row(
                    "unwraps_the_error",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(\"abcdefghij\").err().unwrap(), Problem::TooLong);",
                ),
                row(
                    "wraps_the_call",
                    OracleStrength::Strong,
                    "assert_eq!(Ok(parse_name(\"abcdefghij\")), expected);",
                ),
                row(
                    "unwraps_the_expectation",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(\"abcdefghij\"), expected.unwrap());",
                ),
                row(
                    "pins_a_bound_result",
                    OracleStrength::Strong,
                    "assert_eq!(Ok(7), result);",
                ),
                row(
                    "pins_a_bound_string",
                    OracleStrength::Strong,
                    "assert_eq!(result, Ok(\"ada\".to_string()));",
                ),
                row(
                    "unwraps_a_bound_result",
                    OracleStrength::Strong,
                    "assert_eq!(result.unwrap(), \"ada\".to_string());",
                ),
                row(
                    "unwrapped_error",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(input).unwrap_err(), Problem::Empty);",
                ),
                row(
                    "expected_error",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(input).expect_err(\"invalid\"), Problem::Empty);",
                ),
                row(
                    "mapped_error",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(input).map_err(classify), Ok(name));",
                ),
                row(
                    "reversed_ok",
                    OracleStrength::Strong,
                    "assert_eq!(Ok(name), parse_name());",
                ),
                row(
                    "multiline_ok",
                    OracleStrength::Strong,
                    "assert_eq!(\n    parse_name(input),\n    Ok(name),\n);",
                ),
                RelatedTest {
                    relation_reason: Some(RelationReason::DirectOwnerCall),
                    ..row(
                        "matches_ok",
                        OracleStrength::Weak,
                        "assert!(matches!(parse_name(), Ok(_)));",
                    )
                },
                RelatedTest {
                    relation_reason: Some(RelationReason::DirectOwnerCall),
                    ..row(
                        "matches_other",
                        OracleStrength::Weak,
                        "assert!(matches!(other(parse_name()), Ok(_)));",
                    )
                },
                row(
                    "debug_ok",
                    OracleStrength::Strong,
                    "debug_assert_eq!(parse_name(input), Ok(name));",
                ),
                row(
                    "panic_checks_variant",
                    OracleStrength::Strong,
                    "assert_eq!(parse_name(input).unwrap(), name);",
                ),
                row(
                    "pins_unit",
                    OracleStrength::Strong,
                    "assert_eq!(result, Ok(()));",
                ),
            ];
            let activation = ActivationEvidence {
                missing_discriminators: vec![fact(kind)],
                ..ActivationEvidence::default()
            };
            annotate_related_test_misses(
                &mut rows,
                &crate::domain::ExposureClass::WeaklyExposed,
                true,
                &changed.family,
                &activation,
                Unconfirmed::Confirmed,
                &Default::default(),
            );
            if swaps_one_error_variant_for_another(changed) {
                let mut panic = test_summary(
                    "panic_checks_variant",
                    "assert_eq!(parse_name(input).unwrap(), name);",
                );
                panic.attrs = vec![r#"#[should_panic(expected = "Empty")]"#.to_string()].into();
                panic.file = PathBuf::from("tests/effects.rs");
                panic.start_line = 4;
                mark_ok_only_pins_not_observing(
                    &mut rows,
                    &[(&panic, RelationReason::DirectOwnerCall)],
                    Some("parse_name"),
                );
            }
            rows.into_iter()
                .map(|row| (row.name, row.miss))
                .collect::<Vec<_>>()
        };
        let changed = |family: ProbeFamily, before: Option<&str>, after: &str| Probe {
            before: before.map(str::to_string),
            ..probe(family, after)
        };
        let swap = changed(
            ProbeFamily::ErrorPath,
            Some("        return Err(NameError::Empty);"),
            "return Err(NameError::TooLong)",
        );
        let not_observing = Some(RelatedTestMiss::AssertionNotObserving);
        let exact = Some(RelatedTestMiss::MissingExactAssertion);
        let weak = Some(RelatedTestMiss::WeakAssertion);
        let unchanged = vec![
            ("accepts_short_names".to_string(), exact),
            ("unwraps_short_names".to_string(), exact),
            ("expects_short_names".to_string(), exact),
            ("rejects_long_names".to_string(), weak),
            ("not_an_ok".to_string(), exact),
            ("names_err".to_string(), exact),
            ("unwraps_the_error".to_string(), exact),
            ("wraps_the_call".to_string(), exact),
            ("unwraps_the_expectation".to_string(), exact),
            ("pins_a_bound_result".to_string(), exact),
            ("pins_a_bound_string".to_string(), exact),
            ("unwraps_a_bound_result".to_string(), exact),
            ("unwrapped_error".to_string(), exact),
            ("expected_error".to_string(), exact),
            ("mapped_error".to_string(), exact),
            ("reversed_ok".to_string(), exact),
            ("multiline_ok".to_string(), exact),
            ("matches_ok".to_string(), weak),
            ("matches_other".to_string(), weak),
            ("debug_ok".to_string(), exact),
            ("panic_checks_variant".to_string(), exact),
            ("pins_unit".to_string(), exact),
        ];
        let mut swapped = unchanged.clone();
        for row in &mut swapped[..3] {
            row.1 = not_observing;
        }
        // An `Ok` pin or unwrap of a bound result still pins the success arm,
        // in either operand order and with a no-argument or unit inner value.
        for row in &mut swapped {
            if [
                "matches_ok",
                "debug_ok",
                "reversed_ok",
                "multiline_ok",
                "pins_a_bound_result",
                "pins_a_bound_string",
                "unwraps_a_bound_result",
                "pins_unit",
            ]
            .contains(&row.0.as_str())
            {
                row.1 = not_observing;
            }
        }
        assert_eq!(run(FlowSinkKind::ErrorVariant, &swap), swapped);
        // The return_value probe on the same line gets the same rows.
        let return_value = Probe {
            family: ProbeFamily::ReturnValue,
            ..swap.clone()
        };
        assert_eq!(run(FlowSinkKind::ErrorVariant, &return_value), swapped);
        // A flipped guard keeps the same `Err` but sends `Ok` inputs to it,
        // so an `Ok` pin can fail on the new code: no rewrite.
        let guard_flip = changed(
            ProbeFamily::Predicate,
            Some("if name.is_empty() {"),
            "if !name.is_empty() {",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &guard_flip), unchanged);
        // `Ok` to `Err`: an `Ok` pin that reaches the line now fails.
        let ok_to_err = changed(
            ProbeFamily::ErrorPath,
            Some("return Ok(name);"),
            "return Err(NameError::TooLong);",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &ok_to_err), unchanged);
        // A guard flipped on the same line as the variant: not a swap.
        let same_line_guard = changed(
            ProbeFamily::ErrorPath,
            Some("if a.is_empty() { return Err(NameError::Empty); }"),
            "if !a.is_empty() { return Err(NameError::TooLong); }",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &same_line_guard), unchanged);
        // Two returns on one line, the first turned into `Ok`: not a swap.
        let two_returns = changed(
            ProbeFamily::ReturnValue,
            Some("if a { Err(NameError::Empty) } else { Err(NameError::TooLong) }"),
            "if a { Ok(1) } else { Err(NameError::TooLong) }",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &two_returns), unchanged);
        // A new guarded branch next to an unrelated removed `Err` line.
        let new_branch = changed(
            ProbeFamily::ErrorPath,
            Some("return Err(NameError::Empty);"),
            "if y { return Err(NameError::TooLong); }",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &new_branch), unchanged);
        // Match-arm probes are out of scope: the arm's pattern is part of
        // what changed.
        let arm = changed(
            ProbeFamily::MatchArm,
            Some("Kind::A => Err(NameError::Empty),"),
            "Kind::A => Err(NameError::TooLong),",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &arm), unchanged);
        // The explicit-Err comparison does not infer a swap from propagation.
        let ok_or = changed(
            ProbeFamily::ErrorPath,
            Some("let name = input.ok_or(NameError::Empty)?;"),
            "let name = input.ok_or(NameError::TooLong)?;",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &ok_or), unchanged);
        // Unknown base text fails closed.
        let no_base = changed(
            ProbeFamily::ErrorPath,
            None,
            "return Err(NameError::TooLong);",
        );
        assert_eq!(run(FlowSinkKind::ErrorVariant, &no_base), unchanged);
        // Struct-field control: a strong pin of another field of the same
        // value reaches the change; it stays `missing_exact_assertion`.
        let field = changed(
            ProbeFamily::FieldConstruction,
            Some("limit: 10,"),
            "limit: 20,",
        );
        assert_eq!(run(FlowSinkKind::StructField, &field), unchanged);
    }

    /// #5564: Rust assigns `missing_input` / `missing_exact_assertion` to
    /// every eligible row from one finding-wide fact, so it attaches that
    /// same typed fact to each row it assigns, and only to those rows. The
    /// miss itself is unchanged by the support (control 9).
    #[test]
    fn rust_attaches_the_universal_fact_only_to_rows_it_assigns_the_miss() {
        use crate::domain::{
            DiscriminatorShape, MissingDiscriminatorFact, RelatedTestMiss, RelatedTestMissSupport,
        };
        let fact = |value: &str| MissingDiscriminatorFact {
            value: value.to_string(),
            reason: "no related test passes the boundary".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        };
        let rows = || {
            vec![
                matched_row("strong_a", OracleStrength::Strong),
                matched_row("weak_b", OracleStrength::Weak),
                matched_row("strong_c", OracleStrength::Medium),
            ]
        };
        let run = |family: &ProbeFamily, facts: Vec<MissingDiscriminatorFact>| {
            let mut rows = rows();
            let activation = ActivationEvidence {
                missing_discriminators: facts,
                ..ActivationEvidence::default()
            };
            annotate_related_test_misses(
                &mut rows,
                &crate::domain::ExposureClass::WeaklyExposed,
                true,
                family,
                &activation,
                Unconfirmed::Confirmed,
                &Default::default(),
            );
            rows
        };
        let support = |value: &str| {
            Some(RelatedTestMissSupport {
                value: value.to_string(),
                flow_sink: None,
            })
        };

        let boundary = run(&ProbeFamily::Predicate, vec![fact("len == 0")]);
        assert_eq!(
            boundary.iter().map(|row| row.miss).collect::<Vec<_>>(),
            vec![
                Some(RelatedTestMiss::MissingInput),
                Some(RelatedTestMiss::WeakAssertion),
                Some(RelatedTestMiss::MissingInput),
            ]
        );
        assert_eq!(
            boundary
                .iter()
                .map(|row| row.miss_support.clone())
                .collect::<Vec<_>>(),
            vec![support("len == 0"), None, support("len == 0")]
        );

        let exact = run(&ProbeFamily::ErrorPath, vec![fact("CalcError::TooLarge")]);
        assert_eq!(exact[0].miss, Some(RelatedTestMiss::MissingExactAssertion));
        assert_eq!(exact[0].miss_support, support("CalcError::TooLarge"));
        // The weak row keeps its own reason and no support.
        assert_eq!(exact[1].miss_support, None);

        // No fact: the verdict-side miss assignment is the same shape as
        // before, with no support to carry.
        let none = run(&ProbeFamily::Predicate, Vec::new());
        assert!(none.iter().all(|row| row.miss_support.is_none()));
        assert_eq!(none[0].miss, None);
    }

    #[test]
    fn unverified_observation_marks_every_matched_row_unconfirmed() {
        let mut rows = vec![
            matched_row("strong_exact", OracleStrength::Strong),
            matched_row("medium_mock", OracleStrength::Medium),
        ];
        annotate_related_test_misses(
            &mut rows,
            &crate::domain::ExposureClass::WeaklyExposed,
            true,
            &ProbeFamily::CallDeletion,
            &ActivationEvidence::default(),
            Unconfirmed::AllRows,
            &Default::default(),
        );
        assert!(rows.iter().all(|row| {
            row.miss == Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed)
        }));
    }

    fn probe(family: ProbeFamily, expression: &str) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId("probe:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 12, 2),
            owner: Some(SymbolId("owner:calculate".to_string())),
            family,
            delta: DeltaKind::Value,
            before: Some(expression.to_string()),
            after: Some(expression.to_string()),
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        }
    }

    fn sink(kind: FlowSinkKind, text: &str) -> FlowSinkFact {
        FlowSinkFact {
            kind,
            text: text.to_string(),
            line: 12,
            owner: Some(SymbolId("owner:calculate".to_string())),
        }
    }

    fn related(name: &str, oracle: &str, strength: OracleStrength) -> RelatedTest {
        RelatedTest {
            name: name.to_string(),
            file: PathBuf::from("tests/errors.rs"),
            line: 4,
            oracle: Some(oracle.to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: strength,
            relation_reason: Some(RelationReason::DirectOwnerCall),
            relation_confidence: Some(crate::domain::RelationConfidence::High),
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }
    }

    fn evidence(
        sinks: Vec<FlowSinkFact>,
        related_tests: Vec<RelatedTest>,
    ) -> ClassifiedProbeEvidence {
        let yes = StageEvidence::new(StageState::Yes, Confidence::Medium, "stage");
        ClassifiedProbeEvidence {
            ripr: RiprEvidence {
                reach: yes.clone(),
                infect: yes.clone(),
                propagate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Low,
                    "propagation weak",
                ),
                reveal: RevealEvidence {
                    observe: yes.clone(),
                    discriminate: yes.clone(),
                },
            },
            evidence: Vec::new(),
            flow_sinks: sinks,
            propagation_witness: None,
            activation: ActivationEvidence::default(),
            related_tests_matched_total: related_tests.len(),
            complete_proximity_oracles_only: false,
            direct_rows: Vec::new(),
            related_tests,
            reach: yes.clone(),
            infect: yes.clone(),
            propagate: StageEvidence::new(StageState::Weak, Confidence::Low, "propagation weak"),
            literal_fixture_receiver_pinned: false,
            observe: yes.clone(),
            discriminate: yes,
            reach_ruled_out: true,
            proximity_reach_of_named_owner: false,
            assigned_field_weakly_read: false,
            assertion_refusal: None,
            refusals_are_analyzer_limits: false,
            mixed_refusal_is_analyzer_limit: false,
            implicit_dispatch_tests: Default::default(),
            debug_assert_eq_pins: Vec::new(),
            related_call_budget_saturated: false,
            observer_dispatch_refusals: Vec::new(),
        }
    }

    fn test_summary(name: &str, body: &str) -> TestSummary {
        TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/errors.rs"),
            start_line: 1,
            end_line: 6,
            body: body.into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    fn alignment(
        family: ProbeFamily,
        expression: &str,
        sinks: Vec<FlowSinkFact>,
        related_tests: Vec<RelatedTest>,
        summaries: &[TestSummary],
    ) -> bool {
        let paired = summaries
            .iter()
            .map(|summary| (summary, RelationReason::DirectOwnerCall))
            .collect::<Vec<_>>();
        exact_oracle_aligns_with_sink(
            &probe(family, expression),
            Some("calculate"),
            &paired,
            &evidence(sinks, related_tests),
        )
    }

    #[test]
    fn family_selects_corresponding_sink_and_rejects_siblings() {
        assert!(sink_kind_corresponds(
            &ProbeFamily::ReturnValue,
            &FlowSinkKind::ReturnValue
        ));
        // WCtF: a return-value companion probe on an `Err(...)` change observes
        // the error-variant sink.
        assert!(sink_kind_corresponds(
            &ProbeFamily::ReturnValue,
            &FlowSinkKind::ErrorVariant
        ));
        assert!(sink_kind_corresponds(
            &ProbeFamily::ErrorPath,
            &FlowSinkKind::ErrorVariant
        ));
        assert!(sink_kind_corresponds(
            &ProbeFamily::FieldConstruction,
            &FlowSinkKind::StructField
        ));
        assert!(!sink_kind_corresponds(
            &ProbeFamily::FieldConstruction,
            &FlowSinkKind::ReturnValue
        ));
        assert!(!sink_kind_corresponds(
            &ProbeFamily::ReturnValue,
            &FlowSinkKind::StructField
        ));
    }

    #[test]
    fn error_variant_sink_accepts_return_value_probe_with_pinned_variant() {
        // WCtF: the companion return-value probe of an `Err(...)` change must
        // credit an exact-variant oracle instead of demanding a "broader"
        // assertion.
        assert!(alignment(
            ProbeFamily::ReturnValue,
            "return Err(ParseError::TooLong(name.len()))",
            vec![sink(
                FlowSinkKind::ErrorVariant,
                "Result::Err(ParseError::TooLong)"
            )],
            vec![related(
                "too_long_rejected",
                "assert_eq!(err, ParseError::TooLong(12));",
                OracleStrength::Strong,
            )],
            &[test_summary(
                "too_long_rejected",
                "let err = validate(\"aaaaaaaaaaaa\").unwrap_err();"
            )],
        ));
    }

    /// #9175: a demoted (name-only) row retained for display cannot align an
    /// exact oracle while another related test reaches the owner, exactly
    /// the rule the reveal pass applies to oracle credit.
    #[test]
    fn name_only_relation_cannot_align_an_exact_oracle_beside_a_reaching_test() {
        let probe = probe(ProbeFamily::ReturnValue, "amount");
        let evidence = evidence(
            vec![sink(FlowSinkKind::ReturnValue, "amount")],
            vec![related(
                "amount_pinned",
                "assert_eq!(amount, 3)",
                OracleStrength::Strong,
            )],
        );
        let pinned = test_summary("amount_pinned", "let amount = calculate(5);");
        let reaching = test_summary("reaches_owner", "calculate(1);");
        let aligns = |reason: RelationReason, with_reaching: bool| {
            let mut paired = vec![(&pinned, reason)];
            if with_reaching {
                paired.push((&reaching, RelationReason::DirectOwnerCall));
            }
            exact_oracle_aligns_with_sink(&probe, Some("calculate"), &paired, &evidence)
        };
        assert!(aligns(RelationReason::DirectOwnerCall, true), "setup");
        assert!(
            !aligns(RelationReason::WeakTokenSubstring, true),
            "a demoted row beside a reaching test must not align"
        );
        assert!(
            !aligns(RelationReason::WeakTokenSubstring, false),
            "a name-token row never aligns, even alone (#9169)"
        );
        assert!(
            !aligns(RelationReason::OwnerNamedTest, true),
            "an owner-named row beside a reaching test must not align"
        );
        assert!(
            aligns(RelationReason::OwnerNamedTest, false),
            "with no reaching test the owner-named credit rule is unchanged"
        );
    }

    #[test]
    fn direct_value_and_field_alignment_rejects_embedded_tokens() {
        // An owner-bound assertion aligns the direct value sink.
        assert!(alignment(
            ProbeFamily::ReturnValue,
            "amount",
            vec![sink(FlowSinkKind::ReturnValue, "amount")],
            vec![related(
                "amount_pinned",
                "assert_eq!(amount, 3)",
                OracleStrength::Strong,
            )],
            &[test_summary("amount_pinned", "let amount = calculate(5);")],
        ));
        // An owner-bound field assertion aligns the field sink.
        assert!(alignment(
            ProbeFamily::FieldConstruction,
            "status: amount,",
            vec![sink(FlowSinkKind::StructField, "status: amount")],
            vec![related(
                "status_pinned",
                "assert_eq!(cfg.status, amount)",
                OracleStrength::Strong,
            )],
            &[test_summary("status_pinned", "let cfg = calculate(5);")],
        ));
        // Near-name tokens never align.
        assert!(!alignment(
            ProbeFamily::ReturnValue,
            "amount",
            vec![sink(FlowSinkKind::ReturnValue, "amount")],
            vec![related(
                "amount_total",
                "assert_eq!(amount_total, 3)",
                OracleStrength::Strong,
            )],
            &[test_summary("amount_total", "let amount = calculate(5);")],
        ));
        assert!(!alignment(
            ProbeFamily::FieldConstruction,
            "status: amount,",
            vec![sink(FlowSinkKind::StructField, "status: amount")],
            vec![related(
                "status_code",
                "assert_eq!(cfg.status_code, amount)",
                OracleStrength::Strong,
            )],
            &[test_summary("status_code", "let cfg = calculate(5);")],
        ));
    }

    #[test]
    fn token_only_alignment_without_sink_identity_fails_closed() {
        // WCtH: `other` is a different value than the wrapped `Ok(amount)`
        // sink; the test body binds `other` from an unrelated source, so the
        // token overlap must not suppress repair guidance.
        assert!(!alignment(
            ProbeFamily::ReturnValue,
            "amount",
            vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")],
            vec![related(
                "wrapped_compare",
                "assert_eq!(other, Ok(amount))",
                OracleStrength::Strong,
            )],
            &[test_summary(
                "wrapped_compare",
                "let other = other_producer(); assert_eq!(other, Ok(amount));"
            )],
        ));
        // XQFW: `other.status` is not the constructed sink `status: amount`
        // unless `other` is bound from the changed owner.
        assert!(!alignment(
            ProbeFamily::FieldConstruction,
            "status: amount,",
            vec![sink(FlowSinkKind::StructField, "status: amount")],
            vec![related(
                "field_compare",
                "assert_eq!(other.status, amount)",
                OracleStrength::Strong,
            )],
            &[test_summary(
                "field_compare",
                "let other = unrelated_builder();"
            )],
        ));
    }

    #[test]
    fn owner_bound_assertions_credit_sink_identity() {
        // The test body binds the asserted receiver from the owner call.
        assert!(alignment(
            ProbeFamily::ReturnValue,
            "amount",
            vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")],
            vec![related(
                "wrapped_compare",
                "assert_eq!(other, Ok(amount))",
                OracleStrength::Strong,
            )],
            &[test_summary(
                "wrapped_compare",
                "let other = calculate(5); assert_eq!(other, Ok(amount));"
            )],
        ));
        // The assertion itself calls the owner.
        assert!(alignment(
            ProbeFamily::ReturnValue,
            "amount",
            vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")],
            vec![related(
                "inline_call",
                "assert_eq!(calculate(5), Ok(amount))",
                OracleStrength::Strong,
            )],
            &[test_summary("inline_call", "let seed = 5;")],
        ));
    }

    #[test]
    fn mixed_strength_oracles_require_one_aligned_exact_assertion() {
        // XNFm: a strong-but-unaligned assertion in one test must not be
        // combined with a weak assertion that happens to contain every sink
        // token in another; the repair guidance stays.
        let shared_sinks = vec![sink(FlowSinkKind::ReturnValue, "Ok(amount)")];
        let summaries = [test_summary("weak_token_match", "let seed = calculate(5);")];
        let mixed = vec![
            related(
                "strong_unaligned",
                "assert_eq!(score, 42);",
                OracleStrength::Strong,
            ),
            related(
                "weak_token_match",
                "assert_eq!(result, Ok(amount));",
                OracleStrength::Weak,
            ),
        ];
        assert!(!alignment(
            ProbeFamily::ReturnValue,
            "amount",
            shared_sinks.clone(),
            mixed,
            &summaries,
        ));
        // The same weak token-matcher plus an aligned strong assertion keeps
        // the suppression: one assertion carries both strength and alignment.
        let aligned_strong = vec![
            related(
                "weak_token_match",
                "assert_eq!(result, Ok(amount));",
                OracleStrength::Weak,
            ),
            related(
                "aligned_strong",
                "assert_eq!(other, Ok(amount))",
                OracleStrength::Strong,
            ),
        ];
        let bound_summaries = [
            test_summary("weak_token_match", "let seed = calculate(5);"),
            test_summary("aligned_strong", "let other = calculate(5);"),
        ];
        assert!(alignment(
            ProbeFamily::ReturnValue,
            "amount",
            shared_sinks,
            aligned_strong,
            &bound_summaries,
        ));
    }

    #[test]
    fn alignment_fails_closed_without_test_body_or_owner() {
        // No matching test summary (body unavailable) → fail closed.
        assert!(!alignment(
            ProbeFamily::ReturnValue,
            "amount",
            vec![sink(FlowSinkKind::ReturnValue, "amount")],
            vec![related(
                "amount_pinned",
                "assert_eq!(amount, 3)",
                OracleStrength::Strong,
            )],
            &[test_summary("another_test", "let amount = calculate(5);")],
        ));
        // Token rule without an owner name cannot bind identity.
        assert!(!oracle_text_aligns_with_sink(
            "amount",
            &FlowSinkKind::ReturnValue,
            "amount",
            "assert_eq!(amount, 3)",
            None,
            "let amount = calculate(5);"
        ));
    }

    #[test]
    fn owner_binding_scan_handles_mut_and_fails_closed_on_patterns() {
        assert_eq!(
            bound_identifiers_from_owner_calls(
                "let mut result = calculate(5); let other = helper();",
                "calculate"
            ),
            vec!["result".to_string()]
        );
        // `let Some(x) = calculate()` is a pattern: the bound name is not
        // textually derivable, so nothing is credited.
        assert!(
            bound_identifiers_from_owner_calls("let Some(x) = calculate();", "calculate")
                .is_empty()
        );
        // A longer identifier ending in the owner name is not an owner call.
        assert!(!oracle_binds_sink_identity(
            "assert_eq!(other, Ok(amount))",
            "let other = recalculate(5);",
            Some("calculate")
        ));
    }

    // #1726 review T2: the guard limitation needs a strong assertion
    // observing an owner-bound result, not just any strong assertion
    // in an owner-calling test.
    #[test]
    fn owner_result_observation_requires_bound_strong_assertion() {
        use crate::analysis::rust_index::OracleFact;

        fn summary(body: &str, assertions: Vec<OracleFact>) -> TestSummary {
            let mut test = test_summary("case", body);
            test.assertions = assertions;
            test
        }

        fn strong(text: &str) -> OracleFact {
            OracleFact {
                kind: OracleKind::ExactValue,
                strength: OracleStrength::Strong,
                line: 2,
                text: text.to_string(),
                observed_tokens: Vec::new(),
                ok_value_observed: None,
            }
        }

        fn paired(test: &TestSummary) -> Vec<(&TestSummary, RelationReason)> {
            vec![(test, RelationReason::DirectOwnerCall)]
        }

        // A strong assertion on the owner-bound result observes it.
        let bound = summary(
            "let err = calculate(true).expect_err(\"x\");",
            vec![strong("assert_eq!(err, cancelled_error());")],
        );
        assert!(strong_assertion_observes_owner_result(
            &paired(&bound),
            Some("calculate")
        ));
        // A strong assertion on an unrelated value does not, even
        // when the test calls the owner.
        let unbound = summary(
            "calculate(true);\nassert_eq!(other, 42);",
            vec![strong("assert_eq!(other, 42);")],
        );
        assert!(!strong_assertion_observes_owner_result(
            &paired(&unbound),
            Some("calculate")
        ));
        // A weak assertion on the bound result does not qualify.
        let mut weak_assertion = strong("assert_eq!(err, cancelled_error());");
        weak_assertion.strength = OracleStrength::Weak;
        let weak = summary(
            "let err = calculate(true).expect_err(\"x\");",
            vec![weak_assertion],
        );
        assert!(!strong_assertion_observes_owner_result(
            &paired(&weak),
            Some("calculate")
        ));
        // No owner means no binding to observe through.
        assert!(!strong_assertion_observes_owner_result(
            &paired(&bound),
            None
        ));
    }

    #[test]
    fn owner_binding_scan_never_treats_a_wildcard_as_a_bound_name() {
        for body in ["let _ = tax(100);", "let _: i64 = tax(100);"] {
            assert!(bound_identifiers_from_owner_calls(body, "tax").is_empty());
            assert!(!oracle_binds_sink_identity(
                "assert!(matches!(Some(100), Some(_)))",
                body,
                Some("tax")
            ));
        }
        // Leading underscores are legal bindings, not wildcard patterns.
        for name in ["_amount", "__"] {
            let body = format!("let {name} = tax(100);");
            assert_eq!(
                bound_identifiers_from_owner_calls(&body, "tax"),
                vec![name.to_string()]
            );
            assert!(oracle_binds_sink_identity(
                &format!("assert_eq!({name}, 8)"),
                &body,
                Some("tax")
            ));
        }
        // Discarding a separate call must not invalidate a real binding.
        assert_eq!(
            bound_identifiers_from_owner_calls("let amount = tax(100); let _ = tax(200);", "tax"),
            vec!["amount".to_string()]
        );
        assert!(oracle_binds_sink_identity(
            "assert_eq!(tax(100), 8)",
            "let _ = tax(200);",
            Some("tax")
        ));
        // An outer-scope type alias can share the local's name. Its use in a
        // wildcard annotation must not create a false shadowing event.
        for discarded in [
            "let _: amount = tax(200);",
            "let _: amount = 0;",
            "let _: Option<amount> = Some(tax(200));",
            "let _: [amount; 2] = [tax(200), tax(300)];",
            "let _: Result<(), &mut amount> = Ok(());",
            "let _: Option<Box<dyn Iterator<Item = &mut amount>>> = None;",
            "let _: Result<fn() -> (), &mut amount> = Ok(|| ());",
            "let _: Result<[(); { 1 > 0 } as usize], &mut amount> = Ok([(); 1]);",
        ] {
            let body = format!("let amount = tax(100); {discarded}");
            assert_eq!(
                bound_identifiers_from_owner_calls(&body, "tax"),
                vec!["amount".to_string()],
                "{discarded}"
            );
            assert!(oracle_binds_sink_identity(
                "assert_eq!(amount, 8)",
                &body,
                Some("tax")
            ));
        }
        // A real binding or an initializer-side write still changes the value.
        for body in [
            "let amount = tax(100); let amount: amount = 0;",
            "let mut amount = tax(100); let _: amount = { amount = 0; tax(200) };",
            "let mut amount = tax(100); let _: Option<Box<dyn Iterator<Item = &mut amount>>> = { amount = 0; None };",
        ] {
            assert!(bound_identifiers_from_owner_calls(body, "tax").is_empty());
        }
    }

    #[test]
    fn owner_binding_scan_drops_a_name_the_body_rebinds() {
        // #6973: the covered rebinding forms fail closed; controls keep the
        // owner binding when no covered form rebinds it.
        let bound = |body: &str| bound_identifiers_from_owner_calls(body, "tax");
        assert_eq!(
            bound("let amount = tax(100); assert_eq!(amount, 90);"),
            vec!["amount".to_string()]
        );
        for (label, body) in [
            (
                "shadowing let",
                "let amount = tax(100); let amount = 0; assert_eq!(amount, 0);",
            ),
            (
                "shadowing destructure",
                "let amount = tax(100); let (amount, _) = pair(); assert_eq!(amount, 0);",
            ),
            (
                "shadowing pattern",
                "let amount = tax(100); let Some(amount) = lookup() else { return }; assert_eq!(amount, 0);",
            ),
            (
                "reassignment",
                "let mut amount = tax(100); amount = 0; assert_eq!(amount, 0);",
            ),
            (
                "compound assignment",
                "let mut amount = tax(100); amount *= 0; assert_eq!(amount, 0);",
            ),
            (
                "shifted assignment",
                "let mut amount = tax(100); amount <<= 1; assert_eq!(amount, 0);",
            ),
            (
                "for variable",
                "let amount = tax(100); for amount in 0..3 { assert_eq!(amount, 0); }",
            ),
            (
                "reference type ascription",
                "let amount = tax(100); let &amount: &u32 = &0; assert_eq!(amount, 0);",
            ),
            (
                "type annotation containing semicolon",
                "let amount = tax(100); let amount: [u8; 3] = [0; 3]; assert_eq!(amount, 0);",
            ),
            (
                "lowercase path pattern",
                "let amount = tax(100); let wrap::W(amount) = w; assert_eq!(amount, 0);",
            ),
            (
                "block-tail reassignment",
                "let mut amount = tax(100); if flag { amount = 0 } record(tax(2)); assert_eq!(amount, 0);",
            ),
            (
                "match-arm reassignment",
                "let mut amount = tax(100); match x { A => amount = 0, B => {} } record(tax(2)); assert_eq!(amount, 0);",
            ),
            (
                "tuple field write",
                "let mut amount = tax(100); amount.0 = 5; assert_eq!(amount.0, 5);",
            ),
            (
                "mutable borrow",
                "let mut amount = tax(100); reset(&mut amount); assert_eq!(amount, 0);",
            ),
            (
                "compound field write",
                "let mut amount = tax(100); amount.0 += 1; assert_eq!(amount.0, 5);",
            ),
            (
                "nested field write",
                "let mut amount = tax(100); amount.a.b = 1; assert_eq!(amount.a.b, 1);",
            ),
            (
                "block with a leading discarded owner call",
                "let mut amount = tax(1); amount = { tax(2); 0 }; assert_eq!(amount, 0);",
            ),
            (
                "let block with a leading discarded owner call",
                "let amount = { tax(1); 0 }; assert_eq!(amount, 0);",
            ),
            (
                "block initializer discarding the owner call",
                "let mut amount = tax(1); amount = { let x = 0; tax(2); 0 }; assert_eq!(amount, 0);",
            ),
        ] {
            assert!(bound(body).is_empty(), "{label}: {body}");
        }
        // Rebinding from the owner again, comparisons and other names keep it.
        assert_eq!(
            bound("let mut amount = tax(1); amount = tax(2); assert_eq!(amount, 3);"),
            vec!["amount".to_string()]
        );
        assert_eq!(
            bound("let amount = tax(1); assert!(amount == 1); let other = 0;"),
            vec!["amount".to_string()]
        );
        assert_eq!(
            bound("let amount = tax(1); assert!(amount <= 1 && amount >= 0 && amount != 2);"),
            vec!["amount".to_string()]
        );
        // Only a real rebinding of the local counts: a field write, a quoted
        // or commented loop, a struct-pattern field label and a comparison
        // leave the owner binding in place.
        for (label, body) in [
            (
                "field write",
                "let amount = tax(100); other.amount = 0; assert_eq!(amount, 90);",
            ),
            (
                "nested field of another receiver",
                "let amount = tax(100); other.amount.value = 0; assert_eq!(amount, 90);",
            ),
            (
                "field comparison and method call on the local",
                "let amount = tax(100); assert!(amount.value <= 3 && amount.value == 1 && amount.len() > 0);",
            ),
            (
                "compound write on another receiver",
                "let amount = tax(100); other.amount += 1; assert_eq!(amount, 90);",
            ),
            (
                "block tail is the owner call",
                "let amount = { tax(100) }; assert_eq!(amount, 90);",
            ),
            (
                "quoted loop",
                "let amount = tax(100); let note = \"for amount in examples\"; assert_eq!(amount, 90);",
            ),
            (
                "commented loop",
                "let amount = tax(100); // for amount in examples\n assert_eq!(amount, 90);",
            ),
            (
                "struct field label",
                "let amount = tax(100); let Record { amount: other } = record; assert_eq!(amount, 90);",
            ),
        ] {
            assert_eq!(bound(body), vec!["amount".to_string()], "{label}: {body}");
        }
        // A label never hides a real binding of the same word, or of a word
        // that merely contains the label.
        for (label, body) in [
            (
                "label and binding share a name",
                "let amount = tax(100); let Record { amount: amount } = r; assert_eq!(amount, 0);",
            ),
            (
                "later binding of the label name",
                "let amount = tax(100); let Rec { amount: x, y: amount } = r; assert_eq!(amount, 0);",
            ),
            (
                "shorthand after a longer label",
                "let amount = tax(100); let Record { total_amount: x, amount } = r; assert_eq!(amount, 0);",
            ),
        ] {
            assert!(bound(body).is_empty(), "{label}: {body}");
        }
        // The shadowed test is not credited as observing the owner.
        assert!(!oracle_binds_sink_identity(
            "assert_eq!(amount, 0)",
            "let amount = tax(100); let amount = 0;",
            Some("tax")
        ));
        assert!(oracle_binds_sink_identity(
            "assert_eq!(amount, 90)",
            "let amount = tax(100);",
            Some("tax")
        ));
    }

    #[test]
    fn owner_binding_scan_distinguishes_for_loop_field_labels_from_bindings() {
        let bound = |body: &str| bound_identifiers_from_owner_calls(body, "tax");
        assert!(
            bound("let amount = tax(100); for Record { amount: amount } in records { assert_eq!(amount, 0); }")
                .is_empty(),
            "a same-named field binding in a for-loop pattern rebinds the owner result"
        );
        assert_eq!(
            bound(
                "let amount = tax(100); for Record { amount: other } in records { assert_eq!(amount, 90); }"
            ),
            vec!["amount".to_string()],
            "a struct field label in a for-loop pattern does not rebind the owner result"
        );
    }

    #[test]
    fn error_alignment_rejects_near_name_variant_tokens() {
        assert!(oracle_text_aligns_with_sink(
            "return Err(CalcError::TooLarge);",
            &FlowSinkKind::ErrorVariant,
            "Result::Err(CalcError::TooLarge)",
            "assert_eq!(err, CalcError::TooLarge)",
            Some("calculate"),
            "let err = calculate(5).unwrap_err();",
        ));
        assert!(!oracle_text_aligns_with_sink(
            "return Err(CalcError::TooLarge);",
            &FlowSinkKind::ErrorVariant,
            "Result::Err(CalcError::TooLarge)",
            "assert_eq!(err, CalcError::TooLarger)",
            Some("calculate"),
            "let err = calculate(5).unwrap_err();",
        ));
        // A sibling variant of the same enum does not align an error sink.
        assert!(!oracle_text_aligns_with_sink(
            "return Err(CalcError::TooLarge);",
            &FlowSinkKind::ErrorVariant,
            "Result::Err(CalcError::TooLarge)",
            "assert_eq!(err, CalcError::Negative)",
            Some("calculate"),
            "let err = calculate(5).unwrap_err();",
        ));
    }

    #[test]
    fn refused_assertion_next_step_offers_a_static_limit_only_for_a_limit_refusal() {
        use super::{AssertionRefusalNote, refused_assertion_next_step};
        let note = |calls_owner, is_analyzer_limit| AssertionRefusalNote {
            macro_name: "assert_eq".to_string(),
            location: "`assert_eq!` in t at tests/t.rs:3".to_string(),
            reason: "reason".to_string(),
            calls_owner,
            is_analyzer_limit,
        };
        let limit = refused_assertion_next_step(
            Some(&note(true, true)),
            "assert_eq",
            "changed returned value",
        );
        assert!(
            limit.contains("this is a static limit, not a missing test"),
            "{limit}"
        );

        // #6903: an `#[ignore]`d, cfg-off, conditional or rebound assertion.
        let not_limit = refused_assertion_next_step(
            Some(&note(true, false)),
            "assert_eq",
            "changed returned value",
        );
        assert!(
            not_limit.contains("this is not a static limit"),
            "{not_limit}"
        );
        assert!(
            !not_limit.contains("static limit, not a missing test"),
            "{not_limit}"
        );
        let mut unidentified = note(true, false);
        unidentified.macro_name.clear();
        unidentified.location = "assertion in t at tests/t.rs:3".to_string();
        let generic =
            refused_assertion_next_step(Some(&unidentified), "assert_eq", "changed effect");
        assert!(
            generic.contains("as the intended standard assertion macro"),
            "{generic}"
        );
        assert!(!generic.contains("`!`"), "{generic}");

        for unrelated in [Some(note(false, true)), Some(note(false, false)), None] {
            assert!(
                refused_assertion_next_step(
                    unrelated.as_ref(),
                    "assert_eq",
                    "changed returned value"
                )
                .starts_with("Establish that the test is collected")
            );
        }
    }
}
