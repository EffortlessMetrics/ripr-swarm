mod evidence;
mod finding;
mod owner;
mod test_input_generator;

pub(in crate::analysis) use evidence::OwnerCallerNames;
pub(in crate::analysis) use evidence::assertion_namespace_verified;
pub(in crate::analysis) use evidence::assertion_text_with_local_initializers;
pub(in crate::analysis) use evidence::owner_parameter_names;
pub(in crate::analysis) use finding::oracle_binds_sink_identity;

use self::evidence::{BorrowedCredit, ClassifiedProbeEvidence, borrowed_credit};
use self::finding::build_finding_with_origins;
use self::owner::resolve_owner_function;
use super::classify::{
    DependencyEdgeContext, HelperChain, LinkReading, NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY,
    NO_REACHABLE_TEST_OBSERVE_SUMMARY, ProbeContext, RelatedTestCandidateIndex,
    TransitiveReachIndex, TupleFlowContext, ambiguous_helper_entry_called_by_tests_of,
    associated_const_binding, binding_return_assertion_runs, confidence_score,
    evaluate_binding_return_flow, evaluate_const_flow, evaluate_display_text_flow,
    evaluate_from_str_flow, find_related_tests_with_candidate_index, is_assertion_shaped_owner,
    relation_establishes_reach, same_file_binding_helpers, same_file_const_readers,
    same_file_functions_named, shares_module_scope,
};
use super::diff::{OwnerChanges, OwnerSource};
use super::probes::parser_expression_for_probe;
use super::rust_index::{FunctionSummary, RustIndex, TestSummary, find_file_facts};
use crate::domain::*;
pub(in crate::analysis) use owner::same_source_file;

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
        dependency_edges.and_then(|edges| edges.scip_bindings),
        dependency_edges
            .map(|edges| edges.root)
            .unwrap_or_else(|| std::path::Path::new(".")),
        None,
        OwnerInput::Repo(None),
    )
    .0
}

/// Inputs shared by probes of one file. A repository scan has no patch.
#[derive(Clone, Copy)]
pub(in crate::analysis) enum OwnerInput<'a> {
    Diff(&'a OwnerChanges<'a>),
    Repo(Option<&'a OwnerSource<'a>>),
}

impl<'a> OwnerInput<'a> {
    fn changed_file(self) -> Option<&'a crate::analysis::diff::ChangedFile> {
        match self {
            Self::Diff(changes) => Some(changes.file),
            Self::Repo(_) => None,
        }
    }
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
    scip_bindings: Option<&crate::analysis::scip::ScipReferenceBindings>,
    workspace_root: &std::path::Path,
    whole_function_arm: Option<super::probes::WholeFunctionArm>,
    input: OwnerInput<'_>,
) -> (Finding, Option<bool>) {
    let read_trace = super::probe_read_trace::Scope::begin(probe);
    let owner_fn = resolve_owner_function(probe, index);
    // RIPR-SPEC-0197 generated owners (#9478): an ownerless one-line edit of
    // an owner-macro invocation is classified as the edit of the generated
    // function's tail it expands to, then reported on the invocation.
    let generated = owner_fn
        .is_none()
        .then(|| generated_owner_probe(probe, index, candidate_index, input.changed_file()))
        .flatten();
    if let Some((generated_probe, generated)) = &generated {
        let mut reading = classify_with_settled_credit(
            read_trace,
            generated_probe,
            Some(&generated.owner.function),
            index,
            workspace_complete,
            dependency_edges,
            candidate_index,
            transitive_reach,
            propagation_origin,
            value_origins,
            scip_bindings,
            workspace_root,
            // The generated probe is synthesized from the invocation edit, not
            // a parser-paired arm of a whole-function line.
            None,
            input,
        );
        reading.finding.probe = probe.clone();
        return (reading.finding, reading.pre_cap_syntax_only);
    }
    let reading = classify_with_settled_credit(
        read_trace,
        probe,
        owner_fn,
        index,
        workspace_complete,
        dependency_edges,
        candidate_index,
        transitive_reach,
        propagation_origin,
        value_origins,
        scip_bindings,
        workspace_root,
        whole_function_arm,
        input,
    );
    // #23563: the changed line of a wrapped tail is one piece of the returned
    // expression. Read on one line, the change may be one a test observes.
    if reading.finding.class == ExposureClass::WeaklyExposed
        && whole_function_arm.is_none()
        && let Some(tail) = owner_fn
            .zip(changed_file)
            .and_then(|(owner, changed)| super::classify::one_line_tail(probe, owner, changed))
    {
        let mut joined = classify_with_settled_credit(
            super::probe_read_trace::Scope::begin(probe),
            &tail.probe,
            Some(&tail.owner),
            index,
            workspace_complete,
            dependency_edges,
            candidate_index,
            transitive_reach,
            propagation_origin.map(|_| &tail.line),
            value_origins,
            scip_bindings,
            workspace_root,
            None,
            Some(&tail.changed),
        );
        if joined.finding.class == ExposureClass::Exposed {
            joined.finding.probe = probe.clone();
            return (joined.finding, joined.pre_cap_syntax_only);
        }
    }
    (reading.finding, reading.pre_cap_syntax_only)
}

/// The generated-function reading of an ownerless probe on an owner-macro
/// invocation (`facts::generated_owner_change`): the probe becomes a
/// `return_value` probe on the generated function's changed tail. Only a diff
/// whose one change in the file is that line, replaced in place, qualifies,
/// since the old side is read against the current definition.
fn generated_owner_probe(
    probe: &Probe,
    index: &RustIndex,
    candidate_index: &RelatedTestCandidateIndex,
    changed_file: Option<&crate::analysis::diff::ChangedFile>,
) -> Option<(Probe, crate::analysis::facts::GeneratedOwnerChange)> {
    let changed_file = changed_file?;
    let line = probe.location.line;
    let ([added], [removed]) = (
        changed_file.added_lines.as_slice(),
        changed_file.removed_lines.as_slice(),
    ) else {
        return None;
    };
    if added.line != line || removed.new_side_line != line {
        return None;
    }
    let file = candidate_index.probe_index_file(probe, index)?;
    let facts = find_file_facts(index, &file)?;
    if facts.used_lexical_fallback {
        return None;
    }
    let change =
        crate::analysis::facts::generated_owner_change(&file, &facts.source, line, &removed.text)?;
    let family = ProbeFamily::ReturnValue;
    let generated = Probe {
        id: probe.id.clone(),
        location: probe.location.clone(),
        owner: Some(change.owner.function.id.clone()),
        delta: DeltaKind::Value,
        before: Some(change.before_tail.clone()),
        after: Some(change.tail.clone()),
        before_condition: None,
        expression: change.tail.clone(),
        expected_sinks: super::probes::expected_sinks(&change.tail, &family),
        required_oracles: super::probes::required_oracles(&change.tail, &family),
        family,
    };
    Some((generated, change))
}

/// One probe read against its resolved owner.
struct OwnerReading {
    finding: Finding,
    pre_cap_syntax_only: Option<bool>,
    /// Some test is related to the change, by a relation or a rendered row.
    relates_a_test: bool,
    /// An owner-return pin matched an assertion on the owner's own call.
    owner_pin_credited: bool,
    borrowed_credit: BorrowedCredit,
}

/// [`classify_with_owner`], where `exposed` never rests on a link matched by a
/// name, nor beside a direct call on one that #21212 added.
///
/// ripr follows more callers than it did, and such a link relates a test. Where
/// the credit may owe something to one ([`BorrowedCredit`]), the finding is
/// read again on the settled links alone. `exposed` there too, it stands.
/// Otherwise the settled reading is reported beside a direct call of the owner,
/// and without one ripr says that it cannot tell.
///
/// An added link takes no credit away either: a second caller that is now seen
/// tested leaves the first one's hop reach only. So a finding that took one and
/// does not read `exposed` keeps an `exposed` settled reading.
#[allow(
    clippy::too_many_arguments,
    reason = "classification inputs plus explicit run-local origin context"
)]
fn classify_with_settled_credit(
    read_trace: super::probe_read_trace::Scope,
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    workspace_complete: bool,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidate_index: &RelatedTestCandidateIndex,
    transitive_reach: &TransitiveReachIndex<'_>,
    propagation_origin: Option<&crate::analysis::diff::ChangedLine>,
    value_origins: Option<&std::sync::Mutex<crate::value_origins::ValueOrigins>>,
    scip_bindings: Option<&crate::analysis::scip::ScipReferenceBindings>,
    workspace_root: &std::path::Path,
    whole_function_arm: Option<super::probes::WholeFunctionArm>,
    input: OwnerInput<'_>,
) -> OwnerReading {
    let read = |links: LinkReading, read_trace| {
        links.within(|| {
            let reading = classify_with_owner(
                read_trace,
                probe,
                owner_fn,
                index,
                workspace_complete,
                dependency_edges,
                candidate_index,
                transitive_reach,
                propagation_origin,
                value_origins,
                scip_bindings,
                workspace_root,
                whole_function_arm,
                input,
                true,
            );
            (reading, LinkReading::added_link_was_read())
        })
    };
    let again = |links| read(links, super::probe_read_trace::Scope::begin(probe)).0;
    // No call names `Drop::drop`: `drop(value)` is the prelude's function, so
    // a longer chain of names above it shows nothing.
    let is_destructor = owner_fn.is_some_and(|owner| {
        owner.name == "drop"
            && matches!(
                &owner.item.container,
                crate::analysis::facts::FunctionContainer::TraitImpl { trait_path, .. }
                    if trait_path.rsplit("::").next() == Some("Drop")
            )
    });
    let links = if is_destructor {
        LinkReading::Settled
    } else {
        LinkReading::All
    };
    let (reading, took_added_link) = read(links, read_trace);
    if reading.finding.class != ExposureClass::Exposed {
        if took_added_link {
            let settled = again(LinkReading::Settled);
            if settled.finding.class == ExposureClass::Exposed {
                return settled;
            }
        }
        return reading;
    }
    if reading.borrowed_credit == BorrowedCredit::None {
        return reading;
    }
    let settled = again(LinkReading::Settled);
    if settled.finding.class == ExposureClass::Exposed
        || reading.borrowed_credit == BorrowedCredit::BesideDirectCall
    {
        return settled;
    }
    again(LinkReading::AllWithoutCredit)
}

/// RIPR-SPEC-0297 (#5334), the one place a helper-built value may change a
/// finding. Read with `helper_values` off, a probe gets the finding it would
/// have without the route. When the route related a test, that reading is
/// computed first and returned as is if it relates any test; only a probe it
/// leaves with no related test takes the reading with the route, and that one
/// is never `exposed`.
#[allow(
    clippy::too_many_arguments,
    reason = "classification inputs plus explicit run-local origin context"
)]
fn classify_with_owner(
    read_trace: super::probe_read_trace::Scope,
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
    workspace_complete: bool,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidate_index: &RelatedTestCandidateIndex,
    transitive_reach: &TransitiveReachIndex<'_>,
    propagation_origin: Option<&crate::analysis::diff::ChangedLine>,
    value_origins: Option<&std::sync::Mutex<crate::value_origins::ValueOrigins>>,
    scip_bindings: Option<&crate::analysis::scip::ScipReferenceBindings>,
    workspace_root: &std::path::Path,
    whole_function_arm: Option<super::probes::WholeFunctionArm>,
    input: OwnerInput<'_>,
    helper_values: bool,
) -> OwnerReading {
    // An include can rebase a probe onto an owner in a different file.
    // Keep the original patch but bind the reads to the owner's actual
    // indexed source, exactly as for an uncached lookup.
    let alternate;
    let (changes, source) = match input {
        OwnerInput::Diff(changes) => {
            let changes = if let Some(owner) = owner_fn
                && changes.file.path != owner.file
            {
                let source =
                    find_file_facts(index, &owner.file).map(|facts| facts.data().source.as_ref());
                alternate = OwnerChanges::new(changes.file, source);
                &alternate
            } else {
                changes
            };
            (Some(changes), changes.current.as_ref())
        }
        OwnerInput::Repo(source) => (None, source),
    };
    let changed_file = changes.map(|changes| changes.file);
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
        return OwnerReading {
            finding: test_input_generator::finding(probe),
            pre_cap_syntax_only: None,
            relates_a_test: false,
            owner_pin_credited: false,
            borrowed_credit: BorrowedCredit::None,
        };
    }
    // #20644: a one-line tail that replaces its old tail and lines that could
    // not decide the old return is read as the one-line change it is, so the
    // readers below compare the old tail with the new one.
    let one_line_change = owner_fn
        .zip(changed_file)
        .and_then(|(owner, changed)| super::classify::one_line_tail_change(probe, owner, changed));
    let one_line_changes;
    let (probe, changes) = match &one_line_change {
        Some((probe, changed)) => {
            let text = owner_fn
                .and_then(|owner| find_file_facts(index, &owner.file))
                .map(|facts| facts.data().source.as_ref());
            one_line_changes = OwnerChanges::new(changed, text);
            (probe, Some(&one_line_changes))
        }
        None => (probe, changes),
    };
    let changed_file = changes.map(|changes| changes.file);
    // #3296: one chain resolution per probe, shared by the relation
    // stage and the activation rows (single authority, single scan).
    // Empty-hop chains stay off the relation/activation path (fail closed)
    // but the uniqueness stop is kept so #7080 can abstain as unknown.
    let (mut resolved_chain, private_rule_fired) = match owner_fn {
        Some(owner) => {
            let (chain, fired) = super::classify::resolve_chain_noting_private_rule(
                owner,
                index,
                workspace_complete,
            );
            (Some(chain), fired)
        }
        None => (None, false),
    };
    // An `async fn` hop is not executed by a test that only constructs its
    // future (#7415, #11151): the chain is cut at the first non-synchronous
    // hop unless the test provably polls it (`hop_polling`).
    let mut polled = super::classify::related_through_polled_hops(
        probe,
        owner_fn,
        index,
        workspace_complete,
        resolved_chain.clone(),
        dependency_edges,
        candidate_index,
        helper_values,
    );
    let mut saw_helper_value = polled.saw_helper_value;
    // #15932 / #5334: ignoring an integration test's call of a lone private
    // production function's name may let the chain progress to a real
    // relation. When it relates no test, the finding is the reading without
    // the rule, so the rule never turns an honest abstention into a verdict.
    // A test only a helper-built value connects (#5334) is no such relation.
    if private_rule_fired
        && polled.related.len() == polled.helper_value_only.len()
        && let Some(owner) = owner_fn
    {
        resolved_chain = Some(super::classify::resolve_chain_without_private_rule(
            owner,
            index,
            workspace_complete,
        ));
        polled = super::classify::related_through_polled_hops(
            probe,
            owner_fn,
            index,
            workspace_complete,
            resolved_chain.clone(),
            dependency_edges,
            candidate_index,
            helper_values,
        );
        saw_helper_value |= polled.saw_helper_value;
    }
    // #5330: a method that delegates to the free function of its own name
    // is read only when nothing else reaches the owner. Where another test
    // does, the finding is the one without the edge, so a test that enters
    // through it never lends its assertions to theirs.
    let mut namesake_delegation_only_reach = false;
    if let Some(owner) = owner_fn
        && !polled
            .related
            .iter()
            .any(|(_, reason)| reason.establishes_reach(true))
        && let Some(chain) = resolved_chain.as_ref().and_then(|chain| {
            super::classify::namesake_delegation_chain(chain, owner, index, workspace_complete)
        })
    {
        let delegated = super::classify::related_through_polled_hops(
            probe,
            owner_fn,
            index,
            workspace_complete,
            Some(chain.clone()),
            dependency_edges,
            candidate_index,
            // Two weak links in one path are not read.
            false,
        );
        if delegated
            .related
            .iter()
            .any(|(_, reason)| *reason == RelationReason::HelperOwnerCall)
        {
            namesake_delegation_only_reach = true;
            resolved_chain = Some(chain);
            polled = delegated;
        }
    }
    let super::classify::PolledHops {
        related: mut related_tests,
        chain: helper_chain,
        mut helper_value_only,
        saw_helper_value: _,
    } = polled;
    // #20220: a removed line of a function the diff removed has no owner in
    // the current tree, but it was function-bodied. An assertion that names
    // one of its tokens is how a module-level item is observed, not a path
    // to that function, so the affinity relation is dropped.
    if owner_fn.is_none()
        && related_tests
            .iter()
            .any(|(_, reason)| *reason == RelationReason::AssertionTargetAffinity)
    {
        let old_source = changed_file.and_then(|changed| {
            crate::analysis::rust_index::find_file_facts(index, &changed.path).and_then(|facts| {
                crate::analysis::diff::reconstruct_old_source(&facts.source, changed)
            })
        });
        if self::owner::removed_function_body_line(probe, changed_file, old_source.as_deref()) {
            related_tests.retain(|(_, reason)| *reason != RelationReason::AssertionTargetAffinity);
        }
    }
    // #5334: the reading without the helper value wins whenever it relates a
    // test. Its value origins are kept apart so a discarded reading records
    // none.
    if saw_helper_value {
        let origins = value_origins.map(|_| std::sync::Mutex::default());
        let without = classify_with_owner(
            super::probe_read_trace::Scope::begin(probe),
            probe,
            owner_fn,
            index,
            workspace_complete,
            dependency_edges,
            candidate_index,
            transitive_reach,
            propagation_origin,
            origins.as_ref(),
            scip_bindings,
            workspace_root,
            whole_function_arm,
            changes.map_or(OwnerInput::Repo(source), OwnerInput::Diff),
            false,
        );
        if without.relates_a_test {
            if let (Some(shared), Some(own)) = (value_origins, origins)
                && let (Ok(mut shared), Ok(own)) = (shared.lock(), own.into_inner())
            {
                shared.extend(own);
            }
            read_trace.finish();
            return without;
        }
    }
    // #16041: an owner no relation reaches may still run under a test that
    // calls a generic entry with a typed argument, through the trait method
    // the entry's body calls on it. Those tests reach the owner; nothing
    // here establishes propagation (see `generic_dispatch_only_reach`).
    let mut generic_dispatch_only_reach = false;
    if let Some(owner) = owner_fn
        && !related_tests.iter().any(|(test, reason)| {
            reason.establishes_reach(true)
                && !helper_value_only
                    .iter()
                    .any(|only| std::ptr::eq(*only, *test))
        })
    {
        let positions = candidate_index
            .generic_dispatch(index, workspace_complete)
            .tests_reaching(owner);
        for &position in positions {
            let test = index.test_at(position);
            related_tests.retain(|(existing, _)| !std::ptr::eq(*existing, test));
            related_tests.push((test, RelationReason::HelperOwnerCall));
            helper_value_only.retain(|only| !std::ptr::eq(*only, test));
            generic_dispatch_only_reach = true;
        }
    }
    // #22119: a test whose import the diff turned to this function ran another
    // one before, so its result says nothing about the edit.
    if let Some(owner) = owner_fn {
        related_tests.retain(|(test, reason)| {
            !reason.establishes_reach(true)
                || !candidate_index.changed_consts().turns_test_to(
                    test,
                    owner,
                    index,
                    candidate_index.owner_pin_syntax(),
                )
        });
    }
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
                    let syntax = candidate_index.owner_pin_syntax();
                    let items_admit = std::cell::OnceCell::new();
                    evaluate_const_flow(
                        change,
                        &const_readers,
                        &reader_tests,
                        &|name| {
                            same_file_functions_named(
                                &facts.source,
                                facts.functions.iter().map(|function| &function.name),
                                name,
                            )
                        },
                        assoc_type.as_deref(),
                        &super::classify::TestRules {
                            decides: &|test| {
                                test.assertions.iter().all(|oracle| {
                                    !const_readers.iter().any(|reader| {
                                        super::classify::mentions_call(&oracle.text, &reader.name)
                                    }) || binding_return_assertion_runs(syntax, test, oracle, index)
                                })
                            },
                            reaches: &|test| {
                                *items_admit.get_or_init(|| {
                                    probe.changed_const_name().is_some_and(|name| {
                                        super::classify::const_items_are_plain(
                                            &facts.source,
                                            name,
                                            &const_readers,
                                        ) && super::classify::readers_are_unedited(
                                            &facts.source,
                                            changed_file,
                                            name,
                                            &const_readers,
                                        )
                                    })
                                }) && super::classify::test_calls_the_readers(
                                    test,
                                    &const_readers,
                                    index,
                                    syntax,
                                ) && candidate_index.changed_consts().led_to_readers(
                                    test,
                                    &const_readers,
                                    index,
                                )
                            },
                            has_its_own: &|test| {
                                test.file != facts.path
                                    && probe.changed_const_name().is_some_and(|name| {
                                        find_file_facts(index, &test.file).is_some_and(|own| {
                                            super::classify::test_declares_its_own(
                                                test,
                                                &own.source,
                                                name,
                                            )
                                        })
                                    })
                            },
                        },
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
        && !namesake_delegation_only_reach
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
            &|name| {
                same_file_functions_named(
                    &facts.source,
                    facts.functions.iter().map(|function| &function.name),
                    name,
                )
            },
            &import_sources,
            &index.package_names,
            changed_file.map(|changed_file| TupleFlowContext {
                file_source: &facts.source,
                changed_file,
            }),
            &|test, oracle| {
                binding_return_assertion_runs(
                    candidate_index.owner_pin_syntax(),
                    test,
                    oracle,
                    index,
                )
            },
        );
    }
    // #5334: a test that pins the whole text of a function's error reaches the
    // `Display` line that writes it, though it names neither.
    let display_text_flow = owner_fn.zip(changes).and_then(|(owner, changed)| {
        let reading = evaluate_display_text_flow(
            probe,
            owner,
            changed,
            index,
            candidate_index.owner_pin_syntax(),
            candidate_index.module_declarations(),
            workspace_complete && candidate_index.changed_line_counts().is_some(),
        )?;
        related_tests.retain(|(test, _)| {
            !reading
                .renamed
                .iter()
                .any(|renamed| std::ptr::eq(*renamed, *test))
        });
        put_first(
            &mut related_tests,
            reading.tests,
            RelationReason::HelperOwnerCall,
        );
        reading.flow
    });
    // #5334: a test that parses the text of a changed `from_str` arm notices it,
    // though it may name neither.
    let from_str_flow = owner_fn.zip(changes).and_then(|(owner, changed)| {
        let (flow, tests) = evaluate_from_str_flow(
            probe,
            owner,
            changed,
            index,
            candidate_index.owner_pin_syntax(),
            candidate_index.module_declarations(),
            // A file of the diff that this run does not see may have given
            // the test another type before.
            workspace_complete && candidate_index.changed_line_counts().is_some(),
        )?;
        put_first(&mut related_tests, tests, RelationReason::DirectOwnerCall);
        Some(flow)
    });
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
    .with_scip_authority(workspace_root, scip_bindings)
    .with_helper_chain(helper_chain)
    .with_file_use_statements(candidate_index.file_use_statements())
    .with_owner_pin_syntax(candidate_index.owner_pin_syntax())
    .with_implicit_expansion(candidate_index.implicit_expansion())
    .with_unseen_reach_names(candidate_index.unseen_reach_names())
    .with_test_value_facts(candidate_index.test_value_facts())
    .with_moved_expectations(candidate_index.moved_expectations())
    .with_owner_caller_names(candidate_index.owner_caller_names())
    .with_diff_touched(candidate_index.diff_touched())
    .with_changed_line_counts(candidate_index.changed_line_counts());
    context.credit_rests_on_a_name = LinkReading::current() == LinkReading::AllWithoutCredit;
    context.propagation_origin = propagation_origin;
    context.whole_function_arm = whole_function_arm;
    context.generic_dispatch_only_reach = generic_dispatch_only_reach;
    context.namesake_delegation_only_reach = namesake_delegation_only_reach;
    context.helper_value_only = helper_value_only;
    context.const_readers = const_readers;
    context.const_flow = const_flow;
    context.binding_return_flow = binding_return_flow;
    context.display_text_flow = display_text_flow;
    context.from_str_flow = from_str_flow;
    // #14852: a returned constant replaced by a different constant, read
    // from the owner's base-side body in the diff (never `probe.before`).
    context.constant_tail_change = changes.zip(owner_fn).and_then(|(changed, owner)| {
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
    context.deleted_guard_agreement = changes.zip(owner_fn).and_then(|(changed, owner)| {
        super::classify::deleted_guard_agreement(
            probe,
            owner,
            changed,
            candidate_index.module_declarations(),
        )
    });
    context.unread_panic_text = changed_file
        .zip(owner_fn)
        .and_then(|(changed, owner)| {
            super::classify::panic_text_change(probe, owner, changed, index)
        })
        .is_some_and(|change| {
            !context
                .related_tests
                .iter()
                .any(|(test, _)| change.is_read_by(test))
        });
    // #15104: the legacy constant-tail edge reads only the new-side owner,
    // so it asks the shared owner's gate decision whether a test may run a
    // `cfg` twin instead, only for a probe that edge would read. The #13037
    // bare-name tail sink reads only the new-side owner too, so it asks the
    // same question.
    let bare_name_tail =
        owner_fn.is_some_and(|owner| super::classify::returns_bare_name_tail(probe, owner));
    // #15198: a tail that computes its value asks it only beside a twin.
    // #20366: so does every other probe. A change in the twin a test build
    // compiles out is in no test binary, whatever family reads it, so call
    // and side-effect probes ask the same gate decision as returned tails.
    // The text test keeps files without a second `fn <name>` from a parse.
    let beside_twin = || {
        owner_fn.is_some_and(|owner| {
            find_file_facts(index, &owner.file).is_some_and(|facts| {
                super::classify::names_function_twice(facts.source.as_ref(), &owner.name)
                    && crate::analysis::diff::owner_has_same_path_twin(
                        facts.source.as_ref(),
                        &owner.name,
                        owner.start_line,
                        owner.end_line,
                    )
            })
        })
    };
    let file_may_swap = |owner: &FunctionSummary| {
        // #22220: a new function in a new file comes with a new `mod` line.
        let added = changed_file
            .zip(candidate_index.changed_line_counts())
            .is_some_and(|(changed, counts)| {
                super::classify::adds_owner(owner, changed, counts)
                    && !super::classify::has_namesake(owner, index)
            });
        let may_be_swapped = if added {
            crate::analysis::diff::added_owner_may_be_swapped
        } else {
            crate::analysis::diff::owner_may_be_swapped
        };
        find_file_facts(index, &owner.file).is_none_or(|facts| {
            let text = facts.data().source.as_ref();
            let fallback;
            let current = if let Some(source) = source.filter(|s| s.matches(text)) {
                source
            } else {
                fallback = OwnerSource::new(text);
                &fallback
            };
            may_be_swapped(
                current,
                &owner.file,
                candidate_index.module_declarations(),
                &owner.name,
                owner.start_line,
                owner.end_line,
                || index.member_crates.features_possibly_enabled(&owner.file),
            )
        })
    };
    context.owner_may_be_swapped = owner_fn.is_some_and(|owner| {
        (super::classify::changes_constant_owner_tail(probe, owner)
            || bare_name_tail
            || super::classify::changes_sibling_direct_return_tail_probe(probe, owner, index)
            || beside_twin())
            && file_may_swap(owner)
    });
    // #21971: refused beside a possible twin instead of joining the condition
    // above, which would also withdraw a witness another reader completes.
    context.added_field_read_tail = changed_file.zip(owner_fn).and_then(|(changed, owner)| {
        // Establishing the pin reads the whole workspace: once, not per assertion.
        let pin = std::cell::LazyCell::new(|| {
            super::classify::OwnerReturnPin::establish(probe, owner, index)
        });
        super::classify::added_field_read_tail(
            probe,
            owner,
            changed,
            candidate_index.changed_line_counts(),
            index,
            &context.related_test_summaries(),
            |test, assertion| {
                pin.as_ref().is_some_and(|pin| {
                    pin.admits(
                        test,
                        assertion,
                        index,
                        &|file, name| {
                            find_file_facts(index, file).is_some_and(|facts| {
                                context.test_file_imports_foreign_callee_name(
                                    file,
                                    &facts.source,
                                    name,
                                )
                            })
                        },
                        candidate_index.owner_pin_syntax(),
                    )
                })
            },
        )
        .filter(|_| !file_may_swap(owner))
    });
    // #21084: the return sink of a whole-body `true` or `false` reads the
    // new-side owner alone too, and also asks what the verified base owner
    // does: whether plain `mod` declarations lead to the owner's file, or a
    // macro may declare another file in its place.
    context.owner_may_be_swapped |= owner_fn.is_some_and(|owner| {
        super::classify::changes_whole_boolean_body(probe, owner)
            && !candidate_index.module_declarations().declares(&owner.file)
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
    context.moved_constant = owner_fn.and_then(|owner| {
        super::classify::MovedConstant::of_comparison(
            probe,
            owner,
            candidate_index.changed_consts(),
            index,
        )
    });
    // #14815: a prefix `-`/`!` added to or removed from the owner's whole
    // one-line tail, read from the diff so the base-side owner is established.
    context.unary_tail = owner_fn.zip(changes).and_then(|(owner, changed)| {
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
    context.literal_condition = owner_fn.zip(changes).and_then(|(owner, changed)| {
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
    context.owner_baseline = owner_fn.zip(changes).and_then(|(owner, changed)| {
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
    context.owner_sole_change = changes.zip(owner_fn).and_then(|(changed, owner)| {
        let (_, removed) =
            changed.sole_replacement(owner.start_line, owner.end_line, probe.location.line)?;
        Some(removed.text.clone())
    });
    // Read only for a sole-change float probe: it scans the owner file.
    context.owner_file_attributes_inert = changed_file
        .zip(owner_fn)
        .filter(|_| {
            context.owner_sole_change.is_some()
                && matches!(
                    probe.family,
                    crate::domain::ProbeFamily::ReturnValue | crate::domain::ProbeFamily::MatchArm
                )
        })
        .is_some_and(|(changed, owner)| {
            index.files().get(&owner.file).is_some_and(|facts| {
                super::classify::attributes_inert(facts.data().source.as_ref())
            }) && changed
                .removed_lines
                .iter()
                .all(|removed| super::classify::attributes_inert(&removed.text))
        });
    // #19067: a moved comparison threshold reads its boundary at an input
    // that separates the old and the new line, for a predicate and for a
    // bare returned comparison alike.
    let moved_threshold = owner_fn
        .zip(changed_file)
        .zip(context.owner_sole_change.as_deref())
        .and_then(|((owner, changed), old_line)| {
            let tests = context.related_test_summaries();
            moved_threshold_reading(probe, owner, changed, old_line, &tests)
        });
    match moved_threshold {
        Some(super::classify::MovedThreshold::ReadAt(stand_in)) => {
            context.moved_threshold_probe = Some(*stand_in);
        }
        Some(super::classify::MovedThreshold::NoInputDiffers) => {
            context.moved_threshold_agrees = true;
        }
        None => {}
    }
    // #21839: at a clamp's own limit both sides give one result, so its
    // boundary is read at an input past it.
    if let Some(((owner, changed), old_line)) = owner_fn
        .zip(changed_file)
        .zip(context.owner_sole_change.as_deref())
    {
        let tests = context.related_test_summaries();
        let past = super::classify::clamp_boundary_probe(
            probe,
            owner,
            &tests,
            (old_line, &changed.added_lines),
            index,
        );
        if past.is_some() {
            context.moved_threshold_probe = past;
        }
    }
    context.owner_file_changed_lines = changed_file.map(|changed| {
        changed
            .added_lines
            .iter()
            .chain(&changed.removed_lines)
            .map(|line| line.new_side_line)
            .collect()
    });
    context.owner_file_diff = changed_file;
    context.owner_is_added = owner_fn
        .zip(changed_file)
        .zip(candidate_index.changed_line_counts())
        .is_some_and(|((owner, changed), counts)| {
            super::classify::adds_owner(owner, changed, counts)
                && !super::classify::has_namesake(owner, index)
        });
    context.changed_files = Some(candidate_index.changed_files());
    // #5305: an inserted guard is read with the one return it holds. The
    // return's probe is not a predicate, so this recurses once at most. The
    // owner pin rules out another exit that returns the same error, and it
    // must be credited: the return's class alone may rest on an assertion
    // that names the error of another function (#20273).
    context.guarded_return_exposed = owner_fn
        .zip(changed_file)
        .and_then(|(owner, changed)| {
            let returned = super::classify::inserted_guard_return_probe(probe, owner, changed)?;
            super::classify::OwnerReturnPin::establish_for_diff(
                &returned,
                owner,
                index,
                None,
                context.owner_file_changed_lines.as_deref(),
                super::classify::OldOwner::default(),
            )?;
            Some(returned)
        })
        .is_some_and(|returned| {
            // A test only a helper-built value relates is never `exposed`
            // (#5334), so this question is asked without that route.
            let reading = classify_with_owner(
                super::probe_read_trace::Scope::begin(&returned),
                &returned,
                owner_fn,
                index,
                workspace_complete,
                dependency_edges,
                candidate_index,
                transitive_reach,
                None,
                None,
                scip_bindings,
                workspace_root,
                None,
                changes.map_or(OwnerInput::Repo(source), OwnerInput::Diff),
                false,
            );
            reading.owner_pin_credited && reading.finding.class == ExposureClass::Exposed
        });
    // Only a diff that changes the owner beyond the probe's line reads it.
    context.owner_old_body = changed_file
        .zip(owner_fn)
        .filter(|_| context.owner_sole_change.is_none())
        .and_then(|(changed, owner)| owner_old_body(changed, owner, probe.location.line));
    context.owner_whole_old_body = changed_file
        .zip(owner_fn)
        .filter(|_| context.owner_sole_change.is_none())
        .map(|(changed, owner)| owner_old_body(changed, owner, owner.end_line));
    context.owner_suffix_unchanged = changed_file.zip(owner_fn).is_some_and(|(changed, owner)| {
        let after = |at: usize| at > probe.location.line && at <= owner.end_line + 1;
        !changed
            .added_lines
            .iter()
            .any(|line| after(line.new_side_line))
            && !changed
                .removed_lines
                .iter()
                .any(|line| after(line.new_side_line))
    });
    // #19562: the bare-call closed reader reads the whole old owner.
    context.owner_old_whole_body = changed_file
        .zip(owner_fn)
        .filter(|_| context.owner_sole_change.is_none())
        .and_then(|(changed, owner)| owner_old_whole_body(changed, owner));
    context.byte_peek_change = changes.and_then(|changed| {
        super::classify::byte_peek::byte_peek_change(
            &context,
            changed,
            candidate_index.module_declarations(),
            candidate_index.owner_pin_syntax(),
        )
    });
    context.owner_removes_unpaired = context.owner_sole_change.is_none()
        && changed_file.zip(owner_fn).is_some_and(|(changed, owner)| {
            changed
                .removed_lines
                .iter()
                .any(|removed| (owner.start_line..=owner.end_line).contains(&removed.new_side_line))
        });
    context.bare_name_tail_unpaired = bare_name_tail && context.owner_removes_unpaired;
    context.whole_body_tail_unpaired = !bare_name_tail
        && context.owner_removes_unpaired
        && changed_file.zip(owner_fn).is_some_and(|(changed, owner)| {
            super::classify::whole_body_tail_lost_its_old_return(probe, owner, changed)
        });
    let reveal_expression = parser_expression_for_probe(
        index,
        &probe.location.file,
        probe.location.line,
        &probe.family,
        &probe.expression,
    )
    .unwrap_or(&probe.expression);
    // #18602: a change confined to the payload line of a multi-line
    // `Err(\n    E::V(..),\n)` reveals against the whole construction, as
    // the one-line spelling does, so the RIPR-SPEC-0106 sibling-variant gate
    // binds the changed variant.
    let enclosing_err = if matches!(
        probe.family,
        ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
    ) && super::classify::changed_error_variant(reveal_expression).is_none()
    {
        owner_fn.and_then(|owner| {
            super::classify::enclosing_err_construction(
                &owner.body,
                owner.start_line,
                probe.location.line,
                &probe.expression,
            )
        })
    } else {
        None
    };
    // The construction spans lines (`Err(\n    E::V(8),\n)`); a test spells
    // it on one line (`Err(E::V(8))`), so reveal reads the one-line form.
    let enclosing_err = enclosing_err.map(|text| super::classify::one_line_call_text(&text));
    let reveal_expression = enclosing_err.as_deref().unwrap_or(reveal_expression);
    let mut evidence =
        ClassifiedProbeEvidence::gather(&context, reveal_expression, transitive_reach);
    #[cfg(feature = "lang-rust")]
    {
        context.tier_flow = changed_file
            .filter(|_| !context.namesake_delegation_only_reach)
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
                evidence.can_cite_row(&flow.test, &flow.file, flow.line, &flow.assertion)
            });
        context.arm_value_flow = changed_file
            .and_then(|changed| {
                let tests: Vec<&TestSummary> = context
                    .related_tests
                    .iter()
                    .map(|(test, _)| *test)
                    .collect();
                super::classify::evaluate_arm_value_flow(
                    probe,
                    owner_fn?,
                    changed,
                    &tests,
                    index,
                    candidate_index.owner_pin_syntax(),
                    workspace_complete,
                )
            })
            .filter(|flow| {
                evidence.related_tests.iter().any(|row| {
                    row.name == flow.test && row.file == flow.file && row.line == flow.line
                })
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
        .arm_value_flow
        .as_ref()
        .map_or(class, |flow| evidence.apply_arm_value_flow(flow));
    #[cfg(feature = "lang-rust")]
    let class = context
        .tier_flow
        .as_ref()
        .map_or(class, |flow| evidence.apply_tier_flow(flow));
    let class = context
        .display_text_flow
        .as_ref()
        .map_or(class, |flow| evidence.apply_display_text_flow(flow));
    let class = context
        .from_str_flow
        .as_ref()
        .map_or(class, |flow| evidence.apply_from_str_flow(flow));
    // #5334: every test a helper-reading probe relates here is related by the
    // helper value alone, so the change is at most weakly exposed.
    let class = if saw_helper_value && class == ExposureClass::Exposed {
        ExposureClass::WeaklyExposed
    } else {
        class
    };
    // #7532: `build_finding` rewrites a `no_static_path` finding's misses;
    // keep reveal's so a withheld finding can report them again.
    let reveal_misses: Vec<Option<RelatedTestMiss>> = evidence
        .related_tests
        .iter()
        .map(|test| test.miss)
        .collect();

    let complete_proximity_oracles_only = evidence.complete_proximity_oracles_only;
    let direct_rows = std::mem::take(&mut evidence.direct_rows);
    let owner_pin_credited = evidence.owner_pin_credited;
    let borrowed_credit = if class == ExposureClass::Exposed {
        borrowed_credit(&context)
    } else {
        BorrowedCredit::None
    };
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
        withhold_helper_uniqueness_as_unknown(&mut finding, chain, index, owner_fn, &reveal_misses);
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
    let relates_a_test = !context.related_tests.is_empty() || !finding.related_tests.is_empty();
    read_trace.finish();
    OwnerReading {
        finding,
        pre_cap_syntax_only,
        relates_a_test,
        owner_pin_credited,
        borrowed_credit,
    }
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
        superseded_alignment_reason: None,
        source_currentness: SourceCurrentness::UnresolvedSubject,
        base_line: None,
        base_file: None,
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

/// Lists `tests` before the other related tests, for `reason`.
fn put_first<'a>(
    related: &mut Vec<(&'a TestSummary, RelationReason)>,
    tests: Vec<&'a TestSummary>,
    reason: RelationReason,
) {
    related.retain(|(existing, _)| !tests.iter().any(|test| std::ptr::eq(*test, *existing)));
    related.splice(0..0, tests.into_iter().map(|test| (test, reason)));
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

/// A smoke test linked only by file or name cannot establish reach.
/// If the primary index shows no entry to the owner, missing files
/// leave the answer open in both directions. Reuse the same bounded
/// caller check as a complete run, before searching for witnesses.
pub(in crate::analysis) fn unrevealed_without_indexed_entry(
    finding: &Finding,
    index: &RustIndex,
    candidates: &RelatedTestCandidateIndex,
) -> bool {
    finding.class == ExposureClass::ReachableUnrevealed
        && finding.ripr.reach.state == StageState::Weak
        && finding.static_limit_kind.is_none()
        && finding.related_tests.iter().any(|test| {
            test.relation_reason.is_some_and(|reason| {
                reason != RelationReason::SeamCalleeCall
                    && !relation_establishes_reach(reason, true)
            })
        })
        && resolve_owner_function(&finding.probe, index).is_some_and(|owner| {
            !candidates
                .unseen_reach_names()
                .may_be_entered_unseen(owner, index)
        })
}

fn clear_unsearched_no_path(finding: &mut Finding, reach_summary: &str) {
    let unknown = |summary: &str| StageEvidence::new(StageState::Unknown, Confidence::Low, summary);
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
            .starts_with("No reachable tests were found")
        || finding
            .ripr
            .infect
            .summary
            .starts_with("No statically reachable test path was found")
    {
        stale.push(finding.ripr.infect.summary.clone());
        finding.ripr.infect =
            unknown("Not established: a test may exercise this change through an unindexed file");
    }
    let ruled_out = |stage: &StageEvidence| {
        stage.state == StageState::No
            && (stage
                .summary
                .starts_with("No test reaches the changed owner, so no test can ")
                || stage.summary.starts_with("reach no:")
                || stage.summary.contains("No static test path")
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
            &mut finding.ripr.reveal.observe,
            "An unindexed caller or test may observe this change",
        ),
        (
            &mut finding.ripr.reveal.discriminate,
            "A test may discriminate this change through an unindexed file",
        ),
    ] {
        if ruled_out(stage) {
            *stage = unknown(summary);
        }
    }
    finding
        .evidence
        .retain(|line| !stale.contains(line) && !line.contains("No static test path"));
    finding.ripr.reach = unknown(reach_summary);
    // Undo only the miss assigned by the no-path class. An assertion-free
    // proximity row has its own unestablished call (#18012), even when
    // another test may reach the owner through an omitted file.
    for test in &mut finding.related_tests {
        test.miss = test
            .miss
            .filter(|miss| *miss != RelatedTestMiss::NoCallPath);
    }
}

/// Withhold a conclusion in either direction. Weak proximity and the
/// original related-test rows stay visible when a caller may be missing.
pub(in crate::analysis) fn withhold_unsearched_reach(finding: &mut Finding, reach_summary: &str) {
    if finding.class == ExposureClass::NoStaticPath {
        clear_unsearched_no_path(finding, reach_summary);
    }
    finding.class = ExposureClass::StaticUnknown;
    finding
        .evidence
        .push(format!("partial_index_reach: {reach_summary}"));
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
            StopReason::StaticProbeUnknown | StopReason::MacroReachUnresolved
        )
    });
}

/// #5316, #21975: a test or a caller can be outside the index. Preserve
/// named transitive, macro and facade witnesses.
pub(in crate::analysis) fn withhold_unindexed_test_reach_as_unknown(
    finding: &mut Finding,
    scope_note: &str,
) {
    let unsupported = match finding.class {
        ExposureClass::NoStaticPath => finding.oracle_related_tests().next().is_none(),
        ExposureClass::ReachableUnrevealed => finding.ripr.reach.state == StageState::Weak,
        _ => false,
    };
    if !unsupported || finding.static_limit_kind.is_some() {
        return;
    }
    let reach_summary =
        format!("ripr could not rule out a path through unindexed files ({scope_note})");
    withhold_unsearched_reach(finding, &reach_summary);
    finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    if !finding
        .stop_reasons
        .contains(&StopReason::TransitiveReachUnresolved)
    {
        finding
            .stop_reasons
            .push(StopReason::TransitiveReachUnresolved);
    }
    finding.missing = vec![format!("partial index reach abstains: {scope_note}")];
    finding.activation.missing_discriminators.clear();
    finding.recommended_next_step = Some(format!(
        "Reach is not established. This run omitted files that may contain callers or tests ({scope_note}). Inspect omitted files or rerun with a broader mode and default test recall before treating this as a missing test."
    ));
    finding.evidence.extend([
        format!(
            "{LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX}changed owner in an indexed production file"
        ),
        format!("{LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX}callers or tests in unindexed files"),
        format!("{LIMITATION_ANALYZER_ROUTE_PREFIX}analysis/workspace/select"),
        format!(
            "{LIMITATION_NON_CLAIM_PREFIX}excluded files may connect a test to the changed owner"
        ),
    ]);
}

/// Most definition sites a clash message lists before summarising the rest.
const MAX_LISTED_DEFINITION_SITES: usize = 5;

/// ` (defined at a.rs:1, b.rs:2)` for the workspace functions named `name`,
/// so a clash names the definitions (#18829). Sites order by path then
/// numeric line, use forward slashes, and past
/// `MAX_LISTED_DEFINITION_SITES` end with `and N more`. Empty when none is
/// indexed.
fn definition_sites(index: &RustIndex, name: &str) -> String {
    let mut sites: Vec<(String, usize)> = index
        .functions()
        .iter()
        // A raw spelling (`r#weight`) declares the same name, so it is one of
        // the clashing definitions.
        .filter(|function| {
            crate::analysis::syntax::unraw_identifier(&function.name)
                == crate::analysis::syntax::unraw_identifier(name)
        })
        .map(|function| (super::normalize_path(&function.file), function.start_line))
        .collect();
    sites.sort_unstable();
    sites.dedup();
    if sites.is_empty() {
        return String::new();
    }
    let mut listed: Vec<String> = sites
        .iter()
        .take(MAX_LISTED_DEFINITION_SITES)
        .map(|(path, line)| format!("{path}:{line}"))
        .collect();
    if sites.len() > MAX_LISTED_DEFINITION_SITES {
        listed.push(format!(
            "and {} more",
            sites.len() - MAX_LISTED_DEFINITION_SITES
        ));
    }
    format!(" (defined at {})", listed.join(", "))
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
/// identity rather than a missing probe shape (#7272). When the stop is the
/// changed `owner`'s own name, a type-qualified call that cannot target the
/// owner (`ByteSize::kb(..)` for a free `fn kb`) is not an entry (#18921).
fn withhold_helper_uniqueness_as_unknown(
    finding: &mut Finding,
    chain: &HelperChain,
    index: &RustIndex,
    owner: Option<&crate::analysis::rust_index::FunctionSummary>,
    reveal_misses: &[Option<RelatedTestMiss>],
) {
    if finding.class != ExposureClass::NoStaticPath {
        return;
    }
    let Some(entry) = ambiguous_helper_entry_called_by_tests_of(chain, index, owner) else {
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
    let definitions = definition_sites(index, entry);
    finding.missing = vec![format!(
        "helper chain abstains: `{entry}` is not a unique function in the workspace{definitions}"
    )];
    finding.activation.missing_discriminators.clear();
    finding.recommended_next_step = Some(format!(
        "ripr cannot tell which `{entry}` a test calls because that name is not unique in the workspace{definitions}, so it does not claim that no test reaches this change. Call the changed function by its full path in a test, or give one of the same-named functions another name if the shared name is not intended."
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

/// #19067: what a moved comparison threshold's boundary is read from,
/// for a predicate and for a bare returned comparison alike. `old_line` is
/// [`owner_sole_change`] for the probe's line. The diff path and the review
/// path (#20561) both read the move here, so they name one value.
pub(in crate::analysis) fn moved_threshold_reading(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &crate::analysis::diff::ChangedFile,
    old_line: &str,
    tests: &[&TestSummary],
) -> Option<super::classify::MovedThreshold> {
    let new_line = changed
        .added_lines
        .iter()
        .find(|added| added.new_side_line == probe.location.line)?;
    // #19799: a bare returned comparison is its predicate (#16114), so its
    // moved threshold reads the same stand-in, kept in the `return_value`
    // family.
    let returned = super::classify::returned_comparison_view(probe).map(|mut view| {
        view.family = ProbeFamily::Predicate;
        view
    });
    let mut reading = super::classify::moved_threshold_boundary_probe(
        returned.as_ref().unwrap_or(probe),
        owner,
        tests,
        old_line,
        &new_line.text,
    )?;
    if let super::classify::MovedThreshold::ReadAt(stand_in) = &mut reading {
        stand_in.family = probe.family.clone();
    }
    Some(reading)
}

/// #14387: the old text of `line` when it is the one line of `owner` the diff
/// replaces: exactly one added line inside the owner, at `line`, paired with
/// exactly one removed line inside it.
pub(in crate::analysis) fn owner_sole_change(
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

/// #19190: `owner`'s text before the diff, as far as the closed field reader
/// reads it: the owner's lines up to and including `line` (the changed field
/// line), which hold the signature and the earlier `let`s. Every added line in
/// that prefix must replace one removed line (the diff's positional pairing),
/// and every removed line placed in it must be one an added line of the owner
/// replaces; each such added line is put back to its removed text. Lines after
/// `line` keep their new text: the reader never looks past the field line, so a
/// change there neither shifts the prefix nor makes the old owner unknown.
/// `None` when a prefix line was only added or only removed, since the old
/// owner then has a different shape than the new.
///
/// A restored signature line carries its whole removed text (`pub fn ..`),
/// which can put text before the `fn` token on the body's first line; the
/// reader finds the item by `fn {name}`, so that prefix is harmless.
fn owner_old_body(
    changed: &crate::analysis::diff::ChangedFile,
    owner: &crate::analysis::rust_index::FunctionSummary,
    line: usize,
) -> Option<String> {
    let inside = |at: usize| (owner.start_line..=owner.end_line).contains(&at);
    let in_prefix = |at: usize| (owner.start_line..=line).contains(&at);
    if !inside(line) {
        return None;
    }
    // One pass over the file builds every positional pairing.
    let counterparts = changed.replacement_counterparts();
    // #19190 review: a block whose first added line is the field line and
    // that removes one line (`minor: k + 1,` -> `minor: k,` + `// note`)
    // pairs nothing positionally, yet its one removed line is the field's
    // old line and its other added lines come after the field line, which
    // the reader never reads. Any other uneven block in the prefix stays
    // unknown.
    let field_block_old =
        changed
            .uneven_replacement_blocks()
            .into_iter()
            .find_map(|(added, removed)| match removed.as_slice() {
                [old] if added.first() == Some(&line) => Some(*old),
                _ => None,
            });
    let mut lines: Vec<String> = owner.body.lines().map(str::to_string).collect();
    let mut paired: std::collections::BTreeSet<*const crate::analysis::diff::ChangedLine> =
        std::collections::BTreeSet::new();
    for added in changed
        .added_lines
        .iter()
        .filter(|added| inside(added.new_side_line))
    {
        let positional = counterparts.get(&added.new_side_line).copied();
        let Some(old) =
            positional.or_else(|| field_block_old.filter(|_| added.new_side_line == line))
        else {
            // An added line after the field line may be an insertion; one in
            // the prefix leaves the old owner unknown.
            if in_prefix(added.new_side_line) {
                return None;
            }
            continue;
        };
        // The paired old line must itself sit in the owner's span, and no
        // other added line may claim it.
        if old.text.contains('\n')
            || !inside(old.new_side_line)
            || !paired.insert(std::ptr::from_ref(old))
        {
            return None;
        }
        if in_prefix(added.new_side_line) {
            *lines.get_mut(added.new_side_line.checked_sub(owner.start_line)?)? = old.text.clone();
        }
    }
    // Every removed line placed in the prefix was paired with an added line.
    // A removed line the diff places at the owner's first line and nothing
    // pairs was deleted above that line (a comment over an unchanged
    // signature), so it was never part of the owner and is not counted.
    if !changed
        .removed_lines
        .iter()
        .filter(|removed| in_prefix(removed.new_side_line))
        .all(|removed| {
            paired.contains(&std::ptr::from_ref(removed))
                || removed.new_side_line == owner.start_line
        })
    {
        return None;
    }
    Some(lines.join("\n"))
}

/// #19562: `owner`'s whole text before the diff, when the diff shows all of it:
/// every added line inside the owner replaces one removed line (the diff's
/// positional pairing) and no removed line inside it replaces nothing. Each
/// added line is put back to its removed text; other lines are kept. `None`
/// when a line was only added or only removed, since the old owner then has a
/// different shape than the new.
fn owner_old_whole_body(
    changed: &crate::analysis::diff::ChangedFile,
    owner: &crate::analysis::rust_index::FunctionSummary,
) -> Option<String> {
    let inside = |at: usize| (owner.start_line..=owner.end_line).contains(&at);
    let added = changed
        .added_lines
        .iter()
        .filter(|added| inside(added.new_side_line))
        .count();
    let removed = changed
        .removed_lines
        .iter()
        .filter(|removed| inside(removed.new_side_line))
        .count();
    // An unpaired removed line at the owner's first line (below) can make
    // the removed count larger; fewer removed than added never pairs.
    if added > removed {
        return None;
    }
    // One map for the whole owner: a lookup per added line would rebuild the
    // file's pairing each time.
    let counterparts = changed.replacement_counterparts();
    let mut lines: Vec<String> = owner.body.lines().map(str::to_string).collect();
    let mut paired: Vec<&crate::analysis::diff::ChangedLine> = Vec::new();
    for added in changed
        .added_lines
        .iter()
        .filter(|added| inside(added.new_side_line))
    {
        let old = counterparts.get(&added.new_side_line).copied()?;
        // The paired old line must itself sit in the owner's span, and no
        // other added line may claim it.
        if old.text.contains('\n')
            || !inside(old.new_side_line)
            || paired.iter().any(|seen| std::ptr::eq(*seen, old))
        {
            return None;
        }
        paired.push(old);
        *lines.get_mut(added.new_side_line.checked_sub(owner.start_line)?)? = old.text.clone();
    }
    // Exactly the removed lines attributed to the owner were paired. A
    // removed line the diff places at the owner's first line and nothing
    // pairs was deleted above that line (a doc comment over an unchanged
    // signature), so it was never part of the owner and is not counted.
    if !changed
        .removed_lines
        .iter()
        .filter(|removed| inside(removed.new_side_line))
        .all(|removed| {
            paired.iter().any(|seen| std::ptr::eq(*seen, removed))
                || removed.new_side_line == owner.start_line
        })
    {
        return None;
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
pub(super) mod tests;
