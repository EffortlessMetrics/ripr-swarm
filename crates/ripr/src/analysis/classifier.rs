mod evidence;
mod finding;
mod owner;
mod test_input_generator;

pub(in crate::analysis) use evidence::OwnerCallerNames;
pub(in crate::analysis) use evidence::assertion_text_with_local_initializers;
pub(in crate::analysis) use finding::oracle_binds_sink_identity;

use self::evidence::ClassifiedProbeEvidence;
use self::finding::build_finding_with_origins;
use self::owner::resolve_owner_function;
use super::classify::{
    DependencyEdgeContext, HelperChain, NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY,
    NO_REACHABLE_TEST_OBSERVE_SUMMARY, ProbeContext, RelatedTestCandidateIndex,
    TransitiveReachIndex, ambiguous_helper_entry_called_by_tests, associated_const_binding,
    confidence_score, evaluate_binding_return_flow, evaluate_const_flow,
    find_related_tests_with_candidate_index, is_assertion_shaped_owner, relation_establishes_reach,
    same_file_binding_helpers, same_file_const_readers, shares_module_scope,
};
use super::probes::parser_expression_for_probe;
use super::rust_index::{RustIndex, TestSummary, find_file_facts};
use crate::domain::*;

#[cfg(test)]
pub fn classify_probe(
    probe: &Probe,
    index: &RustIndex,
    workspace_complete: bool,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
) -> Finding {
    let candidate_index =
        RelatedTestCandidateIndex::new(index).with_unchanged_module_declarations(index);
    let transitive_reach = TransitiveReachIndex::new(index);
    classify_probe_with_candidate_index_and_origins(
        probe,
        index,
        workspace_complete,
        dependency_edges,
        &candidate_index,
        &transitive_reach,
        None,
        None,
    )
}

#[cfg(test)]
pub(in crate::analysis) fn classify_probe_with_candidate_index(
    probe: &Probe,
    index: &RustIndex,
    workspace_complete: bool,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidate_index: &RelatedTestCandidateIndex,
    transitive_reach: &TransitiveReachIndex<'_>,
    propagation_origin: Option<&crate::analysis::diff::ChangedLine>,
) -> Finding {
    classify_probe_with_candidate_index_and_origins(
        probe,
        index,
        workspace_complete,
        dependency_edges,
        candidate_index,
        transitive_reach,
        propagation_origin,
        None,
    )
}

#[cfg(test)]
#[allow(
    clippy::too_many_arguments,
    reason = "classification inputs plus origin context"
)]
pub(in crate::analysis) fn classify_probe_with_candidate_index_and_origins(
    probe: &Probe,
    index: &RustIndex,
    workspace_complete: bool,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidate_index: &RelatedTestCandidateIndex,
    transitive_reach: &TransitiveReachIndex<'_>,
    propagation_origin: Option<&crate::analysis::diff::ChangedLine>,
    value_origins: Option<&std::sync::Mutex<crate::value_origins::ValueOrigins>>,
) -> Finding {
    classify_probe_with_candidate_index_and_origins_with_direct_rows(
        probe,
        index,
        workspace_complete,
        dependency_edges,
        candidate_index,
        transitive_reach,
        propagation_origin,
        value_origins,
        None,
    )
    .0
}

#[allow(
    clippy::too_many_arguments,
    reason = "classification inputs plus explicit run-local origin context"
)]
pub(in crate::analysis) fn classify_probe_with_candidate_index_and_origins_with_direct_rows(
    probe: &Probe,
    index: &RustIndex,
    workspace_complete: bool,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidate_index: &RelatedTestCandidateIndex,
    transitive_reach: &TransitiveReachIndex<'_>,
    propagation_origin: Option<&crate::analysis::diff::ChangedLine>,
    value_origins: Option<&std::sync::Mutex<crate::value_origins::ValueOrigins>>,
    changed_file: Option<&crate::analysis::diff::ChangedFile>,
) -> (Finding, Option<bool>) {
    let read_trace = super::probe_read_trace::Scope::begin(probe);
    let owner_fn = resolve_owner_function(probe, index);
    if probe.after.is_some()
        && owner_fn.is_some_and(|owner| {
            owner.source_role == crate::analysis::facts::FunctionSourceRole::TestInputGenerator
                && crate::analysis::facts::is_generator_subject(
                    index,
                    &owner.file,
                    probe.location.line,
                )
        })
    {
        read_trace.finish();
        return (test_input_generator::finding(probe), None);
    }
    // #3296: one chain resolution per probe, shared by the relation
    // stage and the activation rows (single authority, single scan).
    // Empty-hop chains stay off the relation/activation path (fail closed)
    // but the uniqueness stop is kept so #7080 can abstain as unknown.
    let resolved_chain = owner_fn
        .map(|owner| super::classify::resolve_chain(&owner.name, index, workspace_complete, &[]));
    // An `async fn` hop is not executed by a test that only constructs its
    // future (#7415, #11151): the chain is cut at the first non-synchronous
    // hop unless the test provably polls it (`hop_polling`).
    let super::classify::PolledHops {
        related: mut related_tests,
        chain: helper_chain,
    } = super::classify::related_through_polled_hops(
        probe,
        owner_fn,
        index,
        workspace_complete,
        resolved_chain.clone(),
        dependency_edges,
        candidate_index,
    );
    // #9871: a changed constant has no owner function, so the finder had no
    // name to search for and a test calling the function that reads the
    // constant read as "no static test path". Relate the tests that call a
    // same-file reader. The probe family is unchanged (`static_unknown`), so
    // this only corrects the reach evidence; it cannot promote a verdict.
    let mut const_readers = Vec::new();
    let mut const_flow = None;
    if owner_fn.is_none() {
        let mut through_readers: Vec<_> = Vec::new();
        let probe_file = candidate_index.probe_index_file(probe, index);
        let mut readers = probe_file
            .as_deref()
            .map(|file| same_file_const_readers(probe, file, index))
            .unwrap_or_default();
        // RIPR-SPEC-0048 associated-constant extension: a constant declared
        // inside `impl Trait for Type` is read by the trait's default
        // methods, not by a same-file reader of a unique name.
        let mut assoc_type: Option<String> = None;
        if readers.is_empty()
            && let (Some(file), Some(name)) = (probe_file.as_deref(), probe.changed_const_name())
            && let Some(facts) = find_file_facts(index, file)
            && let Some(binding) = associated_const_binding(
                &facts.source,
                probe.location.line,
                name,
                facts.functions.iter(),
            )
            // `Type::name(` resolves to an inherent method of that name before
            // a trait default one, wherever it is defined: a reader name any
            // other workspace function shares is not bound.
            && binding.readers.iter().all(|reader| {
                index
                    .functions()
                    .iter()
                    .filter(|function| function.name == reader.name)
                    .count()
                    == 1
            })
        {
            assoc_type = Some(binding.self_type);
            readers = binding.readers;
        }
        for reader in readers {
            let mut reached = false;
            for (test, reason) in find_related_tests_with_candidate_index(
                probe,
                Some(reader),
                index,
                workspace_complete,
                None,
                dependency_edges,
                candidate_index,
            ) {
                if !relation_establishes_reach(reason, true) {
                    continue;
                }
                reached = true;
                if !through_readers
                    .iter()
                    .any(|(seen, _): &(&TestSummary, RelationReason)| std::ptr::eq(*seen, test))
                {
                    through_readers.push((test, reason));
                }
            }
            if reached {
                const_readers.push(reader);
            }
        }
        // RIPR-SPEC-0048: evaluate the constant through those readers and
        // the tests that reach them. Unreadable in any part: no flow.
        if !through_readers.is_empty()
            && let Some(change) = probe_file.as_deref().and_then(|file| {
                candidate_index
                    .changed_consts()
                    .lookup(file, probe.location.line)
            })
        {
            let reader_tests: Vec<&TestSummary> =
                through_readers.iter().map(|(test, _)| *test).collect();
            const_flow = probe_file
                .as_deref()
                .and_then(|file| find_file_facts(index, file))
                .and_then(|facts| {
                    // Spelling cannot tell an imported or sibling-module
                    // constant from the edited one: the declaration and every
                    // reader must share one module scope.
                    let lines: Vec<usize> = const_readers
                        .iter()
                        .map(|reader| reader.start_line)
                        .collect();
                    // The associated-constant binding checked its own module
                    // chain; a free constant checks it here.
                    if assoc_type.is_none()
                        && !shares_module_scope(&facts.source, probe.location.line, &lines)
                    {
                        return None;
                    }
                    evaluate_const_flow(
                        change,
                        &const_readers,
                        &reader_tests,
                        &|name| facts.functions.iter().filter(|f| f.name == name).count(),
                        assoc_type.as_deref(),
                    )
                });
        }
        if !through_readers.is_empty() {
            related_tests.retain(|(existing, _)| {
                !through_readers
                    .iter()
                    .any(|(seen, _)| std::ptr::eq(*seen, *existing))
            });
            through_readers.append(&mut related_tests);
            related_tests = through_readers;
        }
    }
    // RIPR-SPEC-0096: a changed `let` returned unmodified is the owner's
    // return. Evaluate related tests under the old and new initializer.
    let mut binding_return_flow = None;
    if const_flow.is_none()
        && let Some(owner) = owner_fn
        && let Some(helpers) = same_file_binding_helpers(owner, index)
        && let Some(facts) = find_file_facts(index, &owner.file)
    {
        let reader_tests: Vec<&TestSummary> = related_tests.iter().map(|(test, _)| *test).collect();
        // Share the indexed source allocations: copying every related
        // test file's text per probe held gigabytes across classify workers.
        let import_owned: Vec<std::sync::Arc<str>> = std::iter::once(facts.source.clone())
            .chain(reader_tests.iter().filter_map(|test| {
                find_file_facts(index, &test.file).map(|file| file.source.clone())
            }))
            .collect();
        let import_sources: Vec<&str> = import_owned.iter().map(AsRef::as_ref).collect();
        binding_return_flow = evaluate_binding_return_flow(
            probe,
            owner,
            &helpers,
            &reader_tests,
            &|name| facts.functions.iter().filter(|f| f.name == name).count(),
            &import_sources,
            &index.package_names,
        );
    }
    // RIPR-SPEC-0133: detect assertion-shaped owners (oracles) here, where the
    // full index is available; the context carries the verdict so guidance can
    // be reframed. The exposure class is never changed by this flag.
    let owner_assertion_shaped =
        owner_fn.is_some_and(|owner| is_assertion_shaped_owner(owner, index));
    let mut context = ProbeContext::new(
        probe,
        owner_fn,
        related_tests,
        owner_assertion_shaped,
        index,
        workspace_complete,
    )
    .with_helper_chain(helper_chain)
    .with_file_use_statements(candidate_index.file_use_statements())
    .with_owner_pin_syntax(candidate_index.owner_pin_syntax())
    .with_implicit_expansion(candidate_index.implicit_expansion())
    .with_unseen_reach_names(candidate_index.unseen_reach_names())
    .with_test_value_facts(candidate_index.test_value_facts())
    .with_owner_caller_names(candidate_index.owner_caller_names())
    .with_diff_touched(candidate_index.diff_touched());
    context.propagation_origin = propagation_origin;
    context.const_readers = const_readers;
    context.const_flow = const_flow;
    context.binding_return_flow = binding_return_flow;
    // #14852: a returned constant replaced by a different constant, read
    // from the owner's base-side body in the diff (never `probe.before`).
    context.constant_tail_change = changed_file.zip(owner_fn).and_then(|(changed, owner)| {
        super::classify::constant_tail_change(
            probe,
            owner,
            changed,
            index,
            candidate_index.module_declarations(),
            candidate_index.base_may_rebind_trusted_macros(),
        )
    });
    // #14936: a deleted early return giving the value the remaining tail
    // gives is not discriminated by a pin on the owner's return.
    context.deleted_guard_return = changed_file.zip(owner_fn).and_then(|(changed, owner)| {
        super::classify::deleted_guard_return(
            probe,
            owner,
            changed,
            index,
            candidate_index.module_declarations(),
            candidate_index.base_may_rebind_trusted_macros(),
        )
    });
    // #15104: the legacy constant-tail edge reads only the new-side owner,
    // so it asks the shared owner's gate decision whether a test may run a
    // `cfg` twin instead, only for a probe that edge would read.
    context.owner_may_be_swapped = owner_fn.is_some_and(|owner| {
        super::classify::changes_constant_owner_tail(probe, owner)
            && find_file_facts(index, &owner.file).is_none_or(|facts| {
                crate::analysis::diff::owner_may_be_swapped(
                    facts.source.as_ref(),
                    &owner.file,
                    candidate_index.module_declarations(),
                    &owner.name,
                    owner.start_line,
                    owner.end_line,
                )
            })
    });
    context.compile_time_guarded = owner_fn.is_none()
        && candidate_index
            .probe_index_file(probe, index)
            .and_then(|file| find_file_facts(index, &file))
            .is_some_and(|facts| {
                facts.source.contains("assert")
                    && super::classify::constrained_by_compile_time_assertion(
                        &crate::analysis::extract::mask_comments_and_strings(&facts.source),
                        probe.location.line,
                        probe.changed_const_name(),
                    )
            });
    // #15933: an added line inside a split `compile_error!` (only its message
    // changed) holds no macro name of its own; its line in the new file
    // places it. A removed probe's line is where the deletion sits, so it is
    // not read this way.
    context.in_compile_error = owner_fn.is_none()
        && probe.family == ProbeFamily::StaticUnknown
        && probe.after.is_some()
        && candidate_index
            .probe_index_file(probe, index)
            .and_then(|file| find_file_facts(index, &file))
            .is_some_and(|facts| {
                crate::analysis::probes::compile_error_lines(&facts.source)
                    .contains(&probe.location.line)
            });
    context.unmounted_build_script =
        candidate_index.probe_in_unmounted_build_script(probe, owner_fn, index);
    // #14815: a prefix `-`/`!` added to or removed from the owner's whole
    // one-line tail, read from the diff so the base-side owner is established.
    context.unary_tail = owner_fn.zip(changed_file).and_then(|(owner, changed)| {
        super::classify::unary_tail_change(
            probe,
            owner,
            changed,
            index,
            candidate_index.owner_pin_syntax(),
            candidate_index.module_declarations(),
        )
    });
    // #14816: an `if` condition forced to a literal `true`/`false`, read
    // from the diff so the base-side owner is established.
    context.literal_condition = owner_fn.zip(changed_file).and_then(|(owner, changed)| {
        super::classify::literal_condition_change(
            probe,
            owner,
            changed,
            index,
            candidate_index.module_declarations(),
        )
    });
    // #15272: the base-side owner for any one-line predicate or return-value
    // change, so agreeing asserted inputs do not read as a discriminator.
    context.owner_baseline = owner_fn.zip(changed_file).and_then(|(owner, changed)| {
        let tests = context.related_test_summaries();
        super::classify::sole_line_owner_baseline(
            probe,
            owner,
            &tests,
            changed,
            index,
            candidate_index.module_declarations(),
        )
    });
    context.owner_sole_change = changed_file
        .zip(owner_fn)
        .and_then(|(changed, owner)| owner_sole_change(changed, owner, probe.location.line));
    let reveal_expression = parser_expression_for_probe(
        index,
        &probe.location.file,
        probe.location.line,
        &probe.family,
        &probe.expression,
    )
    .unwrap_or(&probe.expression);
    let mut evidence =
        ClassifiedProbeEvidence::gather(&context, reveal_expression, transitive_reach);
    #[cfg(feature = "lang-rust")]
    {
        context.tier_flow = changed_file
            .and_then(|changed| {
                let owner = owner_fn?;
                let tests: Vec<&TestSummary> = context
                    .related_tests
                    .iter()
                    .map(|(test, _)| *test)
                    .collect();
                super::classify::evaluate_tier_flow(
                    probe,
                    owner,
                    changed,
                    &tests,
                    index,
                    candidate_index.owner_pin_syntax(),
                    workspace_complete,
                )
            })
            .filter(|flow| {
                let matching = |row: &RelatedTest| {
                    row.name == flow.test && row.file == flow.file && row.line == flow.line
                };
                evidence.related_tests.iter().any(|row| {
                    matching(row) && row.oracle.as_deref() == Some(flow.assertion.as_str())
                }) || (evidence.related_tests_matched_total == evidence.related_tests.len()
                    && evidence.related_tests.len() < super::classify::RELATED_TESTS_RENDER_CAP
                    && evidence.related_tests.iter().any(matching))
            });
    }
    #[cfg(not(feature = "lang-rust"))]
    let _ = changed_file;
    // RIPR-SPEC-0048: a changed constant decided by evaluation takes its class
    // from the evaluation; every other probe is classified as before.
    let class = match (
        context.const_flow.as_ref(),
        context.binding_return_flow.as_ref(),
    ) {
        (Some(flow), _) => evidence.apply_const_flow(flow),
        (None, Some(flow)) => evidence.apply_binding_return_flow(flow),
        (None, None) => evidence.classify(context.probe),
    };
    #[cfg(feature = "lang-rust")]
    let class = context
        .tier_flow
        .as_ref()
        .map_or(class, |flow| evidence.apply_tier_flow(flow));
    // #7532: `build_finding` rewrites a `no_static_path` finding's misses;
    // keep reveal's so a withheld finding can report them again.
    let reveal_misses: Vec<Option<RelatedTestMiss>> = evidence
        .related_tests
        .iter()
        .map(|test| test.miss)
        .collect();

    let complete_proximity_oracles_only = evidence.complete_proximity_oracles_only;
    let direct_rows = std::mem::take(&mut evidence.direct_rows);
    let mut finding = build_finding_with_origins(&context, class, evidence, value_origins);
    #[cfg(feature = "lang-rust")]
    if context.tier_flow.is_some() {
        finding.probe.expected_sinks = vec!["return value".to_string()];
        finding.probe.required_oracles = vec!["exact assertion on returned value".to_string()];
    }
    if context.compile_time_guarded {
        withhold_compile_time_guard_as_unknown(&mut finding);
    }
    if let Some(chain) = resolved_chain.as_ref() {
        withhold_helper_uniqueness_as_unknown(&mut finding, chain, index, &reveal_misses);
    }
    // RIPR-SPEC-0352: record a receiver blocked only by an unverifiable macro
    // while the run-shared syntax memo is in scope; the language post-pass
    // decides.
    super::classify::mark_receiver_unestablished(&mut finding, owner_fn, index);
    let pre_cap_syntax_only = super::classify::pre_cap_syntax_only(&finding, index, &direct_rows);
    if complete_proximity_oracles_only
        && let Some(owner) = context
            .owner_fn
            .filter(|owner| owner.impl_context == crate::analysis::facts::FunctionImplContext::Free)
    {
        super::language::apply_complete_proximity_macro_limit(&mut finding, index, &owner.name);
    }
    read_trace.finish();
    (finding, pre_cap_syntax_only)
}

/// Evidence line that marks a finding whose classification stopped on an
/// internal error (#11116). Present only on [`classification_incomplete_finding`].
pub(in crate::analysis) const CLASSIFICATION_INCOMPLETE_EVIDENCE: &str = "classification_incomplete: classification of this probe stopped on an internal error; no exposure claim is made";

/// The fail-closed stand-in for a probe whose classification panicked
/// (#11116). One probe's internal failure must not abort the run or read as a
/// result: the probe keeps its identity and location but is `static_unknown`
/// with every stage unknown, no related tests, no discriminator and no
/// canonical gap, so it can never be `exposed` or an actionable repair signal.
/// The panic payload is not echoed: it can quote repository text and the
/// installed panic hook has already reported it.
pub(in crate::analysis) fn classification_incomplete_finding(probe: &Probe) -> Finding {
    let stage = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        "Not established: classification of this probe stopped on an internal error",
    );
    Finding {
        analysis_scope: AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: probe.id.0.clone(),
        canonical_gap: None,
        probe: probe.clone(),
        class: ExposureClass::StaticUnknown,
        ripr: RiprEvidence {
            reach: stage.clone(),
            infect: stage.clone(),
            propagate: stage.clone(),
            reveal: RevealEvidence {
                observe: stage.clone(),
                discriminate: stage,
            },
        },
        confidence: 0.0,
        evidence: vec![
            CLASSIFICATION_INCOMPLETE_EVIDENCE.to_string(),
            format!("{LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX}the changed probe"),
            format!("{LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX}classification of this probe"),
            format!("{LIMITATION_ANALYZER_ROUTE_PREFIX}analysis/classifier"),
            format!(
                "{LIMITATION_NON_CLAIM_PREFIX}no test gap and no exposure are established for this probe"
            ),
        ],
        missing: vec![
            "classification abstains: ripr stopped on an internal error while classifying this probe".to_string(),
        ],
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: vec![StopReason::StaticProbeUnknown],
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: Some(
            "ripr could not classify this change because of an internal error, so it makes no claim about whether a test would notice it. Inspect the related tests by hand and report the failure at https://github.com/EffortlessMetrics/ripr-swarm/issues.".to_string(),
        ),
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        source_currentness: SourceCurrentness::UnresolvedSubject,
        base_line: None,
    }
}

/// Proc-macro code is exercised through `#[derive]`/attribute expansion in
/// another crate, so a name scan finding no test call proves nothing about
/// reach. `no_static_path` there is an unsupported claim (serde_derive,
/// #8999): the honest state is `static_unknown`. The language adapter calls
/// this after the transitive and macro witness searches, so a concrete
/// candidate-test pointer they found stays in the evidence. Fail closed: only
/// `no_static_path` in the lib root or its modules (see
/// `MemberCrates::is_proc_macro_library_file`) is rewritten, to the
/// non-actionable unknown, and so is a `static_unknown` that still carries a
/// ruled-out `reach no` (#10088); no other class is touched or promoted.
pub(in crate::analysis) fn withhold_proc_macro_no_path_as_unknown(
    finding: &mut Finding,
    index: &RustIndex,
) {
    // #10088: an unmodelled-syntax probe (`let mut n = 0;`, `n += 1;`) is
    // classified `static_unknown` directly, without passing through
    // `no_static_path`, when its owner may be reached unseen (named elsewhere
    // in the workspace outside its own fn line, or a std-trait impl method).
    // It still carries the ruled-out `reach no` and its "no static test path" wording: the same
    // unsupported claim, so it is rewritten the same way.
    let reach_ruled_out = match finding.class {
        ExposureClass::NoStaticPath => true,
        ExposureClass::StaticUnknown => finding.ripr.reach.state == StageState::No,
        _ => false,
    };
    if !reach_ruled_out
        || !index
            .member_crates
            .is_proc_macro_library_file(&finding.probe.location.file)
    {
        return;
    }
    finding.class = ExposureClass::StaticUnknown;
    let unknown = |summary: &str| StageEvidence::new(StageState::Unknown, Confidence::Low, summary);
    // The `no_static_path` rewrite set the later stages to `no` ("no test
    // can activate/observe/discriminate"). That follows from reach being
    // ruled out, which is now unknown; replace those stages and their
    // copied evidence lines. A negative the stage established on its own
    // evidence keeps its state.
    // The infection summary of a finding with no reached test says no tests
    // were found; for proc-macro code that is the expansion boundary, not an
    // absence of tests.
    let mut stale: Vec<String> = Vec::new();
    if finding
        .ripr
        .infect
        .summary
        .starts_with("No tests were found")
        || finding
            .ripr
            .infect
            .summary
            .starts_with("No statically reachable test path was found")
    {
        stale.push(finding.ripr.infect.summary.clone());
        finding.ripr.infect = unknown(
            "Not established: tests may exercise this proc-macro code through derive or attribute expansion, which ripr does not follow",
        );
    }
    let ruled_out = |stage: &StageEvidence| {
        stage.state == StageState::No
            && (stage
                .summary
                .starts_with("No test reaches the changed owner, so no test can ")
                || stage.summary == NO_REACHABLE_TEST_OBSERVE_SUMMARY
                || stage.summary == NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY)
    };
    stale.extend(
        [
            &finding.ripr.infect,
            &finding.ripr.reveal.observe,
            &finding.ripr.reveal.discriminate,
        ]
        .into_iter()
        .filter(|stage| ruled_out(stage))
        .map(|stage| stage.summary.clone()),
    );
    for (stage, summary) in [
        (
            &mut finding.ripr.infect,
            "Not established: tests may exercise this proc-macro code through derive or attribute expansion, which ripr does not follow",
        ),
        (
            &mut finding.ripr.reveal.observe,
            "Not established: whether a derive-expanding test observes this change",
        ),
        (
            &mut finding.ripr.reveal.discriminate,
            "Not established: whether a derive-expanding test discriminates this change",
        ),
    ] {
        if ruled_out(stage) {
            *stage = unknown(summary);
        }
    }
    finding
        .evidence
        .retain(|line| !stale.iter().any(|summary| line == summary));
    finding.ripr.reach = unknown(
        "ripr cannot see whether tests reach this proc-macro code because they exercise it through derive or attribute expansion",
    );
    let ripr = &finding.ripr;
    finding.confidence = finding.confidence.min(confidence_score(
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
        &finding.class,
    ));
    // Those two reasons say the class stays `no_static_path`; drop them so
    // class and stop reason agree. The witness pointer they came with stays
    // in the evidence and static limit. `static_probe_unknown` is the
    // unknown class's own reason; the proc-macro cause is in the evidence.
    finding.stop_reasons.retain(|reason| {
        !matches!(
            reason,
            StopReason::TransitiveReachUnresolved | StopReason::MacroReachUnresolved
        )
    });
    if !finding
        .stop_reasons
        .contains(&StopReason::StaticProbeUnknown)
    {
        finding.stop_reasons.push(StopReason::StaticProbeUnknown);
    }
    finding.missing = vec![
        "proc-macro reach abstains: tests exercise this code through derive or attribute expansion, which ripr does not follow".to_string(),
    ];
    finding.activation.missing_discriminators.clear();
    finding.recommended_next_step = Some(
        "This is proc-macro code, which tests normally reach through `#[derive]` or an attribute in another crate; ripr does not expand macros, so it does not claim that no test reaches this change. Inspect the tests that apply the macro, and add one only if none already does.".to_string(),
    );
    finding.evidence.retain(|line| {
        !line.contains("No static test path") && !line.contains(evidence::UNREFERENCED_IN_WORKSPACE)
    });
    finding.evidence.push(
        "proc_macro_expansion: changed code is in a proc-macro crate; tests reach it through derive or attribute expansion".to_string(),
    );
    if finding.static_limit_kind.is_none() {
        finding.evidence.extend([
            format!("{LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX}changed proc-macro code"),
            format!(
                "{LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX}the derive or attribute expansion that tests exercise"
            ),
            format!("{LIMITATION_ANALYZER_ROUTE_PREFIX}analysis/classifier"),
            format!(
                "{LIMITATION_NON_CLAIM_PREFIX}no missing test is established; expansion-based reach is not modelled"
            ),
        ]);
    }
    // A suggested-location row never called the owner; in proc-macro code
    // that is not a missing call.
    for test in &mut finding.related_tests {
        test.miss = test
            .miss
            .filter(|miss| *miss != RelatedTestMiss::NoCallPath);
    }
}

/// #12040: a changed continuation line of a multi-line compile-time assertion
/// is classified like any ownerless predicate (`no_static_path`), but a
/// violating edit fails to build; "no test reaches it" is the wrong claim. The
/// class abstains as `static_unknown` with the build-time reason, exactly as
/// the assertion's head line does. Only `no_static_path` is rewritten; nothing
/// is promoted or credited.
fn withhold_compile_time_guard_as_unknown(finding: &mut Finding) {
    let reach_ruled_out = match finding.class {
        ExposureClass::NoStaticPath => true,
        ExposureClass::StaticUnknown => finding.ripr.reach.state == StageState::No,
        _ => false,
    };
    if !reach_ruled_out {
        return;
    }
    finding.class = ExposureClass::StaticUnknown;
    let unknown = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        "Not established: a compile-time assertion constrains this line, and tests are not what checks it",
    );
    let mut stale: Vec<String> = Vec::new();
    for stage in [
        &mut finding.ripr.reach,
        &mut finding.ripr.infect,
        &mut finding.ripr.propagate,
        &mut finding.ripr.reveal.observe,
        &mut finding.ripr.reveal.discriminate,
    ] {
        if stage.state == StageState::No {
            stale.push(stage.summary.clone());
            *stage = unknown.clone();
        }
    }
    finding
        .evidence
        .retain(|line| !stale.contains(line) && !line.contains("No static test path"));
    let ripr = &finding.ripr;
    finding.confidence = finding.confidence.min(confidence_score(
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
        &finding.class,
    ));
    finding.stop_reasons.retain(|reason| {
        !matches!(
            reason,
            StopReason::TransitiveReachUnresolved | StopReason::MacroReachUnresolved
        )
    });
    finding.missing = vec![
        "compile-time assertion constrains this line: the build, not a test, checks the new value against it; ripr has not evaluated it"
            .to_string(),
    ];
    finding.activation.missing_discriminators.clear();
    for test in &mut finding.related_tests {
        test.miss = test
            .miss
            .filter(|miss| *miss != RelatedTestMiss::NoCallPath);
    }
    finding.recommended_next_step = super::classify::recommended_next_step(
        &finding.probe,
        &finding.class,
        false,
        &finding.stop_reasons,
    );
}

/// #11544: an owner whose only candidate tests sit inside opaque property
/// macros (`proptest!`, `quickcheck!`) has no ruled-out reach: the macro's
/// own limitation says expansion, collection and reach are unresolved. Calling
/// that `no_static_path` ("no test path found") contradicts the finding's own
/// `non_claim`, so the class abstains as `static_unknown` and the wording
/// stops asserting an absent test. Only `no_static_path` is rewritten; an
/// owner no property macro mentions never reaches this function, and nothing
/// is promoted or credited.
pub(in crate::analysis) fn withhold_property_macro_no_path_as_unknown(finding: &mut Finding) {
    if finding.class != ExposureClass::NoStaticPath {
        return;
    }
    finding.class = ExposureClass::StaticUnknown;
    let unknown = |summary: &str| StageEvidence::new(StageState::Unknown, Confidence::Low, summary);
    let mut stale: Vec<String> = Vec::new();
    for (stage, summary) in [
        (
            &mut finding.ripr.reveal.observe,
            "Not established: whether a test inside the property macro observes this change",
        ),
        (
            &mut finding.ripr.reveal.discriminate,
            "Not established: whether a test inside the property macro discriminates this change",
        ),
    ] {
        if stage.state == StageState::No
            && (stage.summary == NO_REACHABLE_TEST_OBSERVE_SUMMARY
                || stage.summary == NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY)
        {
            stale.push(stage.summary.clone());
            *stage = unknown(summary);
        }
    }
    finding.evidence.retain(|line| {
        !stale.contains(line)
            && !line.contains("No static test path")
            && !line.contains(evidence::UNREFERENCED_IN_WORKSPACE)
    });
    let ripr = &finding.ripr;
    finding.confidence = finding.confidence.min(confidence_score(
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
        &finding.class,
    ));
    // Keep `macro_reach_unresolved`: its human gloss ("a test may reach this
    // through a macro ripr does not expand") is the accurate reason for an
    // unknown, while `static_probe_unknown` would claim the change itself
    // could not be modeled and invite an add-a-test step.
    finding
        .stop_reasons
        .retain(|reason| *reason != StopReason::StaticProbeUnknown);
    if !finding
        .stop_reasons
        .contains(&StopReason::MacroReachUnresolved)
    {
        finding.stop_reasons.push(StopReason::MacroReachUnresolved);
    }
    finding.missing = vec![
        "property-macro reach abstains: ripr does not expand the macro or collect its tests"
            .to_string(),
    ];
    finding.activation.missing_discriminators.clear();
    for test in &mut finding.related_tests {
        test.miss = test
            .miss
            .filter(|miss| *miss != RelatedTestMiss::NoCallPath);
    }
}

/// #7080: a helper chain refused only because an entry name is not unique
/// is not "no test reaches the owner". Relation stays refused (fail closed);
/// when a test actually calls that ambiguous name, the finding abstains as
/// `static_unknown` and names the function. A uniqueness stop that no test
/// enters, including a unique wrapper of a non-unique helper, a
/// receiver/foreign path that only shares the bare name (`req.parse()`,
/// `req.r#parse()`, `foreign::r#parse()`), or a type-qualified sibling of
/// the uniqueness-stop hop (`B::parse` when the hop is `A::parse`), stays
/// `no_static_path` (#7270 / #7268). After the class rewrite, reach is an
/// identity-unknown stage (not `no`) and the stop reason names callee
/// identity rather than a missing probe shape (#7272).
fn withhold_helper_uniqueness_as_unknown(
    finding: &mut Finding,
    chain: &HelperChain,
    index: &RustIndex,
    reveal_misses: &[Option<RelatedTestMiss>],
) {
    if finding.class != ExposureClass::NoStaticPath {
        return;
    }
    let Some(entry) = ambiguous_helper_entry_called_by_tests(chain, index) else {
        return;
    };
    finding.class = ExposureClass::StaticUnknown;
    finding.ripr.reach = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        format!(
            "ripr cannot tell which `{entry}` a test calls because that name is not unique in the workspace"
        ),
    );
    let ripr = &finding.ripr;
    finding.confidence = finding.confidence.min(confidence_score(
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
        &finding.class,
    ));
    finding
        .stop_reasons
        .retain(|reason| *reason != StopReason::StaticProbeUnknown);
    if !finding
        .stop_reasons
        .contains(&StopReason::HelperIdentityUnresolved)
    {
        finding
            .stop_reasons
            .push(StopReason::HelperIdentityUnresolved);
    }
    finding.missing = vec![format!(
        "helper chain abstains: `{entry}` is not a unique function in the workspace"
    )];
    finding.activation.missing_discriminators.clear();
    finding.recommended_next_step = Some(format!(
        "ripr cannot tell which `{entry}` a test calls because that name is not unique in the workspace, so it does not claim that no test reaches this change. Disambiguate the function, or add a test that calls a unique owner, only if none already does."
    ));
    finding.evidence.retain(|line| {
        !line.contains("No static test path") && !line.contains(evidence::UNREFERENCED_IN_WORKSPACE)
    });
    finding.evidence.push(format!(
        "helper_chain_uniqueness: `{entry}` is not a unique function in the workspace; tests call that name"
    ));
    finding.evidence.extend([
        format!("{LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX}tests call `{entry}`"),
        format!(
            "{LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX}which `{entry}` definition the tests invoke"
        ),
        format!("{LIMITATION_ANALYZER_ROUTE_PREFIX}analysis/classify/helper-transfer"),
        format!(
            "{LIMITATION_NON_CLAIM_PREFIX}no missing test is established; the helper-chain relation stays refused"
        ),
    ]);
    restore_reveal_misses(&mut finding.related_tests, reveal_misses);
}

/// #7532: a withheld finding reports the miss `reveal` recorded for each
/// row rather than the `no_call_path` the `no_static_path` annotation wrote.
/// Unlike other `static_unknown` findings, a `no_call_path` from `reveal`
/// itself is cleared too: the abstention is about which function the tests
/// call, so it establishes no missing call. `build_finding` keeps reveal's
/// row order, so rows pair by position.
fn restore_reveal_misses(
    related_tests: &mut [RelatedTest],
    reveal_misses: &[Option<RelatedTestMiss>],
) {
    for (test, reveal_miss) in related_tests.iter_mut().zip(reveal_misses) {
        test.miss = reveal_miss.filter(|miss| *miss != RelatedTestMiss::NoCallPath);
    }
}

/// #14387: the old text of `line` when it is the one line of `owner` the diff
/// replaces: exactly one added line inside the owner, at `line`, paired with
/// exactly one removed line inside it.
fn owner_sole_change(
    changed: &crate::analysis::diff::ChangedFile,
    owner: &crate::analysis::rust_index::FunctionSummary,
    line: usize,
) -> Option<String> {
    let inside = |at: usize| (owner.start_line..=owner.end_line).contains(&at);
    let mut added = changed
        .added_lines
        .iter()
        .filter(|added| inside(added.new_side_line));
    let mut removed = changed
        .removed_lines
        .iter()
        .filter(|removed| inside(removed.new_side_line));
    let (Some(added), None, Some(removed), None) =
        (added.next(), added.next(), removed.next(), removed.next())
    else {
        return None;
    };
    let paired = changed.replaced_line_counterpart(line)?;
    // The counterpart must be this very removed line, not one elsewhere in
    // the file with the same text (#14786 review).
    (added.new_side_line == line && std::ptr::eq(paired, removed)).then(|| removed.text.clone())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::analysis::classify::{recommended_next_step, stop_reasons};
    use crate::analysis::facts::{FunctionImplContext, FunctionSourceRole};
    use crate::analysis::rust_index::{
        CallFact, FileFacts, FunctionSummary, LiteralFact, OracleFact, ProbeShapeFact,
        ProbeShapeKind, ReturnFact, TestSummary, extract_identifier_tokens,
    };
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn given_owner_symbol_when_resolving_owner_then_matches_full_identity() {
        let crate_b_fn = function("crates/crate_b/src/lib.rs", "score");
        let crate_a_fn = function("crates/crate_a/src/lib.rs", "score");
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![crate_b_fn, crate_a_fn],
            tests: vec![
                test(
                    "crates/crate_b/tests/score.rs",
                    "crate_b_score_test",
                    "score(2)",
                    "assert_eq!(score(2), 3);",
                ),
                test(
                    "crates/crate_a/tests/score.rs",
                    "crate_a_score_test",
                    "score(1)",
                    "assert_eq!(score(1), 2);",
                ),
            ],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:crate_a:score".to_string()),
            location: SourceLocation::new("crates/crate_a/src/lib.rs", 2, 1),
            owner: Some(SymbolId("crates/crate_a/src/lib.rs::score".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: None,
            after: Some("score + 1".to_string()),
            expression: "score + 1".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(finding.related_tests[0].name, "crate_a_score_test");
    }

    #[test]
    fn given_unrelated_test_mentions_probe_token_when_owner_is_not_called_then_no_static_path() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "discounted_total")],
            tests: vec![TestSummary {
                name: "token_label_includes_token_text".to_string(),
                file: PathBuf::from("tests/tokens.rs"),
                start_line: 1,
                end_line: 4,
                body: "token_label(\"discount_threshold\");\nassert_eq!(token_label(\"discount_threshold\"), \"token:discount_threshold\");".into(),
                calls: vec![CallFact {
                    line: 1,
                    name: "token_label".to_string(),
                    text: "token_label(\"discount_threshold\")".to_string().into(),
                }].into(),
                assertions: vec![oracle_fact(
                    "assert_eq!(token_label(\"discount_threshold\"), \"token:discount_threshold\");",
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )],
                literals: vec![LiteralFact {
                    line: 1,
                    value: "\"discount_threshold\"".to_string(),
                }].into(),
                attrs: crate::analysis::facts::SharedFactSlice::empty(),
                nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                generated: None,
            }],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::discounted_total".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount >= discount_threshold".to_string()),
            expression: "amount >= discount_threshold".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert!(finding.related_tests.is_empty());
    }

    fn function_with_calls(file: &str, name: &str, calls: &[(&str, &str)]) -> FunctionSummary {
        let mut owner = function(file, name);
        owner.calls = calls
            .iter()
            .map(|(callee, text)| CallFact {
                line: 2,
                name: callee.to_string(),
                text: text.to_string().into(),
            })
            .collect();
        owner
    }

    fn test_calling(file: &str, name: &str, callee: &str, text: &str) -> TestSummary {
        TestSummary {
            name: name.to_string(),
            file: PathBuf::from(file),
            start_line: 1,
            end_line: 4,
            body: format!("{text};").into(),
            calls: vec![CallFact {
                line: 1,
                name: callee.to_string(),
                text: text.to_string().into(),
            }]
            .into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    fn uniqueness_parse_index(call_text: &str) -> RustIndex {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "digit_after_wildcard",
                "parse",
                call_text,
            )],
            ..Default::default()
        })
    }

    /// `A::parse` hops to unique `op`; `B::parse` makes the name non-unique.
    /// Distinct `Impl` contexts so a qualified sibling is not the hop (#7268).
    fn uniqueness_qualified_hop_index(call_text: &str) -> RustIndex {
        let mut hop = function_with_calls("src/a.rs", "parse", &[("op", "op(bytes)")]);
        hop.impl_context = FunctionImplContext::Impl {
            self_type: "A".to_string(),
        };
        let mut sibling = function("src/b.rs", "parse");
        sibling.impl_context = FunctionImplContext::Impl {
            self_type: "B".to_string(),
        };
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/op.rs", "op"), hop, sibling],
            tests: vec![test_calling(
                "tests/req.rs",
                "digit_after_wildcard",
                "parse",
                call_text,
            )],
            ..Default::default()
        })
    }

    fn assert_uniqueness_unknown_identity_stage(finding: &Finding, entry: &str) {
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(finding.ripr.reach.state, StageState::Unknown);
        assert_ne!(finding.ripr.reach.state, StageState::No);
        assert!(
            finding.ripr.reach.summary.contains(&format!("`{entry}`"))
                && finding.ripr.reach.summary.contains("not unique"),
            "{}",
            finding.ripr.reach.summary
        );
        assert!(
            finding
                .stop_reasons
                .contains(&StopReason::HelperIdentityUnresolved),
            "{:?}",
            finding.stop_reasons
        );
        assert!(
            !finding
                .stop_reasons
                .contains(&StopReason::StaticProbeUnknown),
            "{:?}",
            finding.stop_reasons
        );
        assert!(
            finding
                .evidence
                .iter()
                .all(|line| !line.contains("No static test path")),
            "{:?}",
            finding.evidence
        );
        let gloss = StopReason::HelperIdentityUnresolved.describe();
        assert!(
            gloss.contains("workspace function") && gloss.contains("not unique"),
            "{gloss}"
        );
        assert!(!gloss.contains("probe"), "{gloss}");
    }

    fn helper_probe(file: &str, owner: &str) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId(format!("probe:{file}:{owner}")),
            location: SourceLocation::new(file, 2, 1),
            owner: Some(SymbolId(format!("{file}::{owner}"))),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("bytes.get(1) == Some(&b'=')".to_string()),
            expression: "bytes.get(1) == Some(&b'=')".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        }
    }

    // #7080: tests call the non-unique helper-chain entry; the relation stays
    // refused, but the finding must not read as "no test reaches the owner".
    #[test]
    fn given_helper_chain_refused_for_non_unique_entry_when_tests_call_it_then_static_unknown() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "digit_after_wildcard",
                "parse",
                "parse(\">=1.0\")",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_uniqueness_unknown_identity_stage(&finding, "parse");
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.relation_reason != Some(RelationReason::HelperOwnerCall)),
            "uniqueness refusal stays fail-closed: {:?}",
            finding.related_tests
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("`parse`") && line.contains("not a unique function")),
            "{:?}",
            finding.missing
        );
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| {
                    step.contains("`parse`") && !step.contains("no static test path")
                }),
            "{:?}",
            finding.recommended_next_step
        );
    }

    // #7080 negative: tests call a unique wrapper of a non-unique helper.
    #[test]
    fn given_helper_chain_refused_for_non_unique_callee_when_tests_call_a_unique_wrapper_then_no_static_path()
     {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/internal.rs", "inner"),
                function("src/lib.rs", "inner"),
                function_with_calls("src/lib.rs", "outer", &[("inner", "internal::inner(a, b)")]),
            ],
            tests: vec![test_calling(
                "tests/it.rs",
                "outer_returns_difference",
                "outer",
                "outer(10, 3)",
            )],
            ..Default::default()
        });
        let finding = classify_probe(
            &helper_probe("src/internal.rs", "inner"),
            &index,
            true,
            None,
        );

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert!(
            !finding
                .stop_reasons
                .contains(&StopReason::HelperIdentityUnresolved)
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("No static test path")),
            "{:?}",
            finding.missing
        );
    }

    // #7080: `req.parse()` shares the bare name with the non-unique helper
    // but is not that entry; hiding the gap as `static_unknown` would
    // drop it from exposure review.
    #[test]
    fn given_helper_chain_refused_for_non_unique_entry_when_tests_only_call_a_receiver_then_no_static_path()
     {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "parses_on_the_value",
                "parse",
                "req.parse()",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("No static test path")),
            "{:?}",
            finding.missing
        );
    }

    // #7270: `req.r#parse()` is the same receiver call with a raw-identifier
    // method spelling. `CallFact.name` is still `parse`; the `r#` must not
    // make `named_entry_kinds` treat it as a free workspace `parse`.
    #[test]
    fn given_helper_chain_refused_when_tests_only_call_a_raw_ident_receiver_then_no_static_path() {
        let index = uniqueness_parse_index(r#"req.r#parse(">=1.0")"#);
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert!(
            !finding
                .stop_reasons
                .contains(&StopReason::HelperIdentityUnresolved)
        );
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.relation_reason != Some(RelationReason::HelperOwnerCall)),
            "relation stays refused: {:?}",
            finding.related_tests
        );
    }

    // #7270: `foreign::r#parse()` is a foreign-qualified path, not a
    // workspace free `parse`. Pin Free like the `foreign::Parser::<u8>::parse`
    // control: Unknown would still admit any TypePath.
    #[test]
    fn given_helper_chain_refused_when_tests_only_call_a_raw_ident_foreign_path_then_no_static_path()
     {
        let mut parse = function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]);
        parse.impl_context = FunctionImplContext::Free;
        let mut twin = function("src/other.rs", "parse");
        twin.impl_context = FunctionImplContext::Free;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/op.rs", "op"), parse, twin],
            tests: vec![test_calling(
                "tests/req.rs",
                "from_foreign_parser",
                "parse",
                r#"foreign::r#parse(">=1.0")"#,
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert!(
            !finding
                .stop_reasons
                .contains(&StopReason::HelperIdentityUnresolved)
        );
    }

    // The two parse functions leave both callers' paths to op unresolved.
    // Withholding clears the file-only no_call_path, including for the
    // assertion-free caller (#7532, #14808).
    #[test]
    fn given_withheld_helper_uniqueness_finding_then_rows_keep_reveal_misses() {
        let unasserted = test_calling("src/op.rs", "accepts_wildcard", "parse", "parse(\">=1.0\")");
        let mut smoke = test_calling("src/op.rs", "accepts_caret", "parse", "parse(\"^1\")");
        smoke.assertions = vec![oracle_fact(
            "assert!(parse(\"^1\").is_ok());",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        )];
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![unasserted, smoke],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_uniqueness_unknown_identity_stage(&finding, "parse");
        let rows: Vec<(&str, Option<RelationReason>, Option<RelatedTestMiss>)> = finding
            .related_tests
            .iter()
            .map(|test| (test.name.as_str(), test.relation_reason, test.miss))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("accepts_caret", Some(RelationReason::SameTestFile), None),
                ("accepts_wildcard", Some(RelationReason::SameTestFile), None),
            ]
        );
    }

    // #7532: a `no_call_path` from `reveal` is cleared as well; the
    // abstention establishes no missing call. Rows pair by position.
    #[test]
    fn given_reveal_misses_when_restored_then_no_call_path_is_cleared() {
        let row = |miss| RelatedTest {
            name: "row".to_string(),
            file: PathBuf::from("tests/row.rs"),
            line: 1,
            oracle: None,
            oracle_kind: OracleKind::Unknown,
            oracle_strength: OracleStrength::None,
            relation_reason: Some(RelationReason::SameModule),
            relation_confidence: None,
            miss,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        };
        let mut rows = vec![
            row(Some(RelatedTestMiss::NoCallPath)),
            row(Some(RelatedTestMiss::NoCallPath)),
            row(Some(RelatedTestMiss::NoCallPath)),
            row(Some(RelatedTestMiss::AssertionNotObserving)),
        ];
        restore_reveal_misses(
            &mut rows,
            &[
                Some(RelatedTestMiss::AssertionNotCredited),
                Some(RelatedTestMiss::NoCallPath),
                None,
                Some(RelatedTestMiss::AssertionNotObserving),
            ],
        );
        assert_eq!(
            rows.iter().map(|test| test.miss).collect::<Vec<_>>(),
            vec![
                Some(RelatedTestMiss::AssertionNotCredited),
                None,
                None,
                Some(RelatedTestMiss::AssertionNotObserving),
            ]
        );
    }

    // #7270 / retain #7080: bare `r#parse(...)` is the same identifier as
    // `parse(...)` and still enters the uniqueness rewrite.
    #[test]
    fn given_helper_chain_refused_when_tests_call_bare_raw_ident_parse_then_static_unknown() {
        let index = uniqueness_parse_index(r#"r#parse(">=1.0")"#);
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_uniqueness_unknown_identity_stage(&finding, "parse");
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("`parse`") && line.contains("not a unique function")),
            "{:?}",
            finding.missing
        );
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.relation_reason != Some(RelationReason::HelperOwnerCall)),
            "uniqueness refusal stays fail-closed: {:?}",
            finding.related_tests
        );
    }

    #[test]
    fn given_helper_chain_refused_when_tests_call_spaced_receiver_then_no_static_path() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "parses_on_the_value",
                "parse",
                "req. parse()",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_tests_call_a_local_parse_binding_then_no_static_path() {
        let mut local = test_calling(
            "tests/req.rs",
            "uses_local_parse",
            "parse",
            "parse(\">=1.0\")",
        );
        local.nested_fn_names = vec!["parse".to_string()].into();
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![local],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    // #7080: CallFact.text is the original line. A receiver plus a string
    // that contains `parse(` must not hide the gap as static_unknown.
    #[test]
    fn given_helper_chain_refused_when_receiver_shares_line_with_parse_string_then_no_static_path()
    {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "parses_on_the_value",
                "parse",
                r#"req.parse(); assert_eq!(message, "parse(")"#,
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_tests_call_foreign_qualified_from_str_then_no_static_path() {
        let mut from_str =
            function_with_calls("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let mut twin = function("src/other_from_str.rs", "from_str");
        twin.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
                from_str,
                twin,
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "from_json",
                "from_str",
                r#"serde_json::from_str(">=1.0")"#,
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_wrapper_only_foreign_qualifies_parse_then_no_static_path() {
        let mut parse = function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]);
        parse.impl_context = FunctionImplContext::Free;
        let mut twin = function("src/other.rs", "parse");
        twin.impl_context = FunctionImplContext::Free;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                parse,
                twin,
                function_with_calls(
                    "src/from_str.rs",
                    "from_str",
                    &[("parse", "serde_json::parse(text)")],
                ),
                function("src/other_from_str.rs", "from_str"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "from_req",
                "from_str",
                "VersionReq::from_str(\">=1.0\")",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_tests_call_parse_after_match_then_static_unknown() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "digit_after_wildcard",
                "parse",
                r#"match parse(">=1.0") { _ => {} }"#,
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
    }

    #[test]
    fn given_helper_chain_refused_when_call_text_is_fn_item_then_no_static_path() {
        let mut parse = function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]);
        parse.impl_context = FunctionImplContext::Free;
        let mut twin = function("src/other.rs", "parse");
        twin.impl_context = FunctionImplContext::Free;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/op.rs", "op"), parse, twin],
            tests: vec![test_calling(
                "tests/req.rs",
                "parse",
                "parse",
                "fn parse() { prop_assert_eq!(super::parse(1), 1); }",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_tests_call_generic_qualified_parse_then_no_static_path() {
        let mut parse = function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]);
        parse.impl_context = FunctionImplContext::Free;
        let mut twin = function("src/other.rs", "parse");
        twin.impl_context = FunctionImplContext::Free;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/op.rs", "op"), parse, twin],
            tests: vec![test_calling(
                "tests/req.rs",
                "from_foreign_parser",
                "parse",
                "foreign::Parser::<u8>::parse(value)",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_same_line_has_foreign_then_workspace_from_str_then_static_unknown()
     {
        let mut from_str =
            function_with_calls("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let mut twin = function("src/other_from_str.rs", "from_str");
        twin.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        for text in [
            r#"serde_json::from_str(a); VersionReq::from_str(b)"#,
            r#"VersionReq::from_str(b); serde_json::from_str(a)"#,
        ] {
            let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: vec![
                    function("src/op.rs", "op"),
                    function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                    function("src/other.rs", "parse"),
                    from_str.clone(),
                    twin.clone(),
                ],
                tests: vec![test_calling("tests/req.rs", "from_req", "from_str", text)],
                ..Default::default()
            });
            let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{text}");
        }
    }

    // #7268: `B::parse` is a distinct entity from the uniqueness-stop hop
    // `A::parse`. Crediting it as the ambiguous entry hides a real gap.
    #[test]
    fn given_helper_chain_refused_when_tests_call_qualified_sibling_of_hop_then_no_static_path() {
        let index = uniqueness_qualified_hop_index(r#"B::parse(">=1.0")"#);
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert!(
            !finding
                .stop_reasons
                .contains(&StopReason::HelperIdentityUnresolved)
        );
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.relation_reason != Some(RelationReason::HelperOwnerCall)),
            "relation stays refused: {:?}",
            finding.related_tests
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("No static test path")),
            "{:?}",
            finding.missing
        );
    }

    // #7268 / retain #7080: an Impl-qualified hop must still abstain when
    // tests call the unresolved bare name. Without a Free fallback this
    // would regress to no_static_path.
    #[test]
    fn given_helper_chain_refused_when_tests_call_bare_parse_of_qualified_hop_then_static_unknown()
    {
        let index = uniqueness_qualified_hop_index(r#"parse(">=1.0")"#);
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("`parse`") && line.contains("not a unique function")),
            "{:?}",
            finding.missing
        );
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.relation_reason != Some(RelationReason::HelperOwnerCall)),
            "uniqueness refusal stays fail-closed: {:?}",
            finding.related_tests
        );
    }

    // #7268: a call that targets the hop itself still enters the uniqueness
    // rewrite. Relation stays refused (name uniqueness / not a free-function
    // site); do not claim HelperOwnerCall.
    #[test]
    fn given_helper_chain_refused_when_tests_call_qualified_hop_then_static_unknown() {
        let index = uniqueness_qualified_hop_index(r#"A::parse(">=1.0")"#);
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.relation_reason != Some(RelationReason::HelperOwnerCall)),
            "uniqueness refusal stays fail-closed: {:?}",
            finding.related_tests
        );
    }

    #[test]
    fn given_helper_chain_refused_when_tests_call_associated_sibling_of_wrapping_from_str_then_no_static_path()
     {
        let mut wrapping =
            function_with_calls("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        wrapping.impl_context = FunctionImplContext::Free;
        let mut associated = function("src/version_req.rs", "from_str");
        associated.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
                wrapping,
                associated,
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "from_req",
                "from_str",
                "VersionReq::from_str(\">=1.0\")",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_tests_import_foreign_from_str_then_no_static_path() {
        let mut imported = test_calling(
            "tests/req.rs",
            "from_json",
            "from_str",
            "from_str(\">=1.0\")",
        );
        imported.body = "use serde_json::from_str;\nfrom_str(\">=1.0\")".into();
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
                function_with_calls("src/from_str.rs", "from_str", &[("parse", "parse(text)")]),
                function("src/other_from_str.rs", "from_str"),
            ],
            tests: vec![imported],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_foreign_import_and_qualified_from_str_then_static_unknown() {
        let mut imported = test_calling(
            "tests/req.rs",
            "from_req",
            "from_str",
            "VersionReq::from_str(\">=1.0\")",
        );
        imported.body = "use serde_json::from_str;\nVersionReq::from_str(\">=1.0\")".into();
        let mut from_str =
            function_with_calls("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        from_str.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let mut twin = function("src/other_from_str.rs", "from_str");
        twin.impl_context = FunctionImplContext::Impl {
            self_type: "VersionReq".to_string(),
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
                from_str,
                twin,
            ],
            tests: vec![imported],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
    }

    #[test]
    fn given_helper_chain_refused_when_wrapper_imports_foreign_parse_then_no_static_path() {
        let mut wrapping =
            function_with_calls("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
        wrapping.body = "use serde_json::parse;\nparse(text)".into();
        wrapping.impl_context = FunctionImplContext::Free;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/op.rs", "op"),
                function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                function("src/other.rs", "parse"),
                wrapping,
                function("src/other_from_str.rs", "from_str"),
            ],
            tests: vec![test_calling(
                "tests/req.rs",
                "from_req",
                "from_str",
                "from_str(\">=1.0\")",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    #[test]
    fn given_helper_chain_refused_when_tests_call_spaced_or_turbofish_parse_then_static_unknown() {
        for text in [r#"parse (">=1.0")"#, r#"parse::<&str>(">=1.0")"#] {
            let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: vec![
                    function("src/op.rs", "op"),
                    function_with_calls("src/parse.rs", "parse", &[("op", "op(bytes)")]),
                    function("src/other.rs", "parse"),
                ],
                tests: vec![test_calling(
                    "tests/req.rs",
                    "digit_after_wildcard",
                    "parse",
                    text,
                )],
                ..Default::default()
            });
            let finding = classify_probe(&helper_probe("src/op.rs", "op"), &index, true, None);
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{text}");
        }
    }

    #[test]
    fn given_three_character_probe_token_in_test_name_when_owner_is_not_called_then_test_is_related()
     {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "tax_total")],
            tests: vec![TestSummary {
                name: "vat_boundary_is_checked_by_macro".to_string(),
                file: PathBuf::from("tests/tax.rs"),
                start_line: 1,
                end_line: 4,
                body: "assert_eq!(macro_tax_case!(100), 120);".into(),
                calls: vec![CallFact {
                    line: 1,
                    name: "macro_tax_case".to_string(),
                    text: "macro_tax_case!(100)".to_string().into(),
                }]
                .into(),
                assertions: vec![oracle_fact(
                    "assert_eq!(macro_tax_case!(100), 120);",
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )],
                literals: vec![LiteralFact {
                    line: 1,
                    value: "100".to_string(),
                }]
                .into(),
                attrs: crate::analysis::facts::SharedFactSlice::empty(),
                nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                generated: None,
            }],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::tax_total".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("vat >= threshold".to_string()),
            expression: "vat >= threshold".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        // The token match keeps the test visible as the likely location, but
        // a name token is not a captured call, so reach is `Weak` and the
        // neighbour's strong assertion cannot make the owner `Exposed`.
        assert_eq!(finding.ripr.reach.state, StageState::Weak);
        assert_ne!(finding.class, ExposureClass::Exposed);
        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(
            finding.related_tests[0].name,
            "vat_boundary_is_checked_by_macro"
        );
    }

    #[test]
    fn given_infection_unknown_probe_when_classified_then_stop_reason_is_present() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "price")],
            tests: vec![test(
                "tests/pricing.rs",
                "price_test",
                "price(1)",
                "assert_eq!(price(1), 2);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::price".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount >= threshold".to_string()),
            expression: "amount >= threshold".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::InfectionUnknown);
        assert!(finding.unknown_has_stop_reason());
        assert!(
            finding
                .stop_reasons
                .iter()
                .any(|reason| { reason.as_str() == StopReason::InfectionEvidenceUnknown.as_str() })
        );
    }

    #[test]
    fn given_propagation_unknown_probe_when_classified_then_stop_reason_is_present() {
        let function = FunctionSummary {
            body: "value".into(),
            ..function("src/lib.rs", "score")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/score.rs",
                "score_test",
                "score(1)",
                "assert_eq!(score(1), 2);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:return_value".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: None,
            after: Some("value".to_string()),
            expression: "value".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::PropagationUnknown);
        assert!(finding.unknown_has_stop_reason());
        assert!(
            finding.stop_reasons.iter().any(|reason| {
                reason.as_str() == StopReason::PropagationEvidenceUnknown.as_str()
            })
        );
    }

    #[test]
    fn given_static_unknown_probe_when_classified_then_stop_reason_is_present() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_test",
                "score(1)",
                "assert_eq!(score(1), 2);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:static_unknown".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::StaticUnknown,
            delta: DeltaKind::Unknown,
            before: None,
            after: Some("score!(1)".to_string()),
            expression: "score".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert!(finding.unknown_has_stop_reason());
        assert!(
            finding
                .stop_reasons
                .iter()
                .any(|reason| { reason.as_str() == StopReason::StaticProbeUnknown.as_str() })
        );
    }

    /// A changed `Display::fmt` body no test names runs through `format!`,
    /// `to_string()` and generic helpers, so reach stays undecided; the same
    /// body under a trait the workspace declares, and a plain function no
    /// source names, keep `no_static_path`.
    #[test]
    fn given_foreign_trait_impl_with_no_related_test_when_classified_then_reach_is_undecided() {
        let classify_owner = |trait_path: &str, id: &str, name: &str, declared: Option<&str>| {
            let mut owner = function("src/lib.rs", name);
            owner.id = SymbolId(id.to_string());
            if !trait_path.is_empty() {
                owner.item.container = crate::analysis::facts::FunctionContainer::TraitImpl {
                    trait_path: trait_path.to_string(),
                    self_ty: "Money".to_string(),
                };
            }
            let mut functions = vec![owner.clone()];
            if let Some(trait_name) = declared {
                // A trait the workspace declares: its methods are called only
                // by spelling their name, so they get no dispatch allowance.
                let mut decl = function("src/lib.rs", name);
                decl.id = SymbolId(format!("src/lib.rs::trait {trait_name}::{name}"));
                decl.item.container = crate::analysis::facts::FunctionContainer::Trait {
                    trait_name: trait_name.to_string(),
                };
                functions.push(decl);
            }
            let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions,
                ..Default::default()
            });
            let probe = Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib_rs:2:return_value".to_string()),
                location: SourceLocation::new("src/lib.rs", 2, 1),
                owner: Some(owner.id.clone()),
                family: ProbeFamily::ReturnValue,
                delta: DeltaKind::Value,
                before: None,
                after: Some("self.0 + 1".to_string()),
                expression: "self.0 + 1".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            };
            classify_probe(&probe, &index, true, None)
        };

        let display = classify_owner(
            "Display",
            "src/lib.rs::impl Display for Money::fmt",
            "fmt",
            None,
        );
        assert!(display.related_tests.is_empty());
        assert_eq!(display.ripr.reach.state, StageState::Weak);
        assert_eq!(display.class, ExposureClass::InfectionUnknown);

        let workspace = classify_owner(
            "Step",
            "src/lib.rs::impl Step for Money::process",
            "process",
            Some("Step"),
        );
        assert_eq!(workspace.ripr.reach.state, StageState::No);
        assert_eq!(workspace.class, ExposureClass::NoStaticPath);

        let plain = classify_owner("", "src/lib.rs::fmt_money", "fmt_money", None);
        assert_eq!(plain.ripr.reach.state, StageState::No);
        assert_eq!(plain.class, ExposureClass::NoStaticPath);
    }

    /// #9871: a changed `const` with a same-file reader that a test calls.
    fn const_probe_index(source: &str, reader_body: &str) -> (RustIndex, Probe) {
        let mut reader = function("src/lib.rs", "score");
        reader.start_line = 3;
        reader.end_line = 5;
        reader.body = reader_body.to_string().into();
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![reader],
            tests: vec![test(
                "tests/it.rs",
                "score_test",
                "score(1)",
                "assert_eq!(score(1), 2);",
            )],
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: source.to_string().into(),
                    functions: vec![{
                        let mut reader = function("src/lib.rs", "score");
                        reader.start_line = 3;
                        reader.end_line = 5;
                        reader.body = reader_body.to_string().into();
                        reader
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:1:static_unknown".to_string()),
            location: SourceLocation::new("src/lib.rs", 1, 1),
            owner: None,
            family: ProbeFamily::StaticUnknown,
            delta: DeltaKind::Unknown,
            before: Some("pub const LIMIT: u32 = 3;".to_string()),
            after: Some("pub const LIMIT: u32 = 4;".to_string()),
            expression: "pub const LIMIT: u32 = 4;".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };
        (index, probe)
    }

    #[test]
    fn changed_const_relates_tests_that_call_its_reader_without_promoting() {
        let (index, probe) = const_probe_index(
            "pub const LIMIT: u32 = 4;\n\npub fn score(input: i32) -> bool {\n    input < LIMIT\n}\n",
            "pub fn score(input: i32) -> bool {\n    input < LIMIT\n}",
        );

        let finding = classify_probe(&probe, &index, true, None);

        // Fail closed: reach is corrected, the verdict is not.
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(finding.ripr.reach.state, StageState::Weak);
        // A reader-only relation credits no observation or discrimination.
        assert_eq!(finding.ripr.reveal.observe.state, StageState::Unknown);
        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Unknown);
        // No owner pin exists to refuse against, so no refusal note is added.
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.starts_with(crate::domain::ASSERTION_NOT_CREDITED_PREFIX)),
            "{:?}",
            finding.evidence
        );
        assert!(
            finding
                .ripr
                .reach
                .summary
                .contains("`score`, which reads the changed constant `LIMIT`"),
            "{}",
            finding.ripr.reach.summary
        );
        assert!(
            finding
                .related_tests
                .iter()
                .any(|related| related.name == "score_test"),
            "{:?}",
            finding.related_tests
        );
    }

    #[test]
    fn changed_const_nothing_reads_keeps_its_no_path_reach() {
        // `score` does not read `LIMIT`: the test reaches a function the
        // constant never touches, so no reader relates it.
        let (index, probe) = const_probe_index(
            "pub const LIMIT: u32 = 4;\n\npub fn score(input: i32) -> bool {\n    input < 9\n}\n",
            "pub fn score(input: i32) -> bool {\n    input < 9\n}",
        );

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert!(
            !finding
                .ripr
                .reach
                .summary
                .contains("reads the changed constant"),
            "{}",
            finding.ripr.reach.summary
        );
        assert!(
            !finding
                .related_tests
                .iter()
                .any(|related| related.name == "score_test"),
            "{:?}",
            finding.related_tests
        );
    }

    #[test]
    fn changed_const_with_the_same_name_in_another_path_is_not_read() {
        let (index, probe) = const_probe_index(
            "pub const LIMIT: u32 = 4;\n\npub fn score(input: i32) -> u32 {\n    crate::other::LIMIT\n}\n",
            "pub fn score(input: i32) -> u32 {\n    crate::other::LIMIT\n}",
        );

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert!(
            !finding
                .ripr
                .reach
                .summary
                .contains("reads the changed constant"),
            "{}",
            finding.ripr.reach.summary
        );
    }

    #[test]
    fn changed_const_declared_twice_is_not_traced_to_readers() {
        // Two items spell `LIMIT` (an associated const per impl): the reader
        // cannot be tied to the changed one, so no reader relation is made.
        let (index, probe) = const_probe_index(
            "pub const LIMIT: u32 = 4;\nimpl A { const LIMIT: u32 = 9; }\npub fn score(input: i32) -> bool {\n    input < LIMIT\n}\n",
            "pub fn score(input: i32) -> bool {\n    input < LIMIT\n}",
        );

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert!(
            !finding
                .ripr
                .reach
                .summary
                .contains("reads the changed constant"),
            "{}",
            finding.ripr.reach.summary
        );
    }

    #[test]
    fn given_static_unknown_probe_in_unreached_owner_then_next_step_discloses_reach_limit() {
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:static_unknown".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::StaticUnknown,
            delta: DeltaKind::Unknown,
            before: None,
            after: Some("score!(1)".to_string()),
            expression: "score".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };
        // Nothing in this index names `score`: no static test path is
        // admitted, so the finding retains the no-path disclosure (#4428).
        let uncalled = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            ..Default::default()
        });
        let finding = classify_probe(&probe, &uncalled, true, None);
        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert!(
            !finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains("Escalate to real mutation testing")),
            "an uncalled owner must not send the reader to mutation testing: {:?}",
            finding.recommended_next_step
        );

        // A production caller names `score`, so a test may reach it through a
        // chain static evidence does not follow: the shape stays unknown and
        // the next step discloses the reach limitation before inspection guidance.
        let unreached = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source:
                        "pub fn score(x: i32) -> i32 { x }\npub fn total() -> i32 { score(1) }\n"
                            .into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        let finding = classify_probe(&probe, &unreached, true, None);
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.starts_with("No static test path reaches this change")),
            "unreached unknown must disclose the reach limitation first: {:?}",
            finding.recommended_next_step
        );

        // Control: a reached owner keeps the uncertainty inspection guidance.
        let reached = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_test",
                "score(1)",
                "assert_eq!(score(1), 2);",
            )],
            ..Default::default()
        });
        let finding = classify_probe(&probe, &reached, true, None);
        assert_eq!(
            finding.recommended_next_step.as_deref(),
            Some(
                "Inspect the changed behavior and its existing tests; ripr has not established a test gap. Add or tighten a test only if this finds a gap; compare old and new code with the project's configured test runner (`cargo test` for ordinary Cargo tests). The static class may remain unknown."
            )
        );
    }

    #[test]
    fn given_exact_error_variant_assertion_when_error_path_probe_changes_then_oracle_is_strong() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test_with_oracle(
                "tests/errors.rs",
                "revoked_token_is_exact",
                "score(\"\")",
                oracle_fact(
                    "assert_matches!(score(\"\"), Err(AuthError::RevokedToken));",
                    OracleKind::ExactErrorVariant,
                    OracleStrength::Strong,
                ),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:error_path".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ErrorPath,
            delta: DeltaKind::Control,
            before: None,
            after: Some("Err(AuthError::RevokedToken)".to_string()),
            expression: "Err(AuthError::RevokedToken)".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
        assert_eq!(
            finding.ripr.reveal.discriminate.summary,
            "Strong oracle found: exact error variant assertion"
        );
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Strong
        );
    }

    #[test]
    fn given_broad_is_err_assertion_when_error_variant_changes_then_oracle_is_weak() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test_with_oracle(
                "tests/errors.rs",
                "revoked_token_is_broad",
                "score(\"\")",
                oracle_fact(
                    "assert!(score(\"\").is_err());",
                    OracleKind::BroadError,
                    OracleStrength::Weak,
                ),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:error_path".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ErrorPath,
            delta: DeltaKind::Control,
            before: None,
            after: Some("Err(AuthError::RevokedToken)".to_string()),
            expression: "Err(AuthError::RevokedToken)".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
        // RIPR-SPEC-0107: ErrorPath now in needs_token_confirmation. A broad
        // is_err() oracle has no variant token (AuthError/RevokedToken) in its
        // text, so observation_unverified fires instead of the oracle-strength
        // "Only broad error oracle found" message.
        assert!(
            finding
                .ripr
                .reveal
                .discriminate
                .summary
                .contains("observation_unverified"),
            "broad is_err() oracle must emit observation_unverified for error_path after RIPR-SPEC-0107: got `{}`",
            finding.ripr.reveal.discriminate.summary
        );
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Weak
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| { missing == "No exact error variant discriminator was detected" })
        );
    }

    #[test]
    fn given_unwrap_only_test_when_return_value_probe_changes_then_oracle_is_smoke() {
        let unwrap_only = format!("score(1).{}();", "unwrap");
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![FunctionSummary {
                body: "pub fn score(input: i32) -> Result<i32, Error> { Ok(input) }".into(),
                ..function("src/lib.rs", "score")
            }],
            tests: vec![test_with_oracle(
                "tests/score.rs",
                "score_smoke",
                "score(1)",
                oracle_fact(&unwrap_only, OracleKind::SmokeOnly, OracleStrength::Smoke),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:return_value".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: None,
            after: Some("return Ok(input + 1)".to_string()),
            expression: "return Ok(input + 1)".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
        // The smoke-only assertion score(1).unwrap() contains no token from the
        // probe expression "return Ok(input + 1)" — observation_unverified fires
        // before the smoke oracle path, so the summary reflects the honesty fix.
        assert!(
            finding
                .ripr
                .reveal
                .discriminate
                .summary
                .contains("observation_unverified"),
            "ReturnValue with no token_match must emit observation_unverified: got `{}`",
            finding.ripr.reveal.discriminate.summary
        );
        assert_eq!(
            finding.related_tests[0].oracle_strength,
            OracleStrength::Smoke
        );
    }

    #[test]
    fn given_broad_error_assertion_when_non_error_probe_changes_then_gap_stays_generic() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test_with_oracle(
                "tests/score.rs",
                "score_call_is_broad",
                "score(1)",
                // Not an `assert!`: effect families gate that macro on an
                // established execution context (#8927), which this synthetic
                // index has no source file to prove.
                oracle_fact(
                    "score(1).unwrap_err();",
                    OracleKind::BroadError,
                    OracleStrength::Weak,
                ),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:call_deletion".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::CallDeletion,
            delta: DeltaKind::Effect,
            before: None,
            after: Some("client.send(input)".to_string()),
            expression: "client.send(input)".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Weak);
        // The broad error check "score(1).unwrap_err()" contains no
        // token from the CallDeletion probe "client.send(input)" — observation_unverified
        // fires before the broad-error oracle path, reflecting the honesty fix.
        assert!(
            finding
                .ripr
                .reveal
                .discriminate
                .summary
                .contains("observation_unverified"),
            "CallDeletion with no token_match must emit observation_unverified: got `{}`",
            finding.ripr.reveal.discriminate.summary
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|missing| { missing == "No strong discriminator was detected" })
        );
        assert!(
            !finding
                .missing
                .iter()
                .any(|missing| { missing == "No exact error variant discriminator was detected" })
        );
    }

    #[test]
    fn given_changed_predicate_when_branch_returns_value_then_flow_sink_is_return_value() {
        let function = FunctionSummary {
            body: r#"pub fn score(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        amount - 10
    } else {
        amount
    }
}"#
            .into(),
            start_line: 1,
            end_line: 7,
            ..function("src/lib.rs", "score")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/score.rs",
                "score_threshold",
                "score(100, 50)",
                "assert_eq!(score(100, 50), 90);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount >= threshold".to_string()),
            expression: "amount >= threshold".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(finding.flow_sinks[0].text, "amount - 10");
        assert_eq!(finding.flow_sinks[0].line, 3);
        assert_eq!(
            finding.ripr.propagate.summary,
            "Changed behavior appears to influence returned value: amount - 10"
        );
    }

    #[test]
    fn given_changed_error_variant_when_result_err_is_returned_then_flow_sink_is_error_variant() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test_with_oracle(
                "tests/errors.rs",
                "revoked_token_is_broad",
                "score(\"\")",
                oracle_fact(
                    "assert!(score(\"\").is_err());",
                    OracleKind::BroadError,
                    OracleStrength::Weak,
                ),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:error_path".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ErrorPath,
            delta: DeltaKind::Value,
            before: None,
            after: Some("return Err(AuthError::RevokedToken);".to_string()),
            expression: "return Err(AuthError::RevokedToken);".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ErrorVariant);
        assert_eq!(
            finding.flow_sinks[0].text,
            "Result::Err(AuthError::RevokedToken)"
        );
    }

    #[test]
    fn exact_error_guidance_requires_variant_alignment() {
        let source = r#"#[derive(Debug, PartialEq)]
pub enum CalcError { TooLarge, TooLarger }
pub fn compute(input: i32) -> Result<i32, CalcError> {
    if input > 10 {
        return Err(CalcError::TooLarge);
    }
    Err(CalcError::TooLarger)
}
"#;
        let indexed_test = |name: &str, input: i32, variant: &str| {
            let test_source = format!(
                "use demo::{{compute, CalcError}};\n#[test]\nfn {name}() {{\nlet err = compute({input}).unwrap_err();\nassert_eq!(err, CalcError::{variant});\n}}\n"
            );
            parser_backed_index(&[("src/lib.rs", source), ("tests/errors.rs", &test_source)])
        };
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:5:error_path_alignment".to_string()),
            location: SourceLocation::new("src/lib.rs", 5, 1),
            owner: Some(SymbolId("src/lib.rs::compute".to_string())),
            family: ProbeFamily::ErrorPath,
            delta: DeltaKind::Value,
            before: None,
            after: Some("return Err(CalcError::TooLarge);".to_string()),
            expression: "return Err(CalcError::TooLarge);".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let unrelated = indexed_test("negative_error", -1, "TooLarger");
        let unrelated_finding = classify_probe(&probe, &unrelated, true, None);
        // The near-miss oracle (`TooLarger`) does not observe this probe, so
        // the finding stays unobserved — but for a changed `Err(...)`
        // construction the actionable guidance names the exact variant
        // (Xm- review: generic assertion advice is not the discriminator).
        assert_eq!(
            unrelated_finding.recommended_next_step.as_deref(),
            Some(
                "Add a test input that reaches the changed error path and assert the exact error variant it returns."
            )
        );
        assert!(
            !unrelated_finding
                .evidence
                .iter()
                .any(|line| line.contains("no assertion repair is indicated"))
        );

        let aligned = indexed_test("large_error", 100, "TooLarge");
        let aligned_finding = classify_probe(&probe, &aligned, true, None);
        assert_eq!(aligned_finding.class, ExposureClass::Exposed);
        assert!(aligned_finding.recommended_next_step.is_none());
        assert!(
            !aligned_finding
                .evidence
                .iter()
                .any(|line| line.contains("no assertion repair is indicated"))
        );
    }

    #[test]
    fn given_changed_side_effect_call_when_event_is_published_then_flow_sink_is_event_call() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_publishes",
                "score(1)",
                "assert_eq!(score(1), 2);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:side_effect".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::SideEffect,
            delta: DeltaKind::Effect,
            before: None,
            after: Some("events.publish(score)".to_string()),
            expression: "events.publish(score)".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::EventCall);
        assert_eq!(finding.flow_sinks[0].text, "events.publish(score)");
    }

    #[test]
    fn given_changed_field_construction_when_field_is_assigned_then_flow_sink_is_struct_field() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_builds_field",
                "score(1)",
                "assert_eq!(score(1).total, 2);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:field_construction".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::FieldConstruction,
            delta: DeltaKind::Value,
            before: None,
            after: Some("total: computed_total".to_string()),
            expression: "total: computed_total".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::StructField);
        assert_eq!(finding.flow_sinks[0].text, "total: computed_total");
    }

    // anyhow `Own::new`: a token that merely coincides with the field value
    // (`Box` in a downcast type) made the finding `exposed` while the
    // missing-field fact said no assertion observes the constructed field.
    #[test]
    fn given_field_construction_observed_only_by_token_coincidence_when_classified_then_not_exposed()
     {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_boxed",
                "score(1)",
                "assert_eq!(score(1).downcast_ref::<Box<dyn E>>().is_some(), true);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:field_construction".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::FieldConstruction,
            delta: DeltaKind::Value,
            before: None,
            after: Some("ptr: NonNull::from(Box::leak(ptr))".to_string()),
            expression: "ptr: NonNull::from(Box::leak(ptr))".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert!(
            finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.reason.starts_with("No field-value assertion observes")),
            "premise: the missing-field fact is present: {:?}",
            finding.activation.missing_discriminators
        );
        assert_ne!(finding.class, ExposureClass::Exposed);
        assert_ne!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    }

    #[test]
    fn given_changed_match_arm_when_arm_returns_value_then_flow_sink_is_match_arm_return() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_matches",
                "score(1)",
                "assert_eq!(score(1), 2);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:match_arm".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::MatchArm,
            delta: DeltaKind::Control,
            before: None,
            after: Some("Some(value) => value + 1,".to_string()),
            expression: "Some(value) => value + 1,".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::MatchArm);
        assert_eq!(finding.flow_sinks[0].text, "value + 1");
    }

    #[test]
    fn given_changed_return_binding_when_function_returns_ok_then_flow_sink_is_return_value() {
        let function = FunctionSummary {
            body: "pub fn score(input: i32) -> Result<i32, Error> { let value = input + 1; Ok(value) }"
                .into(),
            returns: vec![ReturnFact {
                line: 1,
                text: "Ok(value)".to_string(),
            }],
            ..function("src/lib.rs", "score")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/score.rs",
                "score_returns_value",
                "score(1)",
                "assert_eq!(score(1), Ok(2));",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:1:return_value".to_string()),
            location: SourceLocation::new("src/lib.rs", 1, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: None,
            after: Some("let value = input + 1".to_string()),
            expression: "let value = input + 1".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(finding.flow_sinks[0].text, "Ok(value)");
    }

    #[test]
    fn given_changed_predicate_when_branch_returns_error_then_flow_sink_is_error_variant() {
        let function = FunctionSummary {
            body: r#"pub fn authenticate(token: &str) -> Result<User, AuthError> {
    if token.is_empty() {
        return Err(AuthError::RevokedToken);
    }
    Ok(User)
}"#
            .into(),
            start_line: 1,
            end_line: 6,
            returns: vec![
                ReturnFact {
                    line: 3,
                    text: "return Err(AuthError::RevokedToken);".to_string(),
                },
                ReturnFact {
                    line: 5,
                    text: "Ok(User)".to_string(),
                },
            ],
            ..function("src/lib.rs", "authenticate")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test_with_oracle(
                "tests/auth.rs",
                "empty_token_is_rejected",
                "authenticate(\"\")",
                oracle_fact(
                    "assert!(authenticate(\"\").is_err());",
                    OracleKind::BroadError,
                    OracleStrength::Weak,
                ),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::authenticate".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("token.is_empty()".to_string()),
            expression: "token.is_empty()".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ErrorVariant);
        assert_eq!(
            finding.flow_sinks[0].text,
            "Result::Err(AuthError::RevokedToken)"
        );
    }

    #[test]
    fn given_changed_predicate_when_branch_constructs_field_then_flow_sink_is_struct_field() {
        let function = FunctionSummary {
            body: r#"pub fn quote(amount: i32) -> Quote {
    if amount > 0 {
        Quote {
            total: amount - 10,
        }
    } else {
        Quote {
            total: amount,
        }
    }
}"#
            .into(),
            start_line: 1,
            end_line: 11,
            ..function("src/lib.rs", "quote")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/quote.rs",
                "positive_quote_has_total",
                "quote(100)",
                "assert_eq!(quote(100).total, 90);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::quote".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount > 0".to_string()),
            expression: "amount > 0".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::StructField);
        assert_eq!(finding.flow_sinks[0].text, "total: amount - 10");
    }

    #[test]
    fn given_changed_predicate_when_return_contains_colon_in_string_then_flow_sink_is_return_value()
    {
        let function = FunctionSummary {
            body: r#"pub fn message(code: i32) -> String {
    if code > 0 {
        format!("error:{code}")
    } else {
        "ok".to_string()
    }
}"#
            .into(),
            start_line: 1,
            end_line: 7,
            ..function("src/lib.rs", "message")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/message.rs",
                "message_returns_error_code",
                "message(1)",
                "assert_eq!(message(1), \"error:1\");",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::message".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("code > 0".to_string()),
            expression: "code > 0".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(finding.flow_sinks[0].text, "format!(\"error:{code}\")");
    }

    #[test]
    fn given_changed_predicate_when_next_line_is_assignment_then_flow_sink_stays_unknown() {
        let function = FunctionSummary {
            body: r#"pub fn score(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        let discounted = amount - 10;
        discounted
    } else {
        amount
    }
}"#
            .into(),
            start_line: 1,
            end_line: 8,
            ..function("src/lib.rs", "score")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/score.rs",
                "score_threshold",
                "score(100, 50)",
                "assert_eq!(score(100, 50), 90);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount >= threshold".to_string()),
            expression: "amount >= threshold".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert!(finding.flow_sinks.is_empty());
        assert_eq!(finding.ripr.propagate.state, StageState::Unknown);
    }

    #[test]
    fn given_changed_return_after_early_return_when_no_downstream_return_exists_then_sink_is_unknown()
     {
        let function = FunctionSummary {
            body: r#"pub fn score(amount: i32) -> i32 {
    if amount < 0 {
        return 0;
    }
    let adjusted = amount;
    adjusted
}"#
            .into(),
            start_line: 1,
            end_line: 7,
            returns: vec![ReturnFact {
                line: 3,
                text: "return 0;".to_string(),
            }],
            ..function("src/lib.rs", "score")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/score.rs",
                "score_positive",
                "score(1)",
                "assert_eq!(score(1), 1);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:5:return_value".to_string()),
            location: SourceLocation::new("src/lib.rs", 5, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: None,
            after: Some("adjusted".to_string()),
            expression: "adjusted".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::Unknown);
        assert_eq!(finding.ripr.propagate.state, StageState::Unknown);
    }

    #[test]
    fn given_changed_call_deletion_when_result_ok_is_returned_then_flow_sink_is_return_value() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_returns_value",
                "score(1)",
                "assert_eq!(score(1), Ok(2));",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:call".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::CallDeletion,
            delta: DeltaKind::Effect,
            before: None,
            after: Some("Ok(total)".to_string()),
            expression: "Ok(total)".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(finding.flow_sinks[0].text, "Ok(total)");
    }

    #[test]
    fn given_changed_match_arm_when_arm_returns_error_then_flow_sink_is_error_variant() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "authenticate")],
            tests: vec![test_with_oracle(
                "tests/auth.rs",
                "revoked_token_is_exact",
                "authenticate(\"\")",
                oracle_fact(
                    "assert_matches!(authenticate(\"\"), Err(AuthError::RevokedToken));",
                    OracleKind::ExactErrorVariant,
                    OracleStrength::Strong,
                ),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:match_arm".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::authenticate".to_string())),
            family: ProbeFamily::MatchArm,
            delta: DeltaKind::Control,
            before: None,
            after: Some("None => Err(AuthError::RevokedToken),".to_string()),
            expression: "None => Err(AuthError::RevokedToken),".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::ErrorVariant);
        assert_eq!(
            finding.flow_sinks[0].text,
            "Result::Err(AuthError::RevokedToken)"
        );
    }

    #[test]
    fn given_changed_opaque_return_expression_when_no_sink_is_obvious_then_propagation_is_unknown()
    {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "score")],
            tests: vec![test(
                "tests/score.rs",
                "score_returns_value",
                "score(1)",
                "assert_eq!(score(1), 2);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:return_value".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: None,
            after: Some("value".to_string()),
            expression: "value".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.flow_sinks.len(), 1);
        assert_eq!(finding.flow_sinks[0].kind, FlowSinkKind::Unknown);
        assert_eq!(finding.ripr.propagate.state, StageState::Unknown);
        assert_eq!(
            finding.ripr.propagate.summary,
            "Propagation is not statically obvious from syntax-first analysis"
        );
    }

    #[test]
    fn given_boundary_predicate_when_tests_skip_equal_value_then_activation_names_missing_boundary()
    {
        let source = r#"pub fn score(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        amount - 10
    } else {
        amount
    }
}
"#;
        let tests = r#"use demo::score;
#[test]
fn below_threshold_has_no_discount() {
    assert_eq!(score(50, 100), 50);
}
#[test]
fn far_above_threshold_discounts() {
    assert_eq!(score(10_000, 100), 9_990);
}
"#;
        let index = parser_backed_index(&[("src/lib.rs", source), ("tests/score.rs", tests)]);
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount >= threshold".to_string()),
            expression: "amount >= threshold".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let origins = std::sync::Mutex::new(crate::value_origins::ValueOrigins::default());
        let finding = classify_probe_with_candidate_index_and_origins(
            &probe,
            &index,
            true,
            None,
            &RelatedTestCandidateIndex::new(&index),
            &TransitiveReachIndex::new(&index),
            None,
            Some(&origins),
        );

        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert_eq!(finding.ripr.infect.state, StageState::Weak);
        assert!(finding.activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "amount = 50"
        }));
        assert!(finding.activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "amount = 10_000"
        }));
        assert!(finding.activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "threshold = 100"
        }));
        // #8389: every retained value names the test file it was read from.
        let origins = origins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let files = origins.files(&finding).unwrap_or(&[]);
        assert!(
            !files.is_empty()
                && files
                    .iter()
                    .all(|file| file.as_deref() == Some(std::path::Path::new("tests/score.rs"))),
            "{files:?}"
        );
        assert_eq!(finding.activation.missing_discriminators.len(), 1);
        assert_eq!(
            finding.activation.missing_discriminators[0].value,
            "amount == threshold"
        );
        assert_eq!(
            finding.activation.missing_discriminators[0]
                .flow_sink
                .as_ref()
                .map(|sink| &sink.kind),
            Some(&FlowSinkKind::ReturnValue)
        );
    }

    /// #7135: a trailing operator or `capacity` on a direct collection read
    /// must not confirm the push. #6640: a pure count read (`len()`) pins how
    /// many elements were pushed, not the pushed payload, so it likewise
    /// cannot confirm this side-effect probe. Index and whole-collection
    /// assertions keep credit.
    #[test]
    fn direct_collection_trailing_operator_and_capacity_stay_weakly_exposed() {
        for assertion in [
            "assert_eq!(items.capacity() >= 1, true);",
            "assert_eq!(items.is_empty() || true, true);",
            "assert_eq!(items.len() * 0, 0);",
            "assert_eq!(items.len(), 1);",
        ] {
            let finding = collection_push_finding(assertion);
            assert_eq!(
                finding.class,
                ExposureClass::WeaklyExposed,
                "{assertion} must fall back to weakly_exposed: {:?}",
                finding.class
            );
            assert!(
                finding
                    .ripr
                    .reveal
                    .discriminate
                    .summary
                    .contains("observation_unverified"),
                "{assertion} must not confirm the collection: {}",
                finding.ripr.reveal.discriminate.summary
            );
        }

        for assertion in [
            "assert_eq!(items[0], 20);",
            "assert_eq!(items, vec![20u32]);",
        ] {
            let finding = collection_push_finding(assertion);
            assert!(
                !finding
                    .ripr
                    .reveal
                    .discriminate
                    .summary
                    .contains("observation_unverified"),
                "{assertion} must keep collection credit: {}",
                finding.ripr.reveal.discriminate.summary
            );
            assert_eq!(
                finding.ripr.reveal.discriminate.state,
                StageState::Yes,
                "{assertion} must keep strong discrimination: {:?}",
                finding.ripr.reveal.discriminate
            );
        }
    }

    fn collection_push_finding(assertion: &str) -> Finding {
        let source = "pub fn record(items: &mut Vec<u32>, x: u32) {\n    items.push(x);\n}\n";
        let tests = format!(
            "use demo::record;\n#[test]\nfn observes() {{\n    let mut items = Vec::new();\n    record(&mut items, 20);\n    {assertion}\n}}\n"
        );
        let index = parser_backed_index(&[("src/lib.rs", source), ("tests/record.rs", &tests)]);
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:side_effect".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 5),
            owner: Some(SymbolId("src/lib.rs::record".to_string())),
            family: ProbeFamily::SideEffect,
            delta: DeltaKind::Effect,
            before: Some("items.push(x + 1)".to_string()),
            after: Some("items.push(x)".to_string()),
            expression: "items.push(x)".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };
        classify_probe(&probe, &index, true, None)
    }

    #[test]
    fn given_boundary_predicate_when_equal_value_exists_then_activation_has_no_missing_boundary() {
        let function = FunctionSummary {
            body: r#"pub fn score(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        amount - 10
    } else {
        amount
    }
}"#
            .into(),
            start_line: 1,
            end_line: 7,
            ..function("src/lib.rs", "score")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test(
                "tests/score.rs",
                "equal_threshold_discounts",
                "score(100, 100)",
                "assert_eq!(score(100, 100), 90);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount >= threshold".to_string()),
            expression: "amount >= threshold".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.ripr.infect.state, StageState::Yes);
        assert!(finding.activation.missing_discriminators.is_empty());
        assert!(finding.activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "amount == threshold"
        }));
    }

    #[test]
    fn given_error_path_probe_when_test_uses_is_err_then_exact_error_variant_is_missing() {
        let function = FunctionSummary {
            body: r#"pub fn score(token: &str) -> Result<&'static str, AuthError> {
    if token.is_empty() {
        return Err(AuthError::RevokedToken);
    }
    Ok("accepted")
}"#
            .into(),
            start_line: 1,
            end_line: 6,
            returns: vec![
                ReturnFact {
                    line: 3,
                    text: "return Err(AuthError::RevokedToken);".to_string(),
                },
                ReturnFact {
                    line: 5,
                    text: "Ok(\"accepted\")".to_string(),
                },
            ],
            ..function("src/lib.rs", "score")
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function],
            tests: vec![test_with_oracle(
                "tests/errors.rs",
                "empty_token_is_rejected",
                "score(\"\")",
                oracle_fact(
                    "assert!(score(\"\").is_err());",
                    OracleKind::BroadError,
                    OracleStrength::Weak,
                ),
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:3:error_path".to_string()),
            location: SourceLocation::new("src/lib.rs", 3, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family: ProbeFamily::ErrorPath,
            delta: DeltaKind::Value,
            before: None,
            after: Some("return Err(AuthError::RevokedToken);".to_string()),
            expression: "return Err(AuthError::RevokedToken);".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert!(finding.activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "token = \"\""
        }));
        assert_eq!(finding.activation.missing_discriminators.len(), 1);
        assert_eq!(
            finding.activation.missing_discriminators[0].value,
            "AuthError::RevokedToken"
        );
        assert_eq!(
            finding.activation.missing_discriminators[0]
                .flow_sink
                .as_ref()
                .map(|sink| &sink.kind),
            Some(&FlowSinkKind::ErrorVariant)
        );
    }

    #[test]
    fn given_probe_family_and_exposure_class_when_recommending_next_step_then_guidance_matches() {
        let predicate_probe = probe(ProbeFamily::Predicate, DeltaKind::Control, "value > 10");
        let return_value_probe = probe(ProbeFamily::ReturnValue, DeltaKind::Value, "value + 1");

        assert_eq!(
            recommended_next_step(&predicate_probe, &ExposureClass::Exposed, false, &[]),
            None
        );
        assert_eq!(
            recommended_next_step(&predicate_probe, &ExposureClass::WeaklyExposed, false, &[])
                .as_deref(),
            Some(
                "Add boundary tests for below, equal, and above the changed threshold with exact assertions."
            )
        );
        assert_eq!(
            recommended_next_step(
                &return_value_probe,
                &ExposureClass::WeaklyExposed,
                false,
                &[]
            )
            .as_deref(),
            Some(
                "Replace broad assertions with exact equality or a property that constrains the changed returned value."
            )
        );
        assert_eq!(
            recommended_next_step(
                &predicate_probe,
                &ExposureClass::ReachableUnrevealed,
                false,
                &[]
            )
            .as_deref(),
            Some(
                "Add a meaningful assertion that observes the changed value, branch, error, field, event, or side effect."
            )
        );
        assert_eq!(
            recommended_next_step(&predicate_probe, &ExposureClass::NoStaticPath, false, &[])
                .as_deref(),
            Some(NO_STATIC_PATH_NEXT_STEP)
        );
        assert_eq!(
            recommended_next_step(
                &predicate_probe,
                &ExposureClass::InfectionUnknown,
                false,
                &[]
            )
            .as_deref(),
            Some(
                "Open the related test, check whether it reaches the changed code, and inspect other existing tests. Trace their inputs through the local or computed operand (including default and empty cases) to see which side of the changed condition they exercise, then name an input that would exercise the other side. ripr.toml does not support fixture/builder value mappings. Add or tighten a test only if this finds a gap; compare old and new code with the project's configured test runner (`cargo test` for ordinary Cargo tests). The static class may remain unknown."
            )
        );
        assert_eq!(
            recommended_next_step(&predicate_probe, &ExposureClass::StaticUnknown, false, &[])
                .as_deref(),
            Some(
                "Inspect the changed behavior and its existing tests; ripr has not established a test gap. Add or tighten a test only if this finds a gap; compare old and new code with the project's configured test runner (`cargo test` for ordinary Cargo tests). The static class may remain unknown."
            )
        );
    }

    // RIPR-SPEC-0133: end-to-end through `classify_probe` — an assertion-shaped
    // owner keeps its exposure class but gets oracle-shaped guidance plus the
    // `owner_shape` disclosure line.
    #[test]
    fn given_assertion_shaped_owner_when_classifying_then_guidance_is_reframed_not_reclassified() {
        let mut owner = function("tests/fragments.rs", "assert_paths_are_stable");
        owner.body = "fn assert_paths_are_stable(spans: &[Span]) {\n    for span in spans {\n        assert!(!span.file.contains('\\\\'));\n        assert_eq!(span.root.as_deref(), Some(\"src\"));\n    }\n}\n".into();
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner],
            tests: vec![test(
                "tests/fragments.rs",
                "paths_stay_stable",
                "assert_paths_are_stable(&spans)",
                "assert!(true);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:tests_fragments_rs:2:predicate".to_string()),
            location: SourceLocation::new("tests/fragments.rs", 3, 1),
            owner: Some(SymbolId(
                "tests/fragments.rs::assert_paths_are_stable".to_string(),
            )),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("!span.file.contains('\\\\')".to_string()),
            expression: "!span.file.contains('\\\\')".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        let step = finding.recommended_next_step.as_deref().unwrap_or("");
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.starts_with("owner_shape: assertion_shaped (")),
            "finding must disclose the assertion-shaped owner shape; evidence: {:?}",
            finding.evidence
        );
        assert!(
            !step.contains("co-located test")
                && !step.contains("Replace broad assertions")
                && !step.contains("fixture/builder in ripr.toml"),
            "guidance must be reframed for the oracle, got: {step}"
        );
        // Unknown classes inspect the behavior the oracle checks; the other
        // classes retain their precise reframed guidance.
        let expected = match finding.class {
            ExposureClass::Exposed => None,
            ExposureClass::WeaklyExposed => Some(ASSERTION_SHAPED_WEAKLY_EXPOSED_NEXT_STEP),
            ExposureClass::ReachableUnrevealed => {
                Some(ASSERTION_SHAPED_REACHABLE_UNREVEALED_NEXT_STEP)
            }
            ExposureClass::NoStaticPath => Some(ASSERTION_SHAPED_NO_STATIC_PATH_NEXT_STEP),
            ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
            | ExposureClass::StaticUnknown => Some(ASSERTION_SHAPED_INFECTION_UNKNOWN_NEXT_STEP),
        };
        if matches!(
            finding.class,
            ExposureClass::InfectionUnknown
                | ExposureClass::PropagationUnknown
                | ExposureClass::StaticUnknown
        ) {
            assert!(
                step.starts_with(ASSERTION_SHAPED_INFECTION_UNKNOWN_NEXT_STEP),
                "{step}"
            );
            assert!(
                step.contains("old and new code") && step.contains("may remain unknown"),
                "{step}"
            );
        } else {
            assert_eq!(
                finding.recommended_next_step.as_deref(),
                expected,
                "class {} guidance mismatch",
                finding.class.as_str()
            );
        }
    }

    // RIPR-SPEC-0133 control: an assert-dominated helper WITH a production
    // caller keeps the standard code-under-test guidance.
    #[test]
    fn given_assertion_heavy_owner_with_production_caller_when_classifying_then_guidance_is_standard()
     {
        let mut owner = function("src/lib.rs", "check_invariants");
        owner.body = "fn check_invariants(value: i32) {\n    assert!(value >= 0);\n    assert_eq!(value % 2, 0);\n}\n".into();
        let mut production_caller = function("src/lib.rs", "validate");
        production_caller.calls = vec![CallFact {
            line: 2,
            name: "check_invariants".to_string(),
            text: "check_invariants(value);".to_string().into(),
        }]
        .into();
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner, production_caller],
            tests: vec![test(
                "tests/lib.rs",
                "validate_works",
                "validate(2)",
                "assert_eq!(2 + 2, 4);",
            )],
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::check_invariants".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("value >= 0".to_string()),
            expression: "value >= 0".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);

        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.starts_with("owner_shape:")),
            "production-called helper must not disclose an oracle shape; evidence: {:?}",
            finding.evidence
        );
        if let Some(step) = finding.recommended_next_step.as_deref() {
            assert!(
                !step.contains(crate::domain::ASSERTION_SHAPED_OWNER_REASON),
                "guidance must stay in the code-under-test voice, got: {step}"
            );
        }
    }

    #[test]
    fn given_macro_like_expression_when_collecting_stop_reasons_then_ignores_inequality_tokens() {
        let inequality = probe(
            ProbeFamily::StaticUnknown,
            DeltaKind::Unknown,
            "value != threshold",
        );
        let unary_not = probe(ProbeFamily::StaticUnknown, DeltaKind::Unknown, "!enabled");
        let macro_with_inequality = probe(
            ProbeFamily::StaticUnknown,
            DeltaKind::Unknown,
            "value != threshold && trace!(value)",
        );

        assert_eq!(stop_reason_labels(&inequality), Vec::<&str>::new());
        assert_eq!(stop_reason_labels(&unary_not), Vec::<&str>::new());
        assert_eq!(
            stop_reason_labels(&macro_with_inequality),
            vec!["proc_macro_opaque"]
        );
    }

    #[test]
    fn given_duplicate_stop_reasons_when_collecting_then_results_are_deduplicated_and_sorted() {
        let probe = probe(
            ProbeFamily::StaticUnknown,
            DeltaKind::Unknown,
            "async move { spawn(task).await; trace!(task); }",
        );

        let labels = stop_reason_labels(&probe);
        assert_eq!(labels, vec!["async_boundary_opaque", "proc_macro_opaque"]);
    }

    #[test]
    fn stop_reasons_include_fixture_and_missing_owner_signals() {
        let probe = probe(
            ProbeFamily::CallDeletion,
            DeltaKind::Effect,
            "client.send(input)",
        );
        let fixture_test = test(
            "tests/service.rs",
            "service_uses_fixture",
            "score(1)",
            "let fixture = build_fixture(); assert_eq!(score(1), 2);",
        );

        let reasons = stop_reasons(&probe, None, &[&fixture_test]);
        let labels: Vec<&str> = reasons.iter().map(StopReason::as_str).collect();

        assert_eq!(labels, vec!["fixture_opaque", "no_changed_rust_line"]);
    }

    fn stop_reason_labels(probe: &Probe) -> Vec<&str> {
        let owner = function("crates/ripr/src/lib.rs", "dummy");
        let reasons = stop_reasons(probe, Some(&owner), &[]);
        let labels: Vec<&str> = reasons.iter().map(StopReason::as_str).collect();
        labels
    }

    fn probe(family: ProbeFamily, delta: DeltaKind, expression: &str) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId("probe:test".to_string()),
            location: SourceLocation::new("crates/ripr/src/lib.rs", 1, 1),
            owner: None,
            family,
            delta,
            before: None,
            after: None,
            expression: expression.to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        }
    }

    #[test]
    fn parser_expression_confirms_payload_without_rewriting_emitted_probe() -> Result<(), String> {
        let owner = function("src/gate_watchdog.rs", "classify_gate_watchdog");
        let owner_id = owner.id.clone();
        let path = PathBuf::from("src/gate_watchdog.rs");
        let assertion = r#"ensure!(reason.kind == "run-missing");"#;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner],
            tests: vec![test_with_oracle(
                "src/tests/gate_watchdog_tests.rs",
                "classify_gate_watchdog_reports_run_missing",
                "classify_gate_watchdog(&input)",
                oracle_fact(assertion, OracleKind::ExactValue, OracleStrength::Strong),
            )],
            files: BTreeMap::from([(
                path,
                FileFacts {
                    path: PathBuf::from("src/gate_watchdog.rs"),
                    probe_shapes: vec![ProbeShapeFact {
                        start_line: 190,
                        end_line: 194,
                        start_byte: 1_024,
                        end_byte: 1_074,
                        kind: ProbeShapeKind::CallDeletion,
                        text: "watchdog_reason(\n    \"run-missing\",\n    receipt,\n)".into(),
                        value_consumed: false,
                        source_lines: None,
                    }],
                    ..FileFacts::default()
                },
            )]),
            workspace_authority: None,
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:watchdog-reason".to_string()),
            location: SourceLocation::new(
                PathBuf::from("/repo/ub-review/src/gate_watchdog.rs"),
                190,
                1,
            ),
            owner: Some(owner_id),
            family: ProbeFamily::CallDeletion,
            delta: DeltaKind::Effect,
            before: None,
            after: Some("watchdog_reason(".to_string()),
            expression: "watchdog_reason(".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);
        // The hand-built index carries no producer pin, so under the #12010
        // sink-identity gate this synthetic oracle (a field read naming the
        // payload, with no bound owner result in the test) is only weakly
        // exposed. The parser-backed cases below establish the same payload
        // end to end and keep the exposed expectation.
        if finding.class != ExposureClass::WeaklyExposed {
            return Err(format!("parser payload was not discriminated: {finding:?}"));
        }

        struct Workspace(PathBuf);
        impl Drop for Workspace {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        for (body, expected) in [
            (
                "let input=();\n    assert_eq!(classify_gate_watchdog(&input), \"run-missing\");",
                ExposureClass::Exposed,
            ),
            (
                "let input=();\n    let _=classify_gate_watchdog(&input);\n    let unrelated=\"run-missing\";\n    assert_eq!(unrelated, \"run-missing\");",
                ExposureClass::WeaklyExposed,
            ),
        ] {
            // The call starts at line 190. Real parser facts establish both
            // the payload shape and standard assertion execution; a discarded
            // owner result cannot lend identity to the unrelated-value control.
            let mut source = "\n".repeat(187);
            source.push_str("pub fn classify_gate_watchdog(_input: &()) -> &'static str {\n    let mut reason=\"not-set\";\n    watchdog_reason(\n        \"run-missing\",\n        &mut reason,\n    );\n    reason\n}\nfn watchdog_reason(kind: &'static str, out: &mut &'static str) { *out=kind; }\n");
            source.push_str(&format!(
                "#[test]\nfn reports_run_missing() {{\n    {body}\n}}\n"
            ));
            let root = Workspace(crate::analysis::facts::drop_in::temp_workspace(
                "parser-payload-observer",
                &[
                    (
                        "Cargo.toml",
                        "[package]\nname='payload_evidence'\nversion='0.0.0'\nedition='2024'\n",
                    ),
                    ("src/lib.rs", &source),
                ],
            )?);
            let path = PathBuf::from("src/lib.rs");
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source)?;
            let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                functions: facts.functions.clone(),
                tests: facts.tests.clone(),
                files: BTreeMap::from([(path, facts)]),
                ..Default::default()
            });
            index.member_crates = crate::analysis::facts::member_crates::MemberCrates::new(&root.0);
            crate::analysis::facts::compose_fixture_source_roles(&mut index, &root.0);
            let owner = index
                .functions()
                .iter()
                .find(|owner| owner.name == "classify_gate_watchdog")
                .ok_or("missing parsed owner")?;
            let probe = Probe {
                before_condition: None,
                id: ProbeId("probe:watchdog-reason".to_string()),
                location: SourceLocation::new(PathBuf::from("/repo/ub-review/src/lib.rs"), 190, 1),
                owner: Some(owner.id.clone()),
                family: ProbeFamily::CallDeletion,
                delta: DeltaKind::Effect,
                before: None,
                after: Some("watchdog_reason(".to_string()),
                expression: "watchdog_reason(".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            };
            let finding = classify_probe(&probe, &index, true, None);
            if finding.class != expected {
                return Err(format!("parser payload was not discriminated: {finding:?}"));
            }
            if finding.probe.expression != "watchdog_reason(" {
                return Err(format!(
                    "emitted probe expression changed: {}",
                    finding.probe.expression
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn parser_argument_identifier_does_not_confirm_call_effect() -> Result<(), String> {
        let owner = function("src/gate_watchdog.rs", "classify_gate_watchdog");
        let owner_id = owner.id.clone();
        let path = PathBuf::from("src/gate_watchdog.rs");
        let assertion = "ensure!(reason.receipt == receipt);";
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner],
            tests: vec![test_with_oracle(
                "src/tests/gate_watchdog_tests.rs",
                "classify_gate_watchdog_preserves_receipt",
                "classify_gate_watchdog(&input)",
                oracle_fact(assertion, OracleKind::ExactValue, OracleStrength::Strong),
            )],
            files: BTreeMap::from([(
                path,
                FileFacts {
                    path: PathBuf::from("src/gate_watchdog.rs"),
                    probe_shapes: vec![ProbeShapeFact {
                        start_line: 190,
                        end_line: 194,
                        start_byte: 1_024,
                        end_byte: 1_074,
                        kind: ProbeShapeKind::CallDeletion,
                        text: "watchdog_reason(\n    \"run-missing\",\n    receipt,\n)".into(),
                        value_consumed: false,
                        source_lines: None,
                    }],
                    ..FileFacts::default()
                },
            )]),
            workspace_authority: None,
            ..Default::default()
        });
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:watchdog-reason".to_string()),
            location: SourceLocation::new(
                PathBuf::from("/repo/ub-review/src/gate_watchdog.rs"),
                190,
                1,
            ),
            owner: Some(owner_id),
            family: ProbeFamily::CallDeletion,
            delta: DeltaKind::Effect,
            before: None,
            after: Some("watchdog_reason(".to_string()),
            expression: "watchdog_reason(".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };

        let finding = classify_probe(&probe, &index, true, None);
        if finding.class != ExposureClass::WeaklyExposed {
            return Err(format!(
                "argument identifier falsely confirmed call effect: {finding:?}"
            ));
        }
        if !finding
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("observation_unverified")
        {
            return Err(format!(
                "missing observation boundary for argument-only oracle: {finding:?}"
            ));
        }
        Ok(())
    }

    /// `fragile_fee` has no caller; `eu_tax` tests its same-file sibling
    /// `tax_bps`. `extra_source` is appended to `src/lib.rs` so a case can
    /// add something that names the owner without an indexed call.
    fn uncalled_owner_index(extra_source: &str) -> RustIndex {
        uncalled_owner_index_at("", extra_source)
    }

    /// The uncalled-owner fixture with every path under `prefix`
    /// (`""` or `"crates/derive/"`), so the index, the owner and the probe
    /// name the same file.
    fn uncalled_owner_index_at(prefix: &str, extra_source: &str) -> RustIndex {
        let lib = format!("{prefix}src/lib.rs");
        let mut eu_tax = test(
            &lib,
            "eu_tax",
            "tax_bps(1)",
            "assert_eq!(tax_bps(1), 2000);",
        );
        eu_tax.calls[0].name = "tax_bps".to_string();
        let source = format!(
            "pub fn fragile_fee(weight_grams: u32) -> u32 {{\n    if weight_grams > 2_000 {{ 1 }} else {{ 0 }}\n}}\npub fn tax_bps(region: u32) -> u32 {{ 2000 }}\n{extra_source}"
        );
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function(&lib, "fragile_fee"), function(&lib, "tax_bps")],
            tests: vec![eu_tax],
            files: BTreeMap::from([(
                PathBuf::from(&lib),
                FileFacts {
                    path: PathBuf::from(&lib),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        })
    }

    fn fragile_fee_probe(family: ProbeFamily, owner: &str) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:fragile_fee".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId(format!("src/lib.rs::{owner}"))),
            family,
            delta: DeltaKind::Control,
            before: None,
            after: Some("weight_grams > 2_000".to_string()),
            expression: "weight_grams > 2_000".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        }
    }

    // RC walk RS-1: a new function no test calls read `weakly_exposed`, with
    // "strong oracle found", through a same-file test of a sibling function.
    #[test]
    fn given_uncalled_owner_with_same_file_sibling_test_when_classified_then_no_static_path() {
        let index = uncalled_owner_index("");
        let probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");

        let finding = classify_probe(&probe, &index, true, None);

        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "eu_tax"),
            "premise: the sibling test stays listed as a suggested location: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.ripr.reach.state, StageState::No);
        assert_ne!(finding.ripr.infect.state, StageState::Yes);
        assert_eq!(finding.ripr.reveal.observe.state, StageState::No);
        assert_eq!(finding.ripr.reveal.discriminate.state, StageState::No);
    }

    /// #11544: opaque-property-macro reach abstains instead of reading "no test
    /// path"; the rewrite touches only `no_static_path` and drops the stale
    /// "no test can ..." stages, the missing-check lines and the
    /// `macro_reach_unresolved` reason that said the class stays put.
    #[test]
    fn property_macro_no_path_becomes_unknown_and_other_classes_are_untouched() {
        let index = uncalled_owner_index_at("", "");
        let mut probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");
        probe.id = ProbeId("probe:src/lib.rs:2:fragile_fee".to_string());
        probe.owner = Some(SymbolId("src/lib.rs::fragile_fee".to_string()));
        probe.location = SourceLocation::new("src/lib.rs", 2, 1);
        let mut finding = classify_probe(&probe, &index, true, None);
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "premise: an owner no property macro mentions stays no_static_path"
        );
        finding.stop_reasons.push(StopReason::MacroReachUnresolved);

        let mut other = finding.clone();
        other.class = ExposureClass::WeaklyExposed;
        let before = serde_json::to_value(&other).ok();
        withhold_property_macro_no_path_as_unknown(&mut other);
        assert_eq!(
            serde_json::to_value(&other).ok(),
            before,
            "only no_static_path is rewritten"
        );

        withhold_property_macro_no_path_as_unknown(&mut finding);
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        // A stage keeps `no` only on its own evidence, never on ruled-out reach.
        for stage in [
            &finding.ripr.reveal.observe,
            &finding.ripr.reveal.discriminate,
        ] {
            assert!(
                stage.summary != NO_REACHABLE_TEST_OBSERVE_SUMMARY
                    && stage.summary != NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY,
                "{stage:?}"
            );
        }
        assert!(
            finding
                .stop_reasons
                .contains(&StopReason::MacroReachUnresolved)
                && !finding
                    .stop_reasons
                    .contains(&StopReason::StaticProbeUnknown),
            "{:?}",
            finding.stop_reasons
        );
        assert!(finding.activation.missing_discriminators.is_empty());
        assert_eq!(finding.missing.len(), 1);
        assert!(!finding.missing[0].contains("No detected boundary"));
    }

    const PROC_MACRO_MANIFEST: &str =
        "[package]\nname = \"derive\"\nversion = \"0.1.0\"\n[lib]\nproc-macro = true\n";

    /// `classify_probe` for the owner in `{prefix}{file}` of an on-disk
    /// workspace holding `manifests`, then the proc-macro withhold the
    /// language adapter applies after its witness searches.
    fn withheld_in_workspace(
        label: &str,
        manifests: &[(&str, &str)],
        prefix: &str,
        file: &str,
        extra_source: &str,
    ) -> Result<Finding, String> {
        let root = crate::analysis::facts::drop_in::temp_workspace(label, manifests)?;
        let mut index = uncalled_owner_index_at(prefix, extra_source);
        index.member_crates = crate::analysis::facts::member_crates::MemberCrates::new(&root);
        let lib = format!("{prefix}src/lib.rs");
        let mut probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");
        probe.id = ProbeId(format!("probe:{lib}:2:fragile_fee"));
        probe.owner = Some(SymbolId(format!("{lib}::fragile_fee")));
        probe.location = SourceLocation::new(format!("{prefix}{file}"), 2, 1);
        let mut finding = classify_probe(&probe, &index, true, None);
        let premise = finding.class.clone();
        withhold_proc_macro_no_path_as_unknown(&mut finding, &index);
        let _ = std::fs::remove_dir_all(&root);
        if premise != ExposureClass::NoStaticPath {
            return Err(format!("premise: classify_probe gave {premise:?}"));
        }
        Ok(finding)
    }

    fn assert_proc_macro_unknown(finding: &Finding) {
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(finding.class.severity(), "note");
        assert_eq!(finding.ripr.reach.state, StageState::Unknown);
        // The later stages were `no` only because reach was ruled out.
        // A stage keeps `no` only on evidence of its own that does not
        // lean on reach (e.g. the related tests carry no assertion).
        for stage in [
            &finding.ripr.infect,
            &finding.ripr.reveal.observe,
            &finding.ripr.reveal.discriminate,
        ] {
            assert!(
                stage.state != StageState::No
                    || !(stage.summary.contains("reach") || stage.summary.contains("no test can")),
                "{stage:?}"
            );
        }
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("no test can ")),
            "{:?}",
            finding.evidence
        );
        assert!(
            finding
                .stop_reasons
                .contains(&StopReason::StaticProbeUnknown)
        );
        assert!(
            !finding
                .stop_reasons
                .contains(&StopReason::TransitiveReachUnresolved)
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.starts_with("proc_macro_expansion:")),
            "{:?}",
            finding.evidence
        );
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.miss != Some(RelatedTestMiss::NoCallPath))
        );
    }

    #[test]
    fn given_uncalled_owner_in_manifest_proc_macro_crate_without_markers_when_classified_then_static_unknown()
    -> Result<(), String> {
        let finding = withheld_in_workspace(
            "pm-classify",
            &[("Cargo.toml", PROC_MACRO_MANIFEST)],
            "",
            "src/lib.rs",
            "",
        )?;
        assert_proc_macro_unknown(&finding);
        Ok(())
    }

    #[test]
    fn given_proc_macro_underscore_spelling_when_classified_then_static_unknown()
    -> Result<(), String> {
        let manifest = PROC_MACRO_MANIFEST.replace("proc-macro", "proc_macro");
        let finding = withheld_in_workspace(
            "pm-underscore",
            &[("Cargo.toml", &manifest)],
            "",
            "src/lib.rs",
            "",
        )?;
        assert_proc_macro_unknown(&finding);
        Ok(())
    }

    #[test]
    fn given_nested_workspace_member_proc_macro_crate_when_classified_then_static_unknown()
    -> Result<(), String> {
        let finding = withheld_in_workspace(
            "pm-nested",
            &[
                ("Cargo.toml", "[workspace]\nmembers = [\"crates/derive\"]\n"),
                ("crates/derive/Cargo.toml", PROC_MACRO_MANIFEST),
            ],
            "crates/derive/",
            "src/lib.rs",
            "",
        )?;
        assert_proc_macro_unknown(&finding);
        Ok(())
    }

    // A build script, a bin and an integration test of a proc-macro package
    // are not the proc-macro library: their `no_static_path` stands.
    #[test]
    fn given_non_library_target_of_proc_macro_package_when_classified_then_still_no_static_path()
    -> Result<(), String> {
        for file in ["build.rs", "src/bin/tool.rs", "src/main.rs", "tests/it.rs"] {
            let finding = withheld_in_workspace(
                "pm-nonlib",
                &[("Cargo.toml", PROC_MACRO_MANIFEST)],
                "",
                file,
                "",
            )?;
            assert_eq!(finding.class, ExposureClass::NoStaticPath, "{file}");
            assert!(
                !finding
                    .evidence
                    .iter()
                    .any(|line| line.starts_with("proc_macro_expansion:")),
                "{file}"
            );
        }
        Ok(())
    }

    #[test]
    fn given_proc_macro_marker_only_in_comment_or_string_of_ordinary_crate_when_classified_then_still_no_static_path()
    -> Result<(), String> {
        let plain = "[package]\nname = \"plain\"\nversion = \"0.1.0\"\n";
        let finding = withheld_in_workspace(
            "pm-negative",
            &[("Cargo.toml", plain)],
            "",
            "src/lib.rs",
            "// #[proc_macro_derive(Fee)]\npub const NOTE: &str = \"#[proc_macro_attribute]\";\n",
        )?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        Ok(())
    }

    #[test]
    fn given_uncalled_owner_in_ordinary_lib_when_classified_then_still_no_static_path() {
        let index = uncalled_owner_index("");
        let probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    // A changed line inside a `macro_rules!` template has no resolved owner,
    // so no name scan can show that nothing calls it. time-rs `num_digits`
    // (generated per integer type) read `no_static_path` while 27 rstest
    // cases failed under its mutant.
    #[test]
    fn given_proximity_only_probe_without_resolved_owner_when_classified_then_not_no_static_path() {
        let index = uncalled_owner_index("");
        let mut probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");
        probe.owner = None;

        let finding = classify_probe(&probe, &index, true, None);

        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "eu_tax"),
            "premise: the same-file test is listed: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.ripr.reach.state, StageState::Weak);
        assert_ne!(finding.class, ExposureClass::NoStaticPath);
    }

    // A production caller may carry a test's reach through a chain the
    // relation stage did not resolve, so proximity stays weak reach there.
    // Review of #4428: tests reach a function through callers, function
    // pointers, aliases, doctests and macro blocks without any indexed test
    // body calling it. Anything that names the owner keeps reach undecided.
    #[test]
    fn given_proximity_only_owner_named_elsewhere_when_classified_then_not_no_static_path() {
        for (shape, extra_source) in [
            (
                "production caller",
                "pub fn quote(w: u32) -> u32 { fragile_fee(w) }\n",
            ),
            (
                "test helper",
                "#[cfg(test)]\nfn run_case(w: u32) -> u32 { fragile_fee(w) }\n",
            ),
            (
                "function pointer",
                "pub fn all(v: &[u32]) -> Vec<u32> { v.iter().copied().map(fragile_fee).collect() }\n",
            ),
            ("use alias", "pub use crate::fragile_fee as fee;\n"),
            (
                "doctest",
                "/// assert_eq!(demo::fragile_fee(1), 0);\npub struct Demo;\n",
            ),
            (
                "proptest block",
                "proptest! {\n    fn p(w in 0u32..) { prop_assert!(fragile_fee(w) < 2); }\n}\n",
            ),
        ] {
            let index = uncalled_owner_index(extra_source);
            let probe = fragile_fee_probe(ProbeFamily::Predicate, "fragile_fee");

            let finding = classify_probe(&probe, &index, true, None);

            assert!(
                finding
                    .related_tests
                    .iter()
                    .any(|test| test.name == "eu_tax"),
                "{shape}: premise: the sibling test is listed: {:?}",
                finding.related_tests
            );
            assert_eq!(finding.ripr.reach.state, StageState::Weak, "{shape}");
            assert_ne!(finding.class, ExposureClass::NoStaticPath, "{shape}");
        }
    }

    // Review of #4428: `format!`, operators and `Deref` run trait-impl
    // methods without spelling their names.
    #[test]
    fn given_proximity_only_trait_impl_owner_when_classified_then_not_no_static_path() {
        let mut index = uncalled_owner_index("");
        let mut owner = function("src/lib.rs", "fmt");
        owner.id = SymbolId("src/lib.rs::impl Display for Money::fmt".to_string());
        // Replace `fragile_fee`: nothing in the source names `fmt`.
        *index.function_at_mut(0) = owner;
        let mut probe = fragile_fee_probe(ProbeFamily::Predicate, "fmt");
        probe.owner = Some(SymbolId(
            "src/lib.rs::impl Display for Money::fmt".to_string(),
        ));

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.ripr.reach.state, StageState::Weak);
        assert_ne!(finding.class, ExposureClass::NoStaticPath);
    }

    // RC walk LLM-2: unknown-shape lines inside a function no test calls read
    // "cannot classify; escalate to real mutation testing".
    #[test]
    fn given_static_unknown_probe_in_unreached_owner_when_classified_then_no_static_path() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "fragile_fee")],
            ..Default::default()
        });
        let probe = fragile_fee_probe(ProbeFamily::StaticUnknown, "fragile_fee");

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::NoStaticPath);
    }

    // #4428 review (devin): with no related test at all, an owner that a
    // production function names may still be reached through a caller chain
    // the resolver cannot follow, so its unknown shape stays unknown.
    #[test]
    fn given_static_unknown_probe_with_named_caller_and_no_related_test_then_static_unknown() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "fragile_fee")],
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: "pub fn fragile_fee(w: u32) -> u32 { w }\npub fn calculate() -> u32 { fragile_fee(1) }\n".into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        let probe = fragile_fee_probe(ProbeFamily::StaticUnknown, "fragile_fee");

        let finding = classify_probe(&probe, &index, true, None);

        assert!(finding.related_tests.is_empty(), "premise: no related test");
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
    }

    #[test]
    fn given_static_unknown_probe_without_resolved_owner_when_classified_then_static_unknown() {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![function("src/lib.rs", "fragile_fee")],
            ..Default::default()
        });
        let probe = fragile_fee_probe(ProbeFamily::StaticUnknown, "not_indexed");

        let finding = classify_probe(&probe, &index, true, None);

        assert_eq!(finding.class, ExposureClass::StaticUnknown);
    }

    fn function(file: &str, name: &str) -> FunctionSummary {
        FunctionSummary {
            id: SymbolId(format!("{file}::{name}")),
            name: name.to_string(),
            file: PathBuf::from(file),
            start_line: 1,
            end_line: 3,
            body: format!("pub fn {name}(input: i32) -> i32 {{ input }}").into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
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

    /// #9175 end to end: captured-call facts through signal derivation and
    /// cap packing, then the human renderer. A demoted test that calls the
    /// owner (receiver type unresolved among same-named owners) must be
    /// visible within the first five human related-test rows, never primary,
    /// with its low-confidence disclosure intact.
    pub(in crate::analysis) fn retention_finding(
        docs: usize,
        demoted_call: &str,
        demoted_asserts: usize,
    ) -> Finding {
        let mut source = String::from(
            "pub struct Bytes { len: usize }\npub struct BytesMut { len: usize }\nimpl Bytes {\n    pub fn truncate(&mut self, len: usize) {\n        if len == 0 {\n            self.len = 0;\n        } else if len < self.len {\n            self.len = len;\n        }\n    }\n}\nimpl BytesMut {\n    pub fn truncate(&mut self, len: usize) {\n        self.len = len;\n    }\n}\n#[cfg(test)]\nmod tests {\n",
        );
        for index in 0..docs {
            source.push_str(&format!(
                "    #[test]\n    fn doc_{index:02}() {{\n        let len = 0;\n        assert_eq!(len, 0);\n    }}\n"
            ));
        }
        source.push_str("}\n");
        let mut tests = String::from("use demo::Bytes;\n");
        tests.push_str(&format!(
            "#[test]\nfn truncate_to_zero_releases_shared_reference() {{\n    let mut truncated = make().freeze();\n    {demoted_call};\n    let len = 0;\n"
        ));
        for index in 0..demoted_asserts {
            tests.push_str(&format!("    assert_eq!(len, 0 + {index} - {index});\n"));
        }
        tests.push_str("}\n");
        let index = parser_backed_index(&[("src/bytes.rs", &source), ("tests/trunc.rs", &tests)]);
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_bytes_rs:5:predicate".to_string()),
            location: SourceLocation::new("src/bytes.rs", 5, 1),
            owner: Some(SymbolId("src/bytes.rs::impl Bytes::truncate".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: Some("len < self.len".to_string()),
            after: Some("len == 0".to_string()),
            expression: "len == 0".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };
        classify_probe(&probe, &index, true, None)
    }

    /// The human renderer lists the first five related tests
    /// (`MAX_RELATED_TESTS_SHOWN`); analysis cannot render output, so the
    /// window position is asserted here and the rendering in `output::human`.
    const HUMAN_RELATED_ROWS_SHOWN: usize = 5;

    fn demoted_row_index(finding: &Finding) -> Option<usize> {
        finding
            .related_tests
            .iter()
            .position(|test| test.name == "truncate_to_zero_releases_shared_reference")
    }

    #[test]
    fn given_demoted_owner_calling_test_when_cap_overflows_then_it_is_retained_within_the_first_five_rows()
     {
        let finding = retention_finding(9, "truncated.truncate(0)", 1);
        let retained: Vec<_> = finding
            .related_tests
            .iter()
            .filter(|test| test.name == "truncate_to_zero_releases_shared_reference")
            .collect();
        assert_eq!(retained.len(), 1, "{:#?}", finding.related_tests);
        assert_eq!(finding.related_tests.len(), 8);
        assert_ne!(
            finding.related_tests[0].name,
            "truncate_to_zero_releases_shared_reference"
        );
        assert_eq!(
            retained[0].relation_reason,
            Some(RelationReason::WeakTokenSubstring)
        );
        assert_eq!(
            retained[0].relation_confidence,
            Some(RelationConfidence::Low)
        );
        assert_eq!(retained[0].miss, Some(RelatedTestMiss::NoCallPath));
        let index = demoted_row_index(&finding);
        assert!(
            index.is_some_and(|index| (1..HUMAN_RELATED_ROWS_SHOWN).contains(&index)),
            "{index:?} in {:#?}",
            finding.related_tests
        );
    }

    #[test]
    fn given_repeated_assertions_when_cap_overflows_then_demoted_test_keeps_one_row() {
        let finding = retention_finding(9, "truncated.truncate(0)", 4);
        let rows = finding
            .related_tests
            .iter()
            .filter(|test| test.name == "truncate_to_zero_releases_shared_reference")
            .count();
        assert_eq!(rows, 1, "{:#?}", finding.related_tests);
        assert_eq!(finding.related_tests.len(), 8);
        // Pre-cap count: nine docs plus four distinct demoted assertions.
        assert_eq!(finding.related_tests_total(), 13);
    }

    #[test]
    fn given_demoted_test_already_in_the_window_when_cap_overflows_then_it_moves_within_the_first_five_rows()
     {
        let finding = retention_finding(7, "truncated.truncate(0)", 3);
        assert_eq!(finding.related_tests_total(), 10);
        assert_eq!(finding.related_tests.len(), 8);
        let demoted: Vec<_> = finding
            .related_tests
            .iter()
            .filter(|test| test.name == "truncate_to_zero_releases_shared_reference")
            .collect();
        assert_eq!(demoted.len(), 1, "{:#?}", finding.related_tests);
        assert_eq!(
            demoted[0].relation_reason,
            Some(RelationReason::WeakTokenSubstring)
        );
        assert_ne!(
            finding.related_tests[0].name,
            "truncate_to_zero_releases_shared_reference"
        );
        let index = demoted_row_index(&finding);
        assert!(
            index.is_some_and(|index| (1..HUMAN_RELATED_ROWS_SHOWN).contains(&index)),
            "{index:?} in {:#?}",
            finding.related_tests
        );
    }

    #[test]
    fn given_wrong_call_name_when_cap_overflows_then_nothing_is_retained() {
        let finding = retention_finding(9, "truncated.clear()", 1);
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.name != "truncate_to_zero_releases_shared_reference"),
            "{:#?}",
            finding.related_tests
        );
    }

    #[test]
    fn given_no_overflow_when_demoted_test_calls_owner_then_rows_are_unchanged_by_the_signal() {
        let finding = retention_finding(2, "truncated.truncate(0)", 1);
        assert!(finding.related_tests.len() <= 8);
        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "truncate_to_zero_releases_shared_reference")
        );
    }

    /// Admission-sensitive tests need actual parser facts and exact function /
    /// assertion coordinates; fabricated TestSummary rows cannot establish them.
    fn parser_backed_index(sources: &[(&str, &str)]) -> RustIndex {
        let mut index = RustIndex::default();
        index.package_names.insert("demo".to_string());
        for (path, source) in sources {
            let facts = crate::analysis::rust_index::summarize_file(
                PathBuf::from(path),
                (*source).to_string(),
            );
            assert!(!facts.used_lexical_fallback, "{path}");
            index.insert_file(PathBuf::from(path), facts, true);
        }
        crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
        index
    }

    fn test(file: &str, name: &str, call: &str, assertion: &str) -> TestSummary {
        test_with_oracle(
            file,
            name,
            call,
            oracle_fact(assertion, OracleKind::ExactValue, OracleStrength::Strong),
        )
    }

    fn test_with_oracle(file: &str, name: &str, call: &str, oracle: OracleFact) -> TestSummary {
        let body = format!("{call};\n{}", oracle.text.as_str());
        TestSummary {
            name: name.to_string(),
            file: PathBuf::from(file),
            start_line: 1,
            end_line: 4,
            body: body.into(),
            calls: vec![CallFact {
                line: 1,
                name: "score".to_string(),
                text: call.to_string().into(),
            }]
            .into(),
            assertions: vec![oracle],
            literals: vec![LiteralFact {
                line: 1,
                value: "1".to_string(),
            }]
            .into(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    fn oracle_fact(assertion: &str, kind: OracleKind, strength: OracleStrength) -> OracleFact {
        OracleFact {
            line: 2,
            text: assertion.to_string(),
            kind,
            strength,
            observed_tokens: extract_identifier_tokens(assertion),
            ok_value_observed: None,
        }
    }
}
