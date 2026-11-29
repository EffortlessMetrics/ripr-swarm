//! Activation evidence: what input values the related tests feed the owner.
//!
//! Builds the infection-side value facts for a probe, namely the parameter
//! values each test passes ([`TestValueFacts`]) and the discriminator values
//! it observes, and pairs them with boundary input through
//! [`activation_and_boundary_input`]. Output feeds the infect stage; it never
//! claims a runtime outcome.

use super::super::rust_index::{FunctionSummary, OracleFact, TestSummary};
use super::arm_selection::{may_declare_items_in_owner_scope, may_name_constant};
use super::text::{
    delimited_contents_at, enum_variant_values, exact_error_variant, path_value_is_constant,
};
use crate::analysis::sync_memo::SyncMemo;
use crate::domain::*;
use crate::value_origins::{
    LocatedActivationEvidence as ActivationEvidence, LocatedValueFact as ValueFact,
};

#[cfg(test)]
pub(in crate::analysis) fn activation_evidence(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> ActivationEvidence {
    activation_evidence_with_value_facts(
        probe,
        owner_fn,
        related_tests,
        flow_sinks,
        helper_chain,
        index,
        workspace_complete,
        None,
    )
}

/// `activation_evidence`, reading each related test's owner-independent
/// value facts through `value_facts` when the classifier supplies its
/// run-scoped memo.
#[cfg(test)]
#[allow(
    clippy::too_many_arguments,
    reason = "activation_evidence's inputs plus the optional run-scoped memo"
)]
pub(in crate::analysis) fn activation_evidence_with_value_facts(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
    value_facts: Option<&TestValueFacts>,
) -> ActivationEvidence {
    activation_and_boundary_input(
        probe,
        owner_fn,
        related_tests,
        flow_sinks,
        helper_chain,
        index,
        workspace_complete,
        value_facts,
    )
    .activation
}

/// Activation evidence plus, for a changed boundary whose inputs ripr
/// cannot read, why (#6674, #6693, #6672). The infection stage reads the
/// reason to stay unknown instead of reporting a missing boundary input.
pub(in crate::analysis) struct ActivationWithBoundaryInput {
    pub(in crate::analysis) activation: ActivationEvidence,
    pub(in crate::analysis) unresolved_boundary: Option<String>,
    pub(in crate::analysis) literal_length_boundary:
        Option<super::literal_length_boundary::LiteralLengthBoundary>,
    pub(in crate::analysis) slice_counter_boundary:
        Option<super::slice_counter_boundary::SliceCounterBoundary>,
}

/// `activation_evidence_with_value_facts` that also returns the
/// unresolved-boundary reason computed on the same pass.
#[allow(
    clippy::too_many_arguments,
    reason = "activation_evidence's inputs plus the optional run-scoped memo"
)]
pub(in crate::analysis) fn activation_and_boundary_input(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
    value_facts: Option<&TestValueFacts>,
) -> ActivationWithBoundaryInput {
    let mut observed_values = related_tests
        .iter()
        .flat_map(|test| match value_facts {
            Some(memo) => memo.facts_for(index, test, owner_fn),
            None => value_facts_for_test(
                test,
                owner_fn,
                super::argument_fold::FoldScope::of_test(test, index),
                Some(index),
            ),
        })
        .collect::<Vec<_>>();
    observed_values.extend(observed_discriminator_values(
        probe,
        owner_fn,
        related_tests,
        helper_chain,
        index,
        workspace_complete,
    ));
    sort_value_facts(&mut observed_values);

    let mut unresolved_boundary = None;
    let mut missing_discriminators = missing_discriminator_facts(
        probe,
        owner_fn,
        related_tests,
        flow_sinks,
        &observed_values,
        helper_chain,
        index,
        workspace_complete,
        &mut unresolved_boundary,
    );
    missing_discriminators.sort_by(|left, right| {
        left.value
            .cmp(&right.value)
            .then(left.reason.cmp(&right.reason))
            .then(
                left.flow_sink
                    .as_ref()
                    .map(|sink| sink.kind.as_str())
                    .cmp(&right.flow_sink.as_ref().map(|sink| sink.kind.as_str())),
            )
    });
    missing_discriminators
        .dedup_by(|left, right| left.value == right.value && left.reason == right.reason);

    ActivationWithBoundaryInput {
        activation: ActivationEvidence {
            observed_values,
            missing_discriminators,
        },
        unresolved_boundary,
        literal_length_boundary: None,
        slice_counter_boundary: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParameterValue {
    parameter: String,
    value: String,
    line: usize,
    text: String,
    /// The test file whose call produced the row, so a fact built from it
    /// can be matched back to that test alone.
    file: Option<std::path::PathBuf>,
}

/// `value_facts_for_test` per (related test, owner), computed at most once
/// for as long as the memo lives.
///
/// The facts depend only on the test and the owner, never on the probe, and
/// every probe in an owner relates to largely the same tests, so a
/// classification run shares one memo across its probes (it rides the
/// run-scoped `RelatedTestCandidateIndex`). Entries are keyed by the test's
/// and owner's slots in the index the memo was first queried with; a test
/// or owner that is not an element of that index, or a query against
/// another index, is computed fresh and never cached, so a key can only
/// ever name the same fact values.
/// A related test's slot in `RustIndex::tests` and its owner's slot in
/// `RustIndex::functions` (`None` for an ownerless probe).
type TestOwnerSlot = (usize, Option<usize>);

#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct TestValueFacts {
    index_identity: SyncMemo<Option<(usize, usize, u64)>>,
    by_slot: SyncMemo<std::collections::BTreeMap<TestOwnerSlot, Vec<ValueFact>>>,
}

impl TestValueFacts {
    /// `value_facts_for_test(test, owner_fn)`.
    pub(in crate::analysis) fn facts_for(
        &self,
        index: &crate::analysis::rust_index::RustIndex,
        test: &TestSummary,
        owner_fn: Option<&FunctionSummary>,
    ) -> Vec<ValueFact> {
        let scope = super::argument_fold::FoldScope::of_test(test, index);
        let Some(key) = self.slot_key(index, test, owner_fn) else {
            return value_facts_for_test(test, owner_fn, scope, Some(index));
        };
        if let Some(facts) = self.by_slot.borrow().get(&key) {
            return facts.clone();
        }
        let facts = value_facts_for_test(test, owner_fn, scope, Some(index));
        self.by_slot.borrow_mut().insert(key, facts.clone());
        facts
    }

    fn slot_key(
        &self,
        index: &crate::analysis::rust_index::RustIndex,
        test: &TestSummary,
        owner_fn: Option<&FunctionSummary>,
    ) -> Option<TestOwnerSlot> {
        let identity = index.storage_identity();
        {
            let mut bound = self.index_identity.borrow_mut();
            match *bound {
                None => *bound = Some(identity),
                Some(bound) if bound != identity => return None,
                Some(_) => {}
            }
        }
        let test_slot = index.test_slot(test)?;
        let owner_slot = match owner_fn {
            Some(owner) => Some(index.function_slot(owner)?),
            None => None,
        };
        Some((test_slot, owner_slot))
    }
}

fn is_free(function: &FunctionSummary) -> bool {
    function.impl_context == crate::analysis::facts::FunctionImplContext::Free
}

/// The part of a captured call line that is a call of the owner: the whole
/// line, or for a module-level `fn` the suffix from its own bare or
/// module-qualified call, never a same-line `Type::name(..)` (#6713).
fn owner_name_call_text<'text>(
    text: &'text str,
    owner_name: &str,
    free_owner: bool,
) -> Option<&'text str> {
    if free_owner && !owner_name.is_empty() {
        super::related_tests::free_function_call_text(text, owner_name)
    } else {
        Some(text)
    }
}

/// Read each direct free-owner occurrence in a captured line (#13373).
/// Facts intentionally share the full line. Mask before locating occurrences
/// so quoted or commented calls cannot contribute arguments; retain raw bytes
/// for the existing argument reader. Nested calls are separate rows, not an
/// evaluation of the outer argument. Identity remains the caller's authority.
/// Associated owners keep their existing single-site reading: a repeated name
/// alone does not establish that two receivers have the same type.
fn owner_call_argument_rows(text: &str, name: &str, free_owner: bool) -> Vec<Vec<String>> {
    if !free_owner {
        return call_arguments(text, name).into_iter().collect();
    }
    if name.is_empty() {
        return Vec::new();
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    masked
        .match_indices(name)
        .filter(|(at, _)| super::related_tests::is_free_function_call_at(&masked, *at, name))
        .filter_map(|(at, _)| {
            // Whitespace or a comment may separate the name from `(`; the
            // mask turns a comment into blanks, so the paren is the first
            // non-blank byte after the name. Rebuild an adjacent spelling
            // for the argument reader.
            let after = at + name.len();
            let open = after + (masked[after..].len() - masked[after..].trim_start().len());
            if !masked[open..].starts_with('(') {
                return None;
            }
            call_arguments(&format!("{name}{}", &text[open..]), name)
        })
        .collect()
}

/// The value context of a qualified path token found in a test (#5357):
/// `Constant` when the path's spelling establishes a constant, otherwise the
/// historical `EnumVariant`.
fn path_value_context(path: &str) -> ValueContext {
    if path_value_is_constant(path) {
        ValueContext::Constant
    } else {
        ValueContext::EnumVariant
    }
}

fn value_facts_for_test(
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    scope: super::argument_fold::FoldScope<'_>,
    index: Option<&crate::analysis::rust_index::RustIndex>,
) -> Vec<ValueFact> {
    let owner_name = owner_fn.map(|owner| owner.name.as_str()).unwrap_or("");
    let parameters = owner_fn.map(function_parameters).unwrap_or_default();
    let mut facts = Vec::new();

    let free_owner = owner_fn.is_some_and(is_free);
    for call in test.body_calls() {
        if !owner_name.is_empty() && call.name != owner_name {
            continue;
        }
        let argument_rows = owner_call_argument_rows(&call.text, &call.name, free_owner);
        // The expansion must not newly label a rival or shadowed call's
        // arguments as owner inputs. Preserve the existing whole-line refusal.
        if argument_rows.len() > 1
            && let (Some(index), Some(owner)) = (index, owner_fn)
            && !super::call_identity::qualified_owner_calls_resolve(
                index, owner, test, &call.text, call.line,
            )
        {
            continue;
        }
        for arguments in argument_rows {
            for (idx, argument) in arguments.iter().enumerate() {
                for value in owner_row_argument_values(test, argument, false, scope) {
                    let value = parameters
                        .get(idx)
                        .map(|parameter| format!("{parameter} = {value}"))
                        .unwrap_or(value);
                    facts.push(ValueFact {
                        file: None,
                        line: call.line,
                        text: call.text.to_string(),
                        value,
                        context: ValueContext::FunctionArgument,
                    });
                }
                for value in enum_variant_values(argument) {
                    facts.push(ValueFact {
                        file: None,
                        line: call.line,
                        text: call.text.to_string(),
                        context: path_value_context(&value),
                        value,
                    });
                }
            }
        }
    }

    for assertion in &test.assertions {
        let assertion_arguments = macro_arguments(&assertion.text).unwrap_or_default();
        for argument in assertion_arguments {
            if argument.contains(owner_name) && !owner_name.is_empty() {
                continue;
            }
            for value in scalar_values(&argument) {
                facts.push(ValueFact {
                    file: None,
                    line: assertion.line,
                    text: assertion.text.clone(),
                    value,
                    context: ValueContext::AssertionArgument,
                });
            }
        }
        for value in enum_variant_values(&assertion.text) {
            facts.push(ValueFact {
                file: None,
                line: assertion.line,
                text: assertion.text.clone(),
                context: path_value_context(&value),
                value,
            });
        }
    }

    for (offset, line) in test.body.lines().enumerate() {
        let line_number = test.start_line + offset;
        let trimmed = line.trim();
        if looks_like_table_row(trimmed) {
            for value in spelled_scalar_values(trimmed) {
                facts.push(ValueFact {
                    file: None,
                    line: line_number,
                    text: trimmed.to_string(),
                    value,
                    context: ValueContext::TableRow,
                });
            }
        }
        if looks_like_builder_method(trimmed) {
            for value in spelled_scalar_values(trimmed) {
                facts.push(ValueFact {
                    file: None,
                    line: line_number,
                    text: trimmed.to_string(),
                    value,
                    context: ValueContext::BuilderMethod,
                });
            }
        }
    }

    // #8389: the run-wide value list merges facts from every related test, so
    // each fact records its own test file; a bare line number is ambiguous.
    for fact in &mut facts {
        fact.file = Some(test.file.clone());
    }
    sort_value_facts(&mut facts);
    facts
}

fn observed_discriminator_values(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Vec<ValueFact> {
    let Some(owner) = owner_fn else {
        return Vec::new();
    };
    // #13037: a guarded comparison's boundary rows are the ones that hold
    // its guards. A guarded shape this reading declines gets no boundary
    // row at all: the compound reading below (#9637) would read the
    // comparison without its guards and credit rows that miss them.
    if let Some(guarded) = guarded_comparison(probe, owner) {
        return match guarded.reading(probe, owner, related_tests, helper_chain, index) {
            GuardedReading::Reached(facts) => facts,
            GuardedReading::Unreached(_) | GuardedReading::Unread => Vec::new(),
        };
    }
    let parameters = function_parameters(owner);
    let owner_source = index
        .files()
        .get(&owner.file)
        .map(|facts| &*facts.data().source);
    let Some((left, right)) = oriented_comparison_operands(
        owner,
        owner_source,
        &parameters,
        &probe.expression,
        probe.before.as_deref(),
        probe.location.line,
        index,
    ) else {
        return Vec::new();
    };
    if let Some(view) = adaptor_element_view(
        probe,
        owner,
        &left,
        &right,
        related_tests,
        helper_chain,
        index,
    ) {
        return element_boundary_observations(owner, &view, index);
    }
    let text_cells = emptiness_guard_operand(probe, &left, &right).is_some();
    let call_values = call_values_for_owner(
        owner,
        &parameters,
        related_tests,
        helper_chain,
        index,
        text_cells,
    );
    let closed_form = admits_closed_form(
        owner,
        probe,
        &left,
        &right,
        related_tests,
        &call_values,
        index,
    );
    let left_parameter =
        boundary_operand_parameter(owner, owner_source, &parameters, &left, probe.location.line);
    let right_parameter = boundary_operand_parameter(
        owner,
        owner_source,
        &parameters,
        &right,
        probe.location.line,
    );
    let left_credit = credited_parameter(
        owner,
        &parameters,
        &left,
        &left_parameter,
        probe.location.line,
    );
    let right_credit = credited_parameter(
        owner,
        &parameters,
        &right,
        &right_parameter,
        probe.location.line,
    );
    // #3295: the operands resolve once per probe (initializer or
    // parameter); only the input row changes per call.
    let left_resolved = credited_resolution(
        owner,
        &parameters,
        &left,
        resolve_boundary_operand(
            owner,
            (&left, &right),
            probe.location.line,
            &parameters,
            index,
            workspace_complete,
            closed_form,
        ),
        probe.location.line,
    );
    let right_resolved = credited_resolution(
        owner,
        &parameters,
        &right,
        resolve_boundary_operand(
            owner,
            (&right, &left),
            probe.location.line,
            &parameters,
            index,
            workspace_complete,
            closed_form,
        ),
        probe.location.line,
    );
    let right_constant = (right_resolved.is_none() && right_parameter.is_none())
        .then(|| boundary_constant(owner, &right, index))
        .flatten();
    let left_constant = (left_resolved.is_none() && left_parameter.is_none())
        .then(|| boundary_constant(owner, &left, index))
        .flatten();
    let mut facts = Vec::new();
    let replaced = replaced_equality_constant(probe, owner, owner_source);

    for row in call_values {
        let inputs: super::value_transfer::ExactInputs = row
            .iter()
            .map(|cell| (cell.parameter.clone(), cell.value.clone()))
            .collect();
        let left_exact = left_resolved.as_ref().and_then(|resolved| {
            exact_operand_for_row(resolved, &row, &inputs, index, workspace_complete)
        });
        let right_exact = right_resolved
            .as_ref()
            .and_then(|resolved| {
                exact_operand_for_row(resolved, &row, &inputs, index, workspace_complete)
            })
            .or_else(|| visible_operand(&right, right_constant.as_ref()))
            .or_else(|| scanner_state_path_operand(&right, left_exact.as_slice()));
        if let (Some(left_value), Some(right_value)) = (&left_exact, &right_exact)
            && exact_values_equal(&left_value.value, &right_value.value)
        {
            let (value, _) = equality_value(
                &EqualitySide::new(
                    &left,
                    &left_value.value,
                    left_parameter.as_deref(),
                    left_resolved.as_ref(),
                ),
                &EqualitySide::new(
                    &right,
                    &right_value.value,
                    right_parameter.as_deref(),
                    right_resolved.as_ref(),
                ),
            );
            facts.push(ValueFact {
                // Every equality fact carries its test file: human evidence
                // names it, and same-test pairing matches a fact by line and
                // call text, so a second file's call on the same line must not
                // satisfy it.
                file: row.first().and_then(|cell| cell.file.clone()),
                line: row.first().map(|cell| cell.line).unwrap_or_default(),
                text: format!(
                    "{} | {}; {}",
                    row.first()
                        .map(|cell| cell.text.clone())
                        .unwrap_or_default(),
                    left_value.provenance,
                    right_value.provenance,
                ),
                value,
                context: ValueContext::FunctionArgument,
            });
            continue;
        }
        if let (Some(left_value), Some(old)) = (&left_exact, &replaced)
            && exact_values_equal(&old.value, &left_value.value)
        {
            facts.push(ValueFact {
                file: row.first().and_then(|cell| cell.file.clone()),
                line: row.first().map(|cell| cell.line).unwrap_or_default(),
                text: format!(
                    "{} | {}; replaced constant {}",
                    row.first()
                        .map(|cell| cell.text.clone())
                        .unwrap_or_default(),
                    left_value.provenance,
                    old.text,
                ),
                value: format!("{left} == {}", old.text),
                context: ValueContext::FunctionArgument,
            });
            continue;
        }
        let Some(left_credit) = left_credit.as_deref() else {
            continue;
        };
        let Some(left_value) = parameter_value(&row, left_credit) else {
            continue;
        };
        let right_value = right_credit
            .as_deref()
            .and_then(|parameter| parameter_value(&row, parameter))
            .map(|value| value.value)
            .or_else(|| {
                visible_operand(&right, right_constant.as_ref()).map(|operand| operand.value)
            });
        if right_value.as_deref().is_some_and(|value| {
            boundary_side_values_equal(&left_value.value, value, right_constant.as_ref())
        }) {
            facts.push(ValueFact {
                file: left_value.file.clone(),
                line: left_value.line,
                text: left_value.text.clone(),
                value: format!("{left} == {right}"),
                context: ValueContext::FunctionArgument,
            });
        } else if let Some(old) = &replaced
            && same_literal_value(&old.value, &left_value.value)
        {
            // The row sits on the constant the edit replaced; it flips the
            // same way a row on the new constant does (#10680).
            facts.push(ValueFact {
                file: left_value.file.clone(),
                line: left_value.line,
                text: format!("{} | replaced constant {}", left_value.text, old.text),
                value: format!("{left} == {}", old.text),
                context: ValueContext::FunctionArgument,
            });
        }
    }
    if let Some(constant) = &right_constant
        && constant.lookup.is_declared_once()
        && boundary_parameter_field_projection(&parameters, &left).is_some()
        && let Some(boundary_value) =
            visible_operand(&right, Some(constant)).map(|operand| operand.value)
    {
        collect_boundary_field_values_at_owner_calls(
            owner,
            &parameters,
            &left,
            probe.location.line,
            related_tests,
            index,
            Some(constant),
            |test, call_line, _call_text, value, identity_permitted| {
                if !field_boundary_values_equal(
                    value,
                    &boundary_value,
                    constant,
                    identity_permitted,
                ) {
                    return;
                }
                facts.push(ValueFact {
                    file: Some(test.file.clone()),
                    line: call_line,
                    text: String::new(),
                    value: format!("{left} == {right}"),
                    context: ValueContext::FunctionArgument,
                });
            },
        );
    }
    if let Some(constant) = &left_constant
        && constant.lookup.is_declared_once()
        && boundary_parameter_field_projection(&parameters, &right).is_some()
        && let Some(boundary_value) =
            visible_operand(&left, Some(constant)).map(|operand| operand.value)
    {
        collect_boundary_field_values_at_owner_calls(
            owner,
            &parameters,
            &right,
            probe.location.line,
            related_tests,
            index,
            Some(constant),
            |test, call_line, _call_text, value, identity_permitted| {
                if !field_boundary_values_equal(
                    value,
                    &boundary_value,
                    constant,
                    identity_permitted,
                ) {
                    return;
                }
                facts.push(ValueFact {
                    file: Some(test.file.clone()),
                    line: call_line,
                    text: String::new(),
                    value: format!("{left} == {right}"),
                    context: ValueContext::FunctionArgument,
                });
            },
        );
    }
    if let (Some(constant), Some(left_credit)) = (&right_constant, left_credit.as_deref()) {
        for (file, line, text) in owner_calls_passing_constant(
            related_tests,
            owner,
            &parameters,
            left_credit,
            constant,
            index,
        ) {
            facts.push(ValueFact {
                file: Some(file),
                line,
                text: format!("{text} | argument names constant {right}"),
                value: format!("{left} == {right}"),
                context: ValueContext::FunctionArgument,
            });
        }
    }

    // #10856: a row that an earlier branch or early return handles never
    // reaches the changed equality, so rows on its constants prove nothing.
    if equality_line_may_be_diverted(probe, owner, owner_source) {
        facts.retain(|fact| !fact.value.contains(" == "));
    }
    facts
}

/// The `left == right` text of an equality fact. A parameter compared with a
/// local that the row's inputs evaluated (`bytes == unit`, `unit` being
/// `if si { KIB } else { KB }`, on either side of the comparison) names the
/// local's value instead of the local, so the fact reads like the literal
/// comparison it is: same-test pairing matches `parameter == literal` terms
/// against the literals the call feeds, and a local's name carries nothing to
/// match.
fn equality_value(left: &EqualitySide<'_>, right: &EqualitySide<'_>) -> (String, bool) {
    match (left.kind, right.kind) {
        (SideKind::Parameter, SideKind::Local) => {
            (format!("{} == {}", left.text, right.value), true)
        }
        (SideKind::Local, SideKind::Parameter) => {
            (format!("{} == {}", right.text, left.value), true)
        }
        _ => (format!("{} == {}", left.text, right.text), false),
    }
}

fn is_plain_integer(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
}

/// One operand of an equality fact: its source text, its exact value in the
/// row, and whether it is a plain owner parameter or a resolved local.
struct EqualitySide<'a> {
    text: &'a str,
    value: &'a str,
    kind: SideKind,
}

#[derive(Clone, Copy)]
enum SideKind {
    Parameter,
    Local,
    Other,
}

impl<'a> EqualitySide<'a> {
    fn new(
        text: &'a str,
        value: &'a str,
        parameter: Option<&str>,
        resolved: Option<&ResolvedOperand>,
    ) -> Self {
        let kind = match resolved {
            // Only an integer, the boundary a literal comparison would name;
            // a boolean or text local keeps its own name.
            Some(ResolvedOperand::Local(..)) if is_plain_integer(value) => SideKind::Local,
            _ if parameter == Some(text.trim()) => SideKind::Parameter,
            _ => SideKind::Other,
        };
        EqualitySide { text, value, kind }
    }
}

/// The exact value of one comparison operand under one related-test
/// call row (#3295). A parameter resolves to the row's literal; a
/// local binding resolves through the #3294 binding relation (the
/// predicate must be a direct use in the binding's live span) and the
/// bounded value-transfer evaluator. `None` keeps the operand unknown.
/// One comparison operand resolved once per probe (#3295 review): a
/// shadowing local's initializer (evaluated per row) or the raw
/// parameter.
pub(crate) enum ResolvedOperand {
    Parameter(String),
    /// A local binding's initializer plus the same-file constants it names
    /// (`let unit = if si { KIB } else { KB };`), each declared once with
    /// a plain decimal value. They join the row's exact inputs so the
    /// bounded evaluator reads them like any other named value. The final
    /// field retains declared types of referenced owner parameters and a
    /// directly compared parameter that can constrain the result, so
    /// integer operations cannot inherit the host index width by accident.
    Local(String, String, Vec<(String, String)>, Vec<Option<String>>),
    /// A direct call to a unique helper (`is_word_start(input, 0)`)
    /// whose return value is evaluated over the row's bound inputs
    /// (#3296 boolean-predicate helper family).
    Call {
        callee: Box<crate::analysis::facts::FunctionSummary>,
        arguments: Vec<String>,
    },
    /// A closed-form operand written in the predicate itself (`s.len()`,
    /// `data.len() % 2`, `2 + 2`) whose every identifier is an owner
    /// parameter or a same-file constant, so each related-test row either
    /// evaluates it exactly or leaves it unknown (#9637).
    Expression(String, Vec<(String, String)>),
}

/// Integer scalar type names an expression operand may read.
const WIDE_INTEGER_TYPES: [&str; 8] =
    ["u32", "u64", "u128", "usize", "i32", "i64", "i128", "isize"];

/// The declared type is retained before row literals erase integer width.
/// Parse all plain parameter bindings together; this is syntax evidence,
/// not inference from a decimal argument.
fn plain_parameter_types(
    owner: &FunctionSummary,
) -> Option<std::collections::BTreeMap<String, String>> {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasGenericParams, HasName},
    };
    let parse = crate::analysis::syntax::parse_clean_source_file(&owner.body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.generic_param_list().is_some()
        || function.async_token().is_some()
        || function
            .param_list()
            .is_none_or(|params| params.self_param().is_some())
    {
        return None;
    }
    let params = function.param_list()?;
    Some(
        params
            .params()
            .filter_map(|param| {
                let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                    return None;
                };
                if pattern.mut_token().is_some()
                    || pattern.ref_token().is_some()
                    || pattern.at_token().is_some()
                {
                    return None;
                }
                let ty = param.ty()?;
                let text: String = ty
                    .syntax()
                    .text()
                    .to_string()
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect();
                Some((pattern.name()?.text().to_string(), text))
            })
            .collect(),
    )
}

/// Resolve intrinsic identity before applying an operation family's type
/// limits. Direct expressions and local initializers must use the same
/// evidence: a primitive-looking alias is not an integer-width guarantee.
fn intrinsic_parameter_types(
    owner: &FunctionSummary,
    names: &[&String],
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<Option<String>> {
    // Literal-only initializers need no signature or file/index binding scan.
    if names.is_empty() {
        return Vec::new();
    }
    let Some(types) = plain_parameter_types(owner) else {
        return vec![None; names.len()];
    };
    let standard_root_alias = ["std", "core", "alloc"].iter().any(|root| {
        super::owner_pin::targeted_name_is_alias(index, root)
            || super::owner_pin::targeted_name_is_alias(index, &format!("r#{root}"))
    });
    if standard_root_alias {
        return vec![None; names.len()];
    }
    let source_facts = index.files().get(&owner.file);
    let (source, start_line) = source_facts
        .as_ref()
        .map_or((owner.body.as_str(), 1), |facts| {
            (facts.source.as_ref(), owner.start_line)
        });
    let bindings = crate::analysis::syntax::fn_signature::TypeNameBindings::for_owner(
        source,
        &owner.name,
        start_line,
    );
    names
        .iter()
        .map(|name| {
            types
                .get(name.as_str())
                .filter(|ty| !bindings.shadows(ty.trim_start_matches('&')))
                .cloned()
        })
        .collect()
}

/// Bounded arithmetic fits every admitted wide integer, but checked methods
/// use `usize` overflow/underflow semantics and cannot stand in for another
/// integer type. Text/char methods produce intrinsic indices; boolean flags
/// select an arm without supplying an integer receiver. Unknown types refuse
/// only an evaluated integer operation, preserving the other transfer families.
fn local_integer_operations_supported(
    parameter_types: &[Option<String>],
    provenance: &[super::value_transfer::EvalStep],
) -> bool {
    let checked = provenance
        .iter()
        .any(|step| matches!(step.operation.as_str(), "checked_add" | "checked_sub"));
    let arithmetic = provenance.iter().any(|step| step.operation == "arith");
    if !checked && !arithmetic {
        return true;
    }
    parameter_types
        .iter()
        .all(|ty| integer_operation_type_supported(ty.as_deref(), checked))
}

fn integer_operation_type_supported(ty: Option<&str>, checked: bool) -> bool {
    ty.is_some_and(|ty| {
        matches!(
            ty,
            "usize" | "&str" | "String" | "&String" | "char" | "bool"
        ) || (!checked && WIDE_INTEGER_TYPES.contains(&ty))
    })
}

/// Carry constraints from an existing live local or the directly compared
/// expression. This collects declared parameter inputs and explicit numeric
/// suffixes; it does not
/// infer a local result type. Unsupported local declarations and rebound
/// inputs cannot borrow a former parameter's wide declaration.
struct IntegerComparisonInputs<'a> {
    parameters: Vec<&'a String>,
    literal_types: Vec<&'static str>,
}

fn comparison_integer_inputs<'a>(
    owner: &FunctionSummary,
    counterpart: &str,
    predicate_line: usize,
    parameters: &'a [String],
) -> Option<IntegerComparisonInputs<'a>> {
    // These existing binding/liveness helpers certify plain identifiers.
    // A raw/Unicode value name must not disappear during token collection,
    // nor may an alternate raw spelling hide a later narrow declaration.
    if counterpart.contains("r#") || !counterpart.is_ascii() {
        return None;
    }
    let initializer = live_local_initializer(owner, counterpart, predicate_line);
    if initializer.is_none() && owner_declares_local(owner, counterpart, predicate_line) {
        return None;
    }
    let read = initializer.as_deref().unwrap_or(counterpart);
    let masked_read = crate::analysis::language::mask_rust_comments_and_strings(read);
    if masked_read.contains("r#") || !masked_read.is_ascii() {
        return None;
    }
    let names = free_identifiers(read);
    let inputs: Vec<_> = parameters
        .iter()
        .filter(|name| names.contains(name))
        .collect();
    let masked_owner = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let literal_types = masked_read
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|token| token.starts_with(|ch: char| ch.is_ascii_digit()))
        .filter_map(|token| {
            // An unsuffixed hex number may itself end in f32/f64 digits.
            let chars: Vec<_> = token.char_indices().collect();
            if radix_literal_end(&chars, 0) == Some(chars.len()) {
                return None;
            }
            [
                "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8",
                "i8", "f32", "f64",
            ]
            .into_iter()
            .find(|ty| token.ends_with(ty))
        })
        .collect();
    (!has_name_token(&masked_owner, &format!("r#{counterpart}"))
        && !inputs.iter().any(|name| {
            !is_plain_identifier(name)
                || has_name_token(&masked_owner, &format!("r#{name}"))
                || owner_rebinds_operand(owner, name, predicate_line)
        }))
    .then_some(IntegerComparisonInputs {
        parameters: inputs,
        literal_types,
    })
}

/// A comparison operand that is neither a parameter, a local, nor a direct
/// call but a closed-form expression of parameters, same-file constants and
/// literals (`s.len()`, `data.len() % 2`, `2 + 2`). Anything else (a call,
/// a field read, a cast, a rebound or non-scalar parameter) is `None` and
/// keeps the unknown reading.
fn closed_form_operand(
    owner: &FunctionSummary,
    (operand, counterpart): (&str, &str),
    parameters: &[String],
    predicate_line: usize,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<ResolvedOperand> {
    let text = closed_form_text(owner, operand, parameters, predicate_line, index)?;
    // Unsuffixed arithmetic can inherit its type from the other side even
    // when it reads no integer parameter itself. A declared comparison
    // parameter must therefore meet the same intrinsic wide-integer gate.
    let comparison_parameters =
        comparison_integer_inputs(owner, counterpart, predicate_line, parameters)?;
    if intrinsic_parameter_types(owner, &comparison_parameters.parameters, index)
        .iter()
        .map(|ty| ty.as_deref())
        .chain(
            comparison_parameters
                .literal_types
                .iter()
                .copied()
                .map(Some),
        )
        .any(|ty| !integer_operation_type_supported(ty, false))
    {
        return None;
    }
    let constants = initializer_constants(owner, text, parameters, index);
    Some(ResolvedOperand::Expression(text.to_string(), constants))
}

/// Whether every method the text calls is one the value evaluator models
/// for the closed-form operand shapes (`.len()`,
/// `.split_whitespace()`, `.chars()`, `.count()`), so an unmodelled method
/// (`count_ones`, `abs`) never renames a pre-existing unknown operand.
fn methods_are_evaluated(text: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let mut rest = masked.as_str();
    while let Some(dot) = rest.find('.') {
        let after = &rest[dot + 1..];
        let name: String = after
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect();
        if name.is_empty() && after.starts_with(|ch: char| ch.is_ascii_digit()) {
            // A decimal point, not a method call.
            return false;
        }
        if !matches!(
            name.as_str(),
            "len" | "split_whitespace" | "chars" | "count"
        ) {
            return false;
        }
        rest = &after[name.len()..];
    }
    true
}

/// The trimmed operand text when it is an admitted closed-form expression.
fn closed_form_text<'a>(
    owner: &FunctionSummary,
    operand: &'a str,
    parameters: &[String],
    predicate_line: usize,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<&'a str> {
    let text = operand.trim();
    if text.is_empty()
        || text.len() > 96
        || is_plain_identifier(text)
        || literal_operand_value(text).is_some()
        || !(text.contains(".len()") || text.contains(['+', '-', '*', '/', '%']))
        // A constant (offset) boundary keeps its own named-constant route.
        || crate::analysis::value_resolution::constant_offset_operand(text).is_some()
        || !methods_are_evaluated(text)
    {
        return None;
    }
    let names = free_identifiers(text);
    let parameters_read: Vec<&String> = names
        .iter()
        .filter(|name| parameters.contains(*name))
        .collect();
    let foreign = |name: &String| {
        !parameters.contains(name)
            && (!is_constant_like(name) || matches!(name.as_str(), "true" | "false"))
    };
    if names.iter().any(foreign)
        || parameters_read
            .iter()
            .any(|name| parameter_may_be_rebound(owner, name, predicate_line))
        || intrinsic_parameter_types(owner, &parameters_read, index)
            .iter()
            .any(|ty| {
                !ty.as_deref().is_some_and(|ty| {
                    WIDE_INTEGER_TYPES.contains(&ty) || matches!(ty, "&str" | "String" | "&String")
                })
            })
    {
        return None;
    }
    Some(text)
}

/// Whether a local's initializer evaluates, under some related-call row,
/// through an operation family that may only credit (#9637).
fn uses_credit_only_family(
    resolved: &ResolvedOperand,
    call_values: &[Vec<ParameterValue>],
) -> bool {
    let ResolvedOperand::Local(_, initializer, constants, _) = resolved else {
        return false;
    };
    call_values.iter().any(|row| {
        let mut inputs: super::value_transfer::ExactInputs = row
            .iter()
            .map(|cell| (cell.parameter.clone(), cell.value.clone()))
            .collect();
        for (constant, value) in constants {
            inputs
                .entry(constant.clone())
                .or_insert_with(|| value.clone());
        }
        matches!(
            super::value_transfer::evaluate_initializer(initializer, &inputs),
            super::value_transfer::EvalOutcome::Exact { provenance, .. }
                if provenance.iter().any(|step| {
                    super::value_transfer::CREDIT_ONLY_OPERATIONS.contains(&step.operation.as_str())
                })
        )
    })
}

/// Whether `operand` is an admitted closed-form expression that reads at
/// least one owner parameter, so it is the tested input and not the boundary.
fn is_parameter_expression(
    owner: &FunctionSummary,
    operand: &str,
    parameters: &[String],
    predicate_line: usize,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    closed_form_text(owner, operand, parameters, predicate_line, index).is_some_and(|text| {
        free_identifiers(text)
            .iter()
            .any(|name| parameters.contains(name))
    })
}

/// The parameter whose observed rows may be credited as `operand`'s value
/// (#9197). A name that matches a parameter but that the owner rebinds or
/// mutates on or before the compared line is no longer the value the test
/// passed in, so the observed rows must not satisfy the boundary. The operand
/// stays a known parameter for the unresolved-input reading; only the credit
/// is withheld.
fn credited_parameter(
    owner: &FunctionSummary,
    parameters: &[String],
    operand: &str,
    found: &Option<String>,
    predicate_line: usize,
) -> Option<String> {
    found.clone().filter(|_| {
        !(parameters.iter().any(|parameter| parameter == operand)
            && owner_rebinds_operand(owner, operand, predicate_line))
            && boundary_parameter_field_projection(parameters, operand).is_none_or(
                |(parameter, field)| {
                    !owner_rebinds_boundary_field(owner, &parameter, &field, predicate_line)
                },
            )
    })
}

/// `resolved`, except a parameter operand the owner rebinds or mutates
/// resolves to no exact row value (#9197).
fn credited_resolution(
    owner: &FunctionSummary,
    parameters: &[String],
    operand: &str,
    resolved: Option<ResolvedOperand>,
    predicate_line: usize,
) -> Option<ResolvedOperand> {
    match resolved {
        Some(ResolvedOperand::Parameter(_))
            if credited_parameter(
                owner,
                parameters,
                operand,
                &Some(operand.to_string()),
                predicate_line,
            )
            .is_none() =>
        {
            None
        }
        other => other,
    }
}

fn resolve_boundary_operand(
    owner: &FunctionSummary,
    (operand, counterpart): (&str, &str),
    predicate_line: usize,
    parameters: &[String],
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
    allow_closed_form: bool,
) -> Option<ResolvedOperand> {
    if let Some(initializer) = live_local_initializer(owner, operand, predicate_line) {
        // #3296 scanner/helper remainder: a local whose initializer is
        // itself a direct call to a unique helper (`let final_state =
        // scan_state(input)`) jumps to the helper authority — the value
        // evaluator fails closed on call expressions, so without the
        // jump the operand stays unknown whatever the callee's body.
        if let Some(call) = resolve_direct_call(&initializer, index, workspace_complete) {
            return Some(call);
        }
        // A flat prelude may rebind the flag or a constant the initializer
        // reads (`let si = !si;`, a function-local `const KB`); read exactly,
        // those rebindings are applied below instead of declining (#12771).
        let prelude = super::owner_prelude::owner_prelude(owner, operand, &initializer, parameters);
        let accounted = |name: &str| prelude.as_ref().is_some_and(|found| found.binds(name));
        // A flag-selected initializer reads its flag from the caller's row
        // and its arms from the file's constants, so neither may be rebound
        // in the owner (`let si = !si;`, a local `KB`) beyond the prelude.
        if initializer.trim_start().starts_with("if ")
            && free_identifiers(&initializer)
                .iter()
                .filter(|name| !matches!(name.as_str(), "if" | "else" | "true" | "false"))
                .filter(|name| !accounted(name))
                .any(|name| {
                    name_rebound_in_owner(owner, name)
                        || (!is_constant_like(name) && name_seen_before(owner, name, &initializer))
                })
        {
            return None;
        }
        // The evaluator binds a parameter name in any initializer to the
        // test row's literal; an owner that rebinds the parameter first
        // (`let x = x + 10;`, `let s = s.trim();`) reads a different value.
        // The local's own declaration may shadow the parameter it reads
        // (`let input = input.strip_prefix(..)`); only an earlier rebinding
        // changes what the initializer's parameter name means.
        let declared_line = owner.start_line
            + owner
                .body
                .rfind(initializer.trim())
                .map_or(0, |at| owner.body[..at].matches('\n').count());
        if free_identifiers(&initializer).iter().any(|name| {
            parameters.contains(name)
                && !accounted(name)
                && parameter_rebound_before(owner, name, declared_line, &initializer)
        }) {
            return None;
        }
        let (initializer, constants) = match &prelude {
            Some(found) => {
                let rewritten = found.rewrite_initializer(&initializer)?;
                let mut constants = initializer_constants(owner, &rewritten, parameters, index);
                constants.retain(|(name, _)| !found.binds(name));
                constants.extend(found.constants.iter().cloned());
                (rewritten, constants)
            }
            None => {
                let constants = initializer_constants(owner, &initializer, parameters, index);
                (initializer, constants)
            }
        };
        let names = free_identifiers(&initializer);
        let mut parameters_read: Vec<&String> = names
            .iter()
            .filter(|name| parameters.contains(name))
            .collect();
        // Rust unifies the local's integer type with a directly compared
        // parameter. A bool-selected or literal-only initializer does not
        // establish a wide result independently of that constraint.
        let parameter_types =
            comparison_integer_inputs(owner, counterpart, predicate_line, parameters).map_or_else(
                || vec![None],
                |comparison_parameters| {
                    for parameter in comparison_parameters.parameters {
                        if !parameters_read.contains(&parameter) {
                            parameters_read.push(parameter);
                        }
                    }
                    let mut types = intrinsic_parameter_types(owner, &parameters_read, index);
                    types.extend(
                        comparison_parameters
                            .literal_types
                            .into_iter()
                            .map(|ty| Some(ty.to_string())),
                    );
                    types
                },
            );
        return Some(ResolvedOperand::Local(
            operand.to_string(),
            initializer,
            constants,
            parameter_types,
        ));
    }
    if let Some(parameter) = parameters
        .iter()
        .find(|parameter| parameter.as_str() == operand)
    {
        return Some(ResolvedOperand::Parameter(parameter.clone()));
    }
    resolve_direct_call(operand, index, workspace_complete).or_else(|| {
        allow_closed_form
            .then(|| {
                closed_form_operand(
                    owner,
                    (operand, counterpart),
                    parameters,
                    predicate_line,
                    index,
                )
            })
            .flatten()
    })
}

/// Whether the predicate compares with `<`, `<=`, `>` or `>=`. A closed-form
/// operand (`text.len()`) credits only an ordering boundary: an `==` or `!=`
/// guard has neighbours (`len() < 2` survives an `== 0` test) that one
/// on-boundary row does not discriminate.
fn ordering_predicate(expression: &str) -> bool {
    let expression = expression.replace("->", " ").replace("=>", " ");
    let expression = expression.as_str();
    for operator in [">=", "<=", "==", "!=", ">", "<"] {
        if expression.contains(operator) {
            return !matches!(operator, "==" | "!=");
        }
    }
    false
}

/// The length operand of an emptiness guard: the changed condition is the one
/// comparison `text.len() == 0` or `text.len() != 0` (either orientation) and
/// nothing else. A compound condition, a literal other than `0` or an ordering
/// operator is not one.
fn emptiness_guard_operand<'a>(probe: &Probe, left: &'a str, right: &'a str) -> Option<&'a str> {
    let expression = probe.expression.as_str();
    let equality_operators = expression.matches("==").count() + expression.matches("!=").count();
    if equality_operators != 1
        || ["&&", "||", "<", ">"]
            .iter()
            .any(|operator| expression.contains(operator))
    {
        return None;
    }
    match (left.trim(), right.trim()) {
        (length, "0") | ("0", length) if length.ends_with(".len()") => Some(length),
        _ => None,
    }
}

/// Whether a closed-form operand (`text.len()`) may stand for the boundary.
/// An ordering predicate always admits it. An emptiness guard, `text.len() ==
/// 0` or `!= 0`, admits it only when the related calls give the operand both
/// an empty and a non-empty value: the empty row separates the guard from
/// `!=`, `== 1` and a constant `false`, the non-empty row from a constant
/// `true`. A neighbour such as `len() < 2` is not separated by these rows
/// and is not claimed: the credit covers the one-step negation and constant
/// mutants of the guard. Every related test that calls the owner must also
/// hold only strong assertions, a conservative proxy that keeps a weakly
/// asserted call (`idiom-result-empty-guard`) from being read as pinning the
/// guard. Rows on one side only, other literals and any unreadable row keep
/// the unknown reading. Rows reach this through the same call-value reader as
/// every other boundary input, so a literal table loop counts row by row.
fn admits_closed_form(
    owner: &FunctionSummary,
    probe: &Probe,
    left: &str,
    right: &str,
    related_tests: &[&TestSummary],
    call_values: &[Vec<ParameterValue>],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    if ordering_predicate(&probe.expression) {
        return true;
    }
    let Some(length) = emptiness_guard_operand(probe, left, right) else {
        return false;
    };
    let Some(resolved @ ResolvedOperand::Expression(..)) = resolve_boundary_operand(
        owner,
        (length, "0"),
        probe.location.line,
        &function_parameters(owner),
        index,
        true,
        true,
    ) else {
        return false;
    };
    let every_call_pinned = related_tests
        .iter()
        .filter(|test| test.body_calls().any(|call| call.name == owner.name))
        .all(|test| {
            !test.assertions.is_empty()
                && test
                    .assertions
                    .iter()
                    .all(|assertion| matches!(assertion.strength, OracleStrength::Strong))
        });
    if !every_call_pinned {
        return false;
    }
    // A call whose argument ripr cannot read yields no row, and may be the
    // input that sits on a neighbour of the guard. Per test, either its one
    // owner call supplies the rows (a table loop supplies one per row) or
    // every direct call supplies exactly one; a table beside an unread call
    // cannot hide it behind the table's extra rows.
    for test in related_tests {
        let calls = test
            .body_calls()
            .filter(|call| call.name == owner.name)
            .count();
        if calls == 0 {
            continue;
        }
        let rows = call_values_for_owner(owner, &[], &[*test], None, index, true).len();
        if rows == 0 {
            return false;
        }
        // Several owner calls in one test: counting rows against calls cannot
        // tell an unreadable direct call beside a two-row table (two rows, two
        // calls) from two readable ones, so each call must read a row itself.
        if calls > 1 && !every_owner_call_reads_a_row(owner, test, index) {
            return false;
        }
        // The cell reader takes a literal it finds inside a call chain as the
        // argument (#10484), so a call that runs one is no row even when it
        // is the test's only owner call.
        if !every_owner_call_argument_is_plain(owner, test) {
            return false;
        }
    }
    // Every row must sit on a line that carries a strong assertion, so an
    // unasserted call (`let _ = initial("")`) is not an input row.
    let asserted = |row: &[ParameterValue]| {
        row.iter().all(|cell| {
            related_tests.iter().any(|test| {
                cell.file.as_deref().is_none_or(|file| test.file == file)
                    && test.assertions.iter().any(|assertion| {
                        assertion.line == cell.line
                            && matches!(assertion.strength, OracleStrength::Strong)
                    })
            })
        })
    };
    if !call_values.iter().all(|row| asserted(row)) {
        return false;
    }
    let (mut empty, mut non_empty) = (false, false);
    for row in call_values {
        let inputs: super::value_transfer::ExactInputs = row
            .iter()
            .map(|cell| (cell.parameter.clone(), cell.value.clone()))
            .collect();
        // One unreadable row may be the input that sits on a neighbour of the
        // guard, so it withholds the credit rather than being skipped.
        let Some(exact) = exact_operand_for_row(&resolved, row, &inputs, index, true) else {
            return false;
        };
        match exact.value.trim().parse::<u64>() {
            Ok(0) => empty = true,
            Ok(_) => non_empty = true,
            Err(_) => return false,
        }
    }
    empty && non_empty
}

/// The same-file constants a local's initializer names, as name and plain
/// decimal value. A constant declared twice, imported, or with a value
/// ripr cannot read as one decimal literal is left out, so the evaluator
/// fails closed on that name instead of guessing.
pub(super) fn initializer_constants(
    owner: &FunctionSummary,
    initializer: &str,
    parameters: &[String],
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<(String, String)> {
    let Some(facts) = index.files().get(&owner.file) else {
        return Vec::new();
    };
    free_identifiers(initializer)
        .into_iter()
        .filter(|name| {
            is_constant_like(name)
                && !matches!(name.as_str(), "true" | "false")
                && !parameters.contains(name)
                && !name_rebound_in_owner(owner, name)
                && !name_imported_in_file(&facts.source, name)
        })
        .filter_map(|name| {
            let constant = crate::analysis::value_resolution::named_constant(&facts.source, &name);
            if !constant.is_declared_once() {
                return None;
            }
            let value = constant.value()?.to_string();
            Some((name, value))
        })
        .collect()
}

/// Decompose a direct-call text (`is_word_start(input, 0)`) into the
/// unique callee and its statically splittable arguments. Method or
/// path-qualified call sites, non-unique callee names, and unsplittable
/// argument lists stay unresolved (fail closed).
pub(crate) fn resolve_direct_call(
    text: &str,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Option<ResolvedOperand> {
    let trimmed = text.trim().trim_end_matches(';').trim();
    let callee_name = trimmed
        .split('(')
        .next()
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })?
        .to_string();
    if !trimmed.contains('(') || !trimmed.ends_with(')') {
        return None;
    }
    if !workspace_complete || !super::helper_transfer::callee_is_unique(&callee_name, index) {
        return None;
    }
    let callee = index
        .functions()
        .iter()
        .find(|function| function.name == callee_name)?;
    let arguments = super::helper_transfer::split_call_arguments_text(trimmed, &callee_name)?;
    Some(ResolvedOperand::Call {
        callee: Box::new(callee.clone()),
        arguments,
    })
}

/// Evaluate one resolved operand against one related-test call row.
fn exact_operand_for_row(
    resolved: &ResolvedOperand,
    row: &[ParameterValue],
    inputs: &super::value_transfer::ExactInputs,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Option<ExactOperand> {
    match resolved {
        ResolvedOperand::Local(name, initializer, constants, parameter_types) => {
            let mut with_constants = inputs.clone();
            for (constant, value) in constants {
                with_constants
                    .entry(constant.clone())
                    .or_insert_with(|| value.clone());
            }
            match super::value_transfer::evaluate_initializer(initializer, &with_constants) {
                super::value_transfer::EvalOutcome::Exact { value, provenance }
                    if local_integer_operations_supported(parameter_types, &provenance) =>
                {
                    Some(exact_operand_from_evaluation(
                        name,
                        &value,
                        &provenance,
                        &with_constants,
                    ))
                }
                _ => None,
            }
        }
        ResolvedOperand::Expression(expression, constants) => {
            let mut with_constants = inputs.clone();
            for (constant, value) in constants {
                with_constants
                    .entry(constant.clone())
                    .or_insert_with(|| value.clone());
            }
            match super::value_transfer::evaluate_initializer(expression, &with_constants) {
                // Only an integer is a comparison boundary here; text, char
                // and option results keep the unknown reading.
                super::value_transfer::EvalOutcome::Exact {
                    value: value @ super::value_transfer::TypedValue::Index(_),
                    provenance,
                } => Some(exact_operand_from_evaluation(
                    expression,
                    &value,
                    &provenance,
                    &with_constants,
                )),
                _ => None,
            }
        }
        ResolvedOperand::Parameter(parameter) => {
            let cell = row
                .iter()
                .find(|cell| cell.parameter == *parameter)
                .cloned()?;
            Some(ExactOperand {
                value: cell.value.clone(),
                provenance: format!("exact input {parameter} = {}", cell.value),
            })
        }
        ResolvedOperand::Call { callee, arguments } => {
            // Bind the call-site arguments against the owner's row
            // (literal or the owner's parameter), then evaluate the
            // helper's return over the bound inputs. A computed
            // argument stops the operand (no guessed value).
            let owner_parameters = function_parameters_of_row(row);
            let mut bound = super::value_transfer::ExactInputs::new();
            for (index, argument) in arguments.iter().enumerate() {
                let parameter = function_parameters(callee)
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| format!("arg{index}"));
                let value = if let Some(literal) = super::helper_transfer::strict_literal(argument)
                {
                    literal
                } else if let Some(cell) = owner_parameters
                    .iter()
                    .position(|parameter| parameter.as_str() == argument.trim())
                    .and_then(|position| row.get(position))
                {
                    cell.value.clone()
                } else {
                    return None;
                };
                bound.insert(parameter, value);
            }
            let eval = super::helper_transfer::HelperEval::root(index, workspace_complete);
            let value = super::helper_transfer::helper_return_value(callee, &bound, &eval)?;
            Some(ExactOperand {
                value: value.render(),
                provenance: format!(
                    "{} = {} via helper return of `{}` over bound inputs (1 hop)",
                    callee.name,
                    value.render(),
                    callee.name
                ),
            })
        }
    }
}

/// Whether the parameter a local is compared against holds a value the
/// local can meet in this row. A local that folds to a plain integer meets
/// only a plain integer cell: a string cell is the literal inside a call
/// argument (`to_string(parse("128.000 GiB"), true)`), not the compared
/// number, so such a row says nothing about the boundary. No counterpart
/// parameter, or no cell for it, leaves the row as it was.
fn counterpart_is_comparable(
    row: &[ParameterValue],
    counterpart: Option<&str>,
    local_value: &str,
) -> bool {
    fn plain_decimal(text: &str) -> bool {
        let digits = text.trim().replace('_', "");
        !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
    }
    let Some(cell) = counterpart.and_then(|parameter| parameter_value(row, parameter)) else {
        return true;
    };
    !plain_decimal(local_value) || plain_decimal(&cell.value)
}

/// Whether two exact operand renderings are the same value. Equal text is
/// equal; two plain decimal integers are equal when their digits are, so a
/// test's `1_024` meets the evaluator's `1024`. A suffixed, signed, or
/// non-decimal literal is compared as text only, never parsed from a guess.
fn exact_values_equal(left: &str, right: &str) -> bool {
    fn plain_decimal(text: &str) -> Option<String> {
        let digits = text.trim().replace('_', "");
        (!digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit()))
            .then(|| digits.trim_start_matches('0').to_string())
    }
    left == right
        || plain_decimal(left)
            .zip(plain_decimal(right))
            .is_some_and(|(left, right)| left == right)
}

/// The parameter names implied by a row's cells, in binding order.
fn function_parameters_of_row(row: &[ParameterValue]) -> Vec<String> {
    row.iter().map(|cell| cell.parameter.clone()).collect()
}

/// Build the exact operand with its provenance chain: operation
/// families, source inputs, and chain depth (#3295 evidence contract).
fn exact_operand_from_evaluation(
    operand: &str,
    value: &super::value_transfer::TypedValue,
    provenance: &[super::value_transfer::EvalStep],
    inputs: &super::value_transfer::ExactInputs,
) -> ExactOperand {
    let chain = provenance
        .iter()
        .map(|step| step.operation.as_str())
        .collect::<Vec<_>>()
        .join(" -> ");
    let input_literals = inputs
        .iter()
        .map(|(parameter, literal)| format!("{parameter} = {literal}"))
        .collect::<Vec<_>>()
        .join(", ");
    if provenance.is_empty() {
        return ExactOperand {
            value: value.render(),
            provenance: format!("{operand} = {} (exact literal)", value.render()),
        };
    }
    ExactOperand {
        value: value.render(),
        provenance: format!(
            "{operand} = {} via {chain} over {input_literals} (chain depth {})",
            value.render(),
            provenance.len()
        ),
    }
}

/// One exact comparison operand: the rendered value plus the #3295
/// provenance chain retained on the fact text (source inputs,
/// operation families, chain depth).
struct ExactOperand {
    value: String,
    provenance: String,
}

/// What the owner says about a boundary operand that may be a local
/// binding (#4228).
pub(in crate::analysis) enum LocalBoundary {
    /// No `let` in the owner declares the operand.
    NotLocal,
    /// A live local whose initializer needs no test input
    /// (`let limit = 100;`), folded by the same binding relation and
    /// bounded evaluator `check` uses per row.
    Exact(String),
    /// A local whose value depends on test inputs or that the evaluator
    /// cannot fold. No input-free value exists to match a test against.
    Unresolved,
}

pub(in crate::analysis) fn local_boundary(
    owner: &FunctionSummary,
    operand: &str,
    predicate_line: usize,
) -> LocalBoundary {
    if let Some(initializer) = live_local_initializer(owner, operand, predicate_line)
        && let super::value_transfer::EvalOutcome::Exact { value, .. } =
            super::value_transfer::evaluate_initializer(
                &initializer,
                &super::value_transfer::ExactInputs::new(),
            )
    {
        return LocalBoundary::Exact(value.render());
    }
    if owner_declares_local(owner, operand, predicate_line) {
        LocalBoundary::Unresolved
    } else {
        LocalBoundary::NotLocal
    }
}

/// Whether the owner's body declares `operand` with `let` (or `let mut`)
/// on or before the predicate line. A declaration after the predicate
/// cannot be the compared binding (a same-named constant still is), so it
/// does not count. Comments and strings are masked first; an operand that
/// is not an identifier (a literal such as `100`) returns early.
fn owner_declares_local(owner: &FunctionSummary, operand: &str, predicate_line: usize) -> bool {
    let is_identifier = operand
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && operand
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if !is_identifier {
        return false;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    masked
        .lines()
        .enumerate()
        .take_while(|(offset, _)| owner.start_line + offset <= predicate_line)
        .flat_map(|(_, line)| line.split([';', '{', '}']))
        .any(|statement| {
            let statement = statement.trim();
            let Some(rest) = statement.strip_prefix("let ") else {
                return false;
            };
            let rest = rest.trim_start();
            let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
            rest.strip_prefix(operand).is_some_and(|after| {
                !after
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            })
        })
}

/// Whether the owner may rebind or mutate the identifier `operand` on or before
/// the predicate line, so a name match against an owner parameter no longer
/// proves the compared value is what the test passed in (#9197). Fail-closed:
/// any `let`/`mut`/`ref` binding, assignment or compound assignment, `for` or
/// `let` pattern, closure parameter list, match-arm pattern or `matches!`
/// line that mentions the name counts, without proving it is the same scope.
/// Comments and strings are masked, the signature is skipped (a `mut x`
/// parameter alone is not a rebinding), and a field access (`self.x`) or path
/// segment (`m::x`) is a different name.
fn owner_rebinds_operand(owner: &FunctionSummary, operand: &str, predicate_line: usize) -> bool {
    if owner_declares_local(owner, operand, predicate_line) {
        return true;
    }
    let is_identifier = operand
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && operand
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if !is_identifier {
        return false;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let through_predicate = masked
        .lines()
        .enumerate()
        .take_while(|(offset, _)| owner.start_line + offset <= predicate_line)
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    let Some((signature, body)) = through_predicate.split_once('{') else {
        return false;
    };
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    // Only a `mut` parameter can be changed in place by a receiver call
    // (`x.add_assign(5)`); an immutable one cannot, so `x.abs()` stays a read.
    let mut_parameter = signature.match_indices("mut").any(|(start, _)| {
        !signature[..start].ends_with(is_word)
            && signature[start + 3..]
                .trim_start()
                .strip_prefix(operand)
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
    });
    // Each occurrence asks about the text before it (arm pattern, `for` and
    // `let` heads) and the brackets after it. Reading those afresh per
    // occurrence made one call quadratic in the body, and the call runs once
    // per changed comparison (#11738); the scan answers them from one pass.
    let scan = RebindingScan::new(body);
    body.match_indices(operand).any(|(start, _)| {
        let before = &body[..start];
        let after = &body[start + operand.len()..];
        if before.chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
            || before.ends_with('.')
            || before.ends_with("::")
        {
            return false;
        }
        let before_trimmed = before.trim_end();
        let after_trimmed = after.trim_start();
        let line_before = before.rsplit('\n').next().unwrap_or(before);
        let last_word = before_trimmed
            .rsplit(|ch: char| !is_word(ch))
            .next()
            .unwrap_or("");
        let assigned = (after_trimmed.starts_with('=')
            && !after_trimmed.starts_with("==")
            && !after_trimmed.starts_with("=>"))
            || ["+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "<<=", ">>="]
                .iter()
                .any(|assignment| after_trimmed.starts_with(assignment));
        let binding_keyword = matches!(last_word, "let" | "mut" | "ref");
        // `x.add_assign(5)` on a `mut` parameter: a receiver call (whitespace
        // tolerant) may mutate it in place, so it no longer holds the input.
        let receiver_call = mut_parameter
            && after_trimmed.strip_prefix('.').is_some_and(|rest| {
                let rest = rest.trim_start();
                let name_len = rest.chars().take_while(|ch| is_word(*ch)).count();
                name_len > 0 && rest[name_len..].trim_start().starts_with(['(', ':'])
            });
        // A pattern name sits before the arm's own `=>`: a guard use
        // (`n if 0 > n =>`), the scrutinee of a one-line match, or a use in an
        // earlier arm's result (`Some(v) => x, None =>`) is not a binding. An
        // arm that re-binds the scrutinee's own name is declined too (no
        // attempt to tie it to its match).
        // The one exemption is a bare first-arm binder of the scrutinee's own
        // name (`match n { n if 0 > n => .. }`): it binds the same value the
        // match reads, so it is not a different `n`. Any other arm pattern
        // naming it, or a scrutinee that is more than the bare name, is declined.
        let binds_scrutinee_itself = {
            let opening = before_trimmed.strip_suffix('{').map(str::trim_end);
            opening
                .and_then(|head| head.strip_suffix(operand))
                .is_some_and(|head| {
                    let head = head.trim_end();
                    head.strip_suffix("match")
                        .is_some_and(|rest| !rest.ends_with(is_word))
                })
                && (after_trimmed.starts_with("if ")
                    || after_trimmed.starts_with("=>")
                    || after_trimmed.starts_with(','))
        };
        let match_arm_pattern =
            !binds_scrutinee_itself && in_match_arm_pattern(scan.chars_before(start));
        // A destructuring assignment `(x, y) = (y, x);` or `[x, ..] = ..;`:
        // the bracket group holding the name is followed by a bare `=`.
        let destructuring_assignment = scan
            .first_unmatched_closer_from(start + operand.len())
            .is_some_and(|closer| {
                let rest = body[closer + 1..].trim_start();
                rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>")
            });
        let for_pattern = scan
            .last_for_before(start)
            .filter(|at| at == &0 || !before[..*at].ends_with(is_word))
            .is_some_and(|at| !contains_word(&before[at..], "in"));
        let let_pattern = scan
            .last_let_before(start)
            .filter(|at| at == &0 || !before[..*at].ends_with(is_word))
            .is_some_and(|at| !before[at..].contains(['=', ';']));
        let single_pipes = line_before
            .replace("||", "")
            .replace("|=", "")
            .matches('|')
            .count();
        assigned
            || receiver_call
            || destructuring_assignment
            || binding_keyword
            || match_arm_pattern
            || for_pattern
            || let_pattern
            || single_pipes % 2 == 1
            || line_before.contains("matches!")
    })
}

/// Whether the name just after `before` sits in a `match` arm pattern (before
/// that arm's `=>`), judged by a backward token scan from the name to the arm's
/// start: pattern text (identifiers, paths, `@`, `|`, `..`/`..=`, `:`, `&`,
/// tuple, array and struct groups) up to either the match block's own `{` or
/// the previous arm's `=>` followed by a separating comma or block. A guard
/// (`if`), the scrutinee (`match`), a statement (`;`), an arm's result (after
/// its `=>` with no separator) or any other operator ends it as not a pattern,
/// so guard operators (`==`, `>=`), `1..=5` ranges and struct braces after the
/// name never hide the binding (#9197).
fn in_match_arm_pattern(chars: &[char]) -> bool {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut i = chars.len();
    // After a `,` or a skipped `{}` block at this level the text read back is
    // the previous arm's result (or a tuple's earlier elements), which may be
    // any expression: it is skipped without classification, and the name is a
    // pattern if that read reaches the previous arm's `=>` or the match
    // block's `{` without leaving the level through an unmatched `(` or `[`
    // (a tuple or call comma, which resumes the strict read).
    let mut tolerant = false;
    while i > 0 {
        i -= 1;
        let ch = chars[i];
        if ch.is_whitespace() {
            continue;
        }
        if matches!(ch, ')' | ']' | '}') {
            let mut depth = 1usize;
            while i > 0 && depth > 0 {
                i -= 1;
                match chars[i] {
                    ')' | ']' | '}' => depth += 1,
                    '(' | '[' | '{' => depth -= 1,
                    _ => {}
                }
            }
            if depth > 0 {
                return false;
            }
            if ch == '}' {
                tolerant = true;
            }
            continue;
        }
        if tolerant {
            match ch {
                '(' | '[' => tolerant = false,
                '{' => {
                    if statement_head_names_match(&chars[..i]) {
                        return true;
                    }
                    tolerant = false;
                }
                ';' => return false,
                '>' if i > 0 && chars[i - 1] == '=' => return true,
                _ => {}
            }
            continue;
        }
        match ch {
            '(' | '[' => {}
            '{' => {
                if statement_head_names_match(&chars[..i]) {
                    return true;
                }
            }
            ',' => tolerant = true,
            '|' | '&' | ':' | '@' => {}
            '.' => {
                if i == 0 || chars[i - 1] != '.' {
                    return false;
                }
            }
            '=' => {
                if !(i > 0 && chars[i - 1] == '.') {
                    return false;
                }
            }
            c if is_word(c) => {
                let mut start = i;
                while start > 0 && is_word(chars[start - 1]) {
                    start -= 1;
                }
                let word: String = chars[start..=i].iter().collect();
                if matches!(
                    word.as_str(),
                    "if" | "match" | "while" | "let" | "for" | "in" | "return" | "else"
                ) {
                    return false;
                }
                i = start;
            }
            // `=>` directly before the name is a body use; any other
            // operator ends the pattern.
            _ => return false,
        }
    }
    false
}

/// Whether the statement head that ends `head` (the text after its last `;`,
/// `{` or `}`) holds the word `match`.
fn statement_head_names_match(head: &[char]) -> bool {
    let boundary = head
        .iter()
        .rposition(|ch| matches!(ch, ';' | '{' | '}'))
        .map_or(0, |at| at + 1);
    head[boundary..]
        .split(|ch| !(ch.is_ascii_alphanumeric() || *ch == '_'))
        .any(|token| token.iter().copied().eq("match".chars()))
}

/// The per-body answers [`owner_rebinds_operand`] asks once per occurrence of
/// the operand, each built on first use from one pass over the body.
struct RebindingScan<'a> {
    body: &'a str,
    chars: std::cell::OnceCell<Vec<char>>,
    /// Byte offset of the last prefix handed out and its length in chars.
    /// Occurrences arrive in ascending order, so each prefix is counted from
    /// the previous one.
    counted: std::cell::Cell<(usize, usize)>,
    for_starts: std::cell::OnceCell<Vec<usize>>,
    let_starts: std::cell::OnceCell<Vec<usize>>,
    closers: std::cell::OnceCell<BracketClosers>,
}

impl<'a> RebindingScan<'a> {
    fn new(body: &'a str) -> Self {
        Self {
            body,
            chars: std::cell::OnceCell::new(),
            counted: std::cell::Cell::new((0, 0)),
            for_starts: std::cell::OnceCell::new(),
            let_starts: std::cell::OnceCell::new(),
            closers: std::cell::OnceCell::new(),
        }
    }

    /// The chars of `body[..end]`; `end` is a char boundary.
    fn chars_before(&self, end: usize) -> &[char] {
        let chars = self.chars.get_or_init(|| self.body.chars().collect());
        let (from, counted) = match self.counted.get() {
            (from, counted) if from <= end => (from, counted),
            _ => (0, 0),
        };
        let count = counted + self.body[from..end].chars().count();
        self.counted.set((end, count));
        &chars[..count]
    }

    /// `body[..end].rfind("for ")`.
    fn last_for_before(&self, end: usize) -> Option<usize> {
        let starts = self
            .for_starts
            .get_or_init(|| keyword_starts(self.body, "for "));
        last_start_ending_by(starts, "for ".len(), end)
    }

    /// `body[..end].rfind("let ")`.
    fn last_let_before(&self, end: usize) -> Option<usize> {
        let starts = self
            .let_starts
            .get_or_init(|| keyword_starts(self.body, "let "));
        last_start_ending_by(starts, "let ".len(), end)
    }

    /// The first closing bracket at or after `from` that closes nothing
    /// opened at or after `from`: where a forward scan that counts every
    /// `(`, `[`, `{` up and every `)`, `]`, `}` down first goes below zero.
    fn first_unmatched_closer_from(&self, from: usize) -> Option<usize> {
        self.closers
            .get_or_init(|| BracketClosers::of(self.body))
            .first_unmatched_from(from)
    }
}

/// Every byte offset where `keyword` starts. Neither keyword this is used for
/// can overlap itself, so these are all of its occurrences.
fn keyword_starts(body: &str, keyword: &str) -> Vec<usize> {
    body.match_indices(keyword).map(|(at, _)| at).collect()
}

/// The last of the ascending `starts` whose `len`-byte keyword ends at or
/// before `end`.
fn last_start_ending_by(starts: &[usize], len: usize, end: usize) -> Option<usize> {
    let within = starts.partition_point(|at| at + len <= end);
    within
        .checked_sub(1)
        .and_then(|last| starts.get(last).copied())
}

/// Bracket structure of a body, kinds not distinguished (the scan it replaces
/// counted all three kinds on one depth).
struct BracketClosers {
    /// Per byte offset (and one past the end): the innermost bracket opened
    /// before it and not yet closed.
    enclosing: Vec<Option<usize>>,
    /// Per byte offset of an opening bracket: the offset of its closer.
    closer_of: Vec<Option<usize>>,
    /// Closing brackets met with nothing open, ascending.
    unopened: Vec<usize>,
}

impl BracketClosers {
    fn of(body: &str) -> Self {
        let mut enclosing = Vec::with_capacity(body.len() + 1);
        let mut closer_of = vec![None; body.len()];
        let mut unopened = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        // Brackets are ASCII, and no byte of a multi-byte char is.
        for (at, byte) in body.bytes().enumerate() {
            enclosing.push(open.last().copied());
            match byte {
                b'(' | b'[' | b'{' => open.push(at),
                b')' | b']' | b'}' => match open.pop() {
                    Some(opener) => {
                        if let Some(slot) = closer_of.get_mut(opener) {
                            *slot = Some(at);
                        }
                    }
                    None => unopened.push(at),
                },
                _ => {}
            }
        }
        enclosing.push(open.last().copied());
        Self {
            enclosing,
            closer_of,
            unopened,
        }
    }

    fn first_unmatched_from(&self, from: usize) -> Option<usize> {
        match self.enclosing.get(from).copied()? {
            Some(opener) => self.closer_of.get(opener).copied().flatten(),
            None => {
                let next = self.unopened.partition_point(|closer| *closer < from);
                self.unopened.get(next).copied()
            }
        }
    }
}

fn contains_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .any(|token| token == word)
}

/// The initializer of a local binding whose live span (per the #3294
/// binding relation) covers the predicate line: the predicate must be
/// one of the binding's direct uses, so the initializer provably feeds
/// the compared operand. At most one declaration generation can hold
/// the predicate in its live span; the first that does wins.
pub(in crate::analysis) fn live_local_initializer(
    owner: &FunctionSummary,
    operand: &str,
    predicate_line: usize,
) -> Option<String> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    // Detection runs on the masked line; the initializer is taken from
    // the raw line so string literals survive for evaluation (#3295).
    for (offset, (raw_line, masked_line)) in owner.body.lines().zip(masked.lines()).enumerate() {
        let absolute = owner.start_line + offset;
        let trimmed = masked_line.trim();
        // A trailing comment (`let x = …; // note`) survives on the
        // raw line: cut the raw statement at the masked line's first
        // semicolon, which string masking keeps honest.
        // Masking preserves byte offsets, so the masked semicolon's
        // byte index cuts the raw line directly.
        let raw_statement = masked_line
            .find(';')
            .map(|cut| &raw_line[..=cut])
            .unwrap_or(raw_line);
        if trimmed.starts_with("let ")
            && trimmed.contains(';')
            && let Some((_declared, _)) = crate::analysis::language::changed_let_binding(trimmed)
            && let Some((declared, initializer)) =
                crate::analysis::language::changed_let_binding(raw_statement.trim())
            && declared == operand
        {
            let initializer = initializer.to_string();
            let resolution = crate::analysis::probes::resolve_changed_binding_uses(
                operand,
                &initializer,
                &owner.body,
                owner.start_line,
                absolute,
            );
            if let crate::analysis::probes::BindingPredicateResolution::DirectUses(uses) =
                &resolution
                && uses
                    .iter()
                    .any(|use_site| use_site.predicate_line == predicate_line)
            {
                return Some(initializer);
            }
        }
    }
    None
}

#[allow(
    clippy::too_many_arguments,
    reason = "the shared evidence inputs flow through one authority"
)]
fn missing_discriminator_facts(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    observed_values: &[ValueFact],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
    unresolved_boundary: &mut Option<String>,
) -> Vec<MissingDiscriminatorFact> {
    let mut missing = Vec::new();
    if matches!(probe.family, ProbeFamily::Predicate)
        && let Some(fact) = missing_boundary_discriminator(
            probe,
            owner_fn,
            related_tests,
            flow_sinks,
            helper_chain,
            index,
            workspace_complete,
            unresolved_boundary,
        )
    {
        missing.push(fact);
    }
    // A returned comparison shares both resolved gaps and unresolved input
    // identity with the predicate lens; withheld rows cannot fabricate gaps.
    let mut returned_unresolved = None;
    let returned_view = returned_comparison_view(probe);
    if let Some(view) = returned_view.as_ref()
        && let Some(fact) = missing_boundary_discriminator(
            view,
            owner_fn,
            related_tests,
            flow_sinks,
            helper_chain,
            index,
            workspace_complete,
            &mut returned_unresolved,
        )
        && returned_unresolved.is_none()
        && !owner_fn.is_some_and(|owner| {
            observed_input_separates_threshold_move(view, owner, related_tests)
        })
    {
        missing.push(fact);
    }
    // An entire match can contain comparison-shaped tokens (including =>).
    // Its unsupported operand is not a returned comparison input limitation.
    if returned_unresolved.is_some()
        && returned_view
            .as_ref()
            .is_some_and(|view| is_top_level_comparison(&view.expression))
    {
        *unresolved_boundary = returned_unresolved;
    }
    if (matches!(probe.family, ProbeFamily::ErrorPath)
        || flow_sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ErrorVariant))
        && let Some(fact) = missing_error_variant_discriminator(probe, related_tests, flow_sinks)
    {
        missing.push(fact);
    }
    if matches!(probe.family, ProbeFamily::FieldConstruction)
        && let Some(fact) =
            missing_field_value_discriminator(probe, owner_fn, related_tests, flow_sinks, index)
    {
        missing.push(fact);
    }
    if matches!(probe.family, ProbeFamily::MatchArm)
        && let Some(fact) = missing_match_arm_discriminator(
            probe,
            owner_fn,
            related_tests,
            flow_sinks,
            index,
            workspace_complete,
        )
    {
        missing.push(fact);
    }
    if (matches!(
        probe.family,
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion | ProbeFamily::ErrorPath
    ) || (matches!(probe.family, ProbeFamily::ReturnValue)
        // RIPR-SPEC-0263 (#11147): an error-variant return under an
        // unentered `if` reads the guard on any diff shape.
        && (flow_sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ErrorVariant)
            // #12414: an inserted return value reads the same guard. Its
            // line is new, so the #8659 baseline fold has no before-text to
            // substitute and cannot refuse it; the SPEC-0263 refusals below
            // still hold.
            || probe.before.is_none())))
        && let Some(fact) = missing_guard_entry_discriminator(
            probe,
            owner_fn,
            related_tests,
            flow_sinks,
            index,
            workspace_complete,
        )
    {
        missing.push(fact);
    }
    if missing.is_empty()
        && observed_values
            .iter()
            .any(|fact| fact.value.contains(" == "))
    {
        return Vec::new();
    }
    missing
}

/// Whether the owner may compare something other than the caller's value for
/// `name`. Coarse and fail-closed: true when `name` occurs as a token in the
/// body before the probe line at all (any `let`, `for`, `if let`, `while let`,
/// match-arm or closure binding, or any use that could feed a rebinding), when
/// the probe line itself carries a binding form beside it, or when `name` is
/// ever assigned or bound `mut`. A true result only declines the
/// intermediate-input reading and keeps the gap (#9147).
/// Whether a call's boundary row reaches the guarded comparison on `line`
/// as the caller passed it, as `check`'s guarded reading requires: the
/// compared parameter is never rebound first, and no earlier branch, early
/// return or loop can take the row away from the line (#14873).
pub(in crate::analysis) fn guarded_boundary_row_reaches(
    owner: &FunctionSummary,
    owner_source: Option<&str>,
    parameter: &str,
    line: usize,
) -> bool {
    !parameter_may_be_rebound(owner, parameter, line)
        && owner_source.is_none_or(|source| {
            let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
            let head = line
                .checked_sub(owner.start_line)
                .and_then(|offset| preceding_predicate_prefix(&masked, offset))
                .map_or(line, |(offset, _)| owner.start_line + offset);
            changed_line_is_first_decision(owner.start_line, source, head, false)
        })
}

fn parameter_may_be_rebound(owner: &FunctionSummary, name: &str, predicate_line: usize) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let tokens = |text: &str| {
        text.match_indices(name)
            .filter(|(start, _)| {
                !text[..*start].chars().next_back().is_some_and(is_word)
                    && !text[start + name.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_word)
            })
            .map(|(start, _)| start)
            .collect::<Vec<_>>()
    };
    let lines: Vec<&str> = masked.lines().collect();
    let probe_index = predicate_line.saturating_sub(owner.start_line);
    // The signature is everything up to the body's opening brace.
    let body_start = masked.find('{').map_or(0, |at| at + 1);
    let before_probe = lines
        .iter()
        .take(probe_index)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if before_probe.len() > body_start && !tokens(&before_probe[body_start..]).is_empty() {
        return true;
    }
    let probe_text = if probe_index == 0 {
        lines
            .first()
            .map_or("", |line| &line[body_start.min(line.len())..])
    } else {
        lines.get(probe_index).copied().unwrap_or("")
    };
    // In a plain let initializer the binding is outside the RHS. Its
    // presence alone cannot rebind a parameter read by that initializer.
    let probe_text = simple_let_initializer(probe_text.trim()).unwrap_or(probe_text);
    if !tokens(probe_text).is_empty()
        && ["let ", "|", "=>", " in ", "match "]
            .iter()
            .any(|form| probe_text.contains(form))
    {
        return true;
    }
    tokens(&masked)
        .into_iter()
        .any(|start| name_assigned_or_mut(&masked, name, start))
}

/// Whether the `name` token at `start` in the masked body is assigned or
/// bound `mut`.
fn name_assigned_or_mut(masked: &str, name: &str, start: usize) -> bool {
    let after = masked[start + name.len()..].trim_start();
    let assigned = after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
        || ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="]
            .iter()
            .any(|operator| after.starts_with(operator));
    assigned || masked[..start].trim_end().ends_with("mut")
}

/// Whether parameter `name` may hold something other than the caller's value
/// where the local declared on `declared_line` reads it: an earlier `let`, any
/// assignment or `mut` binding, or a `for`/`if let`/`while let`/`match`/
/// closure binding on or before that line. The declaration's own shadow
/// (`let input = input.trim();`) is not an earlier rebinding.
fn parameter_rebound_before(
    owner: &FunctionSummary,
    name: &str,
    declared_line: usize,
    initializer: &str,
) -> bool {
    if owner_declares_local(owner, name, declared_line.saturating_sub(1)) {
        return true;
    }
    // Char literals are blanked first so `';'` / `'{'` do not end a pattern
    // region early and `'"'` does not open a string (#10228).
    let masked = crate::analysis::language::mask_rust_comments_and_strings(
        &crate::analysis::language::mask_rust_char_literals(&owner.body),
    );
    if pattern_position_binds_before(owner, &masked, name, initializer) {
        return true;
    }
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let is_token = |text: &str, start: usize| {
        !text[..start].chars().next_back().is_some_and(is_word)
            && !text[start + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
    };
    if masked.match_indices(name).any(|(start, _)| {
        let before = masked[..start].trim_end();
        is_token(&masked, start)
                // A `let` declaration is an earlier-`let` question, answered
                // above; only assignments and `mut` parameters count here.
                && !(before.ends_with("let") || before.ends_with("let mut"))
                && name_assigned_or_mut(&masked, name, start)
    }) {
        return true;
    }
    masked
        .lines()
        .enumerate()
        .take_while(|(offset, _)| owner.start_line + offset <= declared_line)
        .any(|(_, line)| {
            line.match_indices(name)
                .any(|(start, _)| is_token(line, start))
                && (["for ", "if let ", "while let ", "match ", "=>"]
                    .iter()
                    .any(|form| line.contains(form))
                    || [
                        format!("|{name}|"),
                        format!("|{name},"),
                        format!(", {name}|"),
                        format!("|{name}:"),
                    ]
                    .iter()
                    .any(|closure| line.contains(closure.as_str())))
        })
}

/// Whether `text` holds `name` as a whole identifier token.
fn has_name_token(text: &str, name: &str) -> bool {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    text.match_indices(name).any(|(start, _)| {
        !text[..start].chars().next_back().is_some_and(is_word)
            && !text[start + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
    })
}

/// Where a `let` pattern ends: the first `;` or the `=` that starts the
/// initializer. The `=` of a range pattern (`0..=9`), `==`, `<=`, `>=`, `!=`
/// and `=>` belongs to the pattern or an expression, not the initializer.
fn let_pattern_end(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b';' => return at,
            b'=' => {
                let prev = at.checked_sub(1).map(|prior| bytes[prior]);
                let next = bytes.get(at + 1).copied();
                if matches!(prev, Some(b'.' | b'=' | b'!' | b'<' | b'>')) || next == Some(b'=') {
                    continue;
                }
                return at;
            }
            _ => {}
        }
    }
    rest.len()
}

/// Whether the text between two adjacent pipes may hold closure parameters:
/// it has no `;` outside brackets. Brackets are not required to balance: a
/// parenthesized or-pattern (`|(A(n) | B(n))|`) puts an internal pipe between
/// the real ones, so each fragment is unbalanced yet still holds a binding.
/// A destructured parameter (`|Foo { n }|`, `|(a, n): (u8, [u8; 2])|`) is
/// kept. Over-declining on a stray fragment is accepted.
fn closure_region_may_bind(region: &str) -> bool {
    let mut depth = 0usize;
    for ch in region.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return false,
            _ => {}
        }
    }
    true
}

/// Token-level, fail-closed scan of the masked body before the declaration
/// that reads `name` (#9774): the name appearing in any pattern position it
/// cannot rule out counts as a rebinding. Covered positions: the pattern of
/// any `let` (plain, destructuring, `let-else`, `if let`, `while let`, also
/// on the same line as the declaration), a `for` pattern, a closure parameter
/// list (`|..|`) and a `match` arm pattern region (before any `=>`, even when
/// the `=>` sits on another line). Over-declining a use that merely looks
/// like a pattern is accepted: abstention beats a wrong credited boundary.
/// The declaration's own `let <pattern> =` is excluded so
/// `let input = input.trim();` is not an earlier rebinding.
fn pattern_position_binds_before(
    owner: &FunctionSummary,
    masked: &str,
    name: &str,
    initializer: &str,
) -> bool {
    let Some(at) = owner.body.rfind(initializer.trim()) else {
        return true;
    };
    if masked.len() != owner.body.len() || !masked.is_char_boundary(at) {
        return true;
    }
    let mut prefix = &masked[..at];
    if let Some(declaration) = prefix.rfind("let ") {
        prefix = &prefix[..declaration];
    }
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let keyword_at = |keyword: &str| {
        prefix
            .match_indices(keyword)
            .filter(|(start, _)| {
                !prefix[..*start].chars().next_back().is_some_and(is_word)
                    && !prefix[start + keyword.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_word)
            })
            .map(|(start, _)| start + keyword.len())
            .collect::<Vec<_>>()
    };
    // `let <pattern> =` / `let <pattern>;`, including `if let` and `while let`.
    let let_binds = keyword_at("let").into_iter().any(|after| {
        let rest = &prefix[after..];
        has_name_token(&rest[..let_pattern_end(rest)], name)
    });
    // `for <pattern> in`.
    let for_binds = keyword_at("for").into_iter().any(|after| {
        let rest = &prefix[after..];
        let end = rest.find(" in ").unwrap_or(rest.len());
        has_name_token(&rest[..end], name)
    });
    // Closure parameter lists: the text between any two adjacent pipes.
    let pipes = prefix
        .match_indices('|')
        .map(|(start, _)| start)
        .collect::<Vec<_>>();
    let closure_binds = pipes.windows(2).any(|pair| {
        let region = &prefix[pair[0] + 1..pair[1]];
        closure_region_may_bind(region) && has_name_token(region, name)
    });
    // Match arm pattern regions: back from each `=>` to the match's own `{`,
    // a `;` or the previous arm's `=>`. Braces are balanced on the way back so
    // a struct pattern (`Foo { n, .. }`) stays inside the region; an earlier
    // arm's block body is crossed as well, which over-declines but never
    // misses a binding.
    let arm_binds = prefix.match_indices("=>").any(|(arrow, _)| {
        let head = &prefix[..arrow];
        let mut depth = 0usize;
        let mut start = 0;
        for (at, ch) in head.char_indices().rev() {
            match ch {
                '}' => depth += 1,
                '{' if depth == 0 => {
                    start = at + 1;
                    break;
                }
                '{' => depth -= 1,
                ';' if depth == 0 => {
                    start = at + 1;
                    break;
                }
                '>' if depth == 0 && head[..at].ends_with('=') => {
                    start = at + 1;
                    break;
                }
                _ => {}
            }
        }
        has_name_token(&head[start..], name)
    });
    let_binds || for_binds || closure_binds || arm_binds
}

/// Whether the owner's body mentions `name` anywhere before the line that
/// holds `initializer`. A flag the initializer reads must still be the
/// caller's parameter there; any earlier mention (a `for si in ..`, an
/// `if let Some(si)`, a closure or match-arm binding, or a use that feeds
/// a rebinding) declines the read, as the scope is not tracked.
fn name_seen_before(owner: &FunctionSummary, name: &str, initializer: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let Some(open) = masked.find('{') else {
        return true;
    };
    // The last occurrence, so a duplicate of the initializer text earlier in
    // the body (which itself mentions the flag) can never hide a rebinding.
    let Some(at) = owner.body.rfind(initializer.trim()) else {
        return true;
    };
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let before = &masked[open + 1..at.max(open + 1)];
    before.match_indices(name).any(|(start, _)| {
        !before[..start].chars().next_back().is_some_and(is_word)
            && !before[start + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
    })
}

/// Whether the file brings `name` in with a `use` line, so a constant of
/// that name declared elsewhere in the file is not the one the owner reads.
pub(super) fn name_imported_in_file(source: &str, name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    masked
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("use ") || line.starts_with("pub use "))
        .any(|line| {
            line.match_indices(name).any(|(start, _)| {
                !line[..start].chars().next_back().is_some_and(is_word)
                    && !line[start + name.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_word)
            })
        })
}

/// Whether the owner rebinds `name` anywhere in its body: a `let`, or an
/// assignment or `mut` binding of it. A flag or constant a local's
/// initializer names must be the caller's value or the file's constant, so
/// any rebinding declines the read (the verdict stays unresolved).
fn name_rebound_in_owner(owner: &FunctionSummary, name: &str) -> bool {
    if owner_declares_local(owner, name, usize::MAX) {
        return true;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let is_token = |text: &str, start: usize| {
        !text[..start].chars().next_back().is_some_and(is_word)
            && !text[start + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
    };
    // A destructuring `let (si, _) = ...;`, `let Some(si) = ... else`, or a
    // local `const`/`static` binds the name in the pattern left of `=`.
    let binds_in_pattern = masked.split([';', '\n']).any(|statement| {
        let statement = statement.trim_start();
        ["let ", "const ", "static "]
            .iter()
            .any(|keyword| statement.starts_with(keyword))
            && statement.split('=').next().is_some_and(|pattern| {
                pattern
                    .match_indices(name)
                    .any(|(at, _)| is_token(pattern, at))
            })
    });
    if binds_in_pattern {
        return true;
    }
    masked.match_indices(name).any(|(start, _)| {
        !masked[..start].chars().next_back().is_some_and(is_word)
            && !masked[start + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
            && name_assigned_or_mut(&masked, name, start)
    })
}

/// Whether an observed exact input of the compared parameter separates the old
/// and new returned comparison when only its integer-literal threshold moved
/// (`x > 100` to `x > 102`: `thr(101)` is true before and false after). Such an
/// input is a discriminator even though it equals neither threshold, so the
/// equality-boundary gap must not be borrowed (#9147). Fail-closed: any shape
/// this cannot read exactly (a different operand, a non-parameter or reversed
/// left side, a suffixed or computed literal, a non-integer input) declines
/// and leaves the gap in place.
fn observed_input_separates_threshold_move(
    view: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
) -> bool {
    fn parts(expression: &str) -> Option<(&'static str, String, i128)> {
        for operator in [">=", "<=", "==", "!=", ">", "<"] {
            if let Some((left, right)) = expression.split_once(operator) {
                let (left, right) = (clean_operand(left), clean_operand(right));
                if left.is_empty() {
                    return None;
                }
                return Some((operator, left, plain_integer(&right)?));
            }
        }
        None
    }
    fn plain_integer(text: &str) -> Option<i128> {
        let digits = text.trim().replace('_', "");
        let unsigned = digits.strip_prefix('-').unwrap_or(&digits);
        if unsigned.is_empty() || !unsigned.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok()
    }
    fn holds(operator: &str, value: i128, threshold: i128) -> bool {
        match operator {
            ">=" => value >= threshold,
            "<=" => value <= threshold,
            "==" => value == threshold,
            "!=" => value != threshold,
            ">" => value > threshold,
            _ => value < threshold,
        }
    }
    let Some(before) = view.before.as_deref() else {
        return false;
    };
    let (Some((old_op, old_left, old_threshold)), Some((new_op, new_left, new_threshold))) =
        (parts(before), parts(&view.expression))
    else {
        return false;
    };
    let parameters = function_parameters(owner);
    if old_left != new_left
        || !parameters.contains(&new_left)
        || parameter_may_be_rebound(owner, &new_left, view.location.line)
    {
        return false;
    }
    // Only unqualified owner calls count: `rival::thr(101)` or `x.thr(101)`
    // may be another function, so a qualified call is never a separating
    // input. Helper-transferred rows are not read.
    let call_pattern = format!("{}(", owner.name);
    owner_call_parameter_values_where(
        related_tests,
        &owner.name,
        is_free(owner),
        &parameters,
        |_, call| {
            call.text.match_indices(&call_pattern).all(|(start, _)| {
                !call.text[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch == ':' || ch == '.')
            })
        },
        &ReceiverParameters::none(),
    )
    .iter()
    .filter_map(|row| parameter_value(row, &new_left))
    .filter_map(|cell| plain_integer(&cell.value))
    .any(|value| holds(old_op, value, old_threshold) != holds(new_op, value, new_threshold))
}

#[allow(
    clippy::too_many_arguments,
    reason = "the shared evidence inputs plus the unresolved-boundary reason computed on the same pass"
)]
fn missing_boundary_discriminator(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
    unresolved: &mut Option<String>,
) -> Option<MissingDiscriminatorFact> {
    let owner = owner_fn?;
    let legacy = |unresolved: &mut Option<String>| {
        missing_boundary_discriminator_in(
            probe,
            owner,
            related_tests,
            flow_sinks,
            helper_chain,
            index,
            workspace_complete,
            unresolved,
        )
    };
    // #13037: `amount >= LIMIT && !express` compares `amount` with `LIMIT`;
    // the `&&` tail only selects which rows reach that boundary, so it is
    // not part of either operand. A guarded boundary no row reaches is
    // reported as unresolved with the guard named, and a guarded shape this
    // reading declines is unresolved too: neither is ever an actionable
    // missing discriminator (fail-closed), and neither falls through to the
    // compound reading (#9637), which ignores the guards. Every shape that
    // is not guarded keeps the reading below unchanged.
    let Some(guarded) = guarded_comparison(probe, owner) else {
        return legacy(unresolved);
    };
    match guarded.reading(probe, owner, related_tests, helper_chain, index) {
        GuardedReading::Reached(_) => None,
        GuardedReading::Unreached(reason) => {
            *unresolved = Some(reason);
            None
        }
        GuardedReading::Unread => {
            *unresolved = Some(guarded.unread_reason());
            None
        }
    }
}

/// What the related-test rows say about a guarded comparison's boundary.
enum GuardedReading {
    /// Readable rows hold every guard and sit on the boundary value; one
    /// `parameter == value && guard == bool` fact per such row.
    Reached(Vec<ValueFact>),
    /// Rows are readable, but none that holds the guards sits on the boundary.
    Unreached(String),
    /// The operands, rows or control flow are not ones this reading trusts.
    Unread,
}

/// A changed comparison joined by top-level `&&` to boolean guards that are
/// each a bare owner parameter or its negation (`amount >= LIMIT &&
/// !express`), so the comparison alone is the boundary and the guards only
/// select which related-test rows reach it (#13037).
pub(in crate::analysis) struct GuardedComparison {
    comparison: String,
    /// `(parameter, value it must hold)`; `!express` requires `false`.
    guards: Vec<(String, bool)>,
    /// A rebound parameter, unsupported conjunct, or changed guard makes
    /// the guarded boundary unreadable from the test arguments.
    unreadable_guard: bool,
    /// The old comparison when the edit changed only the comparison; `None`
    /// for a pure insertion.
    before: Option<String>,
}

impl GuardedComparison {
    fn guard_list(&self) -> String {
        self.guards
            .iter()
            .map(|(parameter, value)| format!("`{parameter} = {value}`"))
            .collect::<Vec<_>>()
            .join(" and ")
    }

    fn unread_reason(&self) -> String {
        format!(
            "the changed boundary `{}` decides the result only when {}, and ripr does not read which test rows reach it here (for example a guard that may be rebound, a moved threshold, operators that agree at the boundary, a boundary value it cannot see, or rows that do not spell each guard as a literal)",
            self.comparison,
            self.guard_list()
        )
    }

    fn unreached_reason(&self, parameter: &str, boundary: &str, value: &str) -> String {
        let guards = self.guard_list();
        format!(
            "the changed boundary `{}` decides the result only when {guards}, and no related test row with {guards} passes `{parameter}` at the boundary value {}, so ripr cannot tell whether a test reaches it",
            self.comparison,
            if boundary == value {
                format!("`{value}`")
            } else {
                format!("`{boundary}` ({value})")
            }
        )
    }

    fn reading(
        &self,
        probe: &Probe,
        owner: &FunctionSummary,
        related_tests: &[&TestSummary],
        helper_chain: Option<&super::helper_transfer::HelperChain>,
        index: &crate::analysis::rust_index::RustIndex,
    ) -> GuardedReading {
        if self.unreadable_guard {
            return GuardedReading::Unread;
        }
        let Some((parameter, boundary, boundary_value)) =
            self.resolved_boundary(probe, owner, index)
        else {
            return GuardedReading::Unread;
        };
        let parameters = function_parameters(owner);
        let rows = call_values_for_owner(
            owner,
            &parameters,
            related_tests,
            helper_chain,
            index,
            false,
        );
        // Every row must spell each guard as a literal: a guard fed from a
        // variable or a helper row without the guard column is not a row
        // that misses the guard, so neither credit nor the unreached reason
        // may rest on it.
        let guards_readable = |row: &Vec<ParameterValue>| {
            self.guards.iter().all(|(guard, _)| {
                parameter_value(row, guard)
                    .is_some_and(|cell| matches!(cell.value.trim(), "true" | "false"))
            })
        };
        if rows.is_empty() || !rows.iter().all(guards_readable) {
            return GuardedReading::Unread;
        }
        let guarded_rows = || rows.iter().filter(|row| self.holds(row));
        let facts = guarded_rows()
            .filter_map(|row| parameter_value(row, &parameter))
            .filter(|cell| comparable_value(&cell.value) == comparable_value(&boundary_value.value))
            .map(|cell| ValueFact {
                file: cell.file.clone(),
                line: cell.line,
                text: cell.text.clone(),
                // The value as fed, plus each guard as fed: same-test
                // pairing matches only `parameter == literal` terms against
                // the literals one call passes, so a call that misses a
                // guard cannot pair with this boundary row.
                value: std::iter::once(format!("{parameter} == {}", cell.value))
                    .chain(
                        self.guards
                            .iter()
                            .map(|(guard, value)| format!("{guard} == {value}")),
                    )
                    .collect::<Vec<_>>()
                    .join(" && "),
                context: ValueContext::FunctionArgument,
            })
            .collect::<Vec<_>>();
        if facts.is_empty() {
            GuardedReading::Unreached(self.unreached_reason(
                &parameter,
                &boundary,
                &boundary_value.value,
            ))
        } else {
            GuardedReading::Reached(facts)
        }
    }

    /// The compared owner parameter, the boundary operand and its visible
    /// value. `None` unless exactly one side is a plain owner parameter the
    /// owner never rebinds, the other is a literal or a named constant whose
    /// value the owner's file shows, and nothing before the changed line can
    /// divert a row away from it.
    fn resolved_boundary(
        &self,
        probe: &Probe,
        owner: &FunctionSummary,
        index: &crate::analysis::rust_index::RustIndex,
    ) -> Option<(String, String, ExactOperand)> {
        let parameters = function_parameters(owner);
        let owner_source = index
            .files()
            .get(&owner.file)
            .map(|facts| &*facts.data().source);
        let (left, right) = comparison_operands(&self.comparison)?;
        let is_parameter = |operand: &str| parameters.iter().any(|parameter| parameter == operand);
        let (parameter, boundary) = match (is_parameter(&left), is_parameter(&right)) {
            (true, false) => (left, right),
            (false, true) => (right, left),
            _ => return None,
        };
        // A row on the boundary value tells the old comparison from the new
        // one only when the edit changed just the operator and the two
        // operators disagree at equality (`>` to `>=`, not `>=` to `<=`), or
        // when an equality test (`==` or `!=`) kept its operator and changed
        // only the value it compares with (`label == "alpha"` to `label ==
        // "beta"`): a row on the new value takes the other branch in each
        // version. A moved ordering threshold (`x >= 5` to `x >= 6`) needs a
        // row this reading does not look for. A pure insertion has no old comparison: the
        // boundary row must enter the inserted branch (#12414), so a strict
        // operator, whose boundary row stays outside it, is not read.
        let new_at_equality = holds_at_equality(&self.comparison)?;
        match self.before.as_deref() {
            None if !new_at_equality => return None,
            None => {}
            Some(before) => {
                let (old_left, old_right) = comparison_operands(before)?;
                let same_operands = (old_left == parameter && old_right == boundary)
                    || (old_right == parameter && old_left == boundary);
                let operator = comparison_operator(&self.comparison)?;
                let moved_equality_value = matches!(operator, "==" | "!=")
                    && comparison_operator(before)? == operator
                    && (old_left == parameter || old_right == parameter)
                    && old_left != boundary
                    && old_right != boundary;
                if !moved_equality_value
                    && (!same_operands || holds_at_equality(before)? == new_at_equality)
                {
                    return None;
                }
            }
        }
        let constant = boundary_constant(owner, &boundary, index);
        let value = visible_operand(&boundary, constant.as_ref())?;
        // An earlier branch or early return may take a row away from the
        // changed line; a rebound parameter is not the caller's value.
        if !guarded_boundary_row_reaches(owner, owner_source, &parameter, probe.location.line) {
            return None;
        }
        Some((parameter, boundary, value))
    }

    /// The comparison alone, without its guards (`amount >= LIMIT`).
    pub(in crate::analysis) fn comparison(&self) -> &str {
        &self.comparison
    }

    /// Whether one owner call's argument values (one list per parameter, in
    /// order) hold every guard as a single literal.
    pub(in crate::analysis) fn guards_hold_in(
        &self,
        parameters: &[String],
        arguments: &[Vec<String>],
    ) -> bool {
        !self.unreadable_guard
            && self.guards.iter().all(|(guard, required)| {
                parameters
                    .iter()
                    .position(|parameter| parameter == guard)
                    .and_then(|at| arguments.get(at))
                    .is_some_and(|values| {
                        values.len() == 1
                            && values[0].trim() == if *required { "true" } else { "false" }
                    })
            })
    }

    /// Whether one owner call's argument values (one list per parameter, in
    /// order) sit on the boundary while holding every guard. Same-test
    /// pairing reads this per observed call, so a call that misses a guard
    /// never pairs. `None` when the shape is not one this reading resolves.
    pub(in crate::analysis) fn call_reaches_boundary(
        &self,
        probe: &Probe,
        owner: &FunctionSummary,
        index: &crate::analysis::rust_index::RustIndex,
        arguments: &[Vec<String>],
    ) -> Option<bool> {
        if self.unreadable_guard {
            return None;
        }
        let (parameter, _, value) = self.resolved_boundary(probe, owner, index)?;
        let parameters = function_parameters(owner);
        let on_boundary = parameters
            .iter()
            .position(|name| *name == parameter)
            .and_then(|at| arguments.get(at))
            .is_some_and(|values| {
                values
                    .iter()
                    .any(|fed| comparable_value(fed) == comparable_value(&value.value))
            });
        Some(on_boundary && self.guards_hold_in(&parameters, arguments))
    }

    fn holds(&self, row: &[ParameterValue]) -> bool {
        self.guards.iter().all(|(parameter, value)| {
            parameter_value(row, parameter)
                .is_some_and(|cell| cell.value.trim() == if *value { "true" } else { "false" })
        })
    }
}

/// Read the single comparison in a conjunction. Unknown conjuncts and
/// potentially rebound parameters keep the guard unreadable. The old
/// comparison is admissible only for a guard-preserving edit.
pub(in crate::analysis) fn guarded_comparison(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<GuardedComparison> {
    let continuation = wrapped_guard_continuation(owner, probe.location.line);
    let with_continuation = |text: &str| guarded_predicate_text(text, continuation.as_deref());
    let (comparison, guards, mut unreadable_guard) = split_guarded(
        &with_continuation(&probe.expression)?,
        owner,
        probe.location.line,
    )?;
    let before = match probe.before.as_deref() {
        None => None,
        Some(before) => {
            let Some((old_comparison, old_guards, old_unreadable)) =
                split_guarded(&with_continuation(before)?, owner, probe.location.line)
            else {
                // A wrapped guard the old line cannot be read with (`if a > T {`
                // becoming `if a >= T` over `&& !x`) is a guard-touching edit:
                // decline it rather than fall back to reading the comparison
                // without its guards.
                if continuation.is_some() {
                    return Some(GuardedComparison {
                        comparison,
                        guards,
                        unreadable_guard: true,
                        before: None,
                    });
                }
                return None;
            };
            let sorted = |guards: &[(String, bool)]| {
                let mut guards = guards.to_vec();
                guards.sort();
                guards
            };
            unreadable_guard |= old_unreadable;
            if !unreadable_guard && sorted(&old_guards) != sorted(&guards) {
                return None;
            }
            Some(old_comparison)
        }
    };
    Some(GuardedComparison {
        comparison,
        guards,
        unreadable_guard,
        before,
    })
}

/// Whether a single comparison holds when its two operands are equal, read
/// from its operator as `comparison_operands` picks it.
fn holds_at_equality(comparison: &str) -> Option<bool> {
    comparison_operator(comparison).map(|operator| matches!(operator, ">=" | "<=" | "=="))
}

/// The comparison operator of a single comparison, two-character operators
/// first so `>=` is not read as `>`.
fn comparison_operator(comparison: &str) -> Option<&'static str> {
    [">=", "<=", "==", "!=", ">", "<"]
        .into_iter()
        .find(|operator| comparison.contains(operator))
}

/// Comparison, guard requirements, and whether any requirement is unreadable.
type GuardedSplit = (String, Vec<(String, bool)>, bool);

/// Repo exposure uses the same conjunction as the diff reader. A seam
/// for another comparison on this line cannot borrow these requirements.
pub(in crate::analysis) fn predicate_line_bool_guards(
    line_text: &str,
    comparison: &str,
    owner: &FunctionSummary,
    line: usize,
) -> Option<(Vec<(String, bool)>, bool)> {
    let text = line_text.trim();
    let text = text
        .strip_prefix("} else if ")
        .or_else(|| text.strip_prefix("else if "))
        .or_else(|| text.strip_prefix("while "))
        .unwrap_or(text);
    let continuation = wrapped_guard_continuation(owner, line);
    let text = guarded_predicate_text(text, continuation.as_deref())?;
    let (found, guards, rebound) = split_guarded(&text, owner, line)?;
    let squash = |text: &str| text.split_whitespace().collect::<String>();
    (squash(&found) == squash(comparison)).then_some((guards, rebound))
}

/// Strip comments before interpreting statement terminators or joining
/// lines. Quoted operands remain available to the comparison reader.
fn guarded_predicate_text(text: &str, continuation: Option<&str>) -> Option<String> {
    let mut text = if text.contains("//") || text.contains("/*") {
        super::arm_selection::without_comments(text)?
    } else {
        text.to_owned()
    };
    if let Some(rest) = continuation {
        text.push(' ');
        text.push_str(rest);
    }
    Some(text)
}

/// Read a continued conjunction through its conditional opening brace or
/// statement terminator. Mask comments before joining the source lines.
fn wrapped_guard_continuation(owner: &FunctionSummary, line: usize) -> Option<String> {
    let offset = line.checked_sub(owner.start_line)?;
    // Comments masked to spaces, so `&& !express // note` reads its guard
    // instead of dropping the line and the comparison's guard with it.
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    if masked.len() != owner.body.len() {
        return None;
    }
    let mut lines = masked.lines().skip(offset);
    let head = lines.next()?.trim();
    let prefix = preceding_predicate_prefix(&masked, offset).map_or(head, |(_, text)| text);
    let statement = simple_let_initializer(prefix).is_some()
        || prefix == "return"
        || prefix.starts_with("return ");
    let condition = ["if ", "} else if ", "else if ", "while "]
        .iter()
        .any(|keyword| prefix.starts_with(keyword) || prefix == keyword.trim_end());
    let terminator = if statement { ';' } else { '{' };
    if !(condition || statement) || head.contains(terminator) {
        return None;
    }
    let mut continuation = Vec::new();
    for next in lines.map(str::trim).filter(|text| !text.is_empty()) {
        let (part, ended) = next
            .split_once(terminator)
            .map_or((next, false), |(part, _)| (part, true));
        if !part.trim().is_empty() {
            continuation.push(part.trim());
        }
        if ended {
            let rest = continuation.join(" ");
            return (!rest.is_empty() && (head.ends_with("&&") || rest.starts_with("&&")))
                .then_some(rest);
        }
    }
    None
}

/// A keyword or binding on its own line introduces the following expression.
fn preceding_predicate_prefix(masked: &str, offset: usize) -> Option<(usize, &str)> {
    let (index, text) = masked
        .lines()
        .take(offset)
        .enumerate()
        .filter(|(_, text)| !text.trim().is_empty())
        .last()?;
    let text = text.trim();
    (matches!(text, "return" | "if" | "while" | "else if" | "} else if")
        || (text.ends_with('=') && simple_let_initializer(text) == Some("")))
    .then_some((index, text))
}

fn simple_let_initializer(statement: &str) -> Option<&str> {
    crate::analysis::language::changed_let_binding(statement).map(|(_, initializer)| initializer)
}

fn split_guarded(expression: &str, owner: &FunctionSummary, line: usize) -> Option<GuardedSplit> {
    let expression = expression.trim();
    let expression = simple_let_initializer(expression)
        .or_else(|| expression.strip_prefix("return "))
        .unwrap_or(expression);
    let expression = clean_operand(expression);
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&expression);
    if masked.len() != expression.len() {
        return None;
    }
    let bytes = masked.as_bytes();
    let mut depth = 0i32;
    let mut cuts = Vec::new();
    let mut start = 0usize;
    let mut at = 0usize;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'|' if depth == 0 && bytes.get(at + 1) == Some(&b'|') => return None,
            b'&' if depth == 0 && bytes.get(at + 1) == Some(&b'&') => {
                cuts.push(expression[start..at].trim());
                at += 2;
                start = at;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    if cuts.is_empty() || depth != 0 {
        return None;
    }
    cuts.push(expression[start..].trim());
    let parameters = function_parameters(owner);
    let mut comparison = None;
    let mut guards = Vec::new();
    let mut unreadable = false;

    for part in cuts {
        let (negated, name) = match part.strip_prefix('!') {
            Some(rest) => (true, rest.trim()),
            None => (false, part),
        };
        // A `mut` parameter is named with its binding mode; it may hold
        // something other than the caller's argument by the changed line.
        let mutable = parameters
            .iter()
            .any(|parameter| parameter.strip_prefix("mut ").map(str::trim) == Some(name));
        if mutable || parameters.iter().any(|parameter| parameter == name) {
            unreadable |= mutable || parameter_may_be_rebound(owner, name, line);
            guards.push((name.to_string(), !negated));
            continue;
        }
        if comparison_operands(part).is_none() {
            // This conjunct must hold as well. Keep its spelling for the
            // reason, but never use a test argument as its value.
            guards.push((name.to_string(), !negated));
            unreadable = true;
            continue;
        }
        if comparison.is_some() {
            return None;
        }
        comparison = Some(part.to_string());
    }
    let comparison = comparison?;
    (!guards.is_empty()).then_some((comparison, guards, unreadable))
}

#[allow(
    clippy::too_many_arguments,
    reason = "the shared evidence inputs plus the unresolved-boundary reason computed on the same pass"
)]
fn missing_boundary_discriminator_in(
    probe: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
    unresolved: &mut Option<String>,
) -> Option<MissingDiscriminatorFact> {
    // #12414: a pure insertion whose changed line is itself a predicate
    // names the inserted guard's activating domain, not the changed
    // comparison's equality boundary: the equality point passes on both
    // sides of the insertion (`amount == 0` under `if amount < 0` returns
    // the same value before and after), so it discriminates nothing. Only
    // the narrow readable shape speaks: one comparison between an immutable
    // integer owner parameter and an integer bound, with every related
    // test's input provably leaving the guard false. A readable test input
    // that enters the guard already activates the change. Every other shape
    // keeps the boundary reading below (fail-closed).
    if probe.before.is_none() && matches!(probe.family, ProbeFamily::Predicate) {
        match inserted_guard_reading(probe, owner, related_tests, index) {
            InsertedGuardReading::Unentered(guard, inputs) => {
                return Some(guard_unentered_fact(&guard, inputs, flow_sinks));
            }
            InsertedGuardReading::Entered => {
                return None;
            }
            InsertedGuardReading::Unread => {}
        }
    }
    let parameters = function_parameters(owner);
    let owner_source = index
        .files()
        .get(&owner.file)
        .map(|facts| &*facts.data().source);
    let (left, right) = oriented_comparison_operands(
        owner,
        owner_source,
        &parameters,
        &probe.expression,
        probe.before.as_deref(),
        probe.location.line,
        index,
    )?;
    if let Some(view) = adaptor_element_view(
        probe,
        owner,
        &left,
        &right,
        related_tests,
        helper_chain,
        index,
    ) {
        return element_boundary_discriminator(owner, &view, flow_sinks, index, unresolved);
    }
    let text_cells = emptiness_guard_operand(probe, &left, &right).is_some();
    let call_values = call_values_for_owner(
        owner,
        &parameters,
        related_tests,
        helper_chain,
        index,
        text_cells,
    );
    if call_values.is_empty()
        && boundary_parameter_field_projection(&parameters, &left).is_none_or(|_| {
            boundary_operand_values_at_owner_calls(
                owner,
                &left,
                probe.location.line,
                related_tests,
                index,
            )
            .is_empty()
        })
    {
        // Every related call passes only computed arguments (#6672): the
        // inputs exist but none is readable, so the boundary is
        // unresolved rather than silently unmeasured.
        // Only a compared parameter is in scope; an unrelated computed
        // argument (an output buffer `&mut [0; 4]`) says nothing here.
        let compared = [
            boundary_operand_parameter(
                owner,
                owner_source,
                &parameters,
                &left,
                probe.location.line,
            ),
            boundary_operand_parameter(
                owner,
                owner_source,
                &parameters,
                &right,
                probe.location.line,
            ),
        ];
        *unresolved =
            computed_input_parameters(owner, &parameters, related_tests, helper_chain, index)
                .into_iter()
                .find(|parameter| compared.iter().flatten().any(|name| name == parameter))
                .map(|parameter| computed_argument_reason(&parameter))
                .or_else(|| {
                    // The owner is called, but only with arguments ripr cannot
                    // read (`score(&[b'f'; 16])`): a compared operand that is
                    // neither a parameter, a literal, nor a constant (a local
                    // counter `count`) has no row to evaluate it under, so it is
                    // unreadable rather than missing (Devin review on #6796).
                    let unknown_operands = [&left, &right]
                        .into_iter()
                        .filter(|operand| {
                            boundary_operand_parameter(
                                owner,
                                owner_source,
                                &parameters,
                                operand,
                                probe.location.line,
                            )
                            .is_none()
                                && literal_operand_value(operand).is_none()
                                && crate::analysis::value_resolution::constant_operand_name(operand)
                                    .is_none()
                                && crate::analysis::value_resolution::constant_offset_operand(
                                    operand,
                                )
                                .is_none()
                        })
                        .map(String::as_str)
                        .collect::<Vec<_>>();
                    (!unknown_operands.is_empty()
                        && owner_is_called(owner, related_tests, helper_chain))
                    .then(|| {
                        unresolved_boundary_input(
                            owner,
                            &parameters,
                            related_tests,
                            helper_chain,
                            index,
                            &unknown_operands,
                            [None, None],
                        )
                    })
                    .flatten()
                })
                .or_else(|| {
                    call_built_input_reason(
                        owner,
                        &parameters,
                        related_tests,
                        compared,
                        &call_values,
                        index,
                    )
                })
                .or_else(|| unresolved_call_identity(owner, related_tests, helper_chain, index))
                .or_else(|| unreadable_spelled_line_reason(owner, related_tests, helper_chain));
        return None;
    }
    let left_parameter =
        boundary_operand_parameter(owner, owner_source, &parameters, &left, probe.location.line);
    let right_parameter = boundary_operand_parameter(
        owner,
        owner_source,
        &parameters,
        &right,
        probe.location.line,
    );
    let left_credit = credited_parameter(
        owner,
        &parameters,
        &left,
        &left_parameter,
        probe.location.line,
    );
    let right_credit = credited_parameter(
        owner,
        &parameters,
        &right,
        &right_parameter,
        probe.location.line,
    );

    let closed_form = admits_closed_form(
        owner,
        probe,
        &left,
        &right,
        related_tests,
        &call_values,
        index,
    );
    // #3295 exact path: when either operand is a computed local, the
    // bounded evaluator resolves its value from the row's exact
    // inputs; the boundary is observed when both sides compare equal
    // under any row.
    let left_resolved = credited_resolution(
        owner,
        &parameters,
        &left,
        resolve_boundary_operand(
            owner,
            (&left, &right),
            probe.location.line,
            &parameters,
            index,
            workspace_complete,
            closed_form,
        ),
        probe.location.line,
    );
    let right_resolved = credited_resolution(
        owner,
        &parameters,
        &right,
        resolve_boundary_operand(
            owner,
            (&right, &left),
            probe.location.line,
            &parameters,
            index,
            workspace_complete,
            closed_form,
        ),
        probe.location.line,
    );
    let right_constant = (right_resolved.is_none() && right_parameter.is_none())
        .then(|| boundary_constant(owner, &right, index))
        .flatten();
    let left_constant = (left_resolved.is_none() && left_parameter.is_none())
        .then(|| boundary_constant(owner, &left, index))
        .flatten();
    let exact_rows: Vec<(Vec<ExactOperand>, Vec<ExactOperand>)> = call_values
        .iter()
        .map(|row| {
            let inputs: super::value_transfer::ExactInputs = row
                .iter()
                .map(|cell| (cell.parameter.clone(), cell.value.clone()))
                .collect();
            let lefts = left_resolved
                .as_ref()
                .and_then(|resolved| {
                    exact_operand_for_row(resolved, row, &inputs, index, workspace_complete)
                })
                .into_iter()
                .collect::<Vec<_>>();
            let rights = right_resolved
                .as_ref()
                .and_then(|resolved| {
                    exact_operand_for_row(resolved, row, &inputs, index, workspace_complete)
                })
                .or_else(|| visible_operand(&right, right_constant.as_ref()))
                .or_else(|| scanner_state_path_operand(&right, &lefts))
                .into_iter()
                .collect::<Vec<_>>();
            (lefts, rights)
        })
        .collect();
    // Exact operands compare by their canonical renderings directly:
    // the digit-oriented literal normalization (underscore/quote
    // stripping) would equate distinct strings (#3295 review).
    let exact_equality_observed = exact_rows.iter().any(|(lefts, rights)| {
        lefts.iter().any(|left_value| {
            rights
                .iter()
                .any(|right_value| exact_values_equal(&right_value.value, &left_value.value))
        })
    });

    let parameter_equality = |left_name: Option<&str>, right_name: Option<&str>| {
        left_name.is_some_and(|left_name| {
            call_values.iter().any(|row| {
                let Some(left_value) = parameter_value(row, left_name) else {
                    return false;
                };
                let right_value = right_name
                    .and_then(|parameter| parameter_value(row, parameter))
                    .map(|value| value.value)
                    .or_else(|| {
                        visible_operand(&right, right_constant.as_ref())
                            .map(|operand| operand.value)
                    });
                right_value.as_deref().is_some_and(|value| {
                    comparable_value(value) == comparable_value(&left_value.value)
                })
            })
        })
    };
    let constant_passed = |left_name: Option<&str>| {
        right_constant
            .as_ref()
            .zip(left_name)
            .is_some_and(|(constant, left_name)| {
                !owner_calls_passing_constant(
                    related_tests,
                    owner,
                    &parameters,
                    left_name,
                    constant,
                    index,
                )
                .is_empty()
            })
    };
    // RIPR-SPEC-0164 (#10304): a changed equality constant (`label == "alpha"`
    // to `label == "beta"`) flips every row that sits on either constant, so
    // a row on the replaced constant discriminates the swap as a row on the
    // new one does. Only a bare `left == literal` / `left != literal` line
    // on both sides of the edit qualifies; a compound predicate, a changed
    // operand or a non-literal constant keeps the missing equality.
    let replaced_constant = replaced_equality_constant(probe, owner, owner_source);
    let replaced_row_observed = replaced_constant.as_ref().is_some_and(|old| {
        exact_rows.iter().any(|(lefts, _)| {
            lefts
                .iter()
                .any(|left_value| exact_values_equal(&old.value, &left_value.value))
        }) || left_credit.as_deref().is_some_and(|name| {
            call_values.iter().any(|row| {
                parameter_value(row, name)
                    .is_some_and(|cell| same_literal_value(&cell.value, &old.value))
            })
        })
    });
    let field_boundary_equality_observed = right_constant.as_ref().is_some_and(|constant| {
        boundary_parameter_field_projection(&parameters, &left).is_some()
            && visible_operand(&right, Some(constant)).is_some_and(|operand| {
                field_boundary_value_observed_at_owner_calls(
                    owner,
                    &left,
                    probe.location.line,
                    related_tests,
                    index,
                    &operand.value,
                    constant,
                )
            })
    }) || left_constant.as_ref().is_some_and(|constant| {
        boundary_parameter_field_projection(&parameters, &right).is_some()
            && visible_operand(&left, Some(constant)).is_some_and(|operand| {
                field_boundary_value_observed_at_owner_calls(
                    owner,
                    &right,
                    probe.location.line,
                    related_tests,
                    index,
                    &operand.value,
                    constant,
                )
            })
    });
    let equality_observed = exact_equality_observed
        || replaced_row_observed
        || parameter_equality(left_credit.as_deref(), right_credit.as_deref())
        || field_boundary_equality_observed;
    let constant_named = constant_passed(left_credit.as_deref());
    if (equality_observed || constant_named)
        && equality_line_may_be_diverted(probe, owner, owner_source)
    {
        *unresolved = Some(
            "an earlier branch or early return may take a related test's row away from the changed equality, so ripr cannot tell which side a test reaches"
                .to_string(),
        );
        return None;
    }
    if equality_observed || constant_named {
        return None;
    }
    // #9197: the owner rebinds or mutates a compared parameter name, and the
    // test input would have satisfied the boundary only by that name. No input
    // can satisfy a repair for a value ripr cannot see, so the boundary is
    // unresolved rather than a named missing equality.
    if parameter_equality(left_parameter.as_deref(), right_parameter.as_deref())
        || constant_passed(left_parameter.as_deref())
    {
        *unresolved = Some(format!(
            "boundary operand `{left}` or `{right}` is rebound or mutated by the owner before the compared line, so a related test's input is not its value and ripr cannot tell which side of the boundary a test reaches"
        ));
        return None;
    }
    // A deep table or builder line that may feed the owner hides its
    // inputs; only after the exact calls above found no boundary input.
    if let Some(reason) = unreadable_spelled_line_reason(owner, related_tests, helper_chain) {
        *unresolved = Some(reason);
        return None;
    }
    // #6674/#6693: an input ripr cannot read is not a missing input. When
    // the compared operand maps to no related-test input (a local
    // accumulator such as `count`, a computed value such as `s.len()` or
    // `name.split_whitespace().count()` that the bounded evaluator cannot
    // fold), or a related test feeds the compared parameter a computed
    // argument (#6672), no row says which side of the boundary a test
    // sits on, so naming a missing equality value would ask for a test
    // that may already exist. The boundary stays unresolved instead.
    let operand_evaluates = |resolved: Option<&ResolvedOperand>, counterpart: Option<&str>| {
        resolved.is_some_and(|resolved| {
            let row_evaluates = |row: &Vec<ParameterValue>| {
                let inputs: super::value_transfer::ExactInputs = row
                    .iter()
                    .map(|cell| (cell.parameter.clone(), cell.value.clone()))
                    .collect();
                exact_operand_for_row(resolved, row, &inputs, index, workspace_complete)
                    .is_some_and(|exact| {
                        !matches!(resolved, ResolvedOperand::Local(..))
                            || counterpart_is_comparable(row, counterpart, &exact.value)
                    })
            };
            // A closed-form expression operand is known only when every
            // related call row evaluates it: one computed-argument row
            // may sit on the other side of the boundary (#9637).
            if matches!(resolved, ResolvedOperand::Expression(..)) {
                call_values.iter().all(row_evaluates)
            } else {
                // A local some row evaluates is still unresolved when
                // another row's chain is refused outright (an absent `rfind`
                // whose `map_or` default is a computed local): that row may
                // sit on the boundary, so the evaluated rows cannot support
                // "no test uses it" (RIPR-SPEC-0158).
                call_values.iter().any(row_evaluates)
                    && call_values.iter().all(|row| {
                        let inputs: super::value_transfer::ExactInputs = row
                            .iter()
                            .map(|cell| (cell.parameter.clone(), cell.value.clone()))
                            .collect();
                        exact_operand_for_row(resolved, row, &inputs, index, workspace_complete)
                            .is_some()
                    })
            }
        })
    };
    // A constant-shaped operand keeps its own named-constant route.
    let unknown = |operand: &str,
                   parameter: Option<&str>,
                   resolved: Option<&ResolvedOperand>,
                   counterpart: Option<&str>| {
        parameter.is_none()
            && !operand_evaluates(resolved, counterpart)
            && literal_operand_value(operand).is_none()
            && crate::analysis::value_resolution::constant_operand_name(operand).is_none()
            && crate::analysis::value_resolution::constant_offset_operand(operand).is_none()
            && boundary_parameter_field_projection(&parameters, operand).is_none_or(|_| {
                boundary_operand_values_at_owner_calls(
                    owner,
                    operand,
                    probe.location.line,
                    related_tests,
                    index,
                )
                .is_empty()
            })
    };
    // When neither side has a value (`out.len() != data.len() / 2`) no
    // row says which side of the boundary a test reaches either, so both
    // operands are named and the boundary stays unresolved.
    let unknown_operands = [
        (
            &left,
            left_parameter.as_deref(),
            left_resolved.as_ref(),
            right_parameter.as_deref(),
        ),
        (
            &right,
            right_parameter.as_deref(),
            right_resolved.as_ref(),
            left_parameter.as_deref(),
        ),
    ]
    .into_iter()
    .filter(|(operand, parameter, resolved, counterpart)| {
        unknown(operand, *parameter, *resolved, *counterpart)
    })
    .map(|(operand, _, _, _)| operand.as_str())
    .collect::<Vec<_>>();
    if let Some(reason) = unresolved_boundary_input(
        owner,
        &parameters,
        related_tests,
        helper_chain,
        index,
        &unknown_operands,
        [left_parameter.as_deref(), right_parameter.as_deref()],
    ) {
        *unresolved = Some(reason);
        return None;
    }
    // #9637 credit-or-unknown: a closed-form expression operand only ever
    // credits through an observed equality row (returned above). When no row
    // lands on the boundary, or a related call passes a computed argument for
    // a parameter it reads, ripr cannot name the missing input as a gap, so
    // the boundary stays unresolved.
    if let Some(expression) = [(&left, &left_resolved), (&right, &right_resolved)]
        .into_iter()
        .find_map(|(operand, resolved)| {
            (matches!(resolved, Some(ResolvedOperand::Expression(..)))
                || resolved
                    .as_ref()
                    .is_some_and(|resolved| uses_credit_only_family(resolved, &call_values)))
            .then_some(operand)
        })
    {
        *unresolved = Some(format!(
            "boundary operand `{expression}` is computed from literal inputs, but no related test row lands on the boundary value, so ripr cannot tell which side of the boundary a test reaches"
        ));
        return None;
    }
    // RIPR-SPEC-0032 (#6615): a compared parameter no row gives a value,
    // fed by a call ripr does not evaluate (`surcharge(big_order())`),
    // may sit on the boundary. A visible one-sided input keeps its gap.
    if let Some(reason) = call_built_input_reason(
        owner,
        &parameters,
        related_tests,
        [left_parameter.clone(), right_parameter.clone()],
        &call_values,
        index,
    ) {
        *unresolved = Some(reason);
        return None;
    }
    // An offset constant whose value ripr cannot see (`LIMIT - 2` with a
    // computed, suffixed, or non-decimal `LIMIT`) has no boundary value a
    // test can match, and a test naming `LIMIT` is not the offset boundary
    // by identity, so no repair would be recognized (#6671).
    if let Some(constant) = right_constant
        .as_ref()
        .filter(|constant| constant.offset != 0 && constant.lookup.value().is_none())
    {
        *unresolved = Some(format!(
            "boundary operand `{right}` offsets constant `{}`, whose value ripr cannot see statically ({}), so it cannot tell which side of the boundary a test reaches",
            constant.name,
            constant.lookup.limitation()
        ));
        return None;
    }
    // A local boundary that no row evaluates (a single-line `let`, or an
    // initializer the bounded evaluator cannot fold) has no value a test
    // can match, so naming it would ask for a repair ripr can never
    // confirm (#4228). The grip path routes the same local to its
    // unresolved-operand limitation.
    if right_parameter.is_none()
        && exact_rows.iter().all(|(_, rights)| rights.is_empty())
        && matches!(
            local_boundary(owner, &right, probe.location.line),
            LocalBoundary::Unresolved
        )
    {
        return None;
    }
    // A constant ripr cannot pin to one declaration in the owner's file
    // (imported, or declared twice) can never be matched by a test, so
    // naming it as the missing discriminator would ask for a repair ripr
    // cannot confirm. The stage stays unknown instead ("no literal
    // boundary was visible"), mirroring the repo-seam unresolved route.
    if right_constant
        .as_ref()
        .is_some_and(|constant| !constant.lookup.is_declared_once())
    {
        return None;
    }

    let mut left_values = left_credit
        .as_deref()
        .map(|parameter| observed_parameter_values(&call_values, parameter))
        .unwrap_or_default();
    if boundary_parameter_field_projection(&parameters, &left).is_some() {
        left_values.extend(boundary_operand_values_at_owner_calls(
            owner,
            &left,
            probe.location.line,
            related_tests,
            index,
        ));
    }
    // Exact evaluated lefts join the observed listing so the reason
    // names real values instead of `unknown` (#3295).
    let exact_lefts: Vec<String> = exact_rows
        .iter()
        .flat_map(|(lefts, _)| lefts.iter().map(|operand| operand.value.clone()))
        .filter(|value| !left_values.contains(value))
        .collect();
    left_values.extend(exact_lefts);
    left_values.sort();
    left_values.dedup();
    let right_parameter_values = right_credit
        .as_deref()
        .and_then(|parameter| parameter_value_set(&call_values, parameter));
    let right_literal =
        visible_operand(&right, right_constant.as_ref()).map(|operand| operand.value);
    let reason = if let Some(right_values) = right_parameter_values {
        format!(
            "No related test call uses {left} equal to {right}; observed {left} values: {}; observed {right} values: {}",
            list_or_unknown(&left_values),
            list_or_unknown(&right_values)
        )
    } else if let Some(right_value) = right_literal {
        format!(
            "No related test call uses {left} equal to {right}; observed {left} values: {}; target {right} value: {right_value}",
            list_or_unknown(&left_values)
        )
    } else if let Some(constant) = right_constant.as_ref() {
        let symbolic = if constant.lookup.is_declared_once() {
            format!("; a test that passes {right} itself is recognized")
        } else {
            String::new()
        };
        format!(
            "No related test call uses {left} equal to {right}; observed {left} values: {}; ripr cannot see the value of constant {right} statically ({}), so a test that already calls with that value is not recognized{symbolic}",
            list_or_unknown(&left_values),
            constant.lookup.limitation()
        )
    } else {
        format!(
            "No related test call uses {left} equal to {right}; observed {left} values: {}",
            list_or_unknown(&left_values)
        )
    };

    Some(MissingDiscriminatorFact {
        value: format!("{left} == {right}"),
        reason,
        flow_sink: first_visible_flow_sink(flow_sinks).cloned(),
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    })
}

/// What the related tests prove about a pure insertion whose changed line
/// is itself a predicate (#12414).
enum InsertedGuardReading {
    /// Every related test's input provably leaves the inserted guard false,
    /// with the shown input values that stay outside it.
    Unentered(super::arm_selection::GuardEntry, Vec<String>),
    /// A readable related test input enters the guard: it activates the
    /// changed line, so this seam has no missing input.
    Entered,
    /// The inserted line is not a readable parameter-vs-integer-bound
    /// guard, or some test's owner calls cannot be read: the boundary
    /// reading keeps its previous path.
    Unread,
}

/// The inserted-guard reading of a predicate probe on a pure insertion
/// (#12414): the probe's own expression is the inserted condition, read by
/// the RIPR-SPEC-0263 machinery, and every related test's input must
/// provably leave the guard false for the domain to be named.
fn inserted_guard_reading(
    probe: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> InsertedGuardReading {
    if related_tests.is_empty() {
        return InsertedGuardReading::Unread;
    }
    let Some(guard) =
        super::arm_selection::GuardEntry::establish_inserted_predicate(probe, owner, |name| {
            super::arm_selection::named_integer_bound(index, owner, name)
        })
    else {
        return InsertedGuardReading::Unread;
    };
    let mut inputs = Vec::new();
    for test in related_tests {
        match guard.evidence_for(test) {
            super::arm_selection::GuardEntryEvidence::Unentered(test_inputs) => {
                inputs.extend(test_inputs);
            }
            super::arm_selection::GuardEntryEvidence::Enters => {
                return InsertedGuardReading::Entered;
            }
            super::arm_selection::GuardEntryEvidence::Unreadable => {
                return InsertedGuardReading::Unread;
            }
        }
    }
    InsertedGuardReading::Unentered(guard, inputs)
}

/// The RIPR-SPEC-0263 fact: the guard no related test's input enters, with
/// the observed values that stay outside it. Shared by
/// [`missing_guard_entry_discriminator`] and the inserted-guard predicate
/// reading (#12414) so both name the same value, reason and shape.
fn guard_unentered_fact(
    guard: &super::arm_selection::GuardEntry,
    mut inputs: Vec<String>,
    flow_sinks: &[FlowSinkFact],
) -> MissingDiscriminatorFact {
    inputs.sort();
    inputs.dedup();
    let condition = format!("if {}", guard.condition());
    MissingDiscriminatorFact {
        reason: format!(
            "{GUARD_UNENTERED_REASON_PREFIX} `{condition}`; observed `{}` values: {}",
            guard.parameter(),
            inputs
                .iter()
                .map(|input| format!("`{input}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        value: condition,
        flow_sink: first_visible_flow_sink(flow_sinks).cloned(),
        shape: DiscriminatorShape::GuardDomain,
        drafted_boundary: None,
    }
}

/// RIPR-SPEC-0265 rule 1: a changed comparison that is the whole closure
/// body of an admitted iterator-adaptor tail, with one operand the closure
/// binding read as an element of the iterated parameter.
struct ElementView {
    tail: super::owner_pin::closure_adaptor::AdaptorTail,
    /// The closure binding, as the operand names it.
    element: String,
    /// The other operand: the boundary.
    boundary: String,
    /// The element sequence of every run of every related call; a run whose
    /// sequence is empty never runs the closure.
    runs: Vec<ElementRun>,
}

/// The elements one run of one related call passes the iterated
/// parameter, in order.
struct ElementRun {
    file: std::path::PathBuf,
    line: usize,
    text: String,
    elements: Vec<String>,
}

/// The element view of `probe`, when every related call of the owner (or,
/// with no direct call, of the resolved helper chain's entry) passes the
/// iterated parameter a literal sequence of literal values, directly or
/// through a constant-row `for` table. Any other argument, or no call at
/// all, answers `None`, which keeps the pre-0265 unresolved reading.
fn adaptor_element_view(
    probe: &Probe,
    owner: &FunctionSummary,
    left: &str,
    right: &str,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<ElementView> {
    let tail = super::owner_pin::closure_adaptor::admitted_owner_adaptor_tail(owner, index)
        .filter(|tail| tail.closure_body_is(&probe.expression))?;
    let (element, boundary) = match (tail.reads_element(left), tail.reads_element(right)) {
        (true, false) => (left, right),
        (false, true) => (right, left),
        _ => return None,
    };
    let runs = adaptor_element_runs(owner, &tail, related_tests, helper_chain, index)?;
    Some(ElementView {
        tail,
        element: element.trim().to_string(),
        boundary: boundary.to_string(),
        runs,
    })
}

/// Every run's elements over the related calls, or `None` when some call's
/// sequence is unreadable or nothing calls.
fn adaptor_element_runs(
    owner: &FunctionSummary,
    tail: &super::owner_pin::closure_adaptor::AdaptorTail,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<Vec<ElementRun>> {
    let (direct, called) = sequence_runs(
        related_tests,
        &owner.name,
        is_free(owner),
        tail.position,
        |_, _| true,
    )?;
    if called {
        return Some(direct);
    }
    // No direct call: bind the parameter up the resolved helper chain, each
    // hop passing exactly its caller's own, never rebound, parameter.
    let chain = helper_chain?;
    if chain.hops.is_empty() || chain.hops.iter().any(|hop| hop.reach_only()) {
        return None;
    }
    let mut position = tail.position;
    for hop in &chain.hops {
        let argument = hop.arguments.get(position)?.trim();
        if super::helper_transfer::caller_rebinds_parameter(&hop.caller.body, argument) {
            return None;
        }
        position = function_parameters(&hop.caller)
            .iter()
            .position(|parameter| parameter == argument)?;
    }
    let entry = chain.hops.last()?;
    let (runs, called) = sequence_runs(
        related_tests,
        &entry.caller.name,
        is_free(&entry.caller),
        position,
        |test, call| {
            !super::helper_transfer::test_call_is_shadowed(
                index,
                test,
                &entry.caller.name,
                call.line,
            )
        },
    )?;
    called.then_some(runs)
}

/// The runs of every kept call of `name`: one per call whose argument at
/// `position` is a literal sequence, one per row when it is a constant-row
/// table column of them. The flag says whether any call was kept. `None`
/// when a kept call's argument is anything else.
fn sequence_runs(
    related_tests: &[&TestSummary],
    name: &str,
    free: bool,
    position: usize,
    keep: impl Fn(&TestSummary, &crate::analysis::facts::CallFact) -> bool,
) -> Option<(Vec<ElementRun>, bool)> {
    let mut runs = Vec::new();
    let mut called = false;
    for test in related_tests {
        for call in test.body_calls() {
            if call.name != name || !keep(test, call) {
                continue;
            }
            called = true;
            // Two owner calls on one line share one call text: a fact
            // cannot say which call it parsed, so the line is unreadable
            // (`assert_eq!(score(&[0]), score(&v))` must not read `[0]`
            // twice and drop `&v`).
            if super::owner_pin::closure_adaptor::call_count(&call.text, name) != 1 {
                return None;
            }
            let arguments = owner_name_call_text(&call.text, name, free)
                .and_then(|text| call_arguments(text, &call.name))?;
            let argument = arguments.get(position)?;
            for elements in super::owner_pin::closure_adaptor::argument_sequences(
                test, None, argument, &call.text,
            )? {
                runs.push(ElementRun {
                    file: test.file.clone(),
                    line: call.line,
                    text: call.text.to_string(),
                    elements,
                });
            }
        }
    }
    Some((runs, called))
}

/// The visible value of the element view's boundary operand: a literal or a
/// same-file constant ripr can read.
fn element_boundary_value(
    owner: &FunctionSummary,
    view: &ElementView,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    if let Some(value) = super::owner_pin::closure_adaptor::literal_boundary(&view.boundary) {
        return Some(value);
    }
    // Otherwise only a same-file constant: a literal that is not one whole
    // plain decimal (`0x7f`, `1e3`) is never read from its leading digits.
    let constant = boundary_constant(owner, &view.boundary, index)
        .filter(|constant| constant.lookup.is_declared_once())?;
    visible_operand(&view.boundary, Some(&constant)).map(|operand| operand.value)
}

/// One fact per run that reaches the boundary (see
/// [`super::owner_pin::closure_adaptor::AdaptorTail::run_reaches_boundary`]).
fn element_boundary_observations(
    owner: &FunctionSummary,
    view: &ElementView,
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<ValueFact> {
    let Some(boundary) = element_boundary_value(owner, view, index) else {
        return Vec::new();
    };
    view.runs
        .iter()
        .filter(|run| view.tail.run_reaches_boundary(&run.elements, &boundary))
        .map(|run| ValueFact {
            file: Some(run.file.clone()),
            line: run.line,
            text: format!(
                "{} | element {} = {boundary} of {}",
                run.text, view.element, view.tail.parameter
            ),
            value: format!("{} == {}", view.element, view.boundary),
            context: ValueContext::FunctionArgument,
        })
        .collect()
}

/// [`missing_boundary_discriminator`] for an element view: the boundary is
/// observed when some run reaches it, missing otherwise, and unresolved
/// only when the boundary operand's own value is not visible.
fn element_boundary_discriminator(
    owner: &FunctionSummary,
    view: &ElementView,
    flow_sinks: &[FlowSinkFact],
    index: &crate::analysis::rust_index::RustIndex,
    unresolved: &mut Option<String>,
) -> Option<MissingDiscriminatorFact> {
    let (element, boundary, parameter) = (&view.element, &view.boundary, &view.tail.parameter);
    let Some(target) = element_boundary_value(owner, view, index) else {
        *unresolved = Some(format!(
            "boundary operand `{boundary}` is a value ripr cannot read statically, so it cannot tell which side of the boundary an element of `{parameter}` reaches"
        ));
        return None;
    };
    if !element_boundary_observations(owner, view, index).is_empty() {
        return None;
    }
    let mut values = view
        .runs
        .iter()
        .flat_map(|run| run.elements.iter().cloned())
        .collect::<Vec<_>>();
    values.sort();
    values.dedup();
    let observed = if values.is_empty() {
        format!(
            "none (every related call passes `{parameter}` an empty sequence, so the closure never runs)"
        )
    } else {
        values.join(", ")
    };
    let short_circuit = if values
        .iter()
        .any(|value| super::owner_pin::closure_adaptor::same_value(value, &target))
    {
        "; the element equal to it never decides the short-circuiting result"
    } else {
        ""
    };
    Some(MissingDiscriminatorFact {
        value: format!("{element} == {boundary}"),
        reason: format!(
            "No related test call passes `{parameter}` an element {element} equal to {boundary}{short_circuit}; observed {element} values: {observed}; target {boundary} value: {target}"
        ),
        flow_sink: first_visible_flow_sink(flow_sinks).cloned(),
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    })
}

/// A declined call has no trusted owner row. Absence of that row cannot
/// establish a missing boundary discriminator (#10046).
fn unresolved_call_identity(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    let refused = |target: &FunctionSummary| {
        let rival = super::call_identity::shared_owner_call_identity(index, target).is_some();
        let mut resolving = false;
        let mut declined = false;
        let mut foreign = false;
        // With no placeable identity every bare call declines, so absence of
        // a row says nothing about the boundary (#10046).
        let identity_unplaceable =
            super::call_identity::owner_call_identity_unplaceable(index, target);
        for test in related_tests {
            let test_foreign =
                super::call_identity::name_bound_outside_owner_crate(index, target, test);
            for call in test.body_calls() {
                if call.name != target.name {
                    continue;
                }
                if super::call_identity::qualified_owner_calls_resolve(
                    index, target, test, &call.text, call.line,
                ) {
                    resolving = true;
                    continue;
                }
                // A call shadowed inside a shadowing closure whose declared
                // arity differs from the owner's provably cannot be the
                // owner, so it never withholds the inference from the
                // resolved rows: a shadowed call in one closure does not veto
                // the outer real calls. Every other decline still withholds
                // beside resolving rows, and rivals, settled-away or
                // foreign-bound declines withhold even alone: with no trusted
                // row anywhere, absence of a row cannot establish a missing
                // boundary discriminator (#10046).
                if super::call_identity::closure_shadowed_bare_call(
                    index, target, test, &call.text, call.line,
                ) {
                    continue;
                }
                declined = true;
                if test_foreign || identity_unplaceable {
                    foreign = true;
                }
            }
        }
        declined && (resolving || rival || foreign)
    };
    (refused(owner)
        || helper_chain
            .and_then(|chain| chain.hops.last())
            .is_some_and(|entry| refused(&entry.caller)))
    .then(|| {
        "call identity does not resolve to the owner, so ripr cannot establish the boundary inputs"
            .to_string()
    })
}

/// Why a changed boundary's inputs cannot be read, when they cannot
/// (#6674, #6693, #6672): an operand that is neither a parameter, a
/// value the bounded evaluator folds from a row, a literal, nor a named
/// constant; or a compared parameter some related test feeds a computed
/// argument. `None` when every operand is readable.
fn unresolved_boundary_input(
    owner: &FunctionSummary,
    parameters: &[String],
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    unknown_operands: &[&str],
    operand_parameters: [Option<&str>; 2],
) -> Option<String> {
    if !unknown_operands.is_empty() {
        // A predicate the operand splitter cannot cut cleanly (a `let`
        // statement, a closure with its own comparison) is not named.
        if !unknown_operands
            .iter()
            .all(|operand| is_simple_operand(operand))
        {
            return Some(
                "the changed comparison's operands are not ones ripr can map to the related tests' inputs, so it cannot tell which side of the boundary a test reaches"
                    .to_string(),
            );
        }
        return Some(match unknown_operands {
            [unmapped] => format!(
                "boundary operand `{unmapped}` is a local or computed value ripr cannot map to the related tests' inputs, so it cannot tell which side of the boundary a test reaches"
            ),
            _ => format!(
                "boundary operands {} are local or computed values ripr cannot map to the related tests' inputs, so it cannot tell which side of the boundary a test reaches",
                unknown_operands
                    .iter()
                    .map(|operand| format!("`{operand}`"))
                    .collect::<Vec<_>>()
                    .join(" and ")
            ),
        });
    }
    let computed = computed_input_parameters(owner, parameters, related_tests, helper_chain, index);
    let parameter = operand_parameters
        .into_iter()
        .flatten()
        .find(|parameter| computed.iter().any(|name| name == parameter));
    parameter
        .map(computed_argument_reason)
        .or_else(|| unresolved_call_identity(owner, related_tests, helper_chain, index))
}

/// Whether a related test calls the owner, or the resolved helper chain's
/// entry function.
fn owner_is_called(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
) -> bool {
    let entry_name = helper_chain
        .and_then(|chain| chain.hops.last())
        .map(|hop| hop.caller.name.as_str());
    related_tests.iter().any(|test| {
        test.body_calls()
            .any(|call| call.name == owner.name || Some(call.name.as_str()) == entry_name)
    })
}

/// An operand the comparison splitter cut cleanly: no statement keyword,
/// assignment, closure, or block, and balanced parentheses.
fn is_simple_operand(operand: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(operand);
    let opens = masked.matches('(').count();
    let closes = masked.matches(')').count();
    !masked.starts_with("let ")
        && !masked.contains(" if ")
        && !masked.starts_with("if ")
        && !masked.contains(['=', '|', '{', '}'])
        && opens == closes
}

/// Why a compared parameter's input is unreadable when it comes from a
/// call (RIPR-SPEC-0032, #6615): no row gives the parameter a value, and a
/// direct owner call passes it an argument the syntax tree reads as built
/// by a function or method call (`big_order()`, `build::<Order>()`,
/// `order.amount()`) that carries no visible literal. ripr does not
/// evaluate the callee, so which side of the boundary that call reaches
/// is unknown, not missing. A literal-carrying call (`order(5000)`) keeps
/// its visible value, and a parameter some row already gives a value keeps
/// the ordinary missing-equality reading.
fn call_built_input_reason(
    owner: &FunctionSummary,
    parameters: &[String],
    related_tests: &[&TestSummary],
    compared: [Option<String>; 2],
    call_values: &[Vec<ParameterValue>],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    let free_owner = is_free(owner);
    compared.into_iter().flatten().find_map(|parameter| {
        if call_values
            .iter()
            .any(|row| parameter_value(row, &parameter).is_some())
        {
            return None;
        }
        let position = parameters.iter().position(|name| *name == parameter)?;
        related_tests.iter().find_map(|test| {
            test.body_calls()
                .filter(|call| call.name == owner.name)
                .find_map(|call| {
                    let text = owner_name_call_text(&call.text, &owner.name, free_owner)?;
                    let open = text.find(&format!("{}(", call.name))? + call.name.len();
                    let contents = delimited_contents_at(text, open)?;
                    let arguments =
                        crate::analysis::syntax::fn_signature::call_argument_facts(&contents)?;
                    let argument = arguments.get(position)?;
                    (argument.built_by_call
                        && owner_row_argument_values(
                            test,
                            &argument.text,
                            false,
                            super::argument_fold::FoldScope::of_test(test, index),
                        )
                        .is_empty())
                        .then(|| {
                            format!(
                                "a related test passes `{parameter}` the result of a call (`{}`), whose value ripr does not evaluate statically, so it cannot tell which side of the boundary that call reaches",
                                argument.text
                            )
                        })
                })
        })
    })
}

fn computed_argument_reason(parameter: &str) -> String {
    format!(
        "a related test passes a computed argument for `{parameter}`, which is not an exact input value, so ripr cannot tell which side of the boundary that call reaches"
    )
}

fn missing_error_variant_discriminator(
    probe: &Probe,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
) -> Option<MissingDiscriminatorFact> {
    let variant = exact_error_variant(&probe.expression).or_else(|| {
        flow_sinks
            .iter()
            .find_map(|sink| exact_error_variant(&sink.text))
    })?;
    let exact_assertion_found = related_tests.iter().any(|test| {
        test.assertions.iter().any(|assertion| {
            assertion.kind == OracleKind::ExactErrorVariant && assertion.text.contains(&variant)
        })
    });
    if exact_assertion_found {
        return None;
    }

    Some(MissingDiscriminatorFact {
        value: variant.clone(),
        reason: format!("No exact error variant assertion for {variant}"),
        flow_sink: flow_sinks
            .iter()
            .find(|sink| sink.kind == FlowSinkKind::ErrorVariant)
            .or_else(|| first_visible_flow_sink(flow_sinks))
            .cloned(),
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    })
}

/// Opens the reason of a match-arm missing discriminator; infection reads
/// it to keep an unselected arm from counting as activated.
pub(in crate::analysis) use crate::domain::ARM_UNSELECTED_REASON_PREFIX;

/// #12078: the repo seam view's reading of [`missing_match_arm_discriminator`]
/// for a `match_arm` seam on `line` of `owner`, so a test whose inputs all
/// select other arms grips the arm as `ripr check` reads it, never strongly.
/// The seam has no diff, so the arm is read as one whose pattern did not
/// change: the probe is the owner's own source line at the seam. The index
/// is read as complete. That holds for the workspace inventories `repair`,
/// `agent brief` and repo exposure read. The check screen's in-file seam view
/// indexes only the finding's file and its related tests; there a rival
/// outside the subset could go unseen, but that view only chooses which
/// refusal to print (it never starts a repair), and `ripr repair` re-reads the
/// full inventory. The same refusals apply as in `check` (a same-named
/// function, a helper or unreadable use of the owner, a computed input), each
/// leaving the arm unnamed. A rebound read macro (#15022) is the one refusal
/// that comes back as [`UnselectedArm::ReadMacroRebound`] rather than `None`
/// (#15233): the inputs the reading saw sit inside a macro whose expansion it
/// does not read, so they do not establish that any test runs the arm either.
pub(in crate::analysis) fn repo_seam_unselected_arm(
    file: &std::path::Path,
    line: usize,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<UnselectedArm> {
    let probe = repo_seam_arm_probe(file, line, owner)?;
    // The selector read is cheap and refuses most arms (a computed or
    // guarded arm, a non-parameter scrutinee) before the workspace lookups.
    super::arm_selection::ArmSelector::establish(&probe, owner)?;
    let reading = unselected_match_arm(&probe, Some(owner), related_tests, &[], index, true)?;
    // The check-side callee-identity defeat (`classifier::evidence`): a test
    // file that imports the owner's name from a foreign path may call that
    // item instead, so its bare call's input says nothing about which arm
    // the owner runs (#15006 review). A same-named function in the test's
    // package is already refused by the unique-name read above.
    let context =
        super::context::ProbeContext::new(&probe, Some(owner), Vec::new(), false, index, true);
    let imports_foreign = related_tests.iter().any(|test| {
        index.files().get(&test.file).is_some_and(|facts| {
            context.test_file_imports_foreign_callee_name(&test.file, &facts.source, &owner.name)
        })
    });
    (!imports_foreign).then_some(reading)
}

/// The probe a repo `match_arm` seam reads as: the owner's own source line
/// at the seam, as an arm whose pattern did not change.
fn repo_seam_arm_probe(
    file: &std::path::Path,
    line: usize,
    owner: &FunctionSummary,
) -> Option<Probe> {
    let source_line = owner
        .body
        .lines()
        .nth(line.checked_sub(owner.start_line)?)?
        .trim()
        .to_string();
    Some(Probe {
        before_condition: None,
        id: ProbeId(format!("repo-seam-arm:{}:{line}", file.display())),
        location: SourceLocation::new(file, line, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Control,
        before: None,
        after: Some(source_line.clone()),
        expression: source_line,
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    })
}

/// #15359: whether some related test's direct owner call passes an input
/// the shared arm reading ([`super::arm_selection::ArmSelector`]) reads as
/// selecting the `match_arm` seam on `line` of `owner`. A call to the owner
/// runs the `match`, not every arm of it, so only this reading shows that a
/// test runs the arm. A guarded arm, a scrutinee computed inside the owner
/// (`match (a.parse::<u64>(), b.parse::<u64>())`), or an input the reading
/// cannot resolve reads `false`: the arm may run or not, and nothing shows
/// which.
pub(in crate::analysis) fn repo_seam_arm_selected(
    file: &std::path::Path,
    line: usize,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let Some(probe) = repo_seam_arm_probe(file, line, owner) else {
        return false;
    };
    let Some(selector) = super::arm_selection::ArmSelector::establish(&probe, owner) else {
        return false;
    };
    // A selecting input names the owner only when a bare call reaches it:
    // a trait method runs from calls that never name it, a same-named
    // function elsewhere makes the call ambiguous, and a test file that
    // imports the name from a foreign path may call that item instead
    // (#15359 review; the same identity refusals as the unselected reading).
    if !matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Free
            | crate::analysis::facts::FunctionContainer::Local
            | crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) {
        return false;
    }
    // A same-named method on another type (`Other::rate` beside
    // `Window::rate`) leaves the name ambiguous, but an inherent method
    // call whose receiver the test built as the owner's own impl type
    // (`let window = Window { .. }; window.rate(..)`) resolves to the owner
    // (#15359 CI): there every mention of the name in the test must be such
    // a call.
    // The receiver reading compares bare type names, so another method of
    // that name on the same bare type (a `Window<Silver>` impl beside
    // `Window<Gold>`, or a trait method, which a by-value receiver may
    // reach first) leaves the call ambiguous (#15359 review).
    let unique = super::helper_transfer::callee_is_unique(&owner.name, index);
    let inherent_method = matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) && owner.item.has_self_param
        && super::helper_transfer::impl_self_type(owner).is_some_and(|self_type| {
            index
                .functions()
                .iter()
                .filter(|function| {
                    function.name == owner.name
                        && !(function.file == owner.file && function.start_line == owner.start_line)
                })
                .all(|function| {
                    super::helper_transfer::impl_self_type(function)
                        .is_some_and(|other| other != self_type)
                })
        });
    if !unique && !inherent_method {
        return false;
    }
    // RIPR-SPEC-0229 decision 7: a constant-row table's cells select the
    // arm the way a literal input does (#5328), as in `check`.
    let selector = selector
        .in_workspace(index, related_tests.iter().map(|test| test.file.as_path()))
        .with_table_rows(related_tests.iter().copied());
    let context =
        super::context::ProbeContext::new(&probe, Some(owner), Vec::new(), false, index, true);
    related_tests.iter().any(|test| {
        let imports_foreign = index.files().get(&test.file).is_some_and(|facts| {
            context.test_file_imports_foreign_callee_name(&test.file, &facts.source, &owner.name)
        });
        // A unique name is enough for a free function, but a method call's
        // receiver may be a dependency value whose same-named method the
        // index never sees, so a method owner always needs a receiver the
        // reading ties to its type (#15359 review).
        let identity = (unique && !owner.item.has_self_param)
            || test
                .body
                .lines()
                .filter(|line| {
                    !super::owner_pin::whole_word_offsets(
                        &crate::analysis::extract::mask_comments_and_strings(line),
                        &owner.name,
                    )
                    .is_empty()
                })
                .all(|line| {
                    super::helper_transfer::receivers_are_entry_type(index, test, owner, line)
                });
        identity
            && !imports_foreign
            && (selector.some_call_selects(test)
                || test
                    .assertions
                    .iter()
                    .any(|assertion| selector.lent_selects(test, assertion)))
    })
}

/// The arm reading's answer when every related test's visible input selects
/// another arm.
#[derive(Debug)]
pub(in crate::analysis) enum UnselectedArm {
    /// No related test runs the arm: its pattern is the missing
    /// discriminator.
    Named(MissingDiscriminatorFact),
    /// #15233: a read macro the owner, a function it reaches, a related test
    /// or a test helper invokes is rebound (#15022), so the arm stays
    /// unnamed, and the visible inputs, read through that macro, establish
    /// no activation of it either. The string is the stage summary.
    ReadMacroRebound(String),
}

/// [`unselected_match_arm`] read as `ripr check` reads it: only a named arm
/// is a missing discriminator.
fn missing_match_arm_discriminator(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Option<MissingDiscriminatorFact> {
    match unselected_match_arm(
        probe,
        owner_fn,
        related_tests,
        flow_sinks,
        index,
        workspace_complete,
    )? {
        UnselectedArm::Named(fact) => Some(fact),
        UnselectedArm::ReadMacroRebound(_) => None,
    }
}

/// RIPR-SPEC-0229 (#5432): name a changed match arm as the missing
/// discriminator when every related test calls the owner directly and every
/// call's scrutinee input provably selects a different arm (`reason(Some(5))`
/// against `None => 0`). One unreadable use of the owner, one variable or
/// computed input, one wildcard or refutable alternative, or one related
/// test that never names the owner leaves the arm unnamed: such a test may
/// select the arm in a way this reading cannot see. A rebound read macro
/// leaves it unnamed too, as [`UnselectedArm::ReadMacroRebound`].
fn unselected_match_arm(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Option<UnselectedArm> {
    let owner = owner_fn?;
    // A trait method runs from calls that never name it (`.into()` reaching
    // `from`, `==` reaching `eq`, `{}` reaching `fmt`), so a test outside the
    // related set may select the arm and no mention scan below can see it.
    // An unestablished container may be one, so only a known non-trait
    // owner reads on.
    if !matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Free
            | crate::analysis::facts::FunctionContainer::Local
            | crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) {
        return None;
    }
    // A same-named function elsewhere makes a direct call ambiguous, and a
    // partial index cannot show that the name is unique.
    if related_tests.is_empty()
        || !workspace_complete
        || !super::helper_transfer::callee_is_unique(&owner.name, index)
    {
        return None;
    }
    let selector = super::arm_selection::ArmSelector::establish(probe, owner)?
        .in_workspace(index, related_tests.iter().map(|test| test.file.as_path()));
    // Every test's inputs first: one test that selects the arm, or an input
    // that does not read, refuses before the workspace-wide lookups below.
    let mut inputs = Vec::new();
    for test in related_tests {
        let observed = selector.observed_inputs(test)?;
        if observed.selection != super::arm_selection::ArmSelection::SelectsOther {
            return None;
        }
        inputs.extend(observed.inputs);
    }
    // Built once per probe: the helper walk below looks names up for every
    // related test.
    let mut functions_by_name = std::collections::BTreeMap::<&str, Vec<_>>::new();
    for function in index.functions() {
        functions_by_name
            .entry(function.name.as_str())
            .or_default()
            .push(function);
    }
    inputs.sort();
    inputs.dedup();
    let pattern = selector.pattern_text();
    let observed = inputs
        .iter()
        .map(|input| format!("`{input}`"))
        .collect::<Vec<_>>()
        .join(", ");
    // The read macros are trusted by name (#15022, as in
    // `missing_guard_entry_discriminator`): a workspace that defines,
    // imports or may glob in another macro under one of those names can run
    // the owner with an input the call it wraps never shows, or never run
    // the call it wraps at all. Only the names the owner, its callees, the
    // related tests and their helpers invoke are asked about, so an
    // unrelated `macro_rules! assert` elsewhere leaves an `assert_eq!`-only
    // arm readable. Asked before the refusals below (#15233): every visible
    // input selects another arm, and those inputs were read through the
    // rebound macro, so they establish no activation whatever else holds. A
    // later refusal would keep the generic `yes` they produced. A rebinding
    // inside an inline test module, for one, also reads as a mention of the
    // owner outside the related tests' calls.
    let rebound = invoked_read_macros_rebound(owner, &functions_by_name, index, related_tests);
    if !rebound.is_empty() {
        return Some(UnselectedArm::ReadMacroRebound(format!(
            "A read macro on the related tests' path ({}) is rebound in the workspace, so ripr cannot tell whether a related test runs arm `{pattern} =>`; the inputs read through it select other arms (observed `{}` values: {observed})",
            rebound
                .iter()
                .map(|name| format!("`{name}!`"))
                .collect::<Vec<_>>()
                .join(", "),
            selector.scrutinee(),
        )));
    }
    if related_tests
        .iter()
        .any(|test| may_reach_owner_unread(test, &owner.name, &functions_by_name))
    {
        return None;
    }
    // A call's input names the first arm it enters, not every arm it runs
    // (#12078 review): an owner that may run again from inside its own call
    // (`Size::Small => price_cents(Size::Medium)`, a helper or function value
    // that calls it back, an operator or `Display` impl that names it) can
    // run the arm from a call that selects another one. Read after every
    // test, so a test that selects the arm skips the workspace scan.
    if owner_may_call_itself(owner, &functions_by_name, index, related_tests) {
        return None;
    }
    Some(UnselectedArm::Named(MissingDiscriminatorFact {
        value: pattern.to_string(),
        reason: format!(
            "{ARM_UNSELECTED_REASON_PREFIX} `{pattern} =>`; observed `{}` values: {observed}",
            selector.scrutinee(),
        ),
        flow_sink: flow_sinks
            .iter()
            .find(|sink| sink.kind == FlowSinkKind::MatchArm)
            .or_else(|| first_visible_flow_sink(flow_sinks))
            .cloned(),
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }))
}

pub(in crate::analysis) use crate::domain::GUARD_UNENTERED_REASON_PREFIX;

/// RIPR-SPEC-0263 (#7132): name the `if` around a changed side effect or
/// call as the missing discriminator when every related test calls the
/// owner directly and every call's input provably leaves the guard false
/// (`add(&mut v, 4)` against `if x > 10`; a let-bound literal or a
/// file-level `const` bound reads too, #7964). The probe then never runs
/// under the tests, so no assertion over its effect can reveal it. The same
/// refusals as [`missing_match_arm_discriminator`] apply: a trait-method or
/// unestablished-container owner (#15010), one unreadable use of the owner,
/// one computed input, a partial index, a same-named function, or a related
/// test that may reach the owner through a helper or macro leaves the guard
/// unnamed.
fn missing_guard_entry_discriminator(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Option<MissingDiscriminatorFact> {
    let owner = owner_fn?;
    if related_tests.is_empty() || !workspace_complete {
        return None;
    }
    // A trait method runs from calls that never name it (`.into()` reaching
    // `from`, `==` reaching `eq`, `{}` reaching `fmt`), so a test outside the
    // related set may enter the guard and no mention scan below can see it
    // (#15010, as in `missing_match_arm_discriminator`). An unestablished
    // container may be one, so only a known non-trait owner reads on.
    if !matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Free
            | crate::analysis::facts::FunctionContainer::Local
            | crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) {
        return None;
    }
    // The cheap text read first: most side effects sit under no readable
    // guard, and those need no workspace lookups.
    let guard = super::arm_selection::GuardEntry::establish(probe, owner, |name| {
        super::arm_selection::named_integer_bound(index, owner, name)
    })?;
    if !super::helper_transfer::callee_is_unique(&owner.name, index) {
        return None;
    }
    let mut functions_by_name = std::collections::BTreeMap::<&str, Vec<_>>::new();
    for function in index.functions() {
        functions_by_name
            .entry(function.name.as_str())
            .or_default()
            .push(function);
    }
    // A helper the owner calls may call the owner back with a value that
    // enters the guard (mutual recursion), which no test input shows.
    // A macro the owner invokes may expand to a call back into the owner
    // (`bump!(v)` → `add(v, 20)`), which neither check above can read.
    // Every mention of the owner outside its own header and plain `use`
    // paths must be a call in a related test, whose input is read below.
    // Any other mention (a production caller, a `Drop` or operator impl, a
    // closure in a `static`, a renamed import, a stored pointer) may run
    // the owner with an input no test shows.
    if owner_may_reenter(owner, &functions_by_name)
        || invokes_unread_macro(&owner.body)
        || owner_named_outside_related_tests(index, &owner.name, related_tests)
    {
        return None;
    }
    // The read macros are trusted by name, so a workspace that defines,
    // imports or may glob in another macro under one of those names
    // (`macro_rules! println { .. }`) leaves that trust unestablished.
    if read_macro_name_rebound(index) {
        return None;
    }
    let mut inputs = Vec::new();
    for test in related_tests {
        if may_reach_owner_unread(test, &owner.name, &functions_by_name) {
            return None;
        }
        inputs.extend(guard.unentered_inputs(test)?);
    }
    Some(guard_unentered_fact(&guard, inputs, flow_sinks))
}

/// Whether `owner` may run again from inside its own call, so a test input
/// that selects one arm can still run another. The same refusals as
/// [`missing_guard_entry_discriminator`]: a callee may call it back
/// ([`owner_may_reenter`]), its body invokes a macro whose expansion is not
/// read, or anything outside the related tests names it
/// ([`owner_named_outside_related_tests`]): its own body (a direct,
/// `Self::`-qualified or `self.` self-call), a helper passed as a function
/// value, an operator, `Display` or `Drop` impl, a stored pointer. Comments
/// and strings are masked; any other mention refuses even when it cannot
/// run inside the owner's call (a production caller the owner never reaches,
/// a same-named local), which costs coverage but never names an arm a test
/// may run.
fn owner_may_call_itself(
    owner: &FunctionSummary,
    functions_by_name: &std::collections::BTreeMap<&str, Vec<&FunctionSummary>>,
    index: &crate::analysis::rust_index::RustIndex,
    related_tests: &[&TestSummary],
) -> bool {
    owner_may_reenter(owner, functions_by_name)
        || invokes_unread_macro(&owner.body)
        || owner_named_outside_related_tests(index, &owner.name, related_tests)
}

/// The [`READ_MACROS`] names that the owner, a function it reaches, a
/// related test or a helper that test reaches invoke and that are rebound
/// in the workspace ([`macro_names_rebound`]); empty when none is. A
/// name nothing on those paths invokes cannot run the owner from a read
/// call (#15022).
fn invoked_read_macros_rebound(
    owner: &FunctionSummary,
    functions_by_name: &std::collections::BTreeMap<&str, Vec<&FunctionSummary>>,
    index: &crate::analysis::rust_index::RustIndex,
    related_tests: &[&TestSummary],
) -> Vec<&'static str> {
    let mut invoked = std::collections::BTreeSet::new();
    let mut pending = Vec::new();
    collect_read_macros(&owner.body, &mut invoked);
    pending.extend(owner.calls.iter().map(|call| call.name.as_str()));
    for test in related_tests {
        collect_read_macros(&test.body, &mut invoked);
        pending.extend(test.body_calls().map(|call| call.name.as_str()));
    }
    let mut visited = std::collections::BTreeSet::new();
    while let Some(name) = pending.pop() {
        if !visited.insert(name) {
            continue;
        }
        for function in functions_by_name.get(name).into_iter().flatten() {
            collect_read_macros(&function.body, &mut invoked);
            pending.extend(function.calls.iter().map(|call| call.name.as_str()));
        }
    }
    let names = invoked.into_iter().collect::<Vec<_>>();
    if names.is_empty() || !macro_names_rebound(index, &names) {
        return Vec::new();
    }
    // The set query refuses; the per-name queries (memoized like it) pick
    // out the names actually rebound, so the summary never names a plain
    // `println!` beside a rebound `assert_eq!` (#15233 review). The scan
    // asks whether any requested name is bound, so some name answers; if
    // none does, the whole set stays named rather than an empty list that
    // would drop the refusal.
    let rebound = names
        .iter()
        .copied()
        .filter(|name| macro_names_rebound(index, &[name]))
        .collect::<Vec<_>>();
    if rebound.is_empty() { names } else { rebound }
}

/// Whether a function the owner reaches through its calls names the owner
/// or invokes an unread macro, so the owner may run again with an argument
/// computed inside the call chain rather than passed by a test.
fn owner_may_reenter(
    owner: &FunctionSummary,
    functions_by_name: &std::collections::BTreeMap<&str, Vec<&FunctionSummary>>,
) -> bool {
    let mut pending = owner
        .calls
        .iter()
        .map(|call| call.name.as_str())
        .filter(|name| *name != owner.name)
        .collect::<Vec<_>>();
    let mut visited = std::collections::BTreeSet::new();
    while let Some(name) = pending.pop() {
        if !visited.insert(name) {
            continue;
        }
        for function in functions_by_name.get(name).into_iter().flatten() {
            if super::reveal::contains_as_whole_word(&function.body, &owner.name)
                || invokes_unread_macro(&function.body)
            {
                return true;
            }
            pending.extend(
                function
                    .calls
                    .iter()
                    .map(|call| call.name.as_str())
                    .filter(|callee| *callee != owner.name),
            );
        }
    }
    false
}

/// Whether the test may run the owner through something its own body does
/// not show: a call to an indexed function whose body names the owner (a
/// helper such as `check_none()`), or a macro other than the standard
/// assertion and formatting macros, whose expansion is not read, in the
/// test or in any helper it reaches.
fn may_reach_owner_unread(
    test: &TestSummary,
    owner: &str,
    functions_by_name: &std::collections::BTreeMap<&str, Vec<&FunctionSummary>>,
) -> bool {
    // Follow helpers transitively: `check_none()` may call `inner(None)`,
    // which calls the owner. The test's own `fn name()` header reads as a
    // call to itself; only a different indexed function is a helper.
    let mut pending = test
        .body_calls()
        .map(|call| call.name.as_str())
        .filter(|name| *name != owner)
        .collect::<Vec<_>>();
    let mut visited = std::collections::BTreeSet::new();
    while let Some(name) = pending.pop() {
        if !visited.insert(name) {
            continue;
        }
        for function in functions_by_name
            .get(name)
            .into_iter()
            .flatten()
            .filter(|function| !(function.name == test.name && function.file == test.file))
        {
            if super::reveal::contains_as_whole_word(&function.body, owner)
                || invokes_unread_macro(&function.body)
            {
                return true;
            }
            pending.extend(
                function
                    .calls
                    .iter()
                    .map(|call| call.name.as_str())
                    .filter(|callee| *callee != owner),
            );
        }
    }
    invokes_unread_macro(&test.body)
}

/// Whether any indexed file mentions `owner` more often than the related
/// tests in it do, names it in a doc comment, or uses `include!`. Mentions
/// in the owner's `fn` header and in plain `use` paths do not count
/// ([`unread_mentions`]), nor do mentions inside a function that provably
/// never runs ([`never_runs`]); every other mention must be one a related
/// test's body holds, since only those calls are read.
fn owner_named_outside_related_tests(
    index: &crate::analysis::rust_index::RustIndex,
    owner: &str,
    related_tests: &[&TestSummary],
) -> bool {
    // A mention inside a function nothing can run (#15006 review: an unused
    // `advertised_small_price()` wrapper) cannot run the owner either.
    let unreachable = index
        .functions()
        .iter()
        .filter(|function| {
            function.name != owner
                && unread_mentions(&function.body, owner) > 0
                && never_runs(index, function)
        })
        .collect::<Vec<_>>();
    // A nested `fn` is its own function and also sits in its parent's body:
    // count each mention once, from the outermost function only.
    let unreachable = unreachable
        .iter()
        .filter(|inner| {
            !unreachable.iter().any(|outer| {
                outer.id != inner.id
                    && outer.file == inner.file
                    && outer.start_line <= inner.start_line
                    && inner.end_line <= outer.end_line
            })
        })
        .copied()
        .collect::<Vec<_>>();
    index.files().iter().any(|(path, file)| {
        let mut seen = std::collections::BTreeSet::new();
        let read: usize = related_tests
            .iter()
            .filter(|test| test.file == *path && seen.insert(test.name.as_str()))
            .map(|test| unread_mentions(&test.body, owner))
            .sum();
        let unreached: usize = unreachable
            .iter()
            .filter(|function| function.file == *path)
            .map(|function| unread_mentions(&function.body, owner))
            .sum();
        unread_mentions(&file.source, owner) > read + unreached
            || doc_comment_names(&file.source, owner)
            || crate::analysis::extract::mask_comments_and_strings(&file.source)
                .contains("include!")
    })
}

/// Whether `function` provably never runs: an attribute-free production
/// `fn` (no `#[test]`, `#[no_mangle]`, `#[export_name]`, `#[cfg]` or harness
/// attribute) outside any trait and outside an attributed `impl`, not
/// `main`, whose name appears nowhere in the workspace but its own header
/// (no call, `use`, comment or string names it; not a raw `r#` name; no
/// file uses `paste` or `concat_idents`), and whose body declares no item and
/// invokes no macro at all. A trait method runs from calls that never name
/// it, an attribute may register a function with a harness or a linker, a
/// nested `impl` runs without its parent, and a macro may expand to either,
/// so any of those keeps the function reachable.
fn never_runs(index: &crate::analysis::rust_index::RustIndex, function: &FunctionSummary) -> bool {
    use crate::analysis::facts::{FunctionContainer, FunctionSourceRole};
    function.source_role == FunctionSourceRole::Production
        && function.attrs.is_empty()
        && function.impl_attrs.is_empty()
        && matches!(
            function.item.container,
            FunctionContainer::Free | FunctionContainer::Inherent { .. }
        )
        && function.name != "main"
        && !function.name.is_empty()
        // `fn r#name` is called as `name`, which the count below would miss.
        && !function.name.starts_with("r#")
        // An item nested in the body can run without its parent: an `impl`
        // (`impl From<Forward> for u32` reached by `.into()`), an exported
        // `macro_rules!`, an attributed `#[no_mangle]` or `extern` fn.
        && !declares_free_standing_item(&function.body)
        // A macro it invokes may expand to such an item (`reg!(price_cents)`
        // emitting an `impl Drop`), which no file read here shows. A read
        // macro's name may be rebound (`macro_rules! dbg`), so none is
        // trusted here.
        && !invokes_any_macro(&function.body)
        // Every whole-word spelling of the name, in code, comments and
        // strings alike, must be its own `fn` header: a string can name it
        // to a derive (`#[serde(default = "medium_price")]`) that runs it.
        && index
            .files()
            .iter()
            .map(|(_, file)| whole_word_count(&file.source, &function.name))
            .sum::<usize>()
            == 1
        // A macro that pastes identifiers together can spell a call to it
        // that no file holds whole.
        && !index.files().iter().any(|(_, file)| {
            whole_word_count(&file.source, "paste") > 0
                || whole_word_count(&file.source, "concat_idents") > 0
        })
}

/// Whether `body` holds an item that runs or is visible without the
/// enclosing function running: any `impl`, `macro_rules!`, `extern` or
/// attribute. Comments and strings are masked. Any `#` refuses, since an
/// attribute may put whitespace or a comment between `#` and `[`
/// (`# [unsafe(export_name = "cb")]`); an `impl Trait` return type or a raw
/// identifier also refuses, which only keeps the function counted as
/// reachable.
fn declares_free_standing_item(body: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    masked.contains('#')
        || ["impl", "macro_rules", "extern"]
            .iter()
            .any(|word| whole_word_count(&masked, word) > 0)
}

/// Whether `body` invokes any macro (`name!(`, `name! [`, `name !{`),
/// standard or not. Comments and strings are masked.
fn invokes_any_macro(body: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let bytes = masked.as_bytes();
    masked.match_indices('!').any(|(offset, _)| {
        let next = bytes[offset + 1..]
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace());
        if !matches!(next, Some(b'(' | b'[' | b'{')) {
            return false;
        }
        let head = masked[..offset].trim_end();
        let name_start = head
            .char_indices()
            .rev()
            .find(|(_, ch)| !(ch.is_alphanumeric() || *ch == '_'))
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        let name = &head[name_start..];
        // `if !(done)` is a negation after a keyword, not a macro.
        !name.is_empty()
            && !matches!(
                name,
                "if" | "while" | "match" | "return" | "in" | "else" | "break"
            )
    })
}

/// How many times `word` appears in `source` with no identifier character on
/// either side, unmasked.
fn whole_word_count(source: &str, word: &str) -> usize {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    source
        .match_indices(word)
        .filter(|(offset, _)| {
            !source[..*offset].chars().next_back().is_some_and(is_word)
                && !source[offset + word.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word)
        })
        .count()
}

/// Whether a doc comment in `source` names `owner`, or a doc attribute
/// includes a file: a doctest there runs under `cargo test` with whatever
/// input it passes, and the masked scan above cannot see it. An `include!` anywhere likewise pulls in code no
/// file read here holds.
fn doc_comment_names(source: &str, owner: &str) -> bool {
    source.lines().any(|line| {
        let line = line.trim_start();
        let doc_attribute = line.starts_with("#[doc") || line.starts_with("#![doc");
        // `#![doc = include_str!("../README.md")]` makes a markdown file's
        // code blocks doctests, which no file read here holds.
        (doc_attribute && line.contains("include_str!"))
            || ((line.starts_with("///") || line.starts_with("//!") || doc_attribute)
                && super::reveal::contains_as_whole_word(line, owner))
    }) || source.split("/**").skip(1).any(|block| {
        block
            .split("*/")
            .next()
            .is_some_and(|doc| super::reveal::contains_as_whole_word(doc, owner))
    }) || source.split("/*!").skip(1).any(|block| {
        block
            .split("*/")
            .next()
            .is_some_and(|doc| super::reveal::contains_as_whole_word(doc, owner))
    })
}

/// How many times `source` names `function` other than in a `fn function`
/// header or a plain `use` path. Calls, renamed imports (`use crate::add as
/// push_big;`), stored pointers (`static BIG: fn(..) = add;`, `[add]`) and
/// arguments (`apply(v, add)`) all count. Comments and strings are masked;
/// a local or field sharing the name also counts, which only withholds the
/// guard reading.
fn unread_mentions(source: &str, function: &str) -> usize {
    if function.is_empty() || !source.contains(function) {
        return 0;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    masked
        .match_indices(function)
        .filter(|(offset, _)| {
            let before = &masked[..*offset];
            let rest = &masked[offset + function.len()..];
            if before.chars().next_back().is_some_and(is_word)
                || rest.chars().next().is_some_and(is_word)
            {
                return false;
            }
            let preceding = before.trim_end();
            if preceding
                .strip_suffix("fn")
                .is_some_and(|head| !head.chars().next_back().is_some_and(is_word))
            {
                return false;
            }
            let renamed = rest
                .trim_start()
                .strip_prefix("as")
                .is_some_and(|tail| !tail.chars().next().is_some_and(is_word));
            renamed || !in_use_item(before)
        })
        .count()
}

/// Whether the text ending at `before` is inside a `use` item: the last
/// whole-word `use` has no `;` after it.
fn in_use_item(before: &str) -> bool {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    before
        .match_indices("use")
        .filter(|(offset, _)| {
            !before[..*offset].chars().next_back().is_some_and(is_word)
                && !before[offset + 3..].chars().next().is_some_and(is_word)
        })
        .last()
        .is_some_and(|(offset, _)| !before[offset..].contains(';'))
}

/// The standard assertion and formatting macros whose expansion cannot
/// call the owner.
pub(super) const READ_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "vec",
    "format",
    "print",
    "println",
    "eprint",
    "eprintln",
    "dbg",
    "panic",
    "matches",
];

/// Whether any indexed file binds a [`READ_MACROS`] name to something other
/// than the standard macro: a `macro_rules!` definition, an import, or a
/// glob or `#[macro_use]` that may bring one in. Uses the parser-backed
/// macro binding scan the trusted-assertion reading uses; an out-of-line
/// module counts as unresolved, which only withholds the guard reading.
fn read_macro_name_rebound(index: &crate::analysis::rust_index::RustIndex) -> bool {
    macro_names_rebound(index, READ_MACROS)
}

/// [`read_macro_name_rebound`] for an arbitrary set of macro names, so a
/// reader that trusts only the assertion macros by name asks the same
/// parser-backed question about just those.
///
/// #10977: the scan is memoized on the index keyed by the sorted
/// requested name set. The production callers use fixed sets, so one
/// analysis holds at most a few entries and every probe after the first
/// reuses the scan instead of walking the corpus again. The memoized
/// answer is the same scan computed before, so binding-detection
/// behavior is unchanged.
pub(in crate::analysis) fn macro_names_rebound(
    index: &crate::analysis::rust_index::RustIndex,
    names: &[&str],
) -> bool {
    let mut key: Vec<String> = names.iter().map(ToString::to_string).collect();
    key.sort();
    key.dedup();
    index
        .call_identity_memos
        .macro_rebound(key, || rebound_scan(index, names))
}

/// The unmemoized whole-index rebound scan [`macro_names_rebound`]
/// caches: whether any indexed file binds a requested macro name to
/// something other than the standard macro.
fn rebound_scan(index: &crate::analysis::rust_index::RustIndex, names: &[&str]) -> bool {
    index.files().iter().any(|(path, file)| {
        if file
            .macro_candidates
            .as_deref()
            .is_some_and(|candidates| names.iter().all(|name| !candidates.may_bind(name)))
        {
            return false;
        }
        !crate::analysis::syntax::trusted_macro_binding_sites(
            &file.source,
            index.macro_scope_crates(),
            names,
            &|_, _| false,
            &|krate| index.drop_in_manifests.verified_root(path, krate),
        )
        .is_empty()
    })
}

/// Whether `body` invokes a macro other than [`READ_MACROS`], whose
/// expansion is not read and may call any function.
fn invokes_unread_macro(body: &str) -> bool {
    macro_invocations(body)
        .iter()
        .any(|(name, foreign_path)| *foreign_path || !READ_MACROS.contains(&name.as_str()))
}

/// Add to `invoked` each [`READ_MACROS`] name that `body` invokes without a
/// path outside the standard crates (#15022).
fn collect_read_macros(body: &str, invoked: &mut std::collections::BTreeSet<&'static str>) {
    for (name, foreign_path) in macro_invocations(body) {
        if let Some(read) = READ_MACROS.iter().find(|read| **read == name)
            && !foreign_path
        {
            invoked.insert(*read);
        }
    }
}

/// The macro invocations in `body`, comments and strings masked: each
/// name, and whether a path outside the standard crates qualifies it.
fn macro_invocations(body: &str) -> Vec<(String, bool)> {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let bytes = masked.as_bytes();
    // Rust allows whitespace on both sides of the `!` (`exercise! ()`,
    // `exercise !()`), so both are skipped before reading the delimiter
    // and the name.
    masked
        .match_indices('!')
        .filter_map(|(offset, _)| {
            let next = bytes[offset + 1..]
                .iter()
                .copied()
                .find(|byte| !byte.is_ascii_whitespace());
            if !matches!(next, Some(b'(' | b'[' | b'{')) {
                return None;
            }
            let name_end = masked[..offset].trim_end().len();
            let name_start = masked[..name_end]
                .char_indices()
                .rev()
                .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || *ch == '_'))
                .map_or(0, |(index, ch)| index + ch.len_utf8());
            let name = &masked[name_start..name_end];
            // A path-qualified name (`util::println!`) is a read macro only
            // under the standard crates.
            let qualifier = masked[..name_start].trim_end();
            let foreign_path = qualifier.ends_with("::")
                && !["std::", "core::", "alloc::"].iter().any(|root| {
                    qualifier.strip_suffix(root).is_some_and(|head| {
                        !head
                            .chars()
                            .next_back()
                            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
                    })
                });
            // `if !(done)` is a negation after a keyword, not a macro.
            (!name.is_empty()
                && !matches!(
                    name,
                    "if" | "while" | "match" | "return" | "in" | "else" | "break"
                ))
            .then(|| (name.to_string(), foreign_path))
        })
        .collect()
}

/// Produce a missing-discriminator fact for a `FieldConstruction` seam whose
/// `RequiredDiscriminator::FieldValue { field }` has no matching producer-owned
/// discriminator in the test evidence.
///
/// Mirrors the Predicate (`missing_boundary_discriminator`) and ErrorPath
/// (`missing_error_variant_discriminator`) arms. The probe expression is the
/// field value the readiness authority (`repair_route.rs`) compares via
/// `exact_key("field_value", field)`. When a related test already asserts the
/// field via an ExactValue / WholeObjectEquality / RelationalCheck / Snapshot
/// oracle, the discriminator is NOT missing and this returns `None`.
fn missing_field_value_discriminator(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<MissingDiscriminatorFact> {
    let owner_name = owner_fn.map(|owner| owner.name.as_str());
    // Only meaningful when there is a StructField flow sink.
    let has_struct_field_sink = flow_sinks
        .iter()
        .any(|sink| sink.kind == FlowSinkKind::StructField);
    if !has_struct_field_sink {
        return None;
    }

    // If any related test observes this field via an accepted oracle kind
    // (ExactValue, WholeObjectEquality, RelationalCheck, Snapshot), the
    // discriminator is already covered — do not emit a missing fact.
    //
    // The match uses word-boundary semantics via `contains_as_whole_word` to
    // avoid token coincidence (e.g. `id` matching inside `provider`), the
    // recurring false-observation family. See reveal.rs:413 for the same guard.
    // A read of the field by name observes it as well as the whole
    // initializer text does, but only on the owner's result (`cfg.retries`
    // after `let cfg = default_config()`, or `default_config().retries`):
    // `fallback.retries` on an unrelated value would clear the fact and let
    // the shared field token promote the initializer (#4428 review).
    let field_read = constructed_field_name(&probe.expression).map(|name| format!(".{name}"));
    // #7131: a literal pushed onto a field collection (`self.log.push(Event
    // { sku, .. })`) is observed whole by an `assert_eq!` on that whole
    // collection, read after the owner call directly or through a getter
    // whose body returns the field (RIPR-SPEC-0228 Decision 2).
    let pushed_into = owner_fn
        .and_then(|owner| pushed_literal_path(owner, probe, index).map(|path| (owner, path)));
    let pushed_literal_observed = |test: &TestSummary, assertion: &OracleFact| {
        pushed_into.as_ref().is_some_and(|(owner, path)| {
            pushed_collection_compared_whole(owner, path, test, assertion, index)
        })
    };
    // RIPR-SPEC-0228: a changed field assignment (`self.count += 1`) is
    // observed by an `assert_eq!` that reads that whole field from the
    // binding the test called the owner on, after the call, directly or
    // through a getter whose body returns it, under the same binding rules
    // as a pushed literal.
    let assigned =
        owner_fn.and_then(|owner| assigned_field_of(owner, probe, index).map(|path| (owner, path)));
    // A default-like expected value (`0`, `false`) cannot tell a deleted
    // write from a kept one, so it does not confirm the assignment.
    let assigned_field_observed = |test: &TestSummary, assertion: &OracleFact| {
        assigned.as_ref().is_some_and(|(owner, path)| {
            assigned_field_read_confirms(owner, path, test, assertion, index)
        })
    };
    // #6578: the variant-field pattern rule's workspace scan depends only on
    // the variant name, so one probe pays for it once.
    let variant_heads = std::cell::RefCell::new(std::collections::BTreeMap::<String, usize>::new());
    let field_already_observed = related_tests.iter().any(|test| {
        test.assertions.iter().any(|assertion| {
            matches!(
                assertion.kind,
                OracleKind::ExactValue
                    | OracleKind::WholeObjectEquality
                    | OracleKind::RelationalCheck
                    | OracleKind::Snapshot
            ) && (super::reveal::contains_as_whole_word(&assertion.text, &probe.expression)
                || field_read
                    .as_deref()
                    .zip(owner_name)
                    .is_some_and(|(read, owner)| {
                        reads_owner_result_field(&test.body, &assertion.text, read, owner)
                    }))
                || pushed_literal_observed(test, assertion)
                || assigned_field_observed(test, assertion)
                // #6578: `assert_matches!(owner(..), Err(E::V { f: 0 }))`
                // pins the constructed variant field by a literal pattern.
                || owner_fn.is_some_and(|owner| {
                    // A `#[should_panic]` test passes when the pattern fails.
                    !test
                        .attrs
                        .iter()
                        .map(String::as_str)
                        .chain(std::iter::once(test.body.as_str()))
                        .any(|text| text.contains("should_panic"))
                        && super::variant_field_pattern::pattern_pins_constructed_field(
                        &super::variant_field_pattern::ConstructedField {
                            owner_body: &owner.body,
                            owner_start_line: owner.start_line,
                            owner_name: &owner.name,
                            probe_line: probe.location.line,
                            probe_expression: &probe.expression,
                        },
                        &test.body,
                        &assertion.text,
                        &|qualifier| {
                            match super::call_identity::shared_owner_call_identity(index, owner) {
                                Some(identity) => {
                                    identity.resolve_call(test, index, qualifier)
                                        == super::call_identity::CallTarget::Owner
                                }
                                // No identity: only a bare or crate-relative
                                // call the test file does not import from
                                // another crate, and only when no other
                                // production function shares the owner's
                                // name (the identity is also absent for
                                // layouts it cannot classify);
                                // `other::owner(..)` may name a foreign
                                // namesake.
                                None => {
                                    qualifier.iter().all(|segment| {
                                        matches!(segment.as_str(), "crate" | "self" | "super")
                                    }) && !index.files().get(&test.file).is_some_and(|facts| {
                                        let source = &facts.data().source;
                                        super::reveal::file_imports_foreign_callee_name(
                                            source,
                                            &owner.name,
                                            &index.package_names,
                                        ) || (qualifier.is_empty()
                                            && super::reveal::file_foreign_glob_defeats_bare_callee_name(
                                                source,
                                                &owner.name,
                                                &index.package_names,
                                            ))
                                    }) && index
                                        .functions()
                                        .iter()
                                        .filter(|function| {
                                            function.name == owner.name
                                                && !function.source_role.is_evidence_role()
                                        })
                                        .count()
                                        == 1
                                }
                            }
                        },
                        &|last| {
                            *variant_heads
                                .borrow_mut()
                                .entry(last.to_string())
                                .or_insert_with(|| {
                                    super::variant_field_pattern::production_literal_heads(
                                        index, last,
                                    )
                                })
                        },
                    )
                })
        })
    });
    if field_already_observed {
        return None;
    }

    Some(MissingDiscriminatorFact {
        value: probe.expression.clone(),
        reason: format!(
            "No field-value assertion observes the constructed field: {}",
            probe.expression
        ),
        flow_sink: flow_sinks
            .iter()
            .find(|sink| sink.kind == FlowSinkKind::StructField)
            .cloned(),
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    })
}

/// RIPR-SPEC-0228: the field path `probe`, a changed field assignment in
/// `owner`, leaves as the owner's last write
/// ([`super::propagation_witness::assigned_field_path`]); `self` methods
/// called after it resolve through `owner`'s inherent impl.
pub(in crate::analysis) fn assigned_field_of(
    owner: &FunctionSummary,
    probe: &Probe,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    let impl_type = super::builder_override::OwnerCall::from_symbol(&owner.id.0)
        .and_then(|call| call.impl_type());
    super::propagation_witness::assigned_field_path(
        owner.body.as_str(),
        owner.start_line,
        probe.location.line,
        &probe.expression,
        &|method| {
            impl_type.and_then(|impl_type| {
                super::builder_override::inherent_method_body(index, impl_type, method)
                    .map(str::to_string)
            })
        },
    )
}

/// RIPR-SPEC-0228, #11398: whether `assertion` confirms the changed write of
/// `self.<path>` in `owner`: an `assert_eq!` that reads the whole field from
/// the binding the test called `owner` on, after the call and under the
/// pushed-literal binding rules ([`pushed_collection_compared_whole`]). A
/// default-like expected value (`0`, `false`) cannot tell a deleted write
/// from a kept one. This is the one read rule for a field write: the diff
/// probe and the repository seam both ask it, so check and repair agree.
///
/// Only an owner that borrows its receiver (`&mut self`) writes the binding
/// the test reads afterwards. A by-value receiver (`self`, `mut self`, a
/// builder's `fn retries(mut self, n) -> Self`) writes a moved copy: for a
/// `Copy` type the test's binding keeps its old field value, so a read of it
/// never sees the write and confirms nothing.
pub(in crate::analysis) fn assigned_field_read_confirms(
    owner: &FunctionSummary,
    path: &str,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    owner_borrows_receiver(&owner.body)
        && !super::propagation_witness::assertion_expects_default_like(&assertion.text)
        && pushed_collection_compared_whole(owner, path, test, assertion, index)
        && !assertion_restates_seeded_field(test, path, assertion)
        && !test_file_declares_owner_type_namesake(owner, test, index)
}

/// #14407: a test outside the owner's file that declares (or aliases) a type
/// named like the owner's impl type, at any scope, may build its receiver from
/// that namesake and run the namesake's same-named method. The relation's
/// shadow check exempts a test file's own root, so this read rule refuses the
/// whole file by a text scan instead. A test in the owner's own file refuses
/// when that file declares, aliases or renames the name more than once (an
/// inline `mod tests` namesake). An owner without an impl type is unaffected.
/// Which type a test outside the owner's file binds by name is reveal's
/// question ([`test_binds_owner_type`]).
fn test_file_declares_owner_type_namesake(
    owner: &FunctionSummary,
    test: &TestSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let Some(impl_type) = super::builder_override::OwnerCall::from_symbol(&owner.id.0)
        .and_then(|call| call.impl_type())
    else {
        return false;
    };
    let Some(facts) = index.files().get(&test.file) else {
        // An unindexed test file cannot be shown free of a namesake.
        return true;
    };
    if test.file == owner.file {
        super::owner_pin::source_type_declaration_count(&facts.source, impl_type) > 1
    } else {
        super::owner_pin::source_declares_or_aliases_type(&facts.source, impl_type)
    }
}

/// #14407: whether `test` names the owner's impl type itself when it spells
/// the type's bare name or crate-qualified name, read by text and fail closed.
/// Reveal's short-field credit asks this; activation and the repository seam
/// do not.
///
/// - The owner's file must declare the name exactly once (no alias or
///   rename), before the owner, so a later inline-module namesake cannot be
///   the one declaration.
/// - The owner's `impl` is a top-level item of its file.
/// - Every `use` in the test's file that could bind the name must reach the
///   owner's type. A rename to the name refuses. In the owner's own file a
///   named import must spell `super::Name` or `crate::<owner module>::Name`;
///   elsewhere `krate::<owner module>::Name`, or `krate::Name` when the
///   library root names the owner's type
///   ([`super::related_tests::root_library_names_owner_type`]).
/// - A glob must be `super::*` or `crate::<owner module>::*` in the owner's
///   file, or `krate::*` elsewhere when the library root binds no other type
///   of the name. Any other glob refuses, in-crate ones included, since the
///   module it reaches may re-export another type of the name.
/// - A test in another file that imports neither the name nor a glob must
///   spell the name only path-qualified; a bare name there is another type.
pub(in crate::analysis) fn test_binds_owner_type(
    owner: &FunctionSummary,
    test: &TestSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let Some(impl_type) = super::builder_override::OwnerCall::from_symbol(&owner.id.0)
        .and_then(|call| call.impl_type())
    else {
        return false;
    };
    let Some(owner_facts) = index.files().get(&owner.file) else {
        return false;
    };
    if super::owner_pin::source_type_declaration_count(&owner_facts.source, impl_type) != 1
        || !super::owner_pin::source_declares_type_before_line(
            &owner_facts.source,
            impl_type,
            owner.start_line,
        )
    {
        return false;
    }
    // The owner's `impl` must be a top-level item of its file, so the file's
    // module path names it (an inline-module owner is not at that path).
    if !super::related_tests::owner_impl_is_top_level_item(index, owner) {
        return false;
    }
    let module = super::related_tests::indexed_library_module_path(index, &owner.file);
    let Some(test_facts) = index.files().get(&test.file) else {
        return false;
    };
    let same_file = test.file == owner.file;
    let krate = index.root_library_name.as_deref();
    if !same_file && (krate.is_none() || module.is_none()) {
        return false;
    }
    let root_names_owner =
        super::related_tests::root_library_names_owner_type(index, owner, impl_type);
    let joined = |head: &str| {
        module.as_ref().map(|module| {
            std::iter::once(head)
                .chain(module.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join("::")
        })
    };
    // In-crate spellings of the owner's module, and the external one (a
    // binary target's file has neither).
    let crate_module = joined("crate");
    let krate_module = krate.and_then(joined);
    let uses = super::reveal::flattened_use_paths(&test_facts.source);
    // Another file reaches the owner's type by a path or an import; with
    // neither, a bare name there is some other type (one a macro made).
    let binds_name = |item: &super::reveal::UsePath| {
        let path = item.path.trim_start_matches("::");
        path.ends_with("::*")
            || item
                .alias
                .as_deref()
                .unwrap_or_else(|| path.rsplit("::").next().unwrap_or(path))
                == impl_type
    };
    if !same_file && !uses.iter().any(binds_name) {
        let masked = crate::analysis::extract::mask_comments_and_strings(&test_facts.source);
        let qualified_only = super::owner_pin::whole_word_offsets(&masked, impl_type)
            .iter()
            .all(|offset| masked[..*offset].trim_end().ends_with("::"));
        if !qualified_only {
            return false;
        }
    }
    uses.iter().all(|item| {
        let path = item.path.trim_start_matches("::");
        if let Some(prefix) = path.strip_suffix("::*") {
            if same_file && (prefix == "super" || Some(prefix) == crate_module.as_deref()) {
                return true;
            }
            // Any other in-crate glob may reach a module that declares or
            // re-exports (`pub use dep::*;`) another type of the name.
            return !same_file
                && Some(prefix) == krate
                && (root_names_owner
                    || !super::related_tests::library_root_binds_type_name(index, impl_type));
        }
        let binding = item
            .alias
            .as_deref()
            .unwrap_or_else(|| path.rsplit("::").next().unwrap_or(path));
        if binding != impl_type {
            return true;
        }
        if item.alias.is_some() {
            return false;
        }
        let Some(parent) = path.strip_suffix(&format!("::{impl_type}")) else {
            return false;
        };
        if same_file {
            parent == "super" || Some(parent) == crate_module.as_deref()
        } else {
            Some(parent) == krate_module.as_deref() || (Some(parent) == krate && root_names_owner)
        }
    })
}

/// #14407: whether the field the assertion reads already held the expected
/// value before the owner ran, so deleting or changing the write may leave the
/// assertion passing. Before the read line, the binding's latest `let` struct
/// literal gives `path` that expected value (or shorthand, or `..base`, whose
/// value this scan cannot read), or a plain `binding.path = <expected>;`
/// assignment seeds it. An expected operand that cannot be told apart from
/// the read refuses too. A receiver built by a constructor (`Counter::new()`)
/// is not read: its field values stay a known limit.
fn assertion_restates_seeded_field(test: &TestSummary, path: &str, assertion: &OracleFact) -> bool {
    let Some(operands) = macro_arguments(&assertion.text) else {
        return true;
    };
    let compact = |text: &str| text.split_whitespace().collect::<String>();
    super::propagation_witness::assertion_whole_collection_equality(&assertion.text, path)
        .iter()
        .any(|read| {
            let prefix = format!("{}.", read.binding);
            let expected = operands
                .iter()
                .take(2)
                .map(|operand| compact(operand))
                .find(|operand| !operand.trim_start_matches(['&', '*']).starts_with(&prefix));
            let Some(expected) = expected else {
                return true;
            };
            binding_seeds_field(test, &read.binding, path, &expected, assertion.line)
        })
}

/// #14407: whether every binding the assertion reads the field `path` from
/// has a pre-call value of that field that reveal can read and tell apart
/// from the expected value. Before the read:
/// - the binding has exactly one `let`, initialized by a visible struct
///   literal that names `path` (a single field segment) with a plain literal;
/// - the assertion's expected operand is a plain literal that differs from
///   that seed by value (a `const`, a variable, another binding's field or an
///   expression such as `0 + 1` may equal the seed, so it refuses); and
/// - apart from that `let`, the binding appears only as the receiver of a
///   top-level `binding.<owner>(..)` statement, so nothing else (a setter, a
///   reassignment, `&mut binding`, an alias, `mem::replace`) can seed the
///   field before the owner runs.
///
/// A constructor, call or other initializer may already leave the expected
/// value in the field (`Counter::new()` building `Counter { n: 1 }`), so
/// reveal's assigned-field credit refuses it. Activation and the repository
/// seam do not ask this.
pub(in crate::analysis) fn assigned_field_seed_is_visible(
    test: &TestSummary,
    owner_name: &str,
    path: &str,
    written: Option<&str>,
    assertion: &OracleFact,
) -> bool {
    let reads =
        super::propagation_witness::assertion_whole_collection_equality(&assertion.text, path);
    let Some(operands) = macro_arguments(&assertion.text) else {
        return false;
    };
    let body = test.body.as_str();
    let end = body
        .split_inclusive('\n')
        .take(assertion.line.saturating_sub(test.start_line))
        .map(str::len)
        .sum::<usize>()
        .min(body.len());
    let Some(raw) = body.get(..end) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(raw);
    !owner_name.is_empty()
        && !path.contains('.')
        && !reads.is_empty()
        && reads.iter().all(|read| {
            let binding = read.binding.as_str();
            let prefix = format!("{binding}.");
            let mut others = operands.iter().take(2).filter(|operand| {
                !operand
                    .trim()
                    .trim_start_matches(['&', '*'])
                    .starts_with(&prefix)
            });
            let (Some(expected), None) = (others.next(), others.next()) else {
                return false;
            };
            super::related_tests::let_statement_count(&masked, binding) == 1
            && binding_mentioned_only_as_owner_receiver(&masked, binding, owner_name)
            && super::reveal::owner_call_binding_let_initializer(&masked, binding)
                .filter(|init| super::related_tests::initializer_is_struct_literal(init))
                .and_then(|init| {
                    let start = init.as_ptr() as usize - masked.as_ptr() as usize;
                    let open = start + init.find('{')?;
                    let close = start + init.rfind('}')?;
                    (close > open).then(|| raw.get(open + 1..close)).flatten()
                })
                .is_some_and(|fields| {
                    let fields = split_top_level_args(fields);
                    let mut seeds = fields.iter().filter_map(|field| {
                        field
                            .split_once(':')
                            .filter(|(name, _)| name.trim() == path)
                            .map(|(_, value)| value.trim())
                    });
                    // A float literal compares as `f64`, which may differ
                    // where the field's `f32` values are equal: refuse it.
                    let float_like = |text: &str| {
                        let text = text.trim();
                        text.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-')
                            && (text.contains('.')
                                || text.contains("f32")
                                || text.contains("f64")
                                || text.contains(['e', 'E']))
                    };
                    matches!(
                        (seeds.next(), seeds.next()),
                        (Some(seed), None)
                            if !float_like(seed)
                                && !float_like(expected)
                                && super::builder_override::literals_equal(seed, expected.trim())
                                    == Some(false)
                                // An expected literal that differs from the
                                // literal the owner writes fails with or
                                // without the write.
                                && written.is_none_or(|written| {
                                    super::builder_override::literals_equal(
                                        written,
                                        expected.trim(),
                                    ) != Some(false)
                                })
                    )
                })
        })
}

/// #14407: the right-hand side of the owner's plain assignment
/// `self.<path> = <value>;`, when its body holds exactly one such statement
/// (a compound `+=` write, or none, gives `None`).
pub(in crate::analysis) fn owner_plain_written_value(body: &str, path: &str) -> Option<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let mut values = super::owner_pin::whole_word_offsets(&masked, "self")
        .into_iter()
        .filter_map(|offset| {
            let after_self = offset + "self".len();
            let rest = masked.get(after_self..)?.strip_prefix('.')?;
            let raw_prefix = usize::from(rest.starts_with("r#")) * 2;
            let rest = &rest[raw_prefix..];
            let field = rest.strip_prefix(path)?;
            if field.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_') {
                return None;
            }
            let assign = field.trim_start();
            if !assign.starts_with('=') || assign.starts_with("==") {
                return None;
            }
            let value_start = masked.len() - assign.len() + 1;
            let value_end = value_start + masked.get(value_start..)?.find(';')?;
            body.get(value_start..value_end)
                .map(|value| value.trim().to_string())
        });
    match (values.next(), values.next()) {
        (Some(value), None) => Some(value),
        _ => None,
    }
}

/// #14407: whether the owner's body touches the receiver only through plain
/// field accesses and names the written field `path` exactly once (the
/// changed write). An earlier write of the same field (`self.n = 1;` before
/// the changed one), a `self` method call that may write it, or a bare `self`
/// that may alias it could already leave the asserted value when the changed
/// write is deleted, so reveal's assigned-field credit refuses those owners.
pub(in crate::analysis) fn owner_writes_field_only_at_probe(body: &str, path: &str) -> bool {
    if path.is_empty() || path.contains('.') {
        return false;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let Some(open) = masked.find('{') else {
        return false;
    };
    let block = &masked[open..];
    let mut field_mentions = 0usize;
    let plain = super::owner_pin::whole_word_offsets(block, "self")
        .into_iter()
        .all(|offset| {
            let Some(rest) = block[offset + "self".len()..].strip_prefix('.') else {
                return false;
            };
            // `self.r#n` is the field `n`.
            let rest = rest.strip_prefix("r#").unwrap_or(rest);
            let field_len = rest
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                .unwrap_or(rest.len());
            let (field, after) = rest.split_at(field_len);
            if field.is_empty() || after.trim_start().starts_with(['(', ':', '!']) {
                return false;
            }
            if field == path {
                field_mentions += 1;
            }
            true
        });
    plain && field_mentions == 1
}

/// #14407: whether every whole-word mention of `binding` in masked `text` is
/// either its `let` declaration or the receiver of a bare statement
/// `binding.<owner_name>(..);` (nothing chained after the call, which might
/// write the field through a returned `&mut Self`). Anything else may write
/// the field before the owner runs, so it refuses.
fn binding_mentioned_only_as_owner_receiver(text: &str, binding: &str, owner_name: &str) -> bool {
    let call = format!("{binding}.{owner_name}(");
    let bare_call = |rest: &str| {
        let Some(args) = rest.strip_prefix(&call) else {
            return false;
        };
        let mut depth = 1usize;
        for (at, ch) in args.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return args[at + 1..].trim_start().starts_with(';');
                    }
                }
                _ => {}
            }
        }
        false
    };
    super::owner_pin::whole_word_offsets(text, binding)
        .into_iter()
        .all(|offset| {
            let before = text[..offset].trim_end();
            let declared = before.ends_with("let")
                || before
                    .strip_suffix("mut")
                    .is_some_and(|rest| rest.trim_end().ends_with("let"));
            let before_char = text[..offset].chars().next_back();
            let qualified = before_char.is_some_and(|ch| ch == '.' || ch == ':');
            !qualified
                && (declared
                    || (bare_call(&text[offset..])
                        && (before.is_empty() || before.ends_with([';', '{', '}']))))
        })
}

/// Whether `test`'s body, before file line `read_line`, seeds `binding.path`
/// with `expected` (compact text) or with a value it cannot read; see
/// [`assertion_restates_seeded_field`].
fn binding_seeds_field(
    test: &TestSummary,
    binding: &str,
    path: &str,
    expected: &str,
    read_line: usize,
) -> bool {
    let body = test.body.as_str();
    let end = body
        .split_inclusive('\n')
        .take(read_line.saturating_sub(test.start_line))
        .map(str::len)
        .sum::<usize>()
        .min(body.len());
    let Some(raw) = body.get(..end) else {
        return true;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(raw);
    let compact = |text: &str| text.split_whitespace().collect::<String>();
    let same = |value: &str| {
        let value = compact(value);
        super::builder_override::literals_equal(&value, expected).unwrap_or(value == expected)
    };
    // The latest `let` initializer, located in masked code and read raw (the
    // masking keeps byte offsets), when it is a struct literal.
    let seeded_by_literal = super::reveal::owner_call_binding_let_initializer(&masked, binding)
        .and_then(|init| {
            let start = init.as_ptr() as usize - masked.as_ptr() as usize;
            let open = start + init.find('{')?;
            let close = start + init.rfind('}')?;
            (close > open).then(|| raw.get(open + 1..close)).flatten()
        })
        .is_some_and(|fields| {
            let first = path.split('.').next().unwrap_or(path);
            if first != path {
                // A nested path's seed sits inside a nested literal: refuse
                // when the expected value appears there at all.
                return compact(fields).contains(expected);
            }
            let fields = split_top_level_args(fields);
            let named = fields.iter().any(|field| {
                field
                    .split_once(':')
                    .map_or(field.trim(), |(name, _)| name.trim())
                    == path
            });
            fields.iter().any(|field| {
                let field = field.trim();
                if field.starts_with("..") {
                    return !named;
                }
                match field.split_once(':') {
                    Some((name, value)) => name.trim() == path && same(value),
                    None => field == path,
                }
            })
        });
    if seeded_by_literal {
        return true;
    }
    // A plain assignment `binding.path = <value>;` before the read.
    let place = format!("{binding}.{path}");
    masked.match_indices(&place).any(|(at, _)| {
        let before_ok = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_' || ch == '.'));
        let after = &masked[at + place.len()..];
        let rest = after.trim_start();
        let rhs_at = at + place.len() + (after.len() - rest.len()) + 1;
        before_ok
            && rest.starts_with('=')
            && !rest.starts_with("==")
            && masked[rhs_at..]
                .find(';')
                .and_then(|stop| raw.get(rhs_at..rhs_at + stop))
                .is_some_and(same)
    })
}

/// #11870: the one start policy for a changed field write that a related test
/// reads but does not check exactly. True only when, over `tests` (the
/// owner's related tests):
/// - the owner borrows its receiver (a by-value `self` writes a moved copy,
///   so no read of the test's binding can see the write);
/// - the owner and the changed `expression` name no type with a non-plain
///   `Drop` impl (a failed assertion may exit while unwinding, so an exact
///   assertion would not be a repair);
/// - no test is `#[ignore]`d or `#[should_panic]` (a strengthened one would
///   not run, or would pass by panicking before its read);
/// - no assertion confirms the write ([`assigned_field_read_confirms`]); a
///   confirmed write is already checked and has nothing to repair;
/// - a test that calls the owner directly has an assertion that reads the
///   written field from the binding it ran the owner on, as one side of a
///   relational check (`>`, `<`, `>=`, `<=`, `!=`) or `assert_ne!`, under
///   the confirming rule's binding guards ([`weak_assigned_field_read`]); and
/// - nothing else in any related test body can be the exact check these rules
///   do not place ([`test_body_may_check_field_elsewhere`]): any statement,
///   not only an assertion, that names the field or uses a weakly read
///   binding other than as the owner call or its declaration (a `let` alias,
///   a destructure, a helper call, a move, an `if`/`panic!` check).
///
/// `check` (the finding's class) and the seam's missing-discriminator fact
/// both ask this, so `ripr check` and `ripr repair` start the same gap. A
/// read the policy cannot place (a sibling field, another binding, a later
/// write, a getter, an equality or a bare boolean) starts nothing.
pub(in crate::analysis) fn assigned_field_weak_read_start(
    owner: &FunctionSummary,
    expression: &str,
    path: &str,
    tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    assigned_field_unchecked(owner, expression, path, tests, index, Placement::WeakRead)
}

/// RIPR-SPEC-0228 examples 3, 4 and 6 (#12771): whether the changed field
/// write is a placed gap for `check`'s class. The same policy as
/// [`assigned_field_weak_read_start`], except that a test may also read only
/// other declared fields of the binding it ran the owner on, directly or
/// through a getter that plainly returns one ([`sibling_field_read`]). Such a
/// test cannot observe the write, and every other guard still withholds when
/// anything else may read it. The repair start stays with the weak-read
/// policy alone: a sibling-only test holds no weak read of the field to
/// strengthen, like a test that reads nothing (`reachable_unrevealed`).
pub(in crate::analysis) fn assigned_field_gap_is_placed(
    owner: &FunctionSummary,
    expression: &str,
    path: &str,
    tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    assigned_field_unchecked(
        owner,
        expression,
        path,
        tests,
        index,
        Placement::WeakOrSibling,
    )
}

/// RIPR-SPEC-0228 example 5 and Decision 3 (#6485): whether every test that
/// runs the owner runs it once on a local binding and observes nothing
/// afterwards ([`runs_owner_and_reads_nothing`]), under the same owner,
/// attribute, owner-name-mention and `Drop` guards as
/// [`assigned_field_gap_is_placed`]. Such a write is `reachable_unrevealed`:
/// no reaching test holds even a weak read, so a file neighbour's assertion
/// on another field must not read as a weak discriminator. It is never a
/// repair start ([`assigned_field_weak_read_start`] stays with weak reads),
/// and a test that holds any assertion withholds it.
pub(in crate::analysis) fn assigned_field_is_unread(
    owner: &FunctionSummary,
    expression: &str,
    path: &str,
    tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    assigned_field_unchecked(owner, expression, path, tests, index, Placement::Unread)
}

/// Which reaching tests [`assigned_field_unchecked`] places.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// A weak relational or `assert_ne!` read of the field (the repair start).
    WeakRead,
    /// A weak read, or a read of only sibling fields (`check`'s gap class).
    WeakOrSibling,
    /// No read at all after one owner call (`reachable_unrevealed`).
    Unread,
}

fn assigned_field_unchecked(
    owner: &FunctionSummary,
    expression: &str,
    path: &str,
    tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
    placement: Placement,
) -> bool {
    let sibling_reads = placement == Placement::WeakOrSibling;
    if !owner_borrows_receiver(&owner.body)
        || path.is_empty()
        || tests.iter().any(|test| {
            super::gap_admission::is_ignored(test)
                || test.attrs.iter().any(|attr| attr.contains("should_panic"))
        })
        || macro_names_rebound(index, &["assert", "assert_ne"])
    {
        return false;
    }
    let Some(call) = super::builder_override::OwnerCall::from_symbol(&owner.id.0) else {
        return false;
    };
    // #11870: a non-public field is read only by a test that can name it.
    let mut reach = None;
    let mut weak = false;
    for test in tests {
        // Every test that runs the owner must itself be a placed weak read:
        // a test that reaches the owner another way (a helper, an alias, a
        // closure or a loop-held call that no read after it can confirm,
        // #6485), or that reads the write through a getter, `Display`, a
        // helper-held assertion or an `if`/`panic!` check, may be the exact
        // check these rules do not place.
        if !super::related_tests::owner_call_is_direct(test, owner, index) {
            return false;
        }
        if placement == Placement::Unread {
            if !runs_owner_and_reads_nothing(test, call.name(), path) {
                return false;
            }
            weak = true;
            continue;
        }
        // Pass one: the weak reads, as (assertion index, binding).
        let mut weak_reads: Vec<(usize, String)> = Vec::new();
        for (at, assertion) in test.assertions.iter().enumerate() {
            if assigned_field_read_confirms(owner, path, test, assertion, index) {
                return false;
            }
            if let Some(binding) =
                weak_assigned_field_read(owner, path, test, assertion).or_else(|| {
                    sibling_reads
                        .then(|| sibling_field_read(owner, path, test, assertion, index))
                        .flatten()
                })
            {
                weak_reads.push((at, binding));
            }
        }
        if weak_reads.is_empty() {
            return false;
        }
        if reach
            .get_or_insert_with(|| super::field_reach::declared_field_reach(owner, path, index))
            .is_some_and(|reach| {
                !super::field_reach::test_can_name_field(
                    reach,
                    owner.file.as_path(),
                    test.file.as_path(),
                )
            })
        {
            return false;
        }
        // Pass two: any other assertion that reads the written field or names
        // a binding it was weakly read from may be the exact check the rules
        // above do not place (`assert_eq!(c.count, 2)` after a relational
        // read, a getter, a compound condition), so it withholds the start.
        for (at, assertion) in test.assertions.iter().enumerate() {
            if weak_reads.iter().any(|(weak_at, _)| *weak_at == at) {
                continue;
            }
            let masked = crate::analysis::extract::mask_comments_and_strings(&assertion.text);
            if names_field_access(&masked, path)
                || weak_reads.iter().any(|(_, binding)| {
                    names_whole_ident(&masked, binding)
                        || names_format_capture(&assertion.text, binding)
                })
            {
                return false;
            }
        }
        // Pass three: the rest of the body, assertions or not.
        if test_body_may_check_field_elsewhere(test, &weak_reads, call.name(), path) {
            return false;
        }
        weak = true;
    }
    // No other mention of the owner's name anywhere in the index (another
    // test, a helper, a `macro_rules!` body, a doctest, production code, an
    // alias path, a method value, a turbofish call) than in the placed weak
    // reads: such a mention may be a runner that observes the write exactly,
    // which no relation or per-test rule places. A name shared with another
    // type only over-withholds.
    let mut placed: Vec<(&std::path::Path, usize)> = Vec::new();
    let mut in_placed = 0;
    for test in tests {
        if !placed.contains(&(test.file.as_path(), test.start_line)) {
            placed.push((test.file.as_path(), test.start_line));
            in_placed += super::field_reach::mentions_in(test.body.as_ref(), &owner.name);
        }
    }
    if weak && super::field_reach::owner_name_mentions(index, &owner.name) != in_placed {
        return false;
    }
    // The type walk is the costly check, so it runs last, only for a start
    // every cheaper rule allowed. The test's binding is the impl's `Self`
    // type, which a `&mut self` signature never names: ask about it
    // explicitly (an owner with no established impl type withholds).
    weak && !crate::analysis::test_grip_evidence::names_non_plain_drop_type(
        owner,
        &format!("{expression} Self"),
        index,
    )
}

/// RIPR-SPEC-0228 example 5 (#6485): whether `test` calls `owner_name` on one
/// owned local binding as its last statement and observes nothing. Fails
/// closed:
/// - the test holds no assertion fact and invokes no macro that could hide one
///   (`check!(..)`);
/// - the masked body names the written field `path` nowhere and spells
///   `.owner_name(` exactly once, on a plain binding, as a bare statement
///   whose result nothing consumes (`.unwrap()`, `.expect(..)` or `?` may
///   panic or return on a changed owner, which observes it);
/// - the call is an unconditional top-level statement of the test body (not
///   inside a loop, `if`, `match`, block or closure: `for _ in 0..0 {
///   stats.record() }` may never run), and nothing follows it but the test
///   fn's closing brace, so no later helper
///   call, move or read of any binding (`verify(&outer)` after
///   `let s = &mut outer; s.record()`) can observe the write;
/// - the binding has exactly one `let [mut]` declaration, with no reference
///   type annotation, initialized by an owned construction headed by a type
///   path (`Stats::default()`, `Stats { .. }`) that borrows nothing (`&`), so
///   the binding is not an alias of another local;
/// - the binding appears nowhere else, format captures included.
fn runs_owner_and_reads_nothing(test: &TestSummary, owner_name: &str, path: &str) -> bool {
    if !test.assertions.is_empty() || super::reach::invokes_opaque_macro(test.body.as_ref()) {
        return false;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(test.body.as_ref());
    if names_field_access(&masked, path) {
        return false;
    }
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let needle = format!(".{owner_name}(");
    let mut sites = masked.match_indices(&needle).map(|(at, _)| at);
    let (Some(dot), None) = (sites.next(), sites.next()) else {
        return false;
    };
    let before = &masked[..dot];
    let binding_start = before
        .char_indices()
        .rev()
        .find(|(_, ch)| !is_ident(*ch))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let binding = &before[binding_start..];
    if binding.is_empty()
        || binding.starts_with(|ch: char| ch.is_ascii_digit())
        || binding == "self"
        || !masked[..binding_start]
            .trim_end()
            .chars()
            .next_back()
            .is_none_or(|ch| matches!(ch, ';' | '{' | '}'))
        || !super::reveal::runs_unconditionally(&masked, binding_start)
    {
        return false;
    }
    let Some((call_end, false)) =
        super::reveal::call_statement_tail(&masked, binding_start, binding.len() + needle.len())
    else {
        return false;
    };
    // Only the test fn's own closing brace may follow: a `}` of a loop, `if`
    // or block around the call would mean the call may not run.
    if masked[call_end..].trim() != "}" {
        return false;
    }
    // Every whole-word `let [mut] binding` declaration, as (start, end of
    // the head).
    let mut declarations = Vec::new();
    for head in [format!("let mut {binding}"), format!("let {binding}")] {
        for (at, _) in masked.match_indices(&head) {
            let end = at + head.len();
            let starts_word = !masked[..at].chars().next_back().is_some_and(is_ident);
            if starts_word && !masked[end..].chars().next().is_some_and(is_ident) {
                declarations.push((at, end));
            }
        }
    }
    let [(declared_at, head_end)] = declarations[..] else {
        return false;
    };
    let Some(statement_len) = masked[head_end..].find(';') else {
        return false;
    };
    let declaration = &masked[head_end..head_end + statement_len];
    let Some((annotation, initializer)) = declaration.split_once('=') else {
        return false;
    };
    let initializer = initializer.trim();
    if annotation.contains('&')
        || initializer.contains('&')
        || !initializer.starts_with(|ch: char| ch.is_ascii_uppercase())
        || !initializer.contains(['(', '{'])
    {
        return false;
    }
    let mut rest = masked.clone();
    rest.replace_range(
        binding_start..dot + needle.len(),
        &" ".repeat(dot + needle.len() - binding_start),
    );
    rest.replace_range(declared_at..head_end, &" ".repeat(head_end - declared_at));
    !names_whole_ident(&rest, binding) && !names_format_capture(test.body.as_ref(), binding)
}

/// Whether `test`'s body, with the weak-read assertions (`weak_reads`) cut
/// out, still names the written field `path` or uses a weakly read binding
/// anywhere but as the owner call `<binding>.<owner>(` or its declaration
/// `let [mut] <binding>`. Such a statement may check the field exactly
/// without being an assertion fact (`let n = c.count; assert_eq!(n, 2)`,
/// `verify(&c)`, `let Counter { count, .. } = c`, `let r = &c.count`,
/// `if c.count != 2 { panic!() }`). A weak assertion whose text cannot be
/// found in the body withholds (fail closed).
fn test_body_may_check_field_elsewhere(
    test: &TestSummary,
    weak_reads: &[(usize, String)],
    owner_name: &str,
    path: &str,
) -> bool {
    let mut rest = crate::analysis::extract::mask_comments_and_strings(test.body.as_ref());
    for (at, _) in weak_reads {
        let Some(assertion) = test.assertions.get(*at) else {
            return true;
        };
        let masked = crate::analysis::extract::mask_comments_and_strings(&assertion.text);
        let text = masked.trim();
        let text = text.strip_suffix(';').unwrap_or(text).trim_end();
        if text.is_empty() || !rest.contains(text) {
            return true;
        }
        rest = rest.replacen(text, " ", 1);
    }
    if names_field_access(&rest, path) {
        return true;
    }
    let mut bindings: Vec<&str> = weak_reads.iter().map(|(_, b)| b.as_str()).collect();
    bindings.sort_unstable();
    bindings.dedup();
    bindings.into_iter().any(|binding| {
        let mut rest = rest.replace(&format!("{binding}.{owner_name}("), " (");
        for head in [format!("let mut {binding}"), format!("let {binding}")] {
            while let Some(at) = rest.find(&head) {
                let end = at + head.len();
                let boundary = rest[end..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'));
                if boundary {
                    rest.replace_range(at..end, " ");
                } else {
                    break;
                }
            }
        }
        names_whole_ident(&rest, binding) || names_format_capture(test.body.as_ref(), binding)
    })
}

/// Whether `masked` names `ident` as a whole identifier.
fn names_whole_ident(masked: &str, ident: &str) -> bool {
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    masked.match_indices(ident).any(|(at, name)| {
        !masked[..at].chars().next_back().is_some_and(is_ident)
            && !masked[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_ident)
    })
}

/// Whether `masked` accesses a field named `path` (`<expr>.path`, not a
/// longer name); whitespace after the dot (`c. count`, a line break) counts.
fn names_field_access(masked: &str, path: &str) -> bool {
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    masked.match_indices('.').any(|(at, _)| {
        let after = masked[at + 1..].trim_start();
        after
            .strip_prefix(path)
            .is_some_and(|tail| !tail.chars().next().is_some_and(is_ident))
    })
}

/// Whether the unmasked `raw` text may capture `ident` inline in a format
/// string (`{c}`, `{c:?}`, `{c :?}`, `{c }`, `{c:>10}`, `{c.field}`, or a
/// `\`-newline continuation inside the string), which masking removes. Fails
/// closed: `{` + `ident` followed by anything but an identifier character
/// counts, comments included.
fn names_format_capture(raw: &str, ident: &str) -> bool {
    let needle = format!("{{{ident}");
    raw.match_indices(&needle).any(|(at, name)| {
        raw[at + name.len()..]
            .chars()
            .next()
            .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'))
    })
}

/// The binding `assertion` reads `<binding>.<path>` from as one whole side of a
/// relational check or an `assert_ne!`, against a side that does not name the
/// binding, after the test ran the owner on that binding and under the same
/// binding guards the confirming read uses.
fn weak_assigned_field_read(
    owner: &FunctionSummary,
    path: &str,
    test: &TestSummary,
    assertion: &OracleFact,
) -> Option<String> {
    let call = super::builder_override::OwnerCall::from_symbol(&owner.id.0)?;
    let masked = crate::analysis::extract::mask_comments_and_strings(&assertion.text);
    let (binding, other) = weak_read_sides(masked.trim(), path)?;
    (!names_whole_ident(other, &binding)
        && !super::reveal::owner_called_on_other_receiver(&test.body, &binding, call.name())
        && super::reveal::owner_call_precedes_read(
            &test.body,
            test.start_line,
            &binding,
            call.name(),
            assertion.line,
            call.impl_type(),
        )
        && super::reveal::binding_untouched_after_owner_call(
            &test.body,
            test.start_line,
            &binding,
            call.name(),
            assertion.line,
        ))
    .then_some(binding)
}

/// RIPR-SPEC-0228 example 4 (#12771): the binding `assertion` reads only
/// other fields of, after the test ran the owner on it. Every member access
/// in the masked assertion must be on that one bare binding, and each must be
/// either a plain field `<binding>.g` or a getter `<binding>.m()` that
/// [`getter_plainly_reads`](super::builder_override::getter_plainly_reads)
/// resolves to a field `g`, where `g` is declared on the owner's impl type and
/// is not the written field `path` (nor a projection of it). The binding
/// appears nowhere else in the assertion (`&c`, `c.clone()`), the test calls
/// the owner on it exactly once, and the confirming rule's binding guards
/// hold. Such a read cannot observe the
/// write, so it places a test for [`assigned_field_gap_is_placed`]: the rest
/// of that policy still withholds when anything
/// else in the test may read `path`. Any other shape (a method on another
/// local, a chained projection, a computed getter, an unknown field) is
/// unplaced, so it fails closed.
fn sibling_field_read(
    owner: &FunctionSummary,
    path: &str,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    let call = super::builder_override::OwnerCall::from_symbol(&owner.id.0)?;
    let impl_type = call.impl_type()?;
    let root = path.split('.').next().filter(|root| !root.is_empty())?;
    let masked = crate::analysis::extract::mask_comments_and_strings(&assertion.text);
    let text = masked.trim();
    let (name, _) = text.split_once('!')?;
    if !matches!(name.trim(), "assert_eq" | "assert_ne" | "assert")
        || macro_names_rebound(index, &["assert", "assert_eq", "assert_ne"])
    {
        return None;
    }
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut binding: Option<&str> = None;
    let mut accesses = 0usize;
    for (dot, _) in text.match_indices('.') {
        let before = &text[..dot];
        let receiver_start = before
            .char_indices()
            .rev()
            .take_while(|(_, ch)| is_ident(*ch))
            .last()
            .map(|(at, _)| at)?;
        let receiver = &before[receiver_start..];
        let preceded = before[..receiver_start].chars().next_back();
        if receiver.is_empty()
            || receiver.starts_with(|ch: char| ch.is_ascii_digit())
            || preceded.is_some_and(|ch| is_ident(ch) || ch == '.' || ch == ':')
        {
            return None;
        }
        if binding.is_some_and(|known| known != receiver) {
            return None;
        }
        binding = Some(receiver);
        let after = &text[dot + 1..];
        let member_len = after.find(|ch: char| !is_ident(ch)).unwrap_or(after.len());
        let member = &after[..member_len];
        let tail = &after[member_len..];
        if member.is_empty() || member.starts_with(|ch: char| ch.is_ascii_digit()) {
            return None;
        }
        let field = if let Some(rest) = tail.strip_prefix("()") {
            if rest.trim_start().starts_with(['.', '[', '?']) {
                return None;
            }
            getter_field(index, impl_type, member)?
        } else {
            if tail.trim_start().starts_with(['.', '[', '(', '?']) {
                return None;
            }
            member.to_string()
        };
        // The only refusal of the written field in a placed assertion: the
        // shared guards skip a placed assertion, so a `.<root>` access here
        // (`c.n + c.m`) or a getter that returns it must decline. A getter
        // named after the field that returns another (`c.count()` reading
        // `self.other`) is a sibling read.
        if field == root || super::field_reach::declared_field_reach(owner, &field, index).is_none()
        {
            return None;
        }
        accesses += 1;
    }
    let binding = binding?;
    // Every mention of the binding is one of the member accesses above.
    if accesses == 0
        || text
            .match_indices(binding)
            .filter(|(at, _)| {
                !text[..*at].chars().next_back().is_some_and(is_ident)
                    && !text[at + binding.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_ident)
            })
            .count()
            != accesses
        || names_format_capture(&assertion.text, binding)
    {
        return None;
    }
    // One owner call on the binding: a second run can carry the first
    // write into a sibling (`self.m = self.count; self.count += 1;` run
    // twice leaves the written value in `m`), so the read could observe it.
    let body = crate::analysis::extract::mask_comments_and_strings(test.body.as_ref());
    let call_text = format!("{binding}.{}(", call.name());
    if body
        .match_indices(&call_text)
        .filter(|(at, _)| !body[..*at].chars().next_back().is_some_and(is_ident))
        .count()
        != 1
    {
        return None;
    }
    let binding = binding.to_string();
    (!super::reveal::owner_called_on_other_receiver(&test.body, &binding, call.name())
        && super::reveal::owner_call_precedes_read(
            &test.body,
            test.start_line,
            &binding,
            call.name(),
            assertion.line,
            call.impl_type(),
        )
        && super::reveal::binding_untouched_after_owner_call(
            &test.body,
            test.start_line,
            &binding,
            call.name(),
            assertion.line,
        ))
    .then_some(binding)
}

/// The field a getter `<impl_type>::<getter>(&self)` plainly returns
/// (`self.g`, `&self.g`, a clone of it; see
/// [`getter_plainly_reads`](super::builder_override::getter_plainly_reads)).
fn getter_field(
    index: &crate::analysis::rust_index::RustIndex,
    impl_type: &str,
    getter: &str,
) -> Option<String> {
    let body = super::builder_override::inherent_method_body(index, impl_type, getter)?;
    let at = body.rfind("self.")?;
    let rest = &body[at + "self.".len()..];
    let len = rest
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(rest.len());
    let field = &rest[..len];
    (!field.is_empty()
        && super::builder_override::getter_plainly_reads(index, impl_type, getter, field))
    .then(|| field.to_string())
}

/// The binding whose field `path` the masked assertion reads as one whole
/// side of a relational check, and the other side's text.
fn weak_read_sides<'a>(masked: &'a str, path: &str) -> Option<(String, &'a str)> {
    let side_binding = |side: &str| -> Option<String> {
        let (binding, field) = side.trim().split_once('.')?;
        let bare = !binding.is_empty()
            && binding
                .chars()
                .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
            && !binding.starts_with(|ch: char| ch.is_ascii_digit());
        (bare && field == path).then(|| binding.to_string())
    };
    let (name, rest) = masked.split_once('!')?;
    let call = rest.trim();
    let call = call.strip_suffix(';').unwrap_or(call);
    let args = super::reveal::macro_arguments(call);
    match name.trim() {
        "assert_ne" => {
            let [left, right, ..] = args.as_slice() else {
                return None;
            };
            side_binding(left)
                .map(|binding| (binding, *right))
                .or_else(|| side_binding(right).map(|binding| (binding, *left)))
        }
        "assert" => {
            let subject = *args.first()?;
            if ["&&", "||", "==", "=>", "->", "::<", "|", "?", "{", "["]
                .iter()
                .any(|token| subject.contains(token))
            {
                return None;
            }
            let mut operator = None;
            let bytes = subject.as_bytes();
            let mut at = 0;
            while at < bytes.len() {
                let two = subject.get(at..at + 2);
                let (len, found) = match (two, bytes[at]) {
                    (Some(">=" | "<=" | "!="), _) => (2, true),
                    (_, b'>' | b'<') => (1, true),
                    _ => (1, false),
                };
                if found {
                    if operator.is_some() {
                        return None;
                    }
                    operator = Some((at, len));
                }
                at += len;
            }
            let (at, len) = operator?;
            let (left, right) = (&subject[..at], &subject[at + len..]);
            side_binding(left)
                .map(|binding| (binding, right))
                .or_else(|| side_binding(right).map(|binding| (binding, left)))
        }
        _ => None,
    }
}

/// Whether the method whose source starts `body` takes its receiver by
/// reference: `&self`, `&mut self`, `&'a mut self`, `self: &Self` or
/// `self: &mut Self`. Anything else, including a signature that cannot be
/// read, is not a borrow (fail closed).
pub(in crate::analysis) fn owner_borrows_receiver(body: &str) -> bool {
    owner_receiver_borrow(body) == Some(true)
}

/// How the method whose source starts `body` takes its receiver, when that is
/// established: `Some(true)` for a reference receiver, `Some(false)` for a
/// plain by-value `self` / `mut self`, and `None` when the signature cannot
/// be read, has no receiver, or types it (`self: Box<Self>`). Guidance that
/// names a value to assert on is worded from `Some` only (#12061).
pub(in crate::analysis) fn owner_receiver_borrow(body: &str) -> Option<bool> {
    // Attributes (`#[inline(always)]`) may precede the item: read the
    // parameter list after the `fn` keyword. Its `(` is the first one outside
    // the generic list, since a bound such as `F: Fn(u32) -> u32` holds
    // parentheses of its own.
    let at = body.find("fn ")?;
    let mut depth = 0usize;
    let mut prev = '\0';
    let mut open = None;
    for (idx, ch) in body[at..].char_indices() {
        match ch {
            '<' => depth += 1,
            '>' if prev != '-' => depth = depth.saturating_sub(1),
            '(' if depth == 0 => {
                open = Some(at + idx);
                break;
            }
            _ => {}
        }
        prev = ch;
    }
    let params = &body[open? + 1..];
    let first = params
        .find([',', ')'])
        .map_or(params, |end| &params[..end])
        .trim();
    if let Some(typed) = first.strip_prefix("self") {
        let typed = typed.trim_start();
        return match typed.strip_prefix(':') {
            // `self: &Self` / `self: &mut Self` borrow; `self: Box<Self>` and
            // other typed receivers are not established either way.
            Some(ty) => ty.trim_start().starts_with('&').then_some(true),
            None if typed.is_empty() => Some(false),
            None => None,
        };
    }
    if first.starts_with('&') {
        let after = first.trim_start_matches('&').trim_start();
        let after = after.strip_prefix('\'').map_or(after, |lifetime| {
            lifetime
                .trim_start_matches(|c: char| c.is_alphanumeric() || c == '_')
                .trim_start()
        });
        // `mut` is a token followed by any Rust whitespace, newlines included.
        let after = after
            .strip_prefix("mut")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map_or(after, str::trim_start);
        return (after == "self").then_some(true);
    }
    // `mut self` is a by-value receiver; any other first parameter means the
    // function has no receiver at all.
    (first == "mut self"
        || first
            .strip_prefix("mut")
            .is_some_and(|r| r.trim_start() == "self"))
    .then_some(false)
}

/// #7131: the field collection path (`lines` for `self.lines.push(Line {
/// sku: .. })`) the owner pushes the probe's literal onto, if the placement
/// is one `pushed_literal_collection_path` accepts.
pub(in crate::analysis) fn pushed_literal_path(
    owner: &FunctionSummary,
    probe: &Probe,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    let impl_type = super::builder_override::OwnerCall::from_symbol(&owner.id.0)
        .and_then(|call| call.impl_type());
    let site = super::propagation_witness::pushed_literal_site(
        owner.body.as_str(),
        owner.start_line,
        probe.location.line,
        &probe.expression,
        &|method| {
            impl_type.and_then(|impl_type| {
                super::builder_override::inherent_method_body(index, impl_type, method)
                    .map(str::to_string)
            })
        },
    )?;
    // A hand-written `PartialEq` may ignore the pushed field, so the whole
    // collection equality that confirms it is not evidence for it.
    (!super::custom_eq::pushed_element_may_compare_leniently(&site.literal, index))
        .then_some(site.path)
}

/// #7131: whether `assertion` compares the whole field collection `path`
/// that `owner` pushes onto, read from the binding the test called `owner`
/// on, after that call and with nothing between that may write through the
/// binding, directly or through an inherent getter whose body returns the
/// field. The test must call `owner` on nothing but that binding and must
/// not copy the binding between its owner calls and the read
/// (`binding_untouched_after_owner_call`), since another value built through
/// the owner, or a snapshot, may carry the same changed value into the other
/// operand.
pub(in crate::analysis) fn pushed_collection_compared_whole(
    owner: &FunctionSummary,
    path: &str,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let Some(call) = super::builder_override::OwnerCall::from_symbol(&owner.id.0) else {
        return false;
    };
    // #14407: an integration test may build the receiver as
    // `krate::Ty { .. }` through the owner's own, unshadowed library name.
    let own_crate = std::cell::OnceCell::new();
    super::propagation_witness::assertion_whole_collection_equality(&assertion.text, path)
        .into_iter()
        .any(|read| {
            !super::reveal::owner_called_on_other_receiver(&test.body, &read.binding, call.name())
                && super::reveal::owner_call_precedes_read_in_crate(
                    &test.body,
                    test.start_line,
                    &read.binding,
                    call.name(),
                    assertion.line,
                    call.impl_type(),
                    *own_crate.get_or_init(|| {
                        super::related_tests::own_crate_qualifier(index, test, owner)
                    }),
                )
                && super::reveal::binding_untouched_after_owner_call(
                    &test.body,
                    test.start_line,
                    &read.binding,
                    call.name(),
                    assertion.line,
                )
                && read.getter.as_deref().is_none_or(|getter| {
                    call.impl_type().is_some_and(|impl_type| {
                        super::builder_override::getter_plainly_reads(
                            index, impl_type, getter, path,
                        )
                    })
                })
        })
}

/// The field a struct-literal initializer line constructs: `retries: 1,` and
/// the shorthand `retries,` both name `retries`. `None` for anything that is
/// not a plain `ident: value` or `ident` initializer.
fn constructed_field_name(expression: &str) -> Option<&str> {
    let trimmed = expression.trim().trim_end_matches(',').trim();
    let name = match trimmed.find(':') {
        Some(colon) if trimmed[colon..].starts_with("::") => return None,
        Some(colon) => trimmed[..colon].trim(),
        None => trimmed,
    };
    let mut chars = name.chars();
    let starts_ident = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    (starts_ident && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')).then_some(name)
}

/// Whether `ch` continues a Rust identifier: Unicode `XID_Continue` (which
/// includes combining marks, so decomposed `a\u{301}r` is one name) plus `_`.
fn is_ident_char(ch: char) -> bool {
    ch == '_' || unicode_ident::is_xid_continue(ch)
}

/// Whether `assertion` reads `read` (`.field`) on a value the test got from
/// calling `owner`: a direct `owner(..).field` chain, or a receiver the test
/// body binds with `let [mut] recv = ..owner(..)..;`.
///
/// A read inside a struct literal's braces (`assert_eq!(c, Config { retries:
/// c.retries, .. })`) copies the owner's value into the expected side, so
/// the comparison cannot fail on it: it observes nothing (RIPR-SPEC-0225
/// acceptance example 12). Any unclosed `{` before the read refuses it, a
/// block or closure body too: that fails closed to a gap. So does a read in
/// an `assert_eq!`/`assert_ne!` operand whose other operand is the whole
/// result (`assert_eq!(c, Config::new(c.retries))`).
fn reads_owner_result_field(body: &str, assertion: &str, read: &str, owner: &str) -> bool {
    owner_result_field_read(body, assertion, read, owner, None)
}

/// Whether every read of `read` (`.field`) among the compared operands of
/// `assertion` is on a local that the test body shows holds a value it
/// built without `owner` (#16551): a struct literal or default bound by a
/// `let`, a loop or pattern binder of such a value shadowing the owner's
/// binding, a reassignment or `mem::replace` with one, or a fresh write of
/// the field itself ([`Holding::Foreign`]). A read on a call chain, an
/// index, or a local whose value ripr cannot follow (a helper's result, a
/// closure parameter, a tuple pattern) is not shown foreign, so it keeps
/// whatever credit the read already had.
pub(super) fn field_read_known_foreign(
    body: &str,
    assertion: &str,
    read: &str,
    owner: &str,
) -> bool {
    let owner_call = format!("{owner}(");
    let masked = crate::analysis::extract::mask_comments_and_strings(assertion);
    let compared_end = compared_operands_end(assertion).unwrap_or(masked.len());
    let mut reads = masked
        .match_indices(read)
        .filter(|(start, matched)| {
            let after = &masked[start + matched.len()..];
            *start < compared_end
                && !after.starts_with(is_ident_char)
                && !after.trim_start().starts_with(['(', ':'])
        })
        .peekable();
    if reads.peek().is_none() {
        return false;
    }
    reads.all(|(start, _)| {
        let before = &masked[..start];
        let receiver_start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| !is_ident_char(*ch))
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        let receiver = &before[receiver_start..];
        !receiver.is_empty()
            && !receiver.starts_with(|ch: char| ch.is_ascii_digit())
            && !before[..receiver_start].trim_end().ends_with(['.', ':'])
            && receiver_holding(body, assertion, receiver, &read[1..], &owner_call)
                == Holding::Foreign
    })
}

/// What `receiver` holds where the one occurrence of `assertion` in `body`
/// reads `field` on it: its nearest visible `let` sets the value (a fresh
/// write of `field` after it makes the field foreign), and
/// [`holding_after`] follows it to the assertion. No such `let` is
/// [`Holding::Unknown`].
fn receiver_holding(
    body: &str,
    assertion: &str,
    receiver: &str,
    field: &str,
    owner_call: &str,
) -> Holding {
    let mut found = body.match_indices(assertion).map(|(index, _)| index);
    let (Some(position), None) = (found.next(), found.next()) else {
        return Holding::Unknown;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let Some(prefix) = masked.get(..position) else {
        return Holding::Unknown;
    };
    let tainted = receiver_derived_bindings(prefix, receiver, owner_call);
    let fresh = |value: &str| {
        !mentions_ident(value, receiver)
            && !tainted.iter().any(|name| mentions_ident(value, name))
            && !value.contains(owner_call)
    };
    let derived = |value: &str| !fresh(value);
    let Some((start, initializer)) = receiver_lets(prefix, receiver)
        .into_iter()
        .rev()
        .find(|(start, _)| visible_at(prefix, *start))
    else {
        return Holding::Unknown;
    };
    if field_assigned(prefix, start, receiver, field, &fresh) {
        return Holding::Foreign;
    }
    holding_after(
        prefix,
        start,
        receiver,
        value_holding(initializer, &derived),
        &fresh,
    )
}

/// [`reads_owner_result_field`] held to what can fail the assertion, for a
/// changed field too short to tokenize (#15274), where this read is the only
/// confirmation:
///
/// - a method call of the field's name (`.y()`, `.y::<T>()`) is refused:
///   nothing reads that method's body here, so a `y()` returning a constant
///   would confirm a field it never reads, and a getter of a short field
///   stays unconfirmed;
/// - only the compared operands count (the first two of `assert_eq!` /
///   `assert_ne!`, the condition of `assert!`); a read in the failure message
///   never fails the test, and any other assertion form refuses;
/// - a bound receiver must still hold the owner's result at the assertion:
///   its latest `let` before the assertion binds from the owner call, so
///   `let p = Point::default();` after `let p = origin_shift(3);` refuses,
///   and an assertion not found exactly once in `body` refuses.
pub(super) fn reads_owner_result_field_value(
    body: &str,
    assertion: &str,
    read: &str,
    owner: &str,
) -> bool {
    let Some(compared_end) = compared_operands_end(assertion) else {
        return false;
    };
    owner_result_field_read(
        body,
        assertion,
        read,
        owner,
        Some(ValueRead { compared_end }),
    )
}

/// The strict reading of [`reads_owner_result_field_value`].
#[derive(Clone, Copy)]
struct ValueRead {
    /// Byte offset in the assertion where its compared operands end.
    compared_end: usize,
}

/// Where the compared operands of `assertion` end: after the second
/// top-level argument of `assert_eq!`/`assert_ne!` (and their `debug_`
/// forms), after the first of `assert!`/`debug_assert!`. Strings and
/// comments are masked so a comma inside a message never splits. `None` for
/// any other form or an unbalanced argument list.
fn compared_operands_end(assertion: &str) -> Option<usize> {
    let masked = crate::analysis::extract::mask_comments_and_strings(assertion);
    let bang = masked.find('!')?;
    let name = masked[..bang].trim();
    let compared = match name {
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        "assert" | "debug_assert" => 1,
        _ => return None,
    };
    let open = bang + 1 + masked[bang + 1..].find(|ch: char| !ch.is_whitespace())?;
    if masked.as_bytes().get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 0_usize;
    let mut seen = 0_usize;
    for (at, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            b',' if depth == 1 => {
                seen += 1;
                if seen == compared {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

fn owner_result_field_read(
    body: &str,
    assertion: &str,
    read: &str,
    owner: &str,
    value: Option<ValueRead>,
) -> bool {
    let is_ident = is_ident_char;
    let owner_call = format!("{owner}(");
    let masked = crate::analysis::extract::mask_comments_and_strings(assertion);
    assertion.match_indices(read).any(|(start, matched)| {
        if value.is_some_and(|value| start >= value.compared_end) {
            return false;
        }
        let braces = masked.get(..start).unwrap_or_default();
        if braces.matches('{').count() > braces.matches('}').count()
            || read_feeds_whole_result_comparison(body, assertion, &masked, start, owner)
        {
            return false;
        }
        let after = &assertion[start + matched.len()..];
        if after.chars().next().is_some_and(is_ident) {
            return false;
        }
        let after = after.trim_start();
        if value.is_some() && (after.starts_with('(') || after.starts_with("::")) {
            return false;
        }
        let before = &assertion[..start];
        if before.ends_with(')') {
            return call_before_is_owner(before, owner);
        }
        // Step past the whole non-identifier character: `index + 1` lands
        // inside a multi-byte one (a CJK path in a preceding string) and
        // panics the slice.
        let receiver_start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| !is_ident(*ch))
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        let receiver = &before[receiver_start..];
        !receiver.is_empty()
            && binds_from_owner_call(body, receiver, &owner_call)
            && (value.is_none()
                || latest_binding_is_owner_call(body, assertion, receiver, &owner_call))
            && !field_overwritten_before(body, assertion, receiver, &read[1..], &owner_call)
    })
}

/// Whether `receiver` still holds the owner's result where the one
/// occurrence of `assertion` in `body` reads it. Fails closed on anything it
/// cannot follow; comments and strings are masked:
///
/// - the latest `let receiver[: T] = ..` before the assertion must not be
///   `mut` (a reassignment, `std::mem::replace(&mut p, ..)` or a `&mut self`
///   method can replace the value without a `let` or a field write);
/// - its initializer must be exactly the owner call, optionally path
///   qualified and followed by `?` (`if c { owner(..) } else { .. }` or
///   `owner(..).other()` may hold another value);
/// - between that `let` and the assertion, every mention of `receiver` must
///   be a `receiver.` access: a `for receiver in`, a pattern
///   `let (receiver, _)`, a closure or match-arm binding of the name shadows
///   it.
fn latest_binding_is_owner_call(
    body: &str,
    assertion: &str,
    receiver: &str,
    owner_call: &str,
) -> bool {
    let mut found = body.match_indices(assertion).map(|(index, _)| index);
    let (Some(at), None) = (found.next(), found.next()) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(&body[..at]);
    // (mutable, initializer, offset where the statement ends)
    let mut latest: Option<(bool, &str, usize)> = None;
    for (start, _) in masked.match_indices("let ") {
        if masked[..start]
            .chars()
            .next_back()
            .is_some_and(is_ident_char)
        {
            continue;
        }
        let rest = masked[start + 4..].trim_start();
        let (mutable, rest) = match rest.strip_prefix("mut ") {
            Some(rest) => (true, rest.trim_start()),
            None => (false, rest),
        };
        let Some(after) = rest.strip_prefix(receiver) else {
            continue;
        };
        if after.chars().next().is_some_and(is_ident_char) {
            continue;
        }
        let statement = after.split(';').next().unwrap_or_default();
        let statement_end = masked.len() - after.len() + statement.len();
        let initializer = statement.split_once('=').map_or("", |(_, init)| init);
        latest = Some((mutable, initializer, statement_end));
    }
    let Some((false, initializer, statement_end)) = latest else {
        return false;
    };
    is_exact_owner_call(initializer, owner_call)
        && only_field_accesses(&masked[statement_end..], receiver)
}

/// Whether `text` is one call `[path::]owner(..)`, optionally followed by
/// `?`, and nothing else.
fn is_exact_owner_call(text: &str, owner_call: &str) -> bool {
    let text = text.trim();
    let Some(call_at) = text.find(owner_call) else {
        return false;
    };
    let path = &text[..call_at];
    if !(path.is_empty()
        || path.ends_with("::") && path.chars().all(|ch| ch == ':' || is_ident_char(ch)))
    {
        return false;
    }
    let open = call_at + owner_call.len() - 1;
    let mut depth = 0_usize;
    for (offset, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
                if depth == 0 {
                    let tail = text[offset + 1..].trim();
                    return tail.is_empty() || tail == "?";
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether every whole-word mention of `receiver` in `text` is followed by
/// `.` (a field or method access on it) and not preceded by `.` or `::`.
fn only_field_accesses(text: &str, receiver: &str) -> bool {
    text.match_indices(receiver).all(|(start, _)| {
        let before = &text[..start];
        let after = &text[start + receiver.len()..];
        if before.chars().next_back().is_some_and(is_ident_char)
            || after.chars().next().is_some_and(is_ident_char)
        {
            return true;
        }
        let before = before.trim_end();
        !before.ends_with('.') && !before.ends_with("::") && after.trim_start().starts_with('.')
    })
}

/// Whether the owner's value of `field` no longer sits in `receiver` where
/// `assertion` reads it (RIPR-SPEC-0005: field credit holds only before
/// shadow or field overwrite). Comments and strings are masked, and only a
/// `let` or assignment in the assertion's own block or an enclosing one
/// counts. Walking back from the assertion, the nearest visible
/// `let receiver` that sets `field` in a struct literal to a value not read
/// from the receiver (`let q = Quote { total: 99, ..q };`) overwrites it; a
/// struct update that leaves `field` to its `..receiver` base passes it
/// through; and a visible `receiver.field = value` after the owner binding
/// overwrites it. Anything else, including an assertion that is not found
/// exactly once in the body, keeps the credit.
fn field_overwritten_before(
    body: &str,
    assertion: &str,
    receiver: &str,
    field: &str,
    owner_call: &str,
) -> bool {
    let mut found = body.match_indices(assertion).map(|(index, _)| index);
    let (Some(position), None) = (found.next(), found.next()) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let Some(prefix) = masked.get(..position) else {
        return false;
    };
    let tainted = receiver_derived_bindings(prefix, receiver, owner_call);
    let fresh = |value: &str| {
        !mentions_ident(value, receiver)
            && !tainted.iter().any(|name| mentions_ident(value, name))
            && !value.contains(owner_call)
    };
    let visible = |start: usize| visible_at(prefix, start);
    for (start, initializer) in receiver_lets(prefix, receiver).into_iter().rev() {
        if !visible(start) {
            continue;
        }
        if let Some((fields, base)) = struct_literal_fields(initializer) {
            match fields.iter().find(|(name, _)| *name == field) {
                // A copied value is the owner's until a later assignment.
                Some((_, value)) => {
                    return value.is_some_and(fresh)
                        || field_assigned(prefix, start, receiver, field, &fresh)
                        || holding_after(prefix, start, receiver, Holding::Owner, &fresh)
                            != Holding::Owner;
                }
                None if base == Some(receiver) => continue,
                None => return false,
            }
        }
        if initializer.contains(owner_call) {
            return field_assigned(prefix, start, receiver, field, &fresh)
                || holding_after(prefix, start, receiver, Holding::Owner, &fresh)
                    != Holding::Owner;
        }
        return false;
    }
    false
}

/// What a receiver name holds at some point of a test body (#16551).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holding {
    /// A value built from the owner's result, or the result itself.
    Owner,
    /// A value the test built without the owner: a literal, a struct
    /// literal or `Default::default()` that reads no owner-derived name.
    Foreign,
    /// Anything ripr cannot follow (a helper call, a closure parameter, a
    /// `&mut` loan, a write in a block that may not run).
    Unknown,
}

/// What `value` (masked text) holds: [`Holding::Owner`] when `derived`
/// says it reads the owner's result, [`Holding::Foreign`] when it is built
/// only from literals, struct literals, `Some`/`Ok`/`Err`, `default()`,
/// macros and field reads on such values, else [`Holding::Unknown`]: a bare
/// local, an index, a helper, an associated function such as `Point::new`
/// or a method call is never shown foreign.
fn value_holding(value: &str, derived: &dyn Fn(&str) -> bool) -> Holding {
    if value.trim().is_empty() {
        return Holding::Unknown;
    }
    if derived(value) {
        return Holding::Owner;
    }
    // Every name must be part of a construction: a type, variant or path
    // segment (`Point`, `Point::default`), a field label (`lift: 1`), a
    // field after `.`, `Some`/`Ok`/`Err`/`default` calls, a macro (`vec!`), a
    // number or `true`/`false`. A bare local (`points`, `r`, `pts[0]`) or any
    // other lowercase call (`make()`, `Point::new(3)`, `p.shift()`) may hold
    // the owner's value, so it is unknown.
    let mut built = true;
    let mut index = 0;
    while index < value.len() {
        let Some(ch) = value[index..].chars().next() else {
            break;
        };
        if !is_ident_char(ch) || ch.is_ascii_digit() {
            if ch.is_ascii_digit() {
                // A number and its suffix (`1u8`, `0x1f`) are one literal.
                while value[index..].chars().next().is_some_and(is_ident_char) {
                    index += value[index..].chars().next().map_or(1, char::len_utf8);
                }
                continue;
            }
            index += ch.len_utf8();
            continue;
        }
        let start = index;
        while value[index..].chars().next().is_some_and(is_ident_char) {
            index += value[index..].chars().next().map_or(1, char::len_utf8);
        }
        let name = &value[start..index];
        let before = value[..start].trim_end();
        let after = value[index..].trim_start();
        // A lowercase call, after `::`, after `.` or bare, may run the owner
        // (`Point::new(3)` delegating to it, `built.shift()`), so only the
        // wrappers and `default` construct.
        let lowercase_call = after.starts_with('(')
            && !name.starts_with(|first: char| first.is_uppercase())
            && !matches!(name, "default");
        let constructs = !lowercase_call
            && (name.starts_with(|first: char| first.is_uppercase())
                || matches!(name, "true" | "false" | "mut")
                || (before.ends_with('.') && !before.ends_with(".."))
                || before.ends_with("::")
                || after.starts_with('!')
                || (after.starts_with(':') && !after.starts_with("::"))
                || after.strip_prefix("::").is_some_and(|rest| {
                    rest.trim_start()
                        .starts_with(|first: char| is_ident_char(first) && !first.is_lowercase())
                })
                || (after.starts_with('(') && matches!(name, "Some" | "Ok" | "Err" | "default")));
        if !constructs {
            built = false;
            break;
        }
    }
    if built {
        Holding::Foreign
    } else {
        Holding::Unknown
    }
}

/// What `receiver` holds at the end of `prefix` (masked), given it held
/// `initial` after the `let receiver` statement at `from`. Each later
/// whole-word mention that is not a `receiver.` access is read in order and
/// the last one in effect wins:
///
/// - a binder: a `let` pattern (`let (receiver, _) = ..`) or a match-arm
///   pattern (`Some(receiver) =>`) while in scope (`visible_at`); a `for
///   receiver in ..`, `if let` or `while let` pattern only inside the body it
///   opens; each holds what its source expression holds. A nested `fn`
///   parameter inside its body and a closure parameter until the closure's
///   statement ends hold [`Holding::Unknown`];
/// - a whole-value write `receiver = value` (or a compound assignment) holds
///   what `value` holds when it runs in scope, else [`Holding::Unknown`];
///   `mem::replace(&mut receiver, value)` likewise, and any other `&mut`
///   loan [`Holding::Unknown`];
/// - anything else (`&receiver`, `assert_eq!(receiver, ..)`) only reads it.
///
/// A later `let receiver` is left to the caller's walk over the lets.
fn holding_after(
    prefix: &str,
    from: usize,
    receiver: &str,
    initial: Holding,
    fresh: &dyn Fn(&str) -> bool,
) -> Holding {
    let derived = |value: &str| !fresh(value);
    let Some(statement) = prefix.get(from..) else {
        return Holding::Unknown;
    };
    let after_let = from + statement_semicolon(statement);
    let Some(rest) = prefix.get(after_let..) else {
        return Holding::Unknown;
    };
    let mut holding = initial;
    for (at, matched) in rest.match_indices(receiver) {
        let before = &rest[..at];
        let after = &rest[at + matched.len()..];
        if before
            .chars()
            .next_back()
            .is_some_and(|ch| is_ident_char(ch) || ch == '.' || ch == ':')
            || after.starts_with(is_ident_char)
        {
            continue;
        }
        let after = after.trim_start();
        if after.starts_with('.') && !after.starts_with("..") {
            continue;
        }
        let in_scope = visible_at(rest, at);
        let before = before.trim_end();
        let tail = &rest[at..];
        // A declaration (`let p = ..`, also inside a block that has since
        // closed) binds a new name; it never writes the one being followed.
        if before.ends_with("let") && !before[..before.len() - 3].ends_with(is_ident_char)
            || before
                .strip_suffix("mut")
                .is_some_and(|head| head.trim_end().ends_with("let"))
        {
            if in_scope {
                holding = head_level_value(tail).map_or(Holding::Unknown, |value| {
                    value_holding(&value[..statement_semicolon(value)], &derived)
                });
            }
            continue;
        }
        if let Some(value) = whole_value_assignment(after) {
            let value = &value[..statement_semicolon(value)];
            holding = if in_scope {
                value_holding(value, &derived)
            } else {
                Holding::Unknown
            };
            continue;
        }
        if let Some(loan) = before.strip_suffix("mut")
            && loan.trim_end().ends_with('&')
        {
            let replaced = loan.trim_end().trim_end_matches('&').trim_end();
            let value = after
                .strip_prefix(',')
                .filter(|_| replaced.ends_with("replace("))
                .map(|value| &value[..argument_end(value)]);
            holding = match value {
                Some(value) if in_scope => value_holding(value, &derived),
                _ => Holding::Unknown,
            };
            continue;
        }
        match binder_kind(before) {
            Some(Binder::For) => {
                let source = tail
                    .find(" in ")
                    .map(|index| index + " in ".len())
                    .unwrap_or(tail.len());
                let open = source + body_open(&tail[source..]);
                if block_still_open(tail, open) {
                    holding = value_holding(&tail[source..open], &derived);
                }
            }
            Some(Binder::IfLet) => {
                let source =
                    head_level_value(tail).map_or(tail.len(), |value| tail.len() - value.len());
                let open = source + body_open(&tail[source..]);
                if block_still_open(tail, open) {
                    holding = value_holding(&tail[source..open], &derived);
                }
            }
            Some(Binder::Fn) => {
                if block_still_open(tail, body_open(tail)) {
                    holding = Holding::Unknown;
                }
            }
            Some(Binder::Closure) => {
                if closure_still_open(tail) {
                    holding = Holding::Unknown;
                }
            }
            Some(Binder::Let) => {
                if in_scope {
                    holding = head_level_value(tail).map_or(Holding::Unknown, |value| {
                        value_holding(&value[..statement_semicolon(value)], &derived)
                    });
                }
            }
            None => {
                let arm_pattern = tail
                    .split([';', '{', '}'])
                    .next()
                    .is_some_and(|pattern| pattern.contains("=>"));
                if arm_pattern && in_scope {
                    holding = before
                        .rfind("match ")
                        .map(|index| &before[index + "match ".len()..])
                        .map_or(Holding::Unknown, |scrutinee| {
                            value_holding(&scrutinee[..body_open(scrutinee)], &derived)
                        });
                }
            }
        }
    }
    holding
}

/// Which pattern a receiver mention sits in, read from the text before it.
#[derive(Clone, Copy)]
enum Binder {
    For,
    IfLet,
    Let,
    Fn,
    Closure,
}

/// The binder whose pattern `before` (trimmed, ending just before the
/// mention) is still in: each statement head from the nearest `;`, `{` or
/// `}` back to the first `;` or `}` is tried, so a record pattern's own
/// braces (`for Wrap { point: p } in ..`) do not hide its keyword.
fn binder_kind(before: &str) -> Option<Binder> {
    let keyword = |head: &str, keyword: &str| {
        head.strip_prefix(keyword)
            .is_some_and(|tail| !tail.starts_with(is_ident_char))
            && !head.contains('=')
            && !head.contains(" in ")
    };
    let mut end = before.len();
    loop {
        let start = before[..end].rfind([';', '{', '}']);
        let head = before[start.map_or(0, |index| index + 1)..].trim_start();
        if keyword(head, "for") {
            return Some(Binder::For);
        }
        if ["if let ", "while let "]
            .iter()
            .any(|form| head.find(form).is_some_and(|at| !head[at..].contains('=')))
        {
            return Some(Binder::IfLet);
        }
        if keyword(head, "let") {
            return Some(Binder::Let);
        }
        if keyword(head, "fn") {
            return Some(Binder::Fn);
        }
        if head.replace("||", "").matches('|').count() % 2 == 1 {
            return Some(Binder::Closure);
        }
        match start {
            Some(index) if before.as_bytes()[index] == b'{' => end = index,
            _ => return None,
        }
    }
}

/// Whether the block whose `{` sits at `open` in `text` is still open at
/// the end of `text`.
fn block_still_open(text: &str, open: usize) -> bool {
    if !text[open..].starts_with('{') {
        return false;
    }
    let mut depth = 0usize;
    for ch in text[open..].chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// The text after the pattern's `=` (not `==` or `=>`) in `text`, a
/// `let`/`if let`/`while let` pattern followed by its value.
fn head_level_value(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 => {
                let value = &text[index + 1..];
                let previous = text[..index].chars().next_back();
                if !value.starts_with(['=', '>'])
                    && !previous.is_some_and(|ch| matches!(ch, '=' | '!' | '<' | '>'))
                {
                    return Some(value);
                }
            }
            _ => {}
        }
    }
    None
}

/// Where the block a `for`/`if let`/`while let` source or a `match`
/// scrutinee opens starts: the first `{` outside parentheses and brackets
/// (a struct literal there must be parenthesized), or the text's end.
fn body_open(text: &str) -> usize {
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '{' if depth == 0 => return index,
            _ => {}
        }
    }
    text.len()
}

/// Where the call argument starting `text` ends: the first `,` or the
/// closing `)` outside nested delimiters, or the text's end.
fn argument_end(text: &str) -> usize {
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return index,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => return index,
            _ => {}
        }
    }
    text.len()
}

/// Whether the closure whose parameter starts `text` may still be running
/// at the end of `text`: its statement has not ended at a `;` and the
/// enclosing block has not closed. A closure body is an expression, so this
/// fails closed for one passed on inside a longer statement.
fn closure_still_open(text: &str) -> bool {
    let mut depth = 0isize;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            ';' if depth == 0 => return false,
            _ => {}
        }
    }
    true
}

/// The assigned value when `after` (the text after a receiver mention) is a
/// plain or compound assignment to it, not a comparison or an arm arrow.
fn whole_value_assignment(after: &str) -> Option<&str> {
    let operator_end = after
        .find(|ch: char| {
            !matches!(
                ch,
                '+' | '-' | '*' | '/' | '%' | '^' | '&' | '|' | '<' | '>'
            )
        })
        .unwrap_or(after.len());
    let (operator, tail) = after.split_at(operator_end);
    let value = tail.strip_prefix('=')?;
    let plain_or_compound = match operator {
        "" => !value.starts_with(['=', '>']),
        "<<" | ">>" => true,
        _ => operator.len() == 1 && !matches!(operator, "<" | ">"),
    };
    plain_or_compound.then_some(value)
}

/// Names bound in `body` from the receiver or another owner call, directly
/// or through another such name (`let t = q.total; let u = t;`,
/// `t = q.total;`, `let base = bundle(3);`): a value built from them may be
/// the owner's own field value.
fn receiver_derived_bindings(body: &str, receiver: &str, owner_call: &str) -> Vec<String> {
    let is_ident = is_ident_char;
    fn binding(statement: &str) -> Option<(&str, &str)> {
        let statement = statement.trim();
        let statement = statement.strip_prefix("let ").unwrap_or(statement);
        let (pattern, initializer) = statement.split_once('=')?;
        if initializer.starts_with('=')
            || pattern.ends_with(['!', '<', '>', '+', '-', '*', '/', '|', '&', '^', '%'])
        {
            return None;
        }
        Some((pattern, initializer))
    }
    // `let pattern = init;` and plain `name = value;` statements. A whole
    // `let` statement is read again up to its `;` so a destructuring pattern
    // (`let Quote { total, .. } = bundle(3);`) keeps its braced names.
    let mut bindings: Vec<(&str, &str)> = body.split([';', '{', '}']).filter_map(binding).collect();
    bindings.extend(
        body.match_indices("let ")
            .filter(|(start, _)| !body[..*start].chars().next_back().is_some_and(is_ident))
            .filter_map(|(start, _)| binding(body[start..].split(';').next().unwrap_or_default())),
    );
    let mut tainted = vec![receiver.to_string()];
    loop {
        let before = tainted.len();
        for (pattern, initializer) in &bindings {
            if initializer.contains(owner_call)
                || tainted.iter().any(|name| mentions_ident(initializer, name))
            {
                for name in pattern.split(|ch: char| !is_ident(ch)) {
                    if !name.is_empty()
                        && name != "mut"
                        && name.starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '_')
                        && !tainted.iter().any(|known| known == name)
                    {
                        tainted.push(name.to_string());
                    }
                }
            }
        }
        if tainted.len() == before {
            break;
        }
    }
    tainted.remove(0);
    tainted
}

/// Whether a statement starting at `start` is still in scope at the end of
/// `prefix`: no block it sits in has closed since.
fn visible_at(prefix: &str, start: usize) -> bool {
    let mut depth = 0isize;
    for ch in prefix[start..].chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn mentions_ident(text: &str, name: &str) -> bool {
    let is_ident = is_ident_char;
    text.match_indices(name).any(|(start, matched)| {
        !text[..start].chars().next_back().is_some_and(is_ident)
            && !text[start + matched.len()..].starts_with(is_ident)
    })
}

/// The index of the statement-ending `;` in `text`: the first one not nested
/// inside `(`, `[` or `{` — an array length's `;` in `[u8; 4]` is part of
/// the type, not the statement end — or the text's end when no such `;`
/// exists.
fn statement_semicolon(text: &str) -> usize {
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
            }
            ';' if depth == 0 => return index,
            _ => {}
        }
    }
    text.len()
}

/// The `let [mut] receiver [: Type] = initializer;` statements in `body`, in
/// order, as (statement start, initializer).
fn receiver_lets<'a>(body: &'a str, receiver: &str) -> Vec<(usize, &'a str)> {
    let is_ident = is_ident_char;
    body.match_indices("let ")
        .filter(|(start, _)| !body[..*start].chars().next_back().is_some_and(is_ident))
        .filter_map(|(start, _)| {
            let rest = &body[start + 4..];
            let statement = &rest[..statement_semicolon(rest)];
            let rest = statement.trim_start();
            let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
            let rest = rest.strip_prefix(receiver)?;
            if rest.starts_with(is_ident) {
                return None;
            }
            let (_, initializer) = rest.split_once('=')?;
            let initializer = initializer.trim();
            (!initializer.starts_with('=')).then_some((start, initializer))
        })
        .collect()
}

/// The fields (with their value, `None` for shorthand) and `..base` of a
/// struct literal `Path { a: x, b, ..base }`; `None` for any other
/// initializer.
type StructLiteral<'a> = (Vec<(&'a str, Option<&'a str>)>, Option<&'a str>);

fn struct_literal_fields(initializer: &str) -> Option<StructLiteral<'_>> {
    let open = initializer.find('{')?;
    let path = initializer[..open].trim();
    // `Quote::<u8> { .. }`: drop the turbofish, whose arguments are type
    // syntax only, however they are spelled (`(u8, Vec<u8>)`, `[u8; 4]`).
    // The generic list must balance back to zero across the path (`->` in a
    // `fn(..) -> ..` type is not a closing angle); an unbalanced shape fails
    // open and keeps the credit.
    let path = match path.find('<') {
        Some(generics) if path.ends_with('>') => {
            let mut depth = 0usize;
            let mut previous = ' ';
            for ch in path[generics..].chars() {
                match ch {
                    '<' => depth += 1,
                    '>' if previous != '-' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                previous = ch;
            }
            if depth != 0 {
                return None;
            }
            path[..generics].trim_end().trim_end_matches("::")
        }
        _ => path,
    };
    // `Quote { .. }` or a qualified `crate::Quote { .. }`: the last path
    // segment names the type.
    let type_name = path.rsplit("::").next().unwrap_or_default();
    if path.is_empty()
        || !type_name.starts_with(|ch: char| ch.is_ascii_uppercase())
        || !path.chars().all(|ch| is_ident_char(ch) || ch == ':')
    {
        return None;
    }
    let inner = initializer[open + 1..].strip_suffix('}')?;
    let mut fields = Vec::new();
    let mut base = None;
    let mut depth = 0usize;
    let mut entry_start = 0;
    for (index, ch) in inner.char_indices().chain([(inner.len(), ',')]) {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                let entry = inner[entry_start..index].trim();
                entry_start = index + 1;
                if let Some(rest) = entry.strip_prefix("..") {
                    base = Some(rest.trim());
                } else if !entry.is_empty() {
                    match entry.split_once(':') {
                        Some((name, value)) => fields.push((name.trim(), Some(value.trim()))),
                        None => fields.push((entry, None)),
                    }
                }
            }
            _ => {}
        }
    }
    Some((fields, base))
}

/// Whether `prefix`, after `from`, assigns `receiver.field = value` (not
/// `==`, not a value read from the receiver) in a statement still in scope
/// at its end.
fn field_assigned(
    prefix: &str,
    from: usize,
    receiver: &str,
    field: &str,
    fresh: &dyn Fn(&str) -> bool,
) -> bool {
    let target = format!("{receiver}.{field}");
    prefix[from..]
        .match_indices(&target)
        .any(|(offset, matched)| {
            let start = from + offset;
            let before_ok = !prefix[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| is_ident_char(ch) || ch == '.');
            let rest = &prefix[start + matched.len()..];
            if rest.starts_with(is_ident_char) {
                return false;
            }
            let rest = rest.trim_start();
            let Some(value) = rest
                .strip_prefix('=')
                .filter(|value| !value.starts_with('='))
            else {
                return false;
            };
            let value = value.split(';').next().unwrap_or_default();
            before_ok && fresh(value) && visible_at(prefix, start)
        })
}
/// Whether the read at `start` sits in one operand of an `assert_eq!` or
/// `assert_ne!` whose other operand is the owner's whole result: the bound
/// receiver or the owner call itself. The read then only feeds the expected
/// side (`assert_eq!(c, Config::new(c.retries))`), a tautology on the field
/// whatever brackets carry it.
fn read_feeds_whole_result_comparison(
    body: &str,
    assertion: &str,
    masked: &str,
    start: usize,
    owner: &str,
) -> bool {
    let Some(open) = ["assert_eq!", "assert_ne!"]
        .iter()
        .filter_map(|name| {
            let after = masked.find(name)? + name.len();
            Some(after + masked[after..].find(['(', '['])? + 1)
        })
        .min()
    else {
        return false;
    };
    let mut operands = Vec::new();
    let mut depth = 0usize;
    // Generic arguments after a turbofish (`Config::<A, B>::new(..)`): their
    // commas do not split operands.
    let mut angle = 0usize;
    let mut from = open;
    for (offset, ch) in masked[open..].char_indices() {
        let at = open + offset;
        match ch {
            '<' if angle > 0 || masked[..at].ends_with("::") => {
                angle += 1;
                depth += 1;
            }
            '>' if angle > 0 => {
                angle -= 1;
                depth = depth.saturating_sub(1);
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => {
                operands.push(from..at);
                break;
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                operands.push(from..at);
                from = at + 1;
            }
            _ => {}
        }
    }
    let [left, right, ..] = operands.as_slice() else {
        return false;
    };
    let other = if left.contains(&start) {
        right
    } else if right.contains(&start) {
        left
    } else {
        return false;
    };
    let Some(other) = assertion.get(other.clone()) else {
        return false;
    };
    let other = whole_value_operand(other);
    if other.ends_with(')') {
        return call_before_is_owner(other, owner);
    }
    !other.is_empty()
        && other.chars().all(is_ident_char)
        && binds_from_owner_call(body, other, &format!("{owner}("))
}

/// The value an operand compares, without the borrows, derefs, `.clone()`
/// and one `Some(..)`/`Ok(..)` around it: `&mut Some(cfg.clone())` is `cfg`.
fn whole_value_operand(operand: &str) -> &str {
    let mut value = operand.trim();
    loop {
        let stripped = value
            .strip_prefix("&mut ")
            .or_else(|| value.strip_prefix('&'))
            .or_else(|| value.strip_prefix('*'))
            .or_else(|| value.strip_suffix(".clone()"))
            .map(str::trim);
        match stripped {
            Some(next) => value = next,
            None => break,
        }
    }
    for wrapper in ["Some(", "Ok("] {
        if let Some(inner) = value
            .strip_prefix(wrapper)
            .and_then(|rest| rest.strip_suffix(')'))
            .filter(|inner| !inner.contains(['(', ')']) || inner.ends_with(')'))
        {
            return whole_value_operand(inner);
        }
    }
    value
}

/// Whether the call whose `)` ends `before` is a call of `owner`: the
/// matching `(` is preceded by `owner` as a whole identifier
/// (`default_config()`, `Config::default_config(..)`), not merely an owner
/// call somewhere else in the assertion (`other().retries` beside
/// `default_config()`).
fn call_before_is_owner(before: &str, owner: &str) -> bool {
    let mut depth = 0usize;
    let mut open = None;
    for (index, ch) in before.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    open = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(callee) = open.map(|index| &before[..index]) else {
        return false;
    };
    callee
        .strip_suffix(owner)
        .is_some_and(|prefix| !prefix.chars().next_back().is_some_and(is_ident_char))
}

/// Whether `body` has `let [mut] receiver = ...;` whose initializer calls
/// the owner.
fn binds_from_owner_call(body: &str, receiver: &str, owner_call: &str) -> bool {
    body.match_indices("let ").any(|(start, _)| {
        if body[..start].chars().next_back().is_some_and(is_ident_char) {
            return false;
        }
        let statement = body[start + 4..].split(';').next().unwrap_or_default();
        let rest = statement.trim_start();
        let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
        let Some(rest) = rest.strip_prefix(receiver) else {
            return false;
        };
        let rest = rest.trim_start();
        (rest.starts_with('=') || rest.starts_with(':')) && rest.contains(owner_call)
    })
}

#[cfg(test)]
fn owner_call_parameter_values(
    related_tests: &[&TestSummary],
    owner_name: &str,
    free_owner: bool,
    parameters: &[String],
) -> Vec<Vec<ParameterValue>> {
    owner_call_parameter_values_where(
        related_tests,
        owner_name,
        free_owner,
        parameters,
        |_, _| true,
        &ReceiverParameters::none(),
    )
}

/// The entry parameters a method hop calls a method on (#9329), with the one
/// reader of their argument text. A receiver parameter's cell is the
/// canonical constructed string of its argument, or absent; it never takes
/// the scalar a compound argument would otherwise lend it.
struct ReceiverParameters<'a> {
    names: Vec<String>,
    value: Option<&'a ReceiverReader<'a>>,
    /// Read a string or char literal table cell as an exact input.
    text_cells: bool,
    /// Where each test's file is read from for a `const` operand or a
    /// nullary helper argument (RIPR-SPEC-0158); without it only the test's
    /// own bindings fold.
    index: Option<&'a crate::analysis::rust_index::RustIndex>,
}

type ReceiverReader<'a> = dyn Fn(&TestSummary, &str) -> Option<String> + 'a;

impl<'a> ReceiverParameters<'a> {
    fn none() -> Self {
        Self {
            names: Vec::new(),
            value: None,
            text_cells: false,
            index: None,
        }
    }

    fn reading_files_of(self, index: &'a crate::analysis::rust_index::RustIndex) -> Self {
        Self {
            index: Some(index),
            ..self
        }
    }

    fn fold_scope(&self, test: &TestSummary) -> super::argument_fold::FoldScope<'a> {
        self.index.map_or_else(Default::default, |index| {
            super::argument_fold::FoldScope::of_test(test, index)
        })
    }

    fn reading_text_cells(text_cells: bool) -> Self {
        Self {
            text_cells,
            ..Self::none()
        }
    }

    fn cell(&self, test: &TestSummary, parameter: &str, argument: &str) -> Option<Vec<String>> {
        if !self.names.iter().any(|name| name == parameter) {
            return None;
        }
        Some(
            self.value
                .and_then(|read| read(test, argument))
                .into_iter()
                .collect(),
        )
    }
}

/// `owner_call_parameter_values` over only the calls `keep` admits.
fn owner_call_parameter_values_where(
    related_tests: &[&TestSummary],
    owner_name: &str,
    free_owner: bool,
    parameters: &[String],
    keep: impl Fn(&TestSummary, &crate::analysis::facts::CallFact) -> bool,
    receivers: &ReceiverParameters<'_>,
) -> Vec<Vec<ParameterValue>> {
    let mut rows = Vec::new();
    if owner_name.is_empty() || parameters.is_empty() {
        return rows;
    }
    for test in related_tests {
        for (call, arguments) in test
            .body_calls()
            .filter(|call| call.name == owner_name && keep(test, call))
            .flat_map(|call| {
                owner_call_argument_rows(&call.text, owner_name, free_owner)
                    .into_iter()
                    .map(move |arguments| (call, arguments))
            })
        {
            // A constant-row `for` table (#5328) yields one value per row,
            // and cells of the same row belong together: the call runs once
            // per row, so it contributes one input row per table row. A
            // single value spreads to every row only when it holds for all
            // of them (a literal or `let`); an rstest `#[case]` column drops
            // the cases it cannot read, so its slots no longer line up with
            // rows and it keeps contributing its first value alone.
            let cells = arguments
                .iter()
                .enumerate()
                .filter_map(|(idx, argument)| {
                    let parameter = parameters.get(idx)?;
                    if let Some(values) = receivers.cell(test, parameter, argument) {
                        return Some((parameter, values, argument.trim(), false));
                    }
                    let values = owner_row_argument_values(
                        test,
                        argument,
                        receivers.text_cells,
                        receivers.fold_scope(test),
                    );
                    let table_column = !values.is_empty()
                        && crate::analysis::syntax::constant_table_column(
                            &test.body,
                            argument.trim(),
                        )
                        .is_some();
                    Some((parameter, values, argument.trim(), table_column))
                })
                .filter(|(_, values, _, _)| !values.is_empty())
                .collect::<Vec<_>>();
            let case_column = |argument: &str| {
                !crate::analysis::value_resolution::test_case_bound_literals(test, argument)
                    .is_empty()
            };
            let case_arguments = cells
                .iter()
                .filter(|(_, _, argument, table)| !*table && case_column(argument))
                .map(|(_, _, argument, _)| *argument)
                .collect::<Vec<_>>();
            let readable_case_rows = if case_arguments.is_empty() {
                Vec::new()
            } else {
                (0..crate::analysis::value_resolution::rstest_case_row_count(test))
                    .filter(|&case_index| {
                        case_arguments.iter().all(|argument| {
                            test_case_scalar_at(test, argument, case_index).is_some()
                        })
                    })
                    .collect::<Vec<_>>()
            };
            let table_height = cells
                .iter()
                .filter(|(_, _, _, table)| *table)
                .map(|(_, values, _, _)| values.len())
                .max();
            let by_row = cells.iter().any(|(_, _, _, table)| *table)
                && cells.iter().all(|(_, values, argument, table)| {
                    *table || (values.len() == 1 && !case_column(argument))
                });
            let mut push_row = |case_index: Option<usize>, table_index: Option<usize>| {
                let row = cells
                    .iter()
                    .filter_map(|(parameter, values, argument, table)| {
                        let value = if *table {
                            table_index.and_then(|idx| values.get(idx)).cloned()?
                        } else if case_column(argument) {
                            test_case_scalar_at(test, argument, case_index?)?
                        } else {
                            values.first()?.clone()
                        };
                        Some(ParameterValue {
                            parameter: (*parameter).clone(),
                            value: value.clone(),
                            line: call.line,
                            text: call.text.to_string(),
                            file: Some(test.file.clone()),
                        })
                    })
                    .collect::<Vec<_>>();
                if !row.is_empty() {
                    rows.push(row);
                }
            };
            if let Some(table_height) = table_height.filter(|_| !readable_case_rows.is_empty()) {
                // Each rstest case runs the inner constant-row loop, so case
                // rows and table rows are independent dimensions (#7127).
                for &case_index in &readable_case_rows {
                    for table_index in 0..table_height {
                        push_row(Some(case_index), Some(table_index));
                    }
                }
            } else if table_height.is_none() && !readable_case_rows.is_empty() {
                // Columns of the same `#[case(..)]` row stay correlated.
                for &case_index in &readable_case_rows {
                    push_row(Some(case_index), None);
                }
            } else if table_height.is_none() {
                let height = if by_row {
                    cells
                        .iter()
                        .map(|(_, values, _, _)| values.len())
                        .max()
                        .unwrap_or(0)
                } else {
                    usize::from(!cells.is_empty())
                };
                for position in 0..height {
                    let row = cells
                        .iter()
                        .filter_map(|(parameter, values, _, _)| {
                            let value = match values.len() {
                                _ if !by_row => values.first(),
                                1 => values.first(),
                                len if len == height => values.get(position),
                                _ => None,
                            }?;
                            Some(ParameterValue {
                                parameter: (*parameter).clone(),
                                value: value.clone(),
                                line: call.line,
                                text: call.text.to_string(),
                                file: Some(test.file.clone()),
                            })
                        })
                        .collect::<Vec<_>>();
                    if !row.is_empty() {
                        rows.push(row);
                    }
                }
            } else {
                let height = if by_row {
                    cells
                        .iter()
                        .map(|(_, values, _, _)| values.len())
                        .max()
                        .unwrap_or(0)
                } else {
                    usize::from(!cells.is_empty())
                };
                for position in 0..height {
                    let row = cells
                        .iter()
                        .filter_map(|(parameter, values, _, _)| {
                            let value = match values.len() {
                                _ if !by_row => values.first(),
                                1 => values.first(),
                                len if len == height => values.get(position),
                                _ => None,
                            }?;
                            Some(ParameterValue {
                                parameter: (*parameter).clone(),
                                value: value.clone(),
                                line: call.line,
                                text: call.text.to_string(),
                                file: Some(test.file.clone()),
                            })
                        })
                        .collect::<Vec<_>>();
                    if !row.is_empty() {
                        rows.push(row);
                    }
                }
            }
        }
    }
    rows
}

/// True when the owner call's argument text runs no call of its own beyond
/// the plain conversions (`.to_string()`, `.to_owned()`, `.into()`,
/// `String::from(..)`). The cell reader takes a literal it finds inside a call
/// chain as the argument (`std::env::var("WHO")` reads as `"WHO"`, #10484), so
/// where several calls share one test this gate declines such a call instead of
/// counting the invented row.
fn argument_text_calls_nothing(call_text: &str, owner_name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(call_text);
    let Some(start) = masked.find(owner_name) else {
        return false;
    };
    // Rust allows whitespace before a call's parenthesis (`var ("WHO")`), so
    // judge the text with it removed.
    let mut arguments: String = masked[start + owner_name.len()..]
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    arguments = arguments.replace("String::from(", "(");
    for conversion in [".to_string()", ".to_owned()", ".into()"] {
        arguments = arguments.replace(conversion, "");
    }
    // The owner's own opening parenthesis follows the name directly; any later
    // parenthesis that follows an identifier, `]`, a closing `)` (grouped
    // callee), `>` (turbofish) or `!` (macro) is a call.
    let chars: Vec<char> = arguments.chars().collect();
    !chars.iter().enumerate().skip(1).any(|(idx, ch)| {
        *ch == '('
            && chars.get(idx - 1).is_some_and(|prev| {
                prev.is_alphanumeric() || matches!(prev, '_' | ']' | ')' | '>' | '!')
            })
    })
}

/// True when no owner call in `test` has an argument that runs a call of its
/// own (see [`argument_text_calls_nothing`]).
fn every_owner_call_argument_is_plain(owner: &FunctionSummary, test: &TestSummary) -> bool {
    test.body_calls()
        .filter(|call| call.name == owner.name)
        .all(|call| argument_text_calls_nothing(&call.text, &owner.name))
}

/// True when each owner call in `test` yields at least one input row on its
/// own, so a call whose argument ripr cannot read is never hidden behind the
/// extra rows another call's table supplies.
fn every_owner_call_reads_a_row(
    owner: &FunctionSummary,
    test: &TestSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let parameters = function_parameters(owner);
    test.body_calls()
        .filter(|call| call.name == owner.name)
        .all(|target| {
            !owner_call_parameter_values_where(
                &[test],
                &owner.name,
                is_free(owner),
                &parameters,
                |candidate_test, call| {
                    std::ptr::eq(call, target)
                        && super::call_identity::qualified_owner_calls_resolve(
                            index,
                            owner,
                            candidate_test,
                            &call.text,
                            call.line,
                        )
                },
                &ReceiverParameters::reading_text_cells(true).reading_files_of(index),
            )
            .is_empty()
        })
}

/// #3296: the owner's exact input rows. Direct test-call rows first
/// (the pre-existing source); when the owner has none and the bounded
/// helper chain resolves, the entry function's rows bind down the
/// chain to the owner's parameters. A chain that stops, or a computed
/// argument at any hop, yields no rows — the stop edge stays with the
/// chain the classifier already recorded.
fn call_values_for_owner(
    owner: &FunctionSummary,
    parameters: &[String],
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    text_cells: bool,
) -> Vec<Vec<ParameterValue>> {
    let parameters = if parameters.is_empty() {
        function_parameters(owner)
    } else {
        parameters.to_vec()
    };
    // #9218: a module-qualified call that does not resolve to the owner's
    // module (`rival::thr(101)`) supplies no owner input row.
    let direct = owner_call_parameter_values_where(
        related_tests,
        &owner.name,
        is_free(owner),
        &parameters,
        |test, call| {
            super::call_identity::qualified_owner_calls_resolve(
                index, owner, test, &call.text, call.line,
            )
        },
        &ReceiverParameters::reading_text_cells(text_cells).reading_files_of(index),
    );
    // #11401: a chain through another workspace crate is a separate test's
    // input, not a stand-in for a direct call, so a direct call beside it must
    // not hide the row that reaches the owner through the other crate.
    let crosses_crate = helper_chain
        .is_some_and(|chain| chain.hops.iter().any(|hop| hop.crate_qualifier.is_some()));
    if !direct.is_empty() && !crosses_crate {
        return direct;
    }
    let Some(chain) = helper_chain else {
        return direct;
    };
    let mut rows = direct;
    rows.extend(helper_transferred_rows(
        &parameters,
        chain,
        related_tests,
        index,
    ));
    rows
}

/// Whether `argument` computes one deterministic value ripr cannot read
/// (#6672): a computed expression (`base + 1`, `[b'f'; 16]`) whose free
/// variables are all bound to exact values (`is_exact`), constants
/// (`LIMIT`), or none at all. Such a call sits at one definite input that
/// may be the boundary, so the boundary is unresolved. A computation over
/// a value ripr cannot bind (a variable of a range loop in
/// `can_retire(age + 1)`) is no more readable than that bare variable,
/// which already yields no input row without unresolving the boundary, so
/// it is not counted. A constant-row table's loop variable is bound (#5328),
/// so a computation over it unresolves the boundary like one over a `let`.
fn deterministic_computed_argument(argument: &str, is_exact: impl Fn(&str) -> bool) -> bool {
    is_computed_value_expression(argument)
        && free_identifiers(argument)
            .iter()
            .all(|name| is_constant_like(name) || is_exact(name))
}

pub(super) fn is_constant_like(name: &str) -> bool {
    matches!(name, "true" | "false")
        || (name.chars().any(|ch| ch.is_ascii_uppercase())
            && name
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_'))
}

/// The variables an expression reads: identifiers that are not a call or
/// macro name, a method or field after `.`, a path segment beside `::`, a
/// type after `as`, a numeric literal or its suffix, or a char/byte
/// literal's contents. Strings and comments are masked first.
pub(super) fn free_identifiers(text: &str) -> Vec<String> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let chars: Vec<char> = masked.chars().collect();
    // Byte offset of each masked char: the mask blanks a char literal, so a
    // byte-literal prefix is recognised against the original text.
    let offsets: Vec<usize> = masked.char_indices().map(|(offset, _)| offset).collect();
    let mut names = Vec::new();
    let mut previous: Option<char> = None;
    let mut after_as = false;
    let mut idx = 0usize;
    while idx < chars.len() {
        let ch = chars[idx];
        if ch == '\'' {
            let close = if chars.get(idx + 1) == Some(&'\\') {
                idx + 3
            } else {
                idx + 2
            };
            if chars.get(close) == Some(&'\'') {
                previous = Some('\'');
                idx = close + 1;
                continue;
            }
        }
        if ch.is_ascii_digit() {
            while idx < chars.len() && (chars[idx].is_ascii_alphanumeric() || chars[idx] == '_') {
                idx += 1;
            }
            previous = Some('0');
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = idx;
            while idx < chars.len() && (chars[idx].is_ascii_alphanumeric() || chars[idx] == '_') {
                idx += 1;
            }
            let name: String = chars[start..idx].iter().collect();
            let next = chars[idx..].iter().find(|ch| !ch.is_whitespace()).copied();
            let path_next = chars.get(idx) == Some(&':') && chars.get(idx + 1) == Some(&':');
            let byte_literal = name == "b"
                && offsets
                    .get(idx)
                    .and_then(|offset| text.as_bytes().get(*offset))
                    == Some(&b'\'');
            let skip = after_as
                || byte_literal
                || name == "as"
                || matches!(next, Some('(' | '!'))
                || matches!(previous, Some('.' | ':'))
                || path_next;
            after_as = name == "as";
            if !skip && !names.contains(&name) {
                names.push(name);
            }
            previous = Some('a');
            continue;
        }
        if !ch.is_whitespace() {
            previous = Some(ch);
        }
        idx += 1;
    }
    names
}

/// The owner parameters some related test feeds a computed argument
/// (`order_discount(base + 1)`), read from the same source rows
/// `call_values_for_owner` uses: direct owner calls when a test calls the
/// owner, otherwise the entry calls of the resolved helper chain carried
/// down the hops where a hop passes its caller's parameter straight
/// through, plus the target of any hop argument that is itself computed
/// (`owner(x + 1)`). Such an argument yields no input row (it is not an exact
/// value), yet the call may still sit on the boundary, so a boundary over
/// one of these parameters is unresolved rather than missing (#6672).
pub(in crate::analysis) fn computed_input_parameters(
    owner: &FunctionSummary,
    parameters: &[String],
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<String> {
    let computed_for = |target: &FunctionSummary, names: &[String]| -> (bool, Vec<String>) {
        let mut called = false;
        let mut computed = Vec::new();
        for test in related_tests {
            for call in test.body_calls() {
                if call.name != target.name
                    || !super::call_identity::qualified_owner_calls_resolve(
                        index, target, test, &call.text, call.line,
                    )
                {
                    continue;
                }
                for arguments in owner_call_argument_rows(&call.text, &target.name, is_free(target))
                {
                    called = true;
                    for (idx, argument) in arguments.iter().enumerate() {
                        if deterministic_computed_argument(argument, |name| {
                            !owner_argument_values(test, name).is_empty()
                        }) && let Some(parameter) = names.get(idx)
                            && !computed.contains(parameter)
                        {
                            computed.push(parameter.clone());
                        }
                    }
                }
            }
        }
        (called, computed)
    };
    let (called, direct) = computed_for(owner, parameters);
    if called {
        return direct;
    }
    let Some(chain) = helper_chain else {
        return Vec::new();
    };
    // #6614: a macro-argument hop binds no argument, so no parameter
    // value crosses it.
    if chain.hops.iter().any(|hop| hop.reach_only()) {
        return Vec::new();
    }
    let Some(entry) = chain.hops.last() else {
        return Vec::new();
    };
    let entry_parameters = function_parameters(&entry.caller);
    let (entry_called, mut computed) = computed_for(&entry.caller, &entry_parameters);
    // A hop argument computed from the caller's parameters is one exact
    // value per row only when the entry calls carry exact rows at all.
    let entry_rows = chain_entry_rows(chain, related_tests, index);
    if !entry_called || entry_rows.is_empty() {
        return Vec::new();
    }
    // A hop argument computed over the caller's parameters is no longer
    // unreadable when the entry rows bind all the way down: the binder folded
    // each such argument exactly (`bind_helper_argument`), so the owner holds
    // an exact row. Entry-call arguments stay as read above.
    // Reuse these entry rows for that transfer instead of walking the chain
    // a second independent time (#12000).
    if computed.is_empty() && !bind_chain_rows(parameters, chain, &entry_rows).is_empty() {
        return Vec::new();
    }
    for step in (0..chain.hops.len()).rev() {
        let hop = &chain.hops[step];
        let target_parameters: Vec<String> = if step == 0 {
            parameters.to_vec()
        } else {
            function_parameters(&chain.hops[step - 1].caller)
        };
        // A hop argument is computed when it carries a computed caller
        // parameter straight through, or computes its value itself
        // (`owner(x + 1)`): `bind_helper_argument` stops the transfer at
        // either, so the target parameter gets no exact row.
        computed = hop
            .arguments
            .iter()
            .enumerate()
            .filter(|(_, argument)| {
                let caller_parameters = function_parameters(&hop.caller);
                deterministic_computed_argument(argument, |name| {
                    caller_parameters.iter().any(|parameter| parameter == name)
                }) || computed.iter().any(|name| name == argument.trim())
            })
            .filter_map(|(idx, _)| target_parameters.get(idx).cloned())
            .collect();
    }
    computed
}

/// Capitalized identifiers in call text that are applied or path-qualified
/// (`Size(..)`, `Size::new(..)`): the names a receiver argument may construct.
fn constructor_names(text: &str) -> impl Iterator<Item = &str> {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    text.match_indices(|ch: char| ch.is_ascii_uppercase())
        .filter(move |(at, _)| !text[..*at].chars().next_back().is_some_and(is_word))
        .filter_map(move |(at, _)| {
            let end = text[at..]
                .find(|ch: char| !is_word(ch))
                .map_or(text.len(), |n| at + n);
            let after = &text[end..];
            (after.starts_with('(') || after.starts_with("::")).then(|| &text[at..end])
        })
}

/// Bind the entry function's direct test rows down the resolved chain
/// to the owner's parameters. Each hop's call-site arguments bind
/// positionally: a literal binds directly, the caller's own parameter
/// resolves through that caller's row, and anything else stops the row.
fn helper_transferred_rows(
    owner_parameters: &[String],
    chain: &super::helper_transfer::HelperChain,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<Vec<ParameterValue>> {
    // #6614: a macro-argument hop binds no argument rows.
    if chain.hops.iter().any(|hop| hop.reach_only()) {
        return Vec::new();
    }
    let rows = chain_entry_rows(chain, related_tests, index);
    if rows.is_empty() {
        return Vec::new();
    }
    bind_chain_rows(owner_parameters, chain, &rows)
}

/// Bind already-collected entry rows down `chain` to `owner_parameters`.
fn bind_chain_rows(
    owner_parameters: &[String],
    chain: &super::helper_transfer::HelperChain,
    entry_rows: &[Vec<ParameterValue>],
) -> Vec<Vec<ParameterValue>> {
    let mut rows = entry_rows.to_vec();
    // hops[0] is the owner's direct caller; hops[len-1] is the entry a
    // test can call. Bind from the entry downward.
    for step in (0..chain.hops.len()).rev() {
        let hop = &chain.hops[step];
        let target_parameters: Vec<String> = if step == 0 {
            owner_parameters.to_vec()
        } else {
            function_parameters(&chain.hops[step - 1].caller)
        };
        let Some(bound) = bind_hop_step(hop, &target_parameters, &rows, step > 0) else {
            return Vec::new();
        };
        rows = bound;
    }
    rows
}

/// One hop of [`bind_chain_rows`]: signature parse and body mask run once
/// for the hop, then each row reuses that foldable set (#12000).
fn bind_hop_step(
    hop: &super::helper_transfer::HelperHop,
    target_parameters: &[String],
    rows: &[Vec<ParameterValue>],
    include_receiver: bool,
) -> Option<Vec<Vec<ParameterValue>>> {
    // The hop's call site lives in the hop's own caller: its
    // arguments reference THAT function's parameters (#3296 review
    // M3 — the previous off-by-one silently dropped every row when
    // parameter names differed between hops).
    let caller_parameters = function_parameters(&hop.caller);
    // #6780 review B1: a parameter the caller rebinds or assigns before
    // the hop (`let qty = qty * 2;`) no longer holds the test's input,
    // so the row stops instead of binding the stale value.
    if hop.arguments.iter().any(|argument| {
        let argument = argument.trim();
        caller_parameters
            .iter()
            .any(|parameter| parameter == argument)
            && super::helper_transfer::caller_rebinds_parameter(&hop.caller.body, argument)
    }) {
        return None;
    }
    let foldable = caller_foldable_parameters(&hop.caller, &caller_parameters);
    let mut bound_rows = Vec::new();
    for row in rows {
        let mut bound = Vec::new();
        for (index, argument) in hop.arguments.iter().enumerate() {
            let parameter = target_parameters.get(index)?;
            let value = bind_helper_argument(argument, &caller_parameters, row, &foldable)?;
            bound.push(ParameterValue {
                parameter: parameter.clone(),
                value,
                line: row.first().map(|cell| cell.line).unwrap_or_default(),
                text: row
                    .first()
                    .map(|cell| cell.text.clone())
                    .unwrap_or_default(),
                file: row.first().and_then(|cell| cell.file.clone()),
            });
        }
        // #9329: a method hop hands its callee the receiver's value as
        // the pseudo-parameter `self`, readable only as `self.<index>`.
        // The owner (step 0) has no lower hop to read it, so no `self`
        // cell ever lands in an owner row.
        if include_receiver
            && let Some(receiver) = hop
                .receiver
                .as_ref()
                .and_then(super::helper_transfer::HopReceiver::parameter)
            && let Some(cell) = row.iter().find(|cell| cell.parameter == *receiver)
            && super::helper_transfer::is_receiver_cell(&cell.value)
        {
            bound.push(ParameterValue {
                parameter: RECEIVER_PSEUDO_PARAMETER.to_string(),
                value: cell.value.clone(),
                line: cell.line,
                text: cell.text.clone(),
                file: cell.file.clone(),
            });
        }
        bound_rows.push(bound);
    }
    Some(bound_rows)
}

/// The first hop argument that cannot bind against `rows` where those rows
/// cover the hop's caller parameters, else against a synthetic `"0"` row
/// (the pre-#12000 probe). `self.<tuple index>` stays bindable without a
/// receiver cell.
fn first_unbindable_hop_argument(
    hop: &super::helper_transfer::HelperHop,
    rows: &[Vec<ParameterValue>],
) -> Option<String> {
    let caller_parameters = function_parameters(&hop.caller);
    let foldable = caller_foldable_parameters(&hop.caller, &caller_parameters);
    let probe_rows = hop_probe_rows(&caller_parameters, rows);
    hop.arguments.iter().find_map(|argument| {
        let trimmed = argument.trim();
        let receiver_index = trimmed
            .strip_prefix("self.")
            .is_some_and(|field| !field.is_empty() && field.chars().all(|ch| ch.is_ascii_digit()));
        let bindable = receiver_index
            || probe_rows.iter().all(|row| {
                bind_helper_argument(argument, &caller_parameters, row, &foldable).is_some()
            });
        (!bindable).then(|| trimmed.to_string())
    })
}

/// Real rows that already hold every caller parameter, or one synthetic
/// `"0"` row so bindability is still asked of the binder (#12000).
fn hop_probe_rows(
    caller_parameters: &[String],
    rows: &[Vec<ParameterValue>],
) -> Vec<Vec<ParameterValue>> {
    let covered: Vec<Vec<ParameterValue>> = rows
        .iter()
        .filter(|row| {
            caller_parameters
                .iter()
                .all(|parameter| row.iter().any(|cell| cell.parameter == *parameter))
        })
        .cloned()
        .collect();
    if !covered.is_empty() {
        return covered;
    }
    vec![
        caller_parameters
            .iter()
            .map(|parameter| ParameterValue {
                parameter: parameter.clone(),
                value: "0".to_string(),
                line: 0,
                text: String::new(),
                file: None,
            })
            .collect(),
    ]
}

/// #9889: the first chain-edge argument that stops row transfer, when the
/// tests call the chain's entry with exact rows yet no row reaches the owner.
/// A hop argument that is neither a strict literal, the caller's own
/// parameter, nor a receiver projection (`input.trim()`, a local, a
/// constant) cannot be bound to a value, so what the owner receives is
/// unreadable: observation through the chain can be neither confirmed nor
/// refuted. A macro hop, a rebound parameter and an entry with no exact rows
/// stop elsewhere and are not named here.
///
/// Bindability is decided from the real entry rows where they cover this
/// hop's caller parameters, so a fold that depends on values (`items / items`
/// at 3 vs 0) is not misnamed by a synthetic `"0"` probe (#12000). The
/// verdict is unchanged: this only names the stop after transfer already
/// failed. `self.<tuple index>` stays bindable without a receiver cell.
/// Hops whose parameters the real rows do not carry still probe with `"0"`.
pub(in crate::analysis) fn chain_row_transfer_stop(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    chain: &super::helper_transfer::HelperChain,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    if chain.hops.iter().any(|hop| hop.reach_only()) {
        return None;
    }
    let mut rows = chain_entry_rows(chain, related_tests, index);
    if rows.is_empty() || !bind_chain_rows(&function_parameters(owner), chain, &rows).is_empty() {
        return None;
    }
    for step in (0..chain.hops.len()).rev() {
        let hop = &chain.hops[step];
        if let Some(stop) = first_unbindable_hop_argument(hop, &rows) {
            return Some(stop);
        }
        let target_parameters: Vec<String> = if step == 0 {
            function_parameters(owner)
        } else {
            function_parameters(&chain.hops[step - 1].caller)
        };
        if let Some(bound) = bind_hop_step(hop, &target_parameters, &rows, step > 0) {
            rows = bound;
        }
    }
    None
}

/// The entry function's exact rows from the tests' direct calls, before any
/// hop binds them down the chain.
fn chain_entry_rows(
    chain: &super::helper_transfer::HelperChain,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<Vec<ParameterValue>> {
    let Some(entry) = chain.hops.last() else {
        return Vec::new();
    };
    let entry_parameters = function_parameters(&entry.caller);
    // #6780 Devin review: an entry call shadowed by a test-local closure or
    // nested fn never reaches the helper, so it binds no row (the same
    // shadow authority that denies its `helper_owner_call` relation).
    // #9329: the entry hop's method receiver (`b` of `b.to_string_as(si)`)
    // is the one parameter whose cell is a constructed receiver string.
    let receiver_reader = |test: &TestSummary, argument: &str| {
        super::helper_transfer::receiver_cell_value(argument, index, &|name| {
            // A let-bound name reads as its literal only through the shared
            // single-immutable-`let` authority, and only a plain decimal.
            crate::analysis::value_resolution::test_let_bound_literal(&test.body, name)
                .filter(|value| !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit()))
                .filter(|_| let_governs_every_use(&test.body, name))
        })
    };
    let receivers = ReceiverParameters {
        names: entry
            .receiver
            .as_ref()
            .and_then(super::helper_transfer::HopReceiver::parameter)
            .map(str::to_string)
            .into_iter()
            .collect(),
        value: Some(&receiver_reader),
        text_cells: false,
        index: Some(index),
    };
    owner_call_parameter_values_where(
        related_tests,
        &entry.caller.name,
        is_free(&entry.caller),
        &entry_parameters,
        |test, call| {
            !super::helper_transfer::test_call_is_shadowed_for_entry(
                index,
                test,
                &entry.caller,
                call.line,
            ) && !constructor_names(&call.text).any(|name| {
                // #9329 Devin review: a test-local `let Size = |n| ..` makes
                // `Size(1024)` something other than the tuple constructor.
                super::helper_transfer::test_body_shadows_name(index, test, name, call.line)
            }) && super::call_identity::qualified_owner_calls_resolve(
                index,
                &entry.caller,
                test,
                &call.text,
                call.line,
            )
        },
        &receivers,
    )
}

/// True when the body's one `let NAME` sits at the body's top block level and
/// is the first mention of `NAME`: a `let` in a closed inner block, or after an
/// earlier use, does not bind a later use (it may name a constant instead).
fn let_governs_every_use(body: &str, name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(body);
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let Some(first) = masked.match_indices(name).map(|(at, _)| at).find(|at| {
        !masked[..*at].chars().next_back().is_some_and(is_word)
            && !masked[*at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
    }) else {
        return false;
    };
    let declared = masked[..first]
        .trim_end()
        .strip_suffix("mut")
        .map_or(masked[..first].trim_end(), str::trim_end)
        .ends_with("let");
    let opens = masked[..first].matches('{').count();
    let closes = masked[..first].matches('}').count();
    // Depth 1 is the test function's own block.
    declared && opens.saturating_sub(closes) == 1
}

/// One bound argument: a literal, or the caller's own parameter
/// resolved through the caller's row. A computed argument stops the
/// transfer for that chain (#3296: named edge, no guessed value).
///
/// `foldable` is the hop's wide-integer, never-rebound parameter set,
/// computed once outside the row loop. `parameter_cell` matches
/// `caller_parameters` by exact string, so a `mut items: u64` pattern never
/// binds the identifier `items` and never folds. An `items: &mut u64`
/// parameter (`&mut x: u64`-style) binds the plain value and never folds:
/// the type is not a wide integer after whitespace is stripped (#12000).
fn bind_helper_argument(
    argument: &str,
    caller_parameters: &[String],
    row: &[ParameterValue],
    foldable: &std::collections::BTreeSet<String>,
) -> Option<String> {
    // #3296 review B2: only a strict whole-token literal binds; the
    // substring scanner must never fabricate a value from an
    // identifier like `a2`.
    if let Some(literal) = super::helper_transfer::strict_literal(argument) {
        return Some(literal);
    }
    let trimmed = argument.trim();
    // #9329: exactly `self.<tuple index>`, read from the pseudo-parameter
    // cell a method hop above handed down. Nothing else names `self`.
    if let Some(field) = trimmed.strip_prefix("self.") {
        return row
            .iter()
            .find(|cell| cell.parameter == RECEIVER_PSEUDO_PARAMETER)
            .and_then(|cell| super::helper_transfer::project_receiver_field(&cell.value, field));
    }
    let parameter_cell = |name: &str| {
        caller_parameters
            .iter()
            .find(|parameter| parameter.as_str() == name)
            .and_then(|parameter| {
                row.iter()
                    .find(|cell| cell.parameter == *parameter)
                    // A constructed receiver string is read only through
                    // `self.<index>`; it never binds as a parameter value.
                    .filter(|cell| !super::helper_transfer::is_receiver_cell(&cell.value))
                    .map(|cell| cell.value.clone())
            })
    };
    if let Some(value) = parameter_cell(trimmed) {
        return Some(value);
    }
    // RIPR-SPEC-0158 (hop edition): a closed integer expression over the
    // caller's own wide integer parameters folds through the shared
    // evaluator when each operand is a decimal row value, the caller never
    // rebinds it and no step overflows.
    super::argument_fold::folded_hop_argument(trimmed, |name| {
        let value = parameter_cell(name)?;
        foldable.contains(name).then_some(value)
    })
}

/// The hop caller's parameters that may fold: declared as a wide integer
/// and never rebound in the caller body. Signature parse and the body mask
/// run once per hop; the set is then reused for every row and name (#12000).
///
/// Lookup keys are `function_parameters` spellings, the same exact strings
/// [`bind_helper_argument`]'s cell match uses. `parameter_type_text` strips
/// a leading `mut `, so a `mut items: u64` pattern is typed as foldable
/// under `items` but is not in this set under that name and does not fold.
fn caller_foldable_parameters(
    caller: &FunctionSummary,
    caller_parameters: &[String],
) -> std::collections::BTreeSet<String> {
    let types = parameter_types_for_fold(caller);
    caller_parameters
        .iter()
        .filter(|name| {
            types.get(*name).is_some_and(|ty| is_wide_integer_type(ty))
                && !super::helper_transfer::caller_rebinds_parameter(&caller.body, name)
        })
        .cloned()
        .collect()
}

/// Declared parameter types keyed by the name [`parameter_type_text`] would
/// match, including after stripping a leading `mut `. First match wins.
fn parameter_types_for_fold(
    function: &FunctionSummary,
) -> std::collections::BTreeMap<String, String> {
    let Some(arguments) = signature_arguments(function) else {
        return std::collections::BTreeMap::new();
    };
    let mut types = std::collections::BTreeMap::new();
    for argument in split_top_level_args(&arguments) {
        let pattern = top_level_pattern(&argument);
        let bound = pattern.trim();
        let bound = bound.strip_prefix("mut ").unwrap_or(bound).trim();
        let Some(ty) = argument[pattern.len()..]
            .trim_start()
            .strip_prefix(':')
            .map(|ty| ty.split_whitespace().collect::<String>())
        else {
            continue;
        };
        types.entry(bound.to_string()).or_insert(ty);
    }
    types
}

/// The declared type text of `function`'s parameter `name`, whitespace
/// removed; `None` when no single-name parameter pattern matches.
///
/// Strips a leading `mut ` from the pattern so `mut x: u64` types as `u64`.
/// That does not make the parameter foldable: [`bind_helper_argument`]'s
/// cell match still requires the exact `function_parameters` string, and
/// `&mut u64` is not a wide integer. Fail-closed (#12000).
#[cfg(test)]
fn parameter_type_text(function: &FunctionSummary, name: &str) -> Option<String> {
    parameter_types_for_fold(function).get(name).cloned()
}

/// Integer types wide enough that a folded result below the evaluator's
/// `i32::MAX` bound cannot overflow them. Narrow, aliased and generic types
/// are not read.
fn is_wide_integer_type(ty: &str) -> bool {
    matches!(
        ty,
        "i32" | "i64" | "i128" | "isize" | "u32" | "u64" | "u128" | "usize"
    )
}

/// The pseudo-parameter a method hop hands its callee for the receiver.
const RECEIVER_PSEUDO_PARAMETER: &str = "self";

fn parameter_value(row: &[ParameterValue], parameter: &str) -> Option<ParameterValue> {
    row.iter()
        .find(|value| value.parameter == parameter)
        .cloned()
}

fn parameter_value_set(rows: &[Vec<ParameterValue>], parameter: &str) -> Option<Vec<String>> {
    let mut values = observed_parameter_values(rows, parameter);
    if values.is_empty() {
        None
    } else {
        values.sort();
        values.dedup();
        Some(values)
    }
}

fn observed_parameter_values(rows: &[Vec<ParameterValue>], parameter: &str) -> Vec<String> {
    let mut values = rows
        .iter()
        .flat_map(|row| {
            row.iter()
                .filter(|value| value.parameter == parameter)
                .map(|value| value.value.clone())
        })
        .collect::<Vec<_>>();
    values.sort();
    values.dedup();
    values
}

/// Parameter names of `function`, read from its whole signature so a
/// rustfmt-wrapped parameter list is still seen (#7840). Each name is the
/// text before the parameter's first `:`, so a destructuring pattern is not
/// widened into its field names (unlike `signature_parameters`).
pub(crate) fn function_parameters(function: &FunctionSummary) -> Vec<String> {
    let Some(arguments) = signature_arguments(function) else {
        return Vec::new();
    };
    parameters_in_arguments(&arguments)
}

/// Parameter names of `function` read from its whole signature, so a
/// parameter list formatted across several lines is still seen. The
/// signature ends at the body's first `{` (#6970 review).
/// Names `function` binds as parameters, read from its whole signature:
/// a parameter list formatted across several lines is still seen, and a
/// destructuring pattern (`Input { subtotal }: Input`) yields the names it
/// binds. Field names in a pattern are kept too, which only widens the
/// owner-scoped set (#6970 review).
pub(crate) fn signature_parameters(function: &FunctionSummary) -> Vec<String> {
    let Some(arguments) = signature_arguments(function) else {
        return Vec::new();
    };
    split_top_level_args(&arguments)
        .iter()
        .flat_map(|argument| pattern_bindings(top_level_pattern(argument)))
        .collect()
}

/// The names of `function`'s call parameters in declaration order, the
/// `self` receiver excluded, so index `i` is the method call's argument
/// `i`. A parameter whose pattern binds more or fewer than one name
/// (`(a, b): (u8, u8)`, `_: u8`) is an empty name.
pub(crate) fn call_parameter_names(function: &FunctionSummary) -> Vec<String> {
    let Some(arguments) = signature_arguments(function) else {
        return Vec::new();
    };
    split_top_level_args(&arguments)
        .iter()
        .filter_map(|argument| {
            let pattern = top_level_pattern(argument).trim();
            let receiver = pattern.is_empty()
                || pattern.strip_prefix("mut ").unwrap_or(pattern).trim() == "self";
            if receiver {
                return None;
            }
            let mut names = pattern_bindings(pattern);
            Some(match (names.pop(), names.is_empty()) {
                (Some(name), true) => name,
                _ => String::new(),
            })
        })
        .collect()
}

/// The declared type text of the one parameter of `function` whose whole
/// pattern is exactly `name` (`flag: &str` gives `&str`), or `None` when no
/// parameter or more than one has that pattern, or it has no type.
pub(crate) fn parameter_type(function: &FunctionSummary, name: &str) -> Option<String> {
    let arguments = signature_arguments(function)?;
    let mut found = split_top_level_args(&arguments)
        .into_iter()
        .filter_map(|argument| {
            let pattern = top_level_pattern(&argument);
            (pattern.trim() == name)
                .then(|| {
                    argument
                        .get(pattern.len() + 1..)
                        .map(|ty| ty.trim().to_string())
                })
                .flatten()
        });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The contents of `function`'s parameter list with comments and strings
/// masked, so a trailing comment such as `// lo: a, b: c` on a wrapped
/// signature cannot add, split or shift parameter names (#7840).
/// The top-level parameter texts of `function`'s whole signature, including a
/// `self` receiver (`&self`, `b: ByteSize`), in order.
pub(super) fn signature_parameter_texts(function: &FunctionSummary) -> Vec<String> {
    signature_arguments(function)
        .map(|arguments| split_top_level_args(&arguments))
        .unwrap_or_default()
}

fn signature_arguments(function: &FunctionSummary) -> Option<String> {
    let masked = crate::analysis::extract::mask_comments_and_strings(&function.body);
    parameter_list_open(&masked).and_then(|open| delimited_contents_at(&masked, open))
}

/// The `(` opening the parameter list: the first one after `fn` that sits
/// outside the generic parameter list (`fn apply<F: Fn(u8)>(f: F)`).
fn parameter_list_open(body: &str) -> Option<usize> {
    let start = body.find("fn ").map_or(0, |at| at + 3);
    let mut angle = 0i32;
    let mut previous = ' ';
    for (offset, ch) in body[start..].char_indices() {
        let arrow = previous == '-';
        previous = ch;
        match ch {
            '<' => angle += 1,
            '>' if !arrow => angle -= 1,
            '(' if angle == 0 => return Some(start + offset),
            '{' | ';' => return None,
            _ => {}
        }
    }
    None
}

/// The pattern of one parameter: the text before its top-level `:`.
fn top_level_pattern(argument: &str) -> &str {
    let bytes = argument.as_bytes();
    let mut depth = 0i32;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' | b'<' => depth += 1,
            b')' | b']' | b'}' | b'>' => depth -= 1,
            b':' if depth == 0 => {
                let path = bytes.get(index + 1) == Some(&b':')
                    || index.checked_sub(1).and_then(|at| bytes.get(at)) == Some(&b':');
                if !path {
                    return &argument[..index];
                }
            }
            _ => {}
        }
    }
    ""
}

/// Lowercase identifiers a parameter pattern names, without `ref`, `mut`,
/// `self` or path roots.
fn pattern_bindings(pattern: &str) -> Vec<String> {
    pattern
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| {
            word.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                && !matches!(*word, "_" | "ref" | "mut" | "self" | "crate" | "super")
        })
        .map(str::to_string)
        .collect()
}

fn parameters_in_arguments(arguments: &str) -> Vec<String> {
    split_top_level_args(arguments)
        .into_iter()
        .filter_map(|argument| {
            argument
                .split_once(':')
                .map(|(name, _)| name.trim().to_string())
        })
        .filter(|name| !name.is_empty() && name != "self" && name != "&self" && name != "mut self")
        .collect()
}

fn boundary_operand_parameter(
    function: &FunctionSummary,
    owner_source: Option<&str>,
    parameters: &[String],
    operand: &str,
    at_line: usize,
) -> Option<String> {
    parameters
        .iter()
        .find(|parameter| parameter.as_str() == operand)
        .cloned()
        .or_else(|| {
            boundary_parameter_field_projection(parameters, operand).map(|(parameter, _)| parameter)
        })
        .or_else(|| mut_boundary_parameter(function, parameters, operand, at_line))
        .or_else(|| boundary_local_operand_parameter(function, owner_source, parameters, operand))
}

pub(in crate::analysis) fn boundary_parameter_field_projection(
    parameters: &[String],
    operand: &str,
) -> Option<(String, String)> {
    let operand = operand.trim().trim_start_matches('&').trim();
    for parameter in parameters {
        let Some(rest) = operand.strip_prefix(parameter) else {
            continue;
        };
        let Some(field) = rest.strip_prefix('.') else {
            continue;
        };
        if is_plain_identifier(field) {
            return Some((parameter.clone(), field.to_string()));
        }
    }
    None
}

fn projected_boundary_field_expression(argument: &str, field: &str) -> Option<String> {
    if !is_plain_identifier(field) {
        return None;
    }
    let argument = argument.trim();
    if is_plain_identifier(argument) {
        return Some(format!("{argument}.{field}"));
    }
    let base = argument
        .strip_prefix('&')
        .map(str::trim)
        .and_then(|borrowed| {
            borrowed
                .strip_prefix("mut ")
                .map(str::trim)
                .or(Some(borrowed))
        })
        .filter(|borrowed| is_plain_identifier(borrowed))?;
    Some(format!("{base}.{field}"))
}

fn owner_rebinds_boundary_field(
    owner: &FunctionSummary,
    parameter: &str,
    field: &str,
    predicate_line: usize,
) -> bool {
    let operand = format!("{parameter}.{field}");
    // A shadowing `let` or a reassignment of the base parameter changes which
    // object the comparison reads, so the caller's field value no longer
    // reaches it. `owner_rebinds_operand` fails closed on such a binding.
    if owner_rebinds_operand(owner, parameter, predicate_line)
        || owner_rebinds_operand(owner, &operand, predicate_line)
    {
        return true;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    masked.lines().enumerate().any(|(offset, line)| {
        owner.start_line.saturating_add(offset) <= predicate_line
            && owner_line_assigns_field(line, &operand)
    })
}

fn owner_line_assigns_field(line: &str, operand: &str) -> bool {
    let line = code_line_before_comment(line);
    let trimmed = line.trim_start();
    trimmed.strip_prefix(operand).is_some_and(|rest| {
        let rest = rest.trim_start();
        (rest.starts_with('=') && !rest.starts_with("=="))
            || ["+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "<<=", ">>="]
                .iter()
                .any(|assignment| rest.starts_with(assignment))
    })
}

/// Whether a field value that merely *names* the boundary constant (`CURRENT`)
/// is that owner constant for this test: declared once, and not shadowed by a
/// declaration in the test file. A spelled value (`7`) never needs this.
fn boundary_field_identity_permitted(
    owner: &FunctionSummary,
    constant: &BoundaryConstant,
    test: &TestSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    constant.lookup.is_declared_once()
        && !crate::analysis::value_resolution::test_file_may_shadow_constant(
            &owner.file,
            &test.file,
            index
                .files()
                .get(&test.file)
                .map(|facts| facts.data().source.as_ref()),
            &constant.name,
        )
}

fn field_boundary_values_equal(
    input: &str,
    boundary: &str,
    constant: &BoundaryConstant,
    identity_permitted: bool,
) -> bool {
    if comparable_value(input) == comparable_value(boundary) {
        return true;
    }
    identity_permitted && constant.offset == 0 && input.trim() == constant.name
}

#[allow(
    clippy::too_many_arguments,
    reason = "policy:6671-field-boundary-scan: one scan authority over owner tests and call sites"
)]
fn collect_boundary_field_values_at_owner_calls<F>(
    owner: &FunctionSummary,
    parameters: &[String],
    operand: &str,
    predicate_line: usize,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
    constant: Option<&BoundaryConstant>,
    mut emit: F,
) where
    F: FnMut(&TestSummary, usize, &str, &str, bool),
{
    let Some((parameter, field)) = boundary_parameter_field_projection(parameters, operand) else {
        return;
    };
    if owner_rebinds_boundary_field(owner, &parameter, &field, predicate_line) {
        return;
    }
    let Some(position) = parameters.iter().position(|name| name == &parameter) else {
        return;
    };
    for test in related_tests {
        // Only a value that names the constant depends on which declaration
        // the test file means; a spelled literal is judged on its own value.
        let identity_permitted = constant.is_some_and(|constant| {
            boundary_field_identity_permitted(owner, constant, test, index)
        });
        let file_scan = crate::analysis::value_resolution::FileValueScan::build(test, index);
        let env_facts =
            crate::analysis::value_resolution::ValueEnvFacts::build(test, &file_scan, index);
        for call in test.body_calls() {
            if call.name != owner.name {
                continue;
            }
            if !super::call_identity::qualified_owner_calls_resolve(
                index, owner, test, &call.text, call.line,
            ) {
                continue;
            }
            let Some(text) = owner_name_call_text(&call.text, &owner.name, is_free(owner)) else {
                continue;
            };
            let Some(arguments) = call_arguments(text, &call.name) else {
                continue;
            };
            let Some(argument) = arguments.get(position) else {
                continue;
            };
            let Some(projected) = projected_boundary_field_expression(argument, &field) else {
                continue;
            };
            for (value, _) in
                env_facts.resolve_at_call(&projected, call.line, &call.name, &call.text)
            {
                emit(test, call.line, &call.text, &value, identity_permitted);
            }
        }
    }
}

fn boundary_operand_values_at_owner_calls(
    owner: &FunctionSummary,
    operand: &str,
    predicate_line: usize,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<String> {
    let parameters = function_parameters(owner);
    let mut values = Vec::new();
    collect_boundary_field_values_at_owner_calls(
        owner,
        &parameters,
        operand,
        predicate_line,
        related_tests,
        index,
        None,
        |_test, _line, _text, value, _identity_permitted| {
            if !values.iter().any(|existing| existing == value) {
                values.push(value.to_string());
            }
        },
    );
    values
}

/// Whether some related test's owner call passes the boundary value in the
/// compared field. A value that only names the constant counts for a test
/// only when that test file does not shadow the constant (#6671).
fn field_boundary_value_observed_at_owner_calls(
    owner: &FunctionSummary,
    operand: &str,
    predicate_line: usize,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
    boundary_value: &str,
    constant: &BoundaryConstant,
) -> bool {
    let parameters = function_parameters(owner);
    let mut observed = false;
    collect_boundary_field_values_at_owner_calls(
        owner,
        &parameters,
        operand,
        predicate_line,
        related_tests,
        index,
        Some(constant),
        |_test, _line, _text, value, identity_permitted| {
            observed |=
                field_boundary_values_equal(value, boundary_value, constant, identity_permitted);
        },
    );
    observed
}

fn boundary_side_values_equal(
    input: &str,
    boundary: &str,
    constant: Option<&BoundaryConstant>,
) -> bool {
    if comparable_value(input) == comparable_value(boundary) {
        return true;
    }
    constant.is_some_and(|constant| constant.offset == 0 && input == constant.name)
}

/// A `mut n` parameter as the operand `n` (#10306): the signature keeps the
/// pattern text, so the plain-name lookup misses it. It maps only while the
/// caller's value is what the comparison at `at_line` reads (see
/// [`crate::analysis::syntax::mut_parameter_unwritten_at`]), and it keeps
/// its `mut` spelling so the test-call rows keyed by it still match.
fn mut_boundary_parameter(
    function: &FunctionSummary,
    parameters: &[String],
    operand: &str,
    at_line: usize,
) -> Option<String> {
    let spelled = format!("mut {operand}");
    let parameter = parameters.iter().find(|parameter| **parameter == spelled)?;
    crate::analysis::syntax::mut_parameter_unwritten_at(
        &function.body,
        operand,
        at_line.checked_sub(function.start_line)?,
    )
    .then(|| parameter.clone())
}

fn boundary_local_operand_parameter(
    function: &FunctionSummary,
    owner_source: Option<&str>,
    parameters: &[String],
    operand: &str,
) -> Option<String> {
    // A numeric literal (`17`) is never a local, so it aliases no parameter;
    // a `Some(17)` literal pattern binds nothing. This is the seam path's
    // rule (`local_operand_alias::is_numeric_literal`, #15189). Each arm of
    // an `a > N` chain compares its own literal, so without it every changed
    // comparison scanned the whole owner body for that literal (#11738).
    if operand.is_empty()
        || crate::analysis::test_grip_evidence::local_operand_alias::is_numeric_literal(operand)
    {
        return None;
    }
    for parameter in parameters {
        if body_contains_wrapped_local_alias(&function.body, "Some", operand, parameter)
            || body_contains_wrapped_local_alias(&function.body, "Ok", operand, parameter)
            || body_contains_direct_local_alias(&function.body, operand, parameter)
            // A bare pattern name may resolve to a constant in scope
            // (`const p: i64 = 0;`), which the guard then compares instead
            // of the scrutinee; without the owner file that stays unread,
            // and so does a file whose items a macro may declare.
            // The cheap body read runs first, so only a real guard alias
            // pays for the owner file's parse.
            || (body_contains_guard_binding_alias(&function.body, operand, parameter)
                && owner_source.is_some_and(|source| {
                    !may_name_constant(source, operand)
                        && !may_declare_items_in_owner_scope(source, &function.name)
                }))
        {
            return Some(parameter.clone());
        }
    }
    None
}

fn body_contains_wrapped_local_alias(
    body: &str,
    wrapper: &str,
    operand: &str,
    parameter: &str,
) -> bool {
    body.lines().any(|line| {
        let line = code_line_before_comment(line);
        let prefix = format!("if let {wrapper}({operand}) = ");
        line.strip_prefix(&prefix)
            .is_some_and(|rest| starts_with_identifier_token(rest, parameter))
    }) || (body_contains_match_parameter(body, parameter)
        && body_contains_wrapper_pattern(body, wrapper, operand))
}

fn body_contains_match_parameter(body: &str, parameter: &str) -> bool {
    body.lines().any(|line| {
        let line = code_line_before_comment(line);
        if is_comment_line(line) {
            return false;
        }
        line.find("match ")
            .map(|index| &line[index + "match ".len()..])
            .is_some_and(|rest| starts_with_identifier_token(rest, parameter))
    })
}

fn body_contains_wrapper_pattern(body: &str, wrapper: &str, operand: &str) -> bool {
    let pattern = format!("{wrapper}({operand})");
    body.lines().any(|line| {
        let line = code_line_before_comment(line);
        !is_comment_line(line) && line.contains(&pattern)
    })
}

fn code_line_before_comment(line: &str) -> &str {
    let line = line.trim();
    let line = line.split_once("//").map_or(line, |(code, _comment)| code);
    line.split_once("/*")
        .map_or(line, |(code, _comment)| code)
        .trim()
}

fn is_comment_line(line: &str) -> bool {
    line.starts_with("//") || line.starts_with("/*") || line.starts_with('*')
}

fn starts_with_identifier_token(text: &str, token: &str) -> bool {
    let text = text.trim_start();
    let end = text
        .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .unwrap_or(text.len());
    end > 0 && &text[..end] == token
}

/// A guarded binding arm (`p if 100 <= p =>`) in the body's only `match`,
/// whose scrutinee is the parameter itself, binds the parameter's value to
/// `p`, so the guard's boundary reads the parameter's inputs. Any second
/// `match` (an arm could belong to either), any mention of the name off a
/// guard line (a `let`, a loop variable, a closure parameter), any mention
/// of the parameter outside the signature and the `match` line (a rebinding
/// or shadowing), or a binding that is not a bare identifier leaves the
/// operand unread.
fn body_contains_guard_binding_alias(body: &str, operand: &str, parameter: &str) -> bool {
    // Comments and string contents are masked to spaces rather than cut
    // per line: a line-level cut at `//` or `/*` (even inside a string)
    // or a skipped `*`-led continuation line would hide a rebinding
    // written after it (`/* shift */ let points = points - 50;`).
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let code = masked
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    // The keyword as a token, so `match(other) {` and a `match` ending
    // its line count too; a raw identifier `r#match` is a name, not one.
    let matches = code
        .iter()
        .map(|line| {
            line.replace("r#", "r_")
                .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                .filter(|word| *word == "match")
                .count()
        })
        .sum::<usize>();
    let guard = format!("{operand} if ");
    matches == 1
        && body_contains_match_parameter(&masked, parameter)
        && code.iter().any(|line| {
            line.find("match ")
                .map(|index| line[index + "match ".len()..].trim_start())
                .is_some_and(|rest| {
                    rest.strip_prefix(parameter)
                        .is_some_and(|tail| tail.trim_start().starts_with('{'))
                })
        })
        && code.iter().any(|line| line.starts_with(&guard))
        // Every other mention binds or reads some other `operand` (a loop
        // variable, a closure parameter, a `let`), so the name is read as
        // the arm binding only inside a guard, between `if` and `=>`. An
        // arm body on the same line may rebind it (`=> { let p = 10; ...`),
        // and a closure in the guard (`|p: i64|`) may shadow it, so either
        // leaves it unread.
        && code
            .iter()
            .filter(|line| mentions_identifier(line, operand))
            .all(|line| guard_reads_only_the_binding(line, &guard, operand))
        // The parameter itself must reach the `match` unchanged: any other
        // mention (`let points = points - 50;`, a closure `|points|`) may
        // rebind or shadow it, so the test argument is not the scrutinee.
        // The body opens with the signature, the parameter's one binding,
        // which ends at its first `{`: a multiline signature declares the
        // parameter on later lines, and a statement after the `{` on the
        // signature line (`{ let points = points - 50; match points {`)
        // is body code.
        && masked
            .split_once('{')
            .map_or("", |(_signature, rest)| rest)
            .lines()
            .map(str::trim)
            .filter(|line| mentions_identifier(line, parameter))
            .all(|line| {
                line.strip_prefix("match ").is_some_and(|rest| {
                    rest.strip_prefix(parameter)
                        .is_some_and(|tail| tail.trim() == "{")
                })
            })
}

/// `line` is a one-line guarded arm (`p if 100 <= p => ...`) whose
/// binding `operand` appears only in the guard, never after the `=>`, and
/// whose guard is a plain expression: no block, statement or closure
/// (`{ let p = other; 100 < p }`, `|p: i64|`) that could rebind it.
fn guard_reads_only_the_binding(line: &str, guard: &str, operand: &str) -> bool {
    let Some(rest) = line.strip_prefix(guard) else {
        return false;
    };
    let Some((condition, body)) = rest.split_once("=>") else {
        return false;
    };
    // `|` covers `||` too: an or-guard is one predicate shape whose
    // boundary has no single test value (`p == -1000 || 100 < p`), so the
    // binding is left unread there as well.
    let rebinds = condition.contains(['{', '}', ';', '|'])
        || ["let", "for", "match", "while", "loop"]
            .iter()
            .any(|keyword| mentions_identifier(condition, keyword));
    !mentions_identifier(body, operand) && !rebinds
}

fn mentions_identifier(line: &str, name: &str) -> bool {
    line.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|word| word == name)
}

fn body_contains_direct_local_alias(body: &str, operand: &str, parameter: &str) -> bool {
    body.lines().any(|line| {
        let line = line.trim().trim_end_matches(';').trim();
        let Some(binding) = line.strip_prefix("let ") else {
            return false;
        };
        let Some((left, right)) = binding.split_once('=') else {
            return false;
        };
        let local_name = left.split_once(':').map(|(name, _)| name).unwrap_or(left);
        local_name.trim() == operand && right.trim() == parameter
    })
}

/// A `return_value` probe's changed expression is one bare relational
/// comparison (`x > 101`), so the returned bool is the changed predicate and
/// its boundary is the boundary a `predicate` probe on the same line reads.
/// When the predicate lens resolves a missing boundary discriminator for it,
/// the probe reads that gap too: reaching the owner with inputs that never
/// separate the old and new threshold is not an activated change. A compound (`&&`/`||`)
/// or non-comparison expression keeps the return-value reading.
///
/// The probe re-read as the bare comparison it returns, when it is one. An
/// explicit `return x > 101;` is the same returned comparison as the implicit
/// tail `x > 101`, so a leading `return ` and trailing `;` are dropped from the
/// changed and prior text before boundary extraction (#9116). Only the
/// comparison itself is exposed: a comparison nested in a call, index,
/// turbofish or compound value never normalises to one and keeps the
/// return-value reading.
pub(in crate::analysis) fn returned_comparison_view(probe: &Probe) -> Option<Probe> {
    if !matches!(probe.family, ProbeFamily::ReturnValue) {
        return None;
    }
    let (expression, _) = strip_explicit_return(&probe.expression);
    // A genuine returned comparison only: the operator must sit at the top
    // level of both texts, explicit `return` or implicit tail alike. A
    // turbofish `sum::<u64>() + 25 * 2`, a call/index-nested comparison or
    // any other arithmetic rewrite contains comparison-shaped tokens
    // without being one, and keeps the return-value reading.
    if !is_top_level_comparison(&expression) {
        return None;
    }
    let before = probe.before.as_deref().map(|before| {
        let (before, before_explicit) = strip_explicit_return(before);
        (before, before_explicit)
    });
    if let Some((before, _)) = &before
        && !is_top_level_comparison(before)
    {
        return None;
    }
    if expression.contains("&&")
        || expression.contains("||")
        || comparison_operands(&expression).is_none()
        || !before
            .as_ref()
            .is_some_and(|(before, _)| same_comparison_shape(before, &expression))
    {
        return None;
    }
    let mut view = probe.clone();
    view.expression = expression;
    view.before = before.map(|(before, _)| before);
    Some(view)
}

/// `return x > 1;` -> (`x > 1`, true); a text without a leading `return`
/// keyword comes back unchanged and `false`. The keyword must be followed by
/// whitespace (space, tab, newline), so `returnx > 1`, `return_x > 1` and
/// `returned > 1` stay identifiers.
fn strip_explicit_return(text: &str) -> (String, bool) {
    let trimmed = text.trim();
    match trimmed.strip_prefix("return") {
        Some(rest) if rest.starts_with(char::is_whitespace) => {
            (rest.trim().trim_end_matches(';').trim().to_string(), true)
        }
        _ => (text.to_string(), false),
    }
}

/// One relational comparison whose operator sits outside every bracket, with
/// no turbofish: `x > 101` and `(a + 1) > 5` qualify; `f(a > 1)`,
/// `v[a > 1]` and `x.parse::<i32>() > 5` do not.
fn is_top_level_comparison(expression: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(expression);
    let mut head = masked.trim_start();
    for keyword in ["async", "move"] {
        if let Some(rest) = head.strip_prefix(keyword)
            && rest.starts_with(|ch: char| ch.is_whitespace() || ch == '|')
        {
            head = rest.trim_start();
        }
    }
    if head.starts_with('|') {
        return false;
    }
    if expression.contains("::<") {
        return false;
    }
    let chars: Vec<char> = expression.chars().collect();
    let mut depth = 0i32;
    let mut top_level = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars.get(index).copied().unwrap_or(' ');
        index += 1;
        match ch {
            '"' => {
                // A raw string has no escapes; its end cannot be found by this
                // scan, so it is not a recognised comparison.
                if matches!(
                    index.checked_sub(2).and_then(|i| chars.get(i)),
                    Some('r' | '#')
                ) {
                    return false;
                }
                loop {
                    match chars.get(index) {
                        None => return false,
                        Some('\\') => index += 2,
                        Some('"') => {
                            index += 1;
                            break;
                        }
                        Some(_) => index += 1,
                    }
                }
            }
            '\'' => {
                // Only a `'x'` or `'\...'` shape is a char literal; anything
                // else (`'a` lifetimes, labels) keeps the plain scan.
                if chars.get(index) == Some(&'\\') {
                    // Skip the backslash and the escaped char, then find the
                    // closing quote (`'\n'`, `'\''`, `'\x41'`, `'\u{41}'`).
                    match chars
                        .get(index + 2..)
                        .and_then(|rest| rest.iter().position(|c| *c == '\''))
                    {
                        Some(offset) => index += 2 + offset + 1,
                        None => return false,
                    }
                } else if chars.get(index + 1) == Some(&'\'') {
                    index += 2;
                }
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            '=' if depth == 0 && chars.get(index) == Some(&'>') => return false,
            '<' | '>' | '=' | '!' if depth == 0 => top_level += 1,
            '<' | '>' => return false,
            _ => {}
        }
    }
    depth == 0 && top_level > 0
}

/// Whether `before` and `after` are bare comparisons in the same operator
/// family (`>`/`>=`, `<`/`<=`, `==`, `!=`) on the same left operand, so only
/// the boundary differs. An operator change across families (`x == 100` to
/// `x > 101`) can separate the versions at an off-boundary input, so it keeps
/// the return-value reading.
fn same_comparison_shape(before: &str, after: &str) -> bool {
    fn operator_and_left(expression: &str) -> Option<(&'static str, String)> {
        for (operator, family) in [
            (">=", ">"),
            ("<=", "<"),
            ("==", "=="),
            ("!=", "!="),
            (">", ">"),
            ("<", "<"),
        ] {
            if let Some((left, right)) = expression.split_once(operator) {
                let left = clean_operand(left);
                if !left.is_empty() && !clean_operand(right).is_empty() {
                    return Some((family, left));
                }
            }
        }
        None
    }
    match (operator_and_left(before), operator_and_left(after)) {
        (Some(before), Some(after)) => before == after,
        _ => false,
    }
}

/// The changed line is an equality (`==` or `!=`) and a decision before it can
/// take a row away from it (#10856).
fn equality_line_may_be_diverted(
    probe: &Probe,
    owner: &FunctionSummary,
    owner_source: Option<&str>,
) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&probe.expression);
    // The comparison the boundary reads, chosen as `comparison_operands`
    // does: a compound line whose credited comparison is `<` or `>=` keeps
    // its unchanged `==` conjunct out of this rule.
    let operator = [">=", "<=", "==", "!=", ">", "<"]
        .into_iter()
        .find(|operator| masked.contains(operator));
    // A match-arm line (`p if other == 0 =>`) is ordered by its match: the
    // enclosing `match` before it is not a diversion, but an earlier arm, an
    // earlier statement or an early return still is. Read on the masked line,
    // so a `=>` inside a string or comment does not count.
    let on_match_arm = owner_source
        .and_then(|source| source.lines().nth(probe.location.line.saturating_sub(1)))
        .is_some_and(|line| {
            crate::analysis::language::mask_rust_comments_and_strings(line).contains("=>")
        });
    matches!(operator, Some("==" | "!="))
        && !first_decision_is_clear(owner, owner_source, probe, on_match_arm)
}

fn first_decision_is_clear(
    owner: &FunctionSummary,
    owner_source: Option<&str>,
    probe: &Probe,
    on_match_arm: bool,
) -> bool {
    // No source model at all (only unit helpers that build an owner without
    // its file): nothing to read, so this guard does not apply. Production
    // owners always come from an indexed file.
    owner_source.is_none_or(|source| {
        changed_line_is_first_decision(owner.start_line, source, probe.location.line, on_match_arm)
    })
}

/// Whether nothing in `owner` before the changed line can divert a row away
/// from it: no earlier `if`, `match`, loop, `return`, `?`, `break` or
/// `continue`. A row that an earlier branch or early return handles never
/// reaches the changed predicate, so equal-to-a-constant rows prove nothing
/// about it (#10856). Fails closed on unreadable source.
fn changed_line_is_first_decision(
    start_line: usize,
    source: &str,
    line: usize,
    on_match_arm: bool,
) -> bool {
    let head: Vec<&str> = source
        .lines()
        .skip(start_line.saturating_sub(1))
        .take(line.saturating_sub(start_line))
        .collect();
    if head.is_empty() {
        return false;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&head.join("\n"));
    // The signature (up to the body's opening brace) is not control flow.
    let Some((_, body)) = masked.split_once('{') else {
        return false;
    };
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    if body.contains('?') || body.contains("=>") {
        return false;
    }
    // On a match arm the one enclosing `match` is allowed; every other
    // decision, and every earlier arm (`=>`, refused above), still diverts.
    let mut enclosing_match_left = usize::from(on_match_arm);
    !body.split(|ch: char| !is_word(ch)).any(|word| {
        if word == "match" && enclosing_match_left > 0 {
            enclosing_match_left -= 1;
            return false;
        }
        matches!(
            word,
            "if" | "else" | "match" | "while" | "for" | "loop" | "return" | "break" | "continue"
        )
    })
}

/// The literal a changed bare equality line replaced: `before` and
/// `probe.expression` are both exactly `left == literal` (or `!=`, after
/// an optional leading `if` and trailing `{`) with the same left operand and
/// operator, and two different single literals (a string, a char or a plain
/// integer). `None` for anything else, so a compound predicate, a changed
/// left operand and a computed or named constant never qualify.
struct ReplacedConstant {
    /// The literal as it was spelled before the edit (`"alpha"`).
    text: String,
    /// Its value in the shared operand rendering.
    value: String,
}

fn replaced_equality_constant(
    probe: &Probe,
    owner: &FunctionSummary,
    owner_source: Option<&str>,
) -> Option<ReplacedConstant> {
    changed_line_is_first_decision(owner.start_line, owner_source?, probe.location.line, false)
        .then(|| replaced_literal_swap(probe))
        .flatten()
}

/// A bare `left == literal` or `left != literal` comparison (whitespace-free
/// left side, operator, literal text): one operator, no connective, and a
/// right side that is a single string or char literal or a digits-only
/// integer. `None` for any other shape.
fn bare_equality(text: &str) -> Option<(String, &'static str, String)> {
    let text = text.trim();
    let text = text.strip_prefix("if ").unwrap_or(text);
    let text = text.strip_suffix('{').unwrap_or(text).trim();
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    if masked.len() != text.len()
        || ["&&", "||", ">=", "<=", "<", ">", "?", ";", "=>", "|"]
            .iter()
            .any(|token| masked.contains(token))
    {
        return None;
    }
    let operator = match (masked.matches("==").count(), masked.matches("!=").count()) {
        (1, 0) => "==",
        (0, 1) => "!=",
        _ => return None,
    };
    let at = masked.find(operator)?;
    let left = text.get(..at)?;
    let right = text.get(at + operator.len()..)?.trim();
    let literal = !right.is_empty()
        && if right.starts_with('"') || right.starts_with('\'') {
            super::match_transfer::is_single_literal(right)
        } else {
            right.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
        };
    (literal && !left.trim().is_empty()).then(|| {
        (
            left.split_whitespace().collect::<String>(),
            operator,
            right.to_string(),
        )
    })
}

fn replaced_literal_swap(probe: &Probe) -> Option<ReplacedConstant> {
    let (before_left, before_operator, before_literal) = bare_equality(probe.before.as_deref()?)?;
    let (after_left, after_operator, after_literal) = bare_equality(&probe.expression)?;
    if before_left != after_left
        || before_operator != after_operator
        || before_literal == after_literal
    {
        return None;
    }
    let value = literal_operand_value(&before_literal)?;
    // `5` to `05` or `"a"` to `"\u{61}"` is the same value: nothing flips.
    if same_literal_value(&value, &literal_operand_value(&after_literal)?) {
        return None;
    }
    Some(ReplacedConstant {
        text: before_literal,
        value,
    })
}

pub(in crate::analysis) fn comparison_operands(expression: &str) -> Option<(String, String)> {
    for operator in [">=", "<=", "==", "!=", ">", "<"] {
        if let Some((left, right)) = expression.split_once(operator) {
            let left = clean_operand(left);
            let right = clean_operand(right);
            if !left.is_empty() && !right.is_empty() {
                return Some((left, right));
            }
        }
    }
    None
}

/// The comparison operands with the owner-bound side first. A reversed
/// predicate (`100 < amount`) compares the parameter on the right, but
/// every boundary resolver reads the left operand as the tested input and
/// the right one as the boundary, so the operands swap when only the right
/// side binds to a parameter or a local (#4228). Equality is symmetric,
/// so the swap changes which side is looked up, not what is compared.
fn oriented_comparison_operands(
    owner: &FunctionSummary,
    owner_source: Option<&str>,
    parameters: &[String],
    expression: &str,
    before: Option<&str>,
    predicate_line: usize,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<(String, String)> {
    let (left, right) = comparison_operands(changed_comparison_conjunct(expression, before)?)?;
    let owner_bound = |operand: &str| {
        boundary_operand_parameter(owner, owner_source, parameters, operand, predicate_line).is_some()
            || live_local_initializer(owner, operand, predicate_line).is_some()
            // Any declared local keeps the left side, as before #4228:
            // the swap exists for literals, not to reinterpret locals.
            || owner_declares_local(owner, operand, usize::MAX)
            || is_parameter_expression(owner, operand, parameters, predicate_line, index)
    };
    if !owner_bound(&left) && owner_bound(&right) {
        return Some((right, left));
    }
    Some((left, right))
}

/// The one comparison a `&&`/`||` predicate's boundary reading may use.
/// Comparison binds tighter than `&&` and `||`, so `a && b > 1` is
/// `a && (b > 1)`; splitting the whole text at `>` would read `a && b` as
/// the compared operand and name a boundary no input can sit on
/// (`a && b == 1`, #9637). A predicate without a top-level connective is
/// read whole, as before. Otherwise exactly one top-level operand may be a
/// comparison, and when the pre-edit text is known it must not already
/// hold that same operand: an edit to another operand (`x > 1 && a` to
/// `x > 1 && b`) does not move `x`'s boundary. Anything else, including
/// text the bounded scanner cannot balance (with or without a connective)
/// and a continuation line that starts with `&&` or `||`, has no single
/// boundary here.
pub(in crate::analysis) fn changed_comparison_conjunct<'a>(
    expression: &'a str,
    before: Option<&str>,
) -> Option<&'a str> {
    let operands = top_level_connective_operands(expression)?;
    if operands.len() == 1 {
        return Some(expression);
    }
    if let Some(added) =
        before.and_then(|before| added_equality_disjunct(expression, &operands, before))
    {
        return Some(added);
    }
    let mut comparisons = operands
        .iter()
        .copied()
        .filter(|operand| comparison_operands(&mask_literal_bodies(operand)).is_some());
    let comparison = comparisons.next()?;
    if comparisons.next().is_some() {
        return None;
    }
    let normalized = |text: &str| {
        let cleaned = clean_operand(text);
        let in_literal = literal_body_bytes(&cleaned);
        cleaned
            .char_indices()
            .filter(|(at, character)| {
                !character.is_whitespace() || in_literal.get(*at).copied().unwrap_or(false)
            })
            .map(|(_, character)| character)
            .collect::<String>()
    };
    let changed = normalized(comparison);
    if let Some(before) = before {
        let before_operands = top_level_connective_operands(before)?;
        if before_operands
            .iter()
            .any(|operand| normalized(operand) == changed)
        {
            return None;
        }
    }
    Some(comparison)
}

/// #14726: the one comparison an edit added as a new `||` disjunct of a bare
/// equality, `x == A` to `x == A || x == B` (either order). An input equal to
/// `B` makes the added disjunct true and the kept one false, because `A` and
/// `B` are different literal values, so that input flips the predicate and
/// `x == B` is its boundary reading. Every part is fail-closed: the
/// pre-edit text must be one bare `==` comparison kept verbatim as one
/// operand, the connective must be a single top-level `||`, the added
/// operand must be a bare `==` on the same left side, and both right sides
/// must be literals whose values differ. Any other shape, including an added
/// `&&` conjunct, a `!=` or ordered comparison, a third operand, a left side
/// that is not a plain place path (a call or index), an escaped literal, or a
/// second literal equal in value to the first (`5` and `05`), keeps the
/// two-comparison refusal (RIPR-SPEC-0158).
fn added_equality_disjunct<'a>(
    expression: &'a str,
    operands: &[&'a str],
    before: &str,
) -> Option<&'a str> {
    let [first, second] = operands else {
        return None;
    };
    let base = expression.as_ptr() as usize;
    let gap_start = first.as_ptr() as usize - base + first.len();
    let gap_end = second.as_ptr() as usize - base;
    if expression.get(gap_start..gap_end)?.trim() != "||" {
        return None;
    }
    if top_level_connective_operands(before)?.len() != 1 {
        return None;
    }
    let kept = bare_equality(before)?;
    let added = match (bare_equality(first), bare_equality(second)) {
        (Some(one), Some(two)) if one == kept => (*second, two),
        (Some(one), Some(two)) if two == kept => (*first, one),
        _ => return None,
    };
    let (kept_left, kept_operator, kept_literal) = kept;
    let (added_text, (added_left, added_operator, added_literal)) = added;
    if kept_operator != "==" || added_operator != "==" || added_left != kept_left {
        return None;
    }
    // Both sides must name the same value: a plain place path (`flag`,
    // `self.mode`), never a call or index that may read a different value on
    // each evaluation (`it.next() == 1 || it.next() == 2`).
    let place_path = kept_left.split('.').all(|segment| {
        segment
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && segment
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    });
    // An escape can spell one value two ways (`"A"` and `"\x41"`), which the
    // textual literal comparison would read as different values.
    if !place_path || kept_literal.contains('\\') || added_literal.contains('\\') {
        return None;
    }
    let kept_value = literal_operand_value(&kept_literal)?;
    let added_value = literal_operand_value(&added_literal)?;
    (!same_literal_value(&kept_value, &added_value)).then_some(added_text)
}

/// `text` with every string and char literal body byte replaced by `x`, so a
/// quoted operator (`s.starts_with('>')`, `s.contains("<")`) never reads as
/// a comparison.
fn mask_literal_bodies(text: &str) -> String {
    let in_literal = literal_body_bytes(text);
    let mut masked = String::with_capacity(text.len());
    for (at, character) in text.char_indices() {
        if in_literal.get(at).copied().unwrap_or(false) {
            masked.push('x');
        } else {
            masked.push(character);
        }
    }
    masked
}

/// Per byte of `text`, whether it sits inside a string or char literal's
/// body (between, not on, the quotes). Uses the same bounded char-literal
/// rule as [`top_level_connective_operands`]; an unterminated string marks
/// the rest of the text.
fn literal_body_bytes(text: &str) -> Vec<bool> {
    let bytes = text.as_bytes();
    let mut in_literal = vec![false; bytes.len()];
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let open = index;
                index += 1;
                while index < bytes.len() && bytes[index] != b'"' {
                    if bytes[index] == b'\\' {
                        index += 1;
                    }
                    index += 1;
                }
                let close = index.min(bytes.len());
                for flag in &mut in_literal[open + 1..close] {
                    *flag = true;
                }
            }
            b'\'' => {
                let body = if bytes.get(index + 1) == Some(&b'\\') {
                    index + 3
                } else {
                    index + 2
                };
                if let Some(close) = bytes
                    .get(body..)
                    .and_then(|rest| rest.iter().take(10).position(|byte| *byte == b'\''))
                    .filter(|close| bytes[index + 1] == b'\\' || *close < 4)
                {
                    let close = body + close;
                    for flag in &mut in_literal[index + 1..close] {
                        *flag = true;
                    }
                    index = close;
                }
            }
            _ => {}
        }
        index += 1;
    }
    in_literal
}

/// The operands of `expression` split at top-level `&&` and `||`, outside
/// brackets and string or char literals. `None` when the text has an
/// unbalanced closing bracket, an unterminated string, a block comment, or
/// an empty operand (text after a `//` line comment is not read),
/// so a shape the scanner cannot read is never split by guess.
fn top_level_connective_operands(expression: &str) -> Option<Vec<&str>> {
    let bytes = expression.as_bytes();
    let mut operands = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut index = 0;
    let mut end = bytes.len();
    while index < bytes.len() {
        match bytes[index] {
            // A line comment ends the predicate text; a block comment is a
            // shape this bounded scan does not read.
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                end = index;
                break;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => return None,
            b'"' => {
                index += 1;
                while index < bytes.len() && bytes[index] != b'"' {
                    if bytes[index] == b'\\' {
                        index += 1;
                    }
                    index += 1;
                }
                if index >= bytes.len() {
                    return None;
                }
            }
            b'\'' => {
                // A char literal (`'-'`, `'é'`, `'\\''`) closes within a few
                // bytes; a lifetime (`'a`) has no close and is one byte.
                let body = if bytes.get(index + 1) == Some(&b'\\') {
                    index + 3
                } else {
                    index + 2
                };
                if let Some(close) = bytes
                    .get(body..)
                    .and_then(|rest| rest.iter().take(10).position(|byte| *byte == b'\''))
                    .filter(|close| bytes[index + 1] == b'\\' || *close < 4)
                {
                    index = body + close;
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b'&' if depth == 0 && bytes.get(index + 1) == Some(&b'&') => {
                operands.push(expression[start..index].trim());
                index += 2;
                start = index;
                continue;
            }
            b'|' if bytes.get(index + 1) == Some(&b'|') && depth == 0 => {
                operands.push(expression[start..index].trim());
                index += 2;
                start = index;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    operands.push(expression[start..end].trim());
    if operands.len() > 1 && operands.iter().any(|operand| operand.is_empty()) {
        return None;
    }
    Some(operands)
}

fn clean_operand(operand: &str) -> String {
    let cleaned = operand
        .trim()
        .trim_start_matches("if ")
        .trim_end_matches('{')
        .trim_end_matches(';')
        .trim();
    let cleaned = cleaned
        .split_once('{')
        .map(|(before, _)| before.trim())
        .unwrap_or(cleaned);
    cleaned.to_string()
}

/// The constant a changed comparison's right-hand operand names
/// (`amount >= DISCOUNT_THRESHOLD` -> `DISCOUNT_THRESHOLD`), if any.
pub(in crate::analysis) fn boundary_constant_operand_name(expression: &str) -> Option<String> {
    let (_, right) = comparison_operands(expression)?;
    crate::analysis::value_resolution::constant_operand_name(&right).map(str::to_string)
}

/// A boundary operand that names a constant (`DISCOUNT_THRESHOLD`,
/// `Self::LIMIT`), with what the owner's source file says about it through
/// the shared named-constant lookup in `analysis::value_resolution`.
struct BoundaryConstant {
    name: String,
    lookup: crate::analysis::value_resolution::NamedConstant,
    /// A bounded integer offset (`CURRENT - 2` -> `-2`, #6671); zero for
    /// the bare constant. Only an offset-free operand is the boundary by
    /// identity when a test names the constant.
    offset: i128,
}

/// Resolve a comparison operand that names a constant. Only a
/// constant-shaped operand is looked up, and only in the owner's own
/// source file.
fn boundary_constant(
    owner: &FunctionSummary,
    operand: &str,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<BoundaryConstant> {
    let (name, offset) = crate::analysis::value_resolution::constant_operand_name(operand)
        .map(|name| (name, 0))
        .or_else(|| crate::analysis::value_resolution::constant_offset_operand(operand))?;
    let lookup = index.files().get(&owner.file).map_or(
        crate::analysis::value_resolution::NamedConstant::Undeclared,
        |facts| crate::analysis::value_resolution::named_constant(&facts.source, name),
    );
    Some(BoundaryConstant {
        name: name.to_string(),
        lookup,
        offset,
    })
}

/// The statically visible value of the right-hand boundary operand: its
/// literal, or the literal value of the same-file constant it names.
fn visible_operand(operand: &str, constant: Option<&BoundaryConstant>) -> Option<ExactOperand> {
    if let Some(value) = literal_operand_value(operand) {
        return Some(ExactOperand {
            provenance: format!("literal operand {operand} = {value}"),
            value,
        });
    }
    let constant = constant?;
    let declared = constant.lookup.value()?;
    let value = if constant.offset == 0 {
        declared.to_string()
    } else {
        // RIPR-SPEC-0001 named-constant rule plus a bounded integer
        // offset: `CURRENT - 2` with `const CURRENT: u32 = 7;` is 5,
        // never the offset literal 2 (#6671).
        // `NamedConstant::Value` holds only a plain decimal literal; a
        // suffixed, hex, octal, or binary initializer (`10u32`, `0x10`)
        // is `Opaque`, never reaches here, and the offset boundary then
        // stays unresolved rather than parsed from a guess.
        crate::analysis::value_resolution::offset_integer_value(declared, constant.offset)?
    };
    Some(ExactOperand {
        provenance: format!("constant {operand} = {value} (same-file const)"),
        value,
    })
}

/// RIPR-SPEC-0163 example 2 (#10108): a path-qualified scanner state such as
/// `Scan::Word` is compared as a normalized text token, so the right operand
/// `Scan::Word` of `final_state == Scan::Word` reads as that token when the
/// left side evaluated to one. The token form is the left value's own
/// (`"Scan::Word"`), never a guess from the operand's spelling alone: a left
/// that is not a quoted path token (an integer, a plain string state, an
/// unresolved side) leaves the operand unresolved as before, and a
/// SCREAMING_CASE tail stays a constant, not a state.
fn scanner_state_path_operand(operand: &str, lefts: &[ExactOperand]) -> Option<ExactOperand> {
    let identifier = |segment: &str| {
        let mut chars = segment.chars();
        chars
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
            && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };
    let is_path = |text: &str| {
        let mut segments = text.split("::");
        let first = segments.next().is_some_and(&identifier);
        let second = segments.next().is_some_and(&identifier);
        first && second && segments.all(&identifier)
    };
    let token = operand.trim();
    // A `crate::`, `self::` or `super::` prefix is a spelling the scanner
    // never returns, so it could only miss; leave such an operand unresolved.
    if !is_path(token)
        || token.starts_with("crate::")
        || token.starts_with("self::")
        || token.starts_with("super::")
        || super::text::path_value_is_constant(token)
    {
        return None;
    }
    // Only a value a helper returned can be a scanner state: a quoted call
    // argument or a literal that merely looks like a path is not (#10308).
    lefts
        .iter()
        .filter(|left| left.provenance.contains(" via helper return of "))
        .any(|left| {
            left.value
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
                .is_some_and(is_path)
        })
        .then(|| ExactOperand {
            provenance: format!("scanner state path {token}"),
            value: format!("\"{token}\""),
        })
}

/// Direct owner calls in related tests whose argument for the compared
/// parameter names the boundary constant itself (`discounted_total(
/// DISCOUNT_THRESHOLD)`): that argument is the boundary value by
/// identity, whatever its value. Requires the owner's file to declare the
/// constant exactly once, and skips a test whose own file may declare a
/// constant of the same name.
fn owner_calls_passing_constant(
    related_tests: &[&TestSummary],
    owner: &FunctionSummary,
    parameters: &[String],
    left_parameter: &str,
    constant: &BoundaryConstant,
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<(std::path::PathBuf, usize, String)> {
    let Some(position) = parameters
        .iter()
        .position(|parameter| parameter == left_parameter)
    else {
        return Vec::new();
    };
    if !constant.lookup.is_declared_once() || constant.offset != 0 {
        return Vec::new();
    }
    related_tests
        .iter()
        .filter(|test| {
            !crate::analysis::value_resolution::test_file_may_shadow_constant(
                &owner.file,
                &test.file,
                index
                    .files()
                    .get(&test.file)
                    .map(|facts| facts.data().source.as_ref()),
                &constant.name,
            )
        })
        .flat_map(|test| test.calls.iter().map(move |call| (test, call)))
        .filter(|(_, call)| call.name == owner.name)
        .filter_map(|(test, call)| {
            // A free owner's arguments come from its own call site, never a
            // same-line `Type::name(..)` (#6713).
            let text = owner_name_call_text(&call.text, &owner.name, is_free(owner))?;
            let arguments = call_arguments(text, &call.name)?;
            let argument = arguments.get(position)?;
            crate::analysis::value_resolution::argument_names_constant(argument, &constant.name)
                .then(|| (test.file.clone(), call.line, call.text.to_string()))
        })
        .collect()
}

pub(in crate::analysis) fn literal_operand_value(operand: &str) -> Option<String> {
    // A computed operand (`2 + 2`, `CURRENT - 2`) is not the literal it
    // happens to contain: reading `CURRENT - 2` as `2` names a boundary
    // the code never compares against (#6671). It stays unresolved.
    if is_computed_value_expression(operand) {
        return None;
    }
    scalar_values(operand).into_iter().next()
}

/// Whether `text` computes its value rather than spelling it: a binary
/// arithmetic or bitwise operator (`base + 1`, `CURRENT - 2`, `n * 2`,
/// `flags | 1`) or an array-repeat length (`[b'f'; 16]`, whose `16` is a
/// length, not an element value). The literals inside such an expression
/// are its operands, not its value, so RIPR-SPEC-0001's rule that a
/// computed binding is not an exact input value applies (#6672, #6671).
/// An operand may end in `)`, `]`, `}` (`{ x } + 1`) or `?`
/// (`parse(s)? - 1`).
/// String and char literal contents are skipped; a unary minus (`-5`,
/// `f(-5)`), a reference (`&x`), a dereference (`*x`), and an
/// exponent sign (`1e-5`) are not binary operators.
pub(in crate::analysis) fn is_computed_value_expression(text: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let chars: Vec<char> = masked.chars().collect();
    let mut bracket_depth = 0usize;
    // The last non-space character.
    let mut previous: Option<char> = None;
    let mut idx = 0usize;
    while idx < chars.len() {
        let ch = chars[idx];
        // A char literal (`'+'`, `'\n'`) is one operand; its contents are
        // never an operator. A lifetime (`'a`) has no closing quote.
        if ch == '\'' {
            let close = if chars.get(idx + 1) == Some(&'\\') {
                idx + 3
            } else {
                idx + 2
            };
            if chars.get(close) == Some(&'\'') {
                previous = Some('\'');
                idx = close + 1;
                continue;
            }
        }
        let after = chars.get(idx + 1).copied();
        let operand_before = previous.is_some_and(|prev| {
            prev.is_ascii_alphanumeric() || matches!(prev, '_' | ')' | ']' | '}' | '?' | '\'')
        });
        match ch {
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            ';' if bracket_depth > 0 => return true,
            // `1 << 4`, `x >> 1`: shifts compute a value too.
            '<' | '>' if operand_before && after == Some(ch) => return true,
            '+' | '-' | '*' | '/' | '%' | '^' | '&' | '|' if operand_before => {
                // `->` (return type), `&&`/`||` (boolean, not a value).
                let not_value_operator = matches!(
                    (ch, after),
                    ('-', Some('>')) | ('&', Some('&')) | ('|', Some('|'))
                );
                let exponent_sign = matches!(ch, '+' | '-') && is_float_exponent_sign(&chars, idx);
                if !not_value_operator && !exponent_sign {
                    return true;
                }
            }
            _ => {}
        }
        if !ch.is_whitespace() {
            previous = Some(ch);
        }
        idx += 1;
    }
    false
}

/// Whether the sign at `sign` is a decimal float exponent's (`1e-5`,
/// `2.5E+3`): it immediately follows the `e`/`E` of a token that is a
/// decimal mantissa. `16usize - 1`, `2isize + 1` and `0xFE - 1` end in an
/// `e`/`E` that is a suffix or a hex digit, so their signs are operators.
fn is_float_exponent_sign(chars: &[char], sign: usize) -> bool {
    let Some(exponent) = sign.checked_sub(1) else {
        return false;
    };
    if !matches!(chars[exponent], 'e' | 'E') {
        return false;
    }
    let mut start = exponent;
    while start > 0
        && (chars[start - 1].is_ascii_alphanumeric() || matches!(chars[start - 1], '_' | '.'))
    {
        start -= 1;
    }
    let mantissa = &chars[start..exponent];
    mantissa.first().is_some_and(char::is_ascii_digit)
        && mantissa
            .iter()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '_' | '.'))
}

/// Two literal values are the same constant: equal text or the same plain
/// decimal, never merely equal once underscores are erased (`"a_b"` is not
/// `"ab"`), which `comparable_value` would claim.
fn same_literal_value(left: &str, right: &str) -> bool {
    let bare = |value: &'_ str| value.trim().trim_matches('"').to_string();
    exact_values_equal(left, right) || bare(left) == bare(right)
}

fn comparable_value(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .chars()
        .filter(|ch| *ch != '_')
        .collect()
}

fn first_visible_flow_sink(flow_sinks: &[FlowSinkFact]) -> Option<&FlowSinkFact> {
    flow_sinks
        .iter()
        .find(|sink| sink.kind != FlowSinkKind::Unknown)
}

pub(super) fn list_or_unknown<T: AsRef<str>>(values: &[T]) -> String {
    if values.is_empty() {
        return "unknown".to_string();
    }

    // This list is explanation only: the decision above has already read all
    // values. Bound both the number and the bytes copied into each finding.
    const MAX_VALUES: usize = 16;
    const MAX_VALUE_BYTES: usize = 1024;
    let mut result = String::new();
    let mut retained = 0;
    for value in values.iter().take(MAX_VALUES) {
        let value = value.as_ref();
        let separator = if retained == 0 { "" } else { ", " };
        if result
            .len()
            .saturating_add(separator.len())
            .saturating_add(value.len())
            > MAX_VALUE_BYTES
        {
            break;
        }
        result.push_str(separator);
        result.push_str(value);
        retained += 1;
    }
    let elided = values.len() - retained;
    if elided > 0 {
        if retained > 0 {
            result.push_str(", ");
        }
        let noun = if elided == 1 { "value" } else { "values" };
        result.push_str(&format!("({elided} {noun} elided)"));
    }
    result
}

/// The values a related test feeds into the changed owner's inputs:
/// arguments of a direct owner call (literal or let-bound, per
/// [`owner_argument_values`]), table-row cells, and builder-method
/// arguments. Assertion arguments are oracle values (the expected side of
/// `assert_eq!(other(x), 2000)`), not inputs, and are excluded, as are the
/// derived `left == right` boundary facts. A `parameter = value` fact
/// yields its bare value.
pub(in crate::analysis) fn owner_input_values(activation: &ActivationEvidence) -> Vec<&str> {
    activation
        .observed_values
        .iter()
        .filter(|fact| {
            matches!(
                fact.context,
                ValueContext::FunctionArgument
                    | ValueContext::TableRow
                    | ValueContext::BuilderMethod
            ) && !fact.value.contains(" == ")
        })
        .map(|fact| {
            fact.value
                .split_once(" = ")
                .filter(|(parameter, _)| is_plain_identifier(parameter))
                .map_or(fact.value.as_str(), |(_, value)| value)
        })
        .collect()
}

/// The scalar values one owner-call argument carries. A literal argument
/// yields its literals; a bare identifier yields the scalar it is bound to
/// by a `let IDENT = LITERAL;` in the same test body, read through the
/// shared value-extraction authority
/// ([`crate::analysis::value_resolution::test_let_bound_literal`]) rather
/// than a second let scanner. Only a bound number or boolean counts: the
/// shared scan strips string contents, so a string binding is not an exact
/// value here. An identifier with no `let` binding may be an rstest
/// `#[case]` parameter, which yields one value per case row
/// ([`crate::analysis::value_resolution::test_case_bound_literals`]).
/// Anything else (a computed expression, a non-literal initializer)
/// yields nothing.
pub(in crate::analysis) fn owner_argument_values(
    test: &TestSummary,
    argument: &str,
) -> Vec<String> {
    owner_argument_values_in(test, argument, false)
}

/// The values an owner call's argument contributes to an input ROW. Unlike
/// [`owner_argument_values`], which also feeds the visible-literal reading of
/// a boundary gap (a literal-carrying call such as `score(order(5000))` stays
/// a visible `5000` there), a row asserts what the call received, so a
/// literal inside a call chain is that call's operand, not the argument:
/// `std::env::var("WHO").unwrap_or_default()` passes no `"WHO"` (#10484).
/// The argument is the literal only when nothing computes around it.
fn owner_row_argument_values(
    test: &TestSummary,
    argument: &str,
    text_cells: bool,
    scope: super::argument_fold::FoldScope<'_>,
) -> Vec<String> {
    if let Some(value) = scope.property_argument(argument) {
        return vec![value];
    }
    // RIPR-SPEC-0158: `level("12")` through the file's one closed parse helper
    // is the number it parses to. The helper call is no literal-carrying
    // argument, so this reads first.
    if let Some(value) = super::argument_fold::folded_parse_argument(&test.body, argument, scope) {
        return vec![value];
    }
    let values = owner_argument_values_in(test, argument, text_cells);
    if values.is_empty() {
        // RIPR-SPEC-0158: arithmetic over the test's own literal bindings
        // is the number it computes (`score(base + 1)` after `let base = 9`).
        return super::argument_fold::folded_argument(&test.body, argument, scope)
            .into_iter()
            .collect();
    }
    if passes_literals_through(strip_literal_wrappers(argument), 0) {
        values
    } else {
        Vec::new()
    }
}

/// [`owner_argument_values`], optionally reading a whole string or char
/// literal in a constant-row table column as the exact input it is. Only an
/// emptiness guard asks for it (see [`admits_closed_form`]): a text cell
/// settles whether the input is empty, but an equality between two text
/// parameters needs rows on both sides that this reader does not check.
fn owner_argument_values_in(test: &TestSummary, argument: &str, text_cells: bool) -> Vec<String> {
    // `order_discount(base + 1)` passes neither `1` nor `base`: a
    // computed argument is not an exact input value (RIPR-SPEC-0001,
    // #6672), so it yields nothing rather than one of its operands.
    if is_computed_value_expression(argument) {
        return Vec::new();
    }
    let direct = scalar_values(argument);
    if !direct.is_empty() {
        return direct;
    }
    let name = argument.trim();
    if !is_plain_identifier(name) {
        return Vec::new();
    }
    let let_bound: Vec<String> =
        crate::analysis::value_resolution::test_let_bound_literal(&test.body, name)
            .filter(|value| !value.starts_with(['"', '\'']))
            .filter(|value| scalar_values(value).as_slice() == std::slice::from_ref(value))
            .into_iter()
            .collect();
    if !let_bound.is_empty() {
        return let_bound;
    }
    // A `for` pattern over a constant-row table carries one value per row
    // (#5328); a row whose cell is not a plain scalar yields nothing at all,
    // since a partial column would hide the rows ripr cannot read.
    if let Some(column) = crate::analysis::syntax::constant_table_column(&test.body, name) {
        let scalars: Option<Vec<String>> = column
            .iter()
            .map(|cell| {
                // The cell must be one whole scalar, as an rstest case is:
                // `Some(1)` or `"1"` is not the value `1`. With `text_cells`
                // a whole string literal is the same exact input a
                // direct call argument gives (`initial("")`) and stays
                // quoted. A char cell is no text input, a raw or byte string
                // is no whole scalar, and an escape the scalar reader would
                // respell is not the same value; each yields nothing.
                let cell = cell.trim();
                ((if text_cells {
                    !cell.starts_with('\'')
                } else {
                    !cell.starts_with(['"', '\''])
                }) && scalar_values(cell).as_slice() == [cell.to_string()])
                .then(|| cell.to_string())
            })
            .collect();
        return scalars.unwrap_or_default();
    }
    // An rstest `#[case]` parameter carries one value per case row.
    crate::analysis::value_resolution::test_case_bound_literals(test, name)
        .into_iter()
        .filter(|value| !value.starts_with(['"', '\'']))
        .filter(|value| scalar_values(value).as_slice() == std::slice::from_ref(value))
        .collect()
}

/// One readable scalar from rstest case row `case_index` for `ident`, using
/// the same guards and scalar filter as [`owner_argument_values_in`].
fn test_case_scalar_at(test: &TestSummary, ident: &str, case_index: usize) -> Option<String> {
    let value = crate::analysis::value_resolution::test_case_bound_cell(test, ident, case_index)?;
    (!value.starts_with(['"', '\''])
        && scalar_values(&value).as_slice() == std::slice::from_ref(&value))
    .then_some(value)
}

/// The argument with the wrappers that keep a literal's value stripped: a
/// reference (`&"Bob"`), `.to_string()`, `.to_owned()`, `.into()` and
/// `String::from(..)`. Anything else around a literal is left in place for
/// [`passes_literals_through`] to judge.
fn strip_literal_wrappers(argument: &str) -> &str {
    let mut text = argument.trim();
    loop {
        let before = text;
        text = text.strip_prefix('&').map_or(text, str::trim_start);
        for method in ["to_string", "to_owned", "into"] {
            text = strip_empty_method_call(text, method);
        }
        text = strip_string_from(text);
        if text == before {
            return text;
        }
    }
}

/// `receiver.method()` with Rust's permitted whitespace around the dot, the
/// name and the empty parentheses, reduced to `receiver`.
fn strip_empty_method_call<'a>(text: &'a str, method: &str) -> &'a str {
    let Some(rest) = text.trim_end().strip_suffix(')') else {
        return text;
    };
    let Some(rest) = rest.trim_end().strip_suffix('(') else {
        return text;
    };
    let Some(rest) = rest.trim_end().strip_suffix(method) else {
        return text;
    };
    rest.trim_end()
        .strip_suffix('.')
        .map_or(text, str::trim_end)
}

/// `String::from(inner)` with whitespace allowed between its tokens, reduced
/// to `inner`.
fn strip_string_from(text: &str) -> &str {
    let rest = text.trim_start();
    let Some(rest) = rest.strip_prefix("String").map(str::trim_start) else {
        return text;
    };
    let Some(rest) = rest.strip_prefix("::").map(str::trim_start) else {
        return text;
    };
    let Some(rest) = rest.strip_prefix("from").map(str::trim_start) else {
        return text;
    };
    rest.strip_prefix('(')
        .and_then(|inner| inner.trim_end().strip_suffix(')'))
        .map_or(text, str::trim)
}

/// Whether every group in `text` passes its contents through as values: a
/// bare tuple or array, a constructor or variant (`Some(10)`), `vec![..]`,
/// at every depth. A call, method call or macro that merely holds a literal
/// computes its value instead (the same rule [`collect_spelled_values`] applies
/// below the line).
fn passes_literals_through(text: &str, depth: usize) -> bool {
    if depth > MAX_SPELLED_DEPTH {
        return false;
    }
    let structure = structural_bytes(text);
    top_level_comma_ranges(&structure)
        .into_iter()
        .all(|(start, end)| {
            let (Some(argument), Some(argument_structure)) =
                (text.get(start..end), structure.get(start..end))
            else {
                return true;
            };
            if argument.trim().is_empty() {
                return true;
            }
            let shape = argument_shape(argument, argument_structure);
            shape.all_groups_transparent
                && shape
                    .groups
                    .iter()
                    .all(|group| passes_literals_through(group, depth + 1))
        })
}

fn is_plain_identifier(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

pub(in crate::analysis) fn has_observed_boundary_equality(activation: &ActivationEvidence) -> bool {
    activation
        .observed_values
        .iter()
        .any(|fact| fact.value.contains(" == "))
}

pub(in crate::analysis) fn sort_value_facts(facts: &mut Vec<ValueFact>) {
    facts.sort_by(|left, right| {
        left.line
            .cmp(&right.line)
            .then(left.context.as_str().cmp(right.context.as_str()))
            .then(left.value.cmp(&right.value))
            .then(left.text.cmp(&right.text))
            // A file is part of the source location, even though machine
            // output omits it. Break otherwise equal ties deterministically.
            .then(left.file.cmp(&right.file))
    });
    facts.dedup_by(|left, right| {
        left.file == right.file
            && left.line == right.line
            && left.text == right.text
            && left.value == right.value
            && left.context == right.context
    });
}

pub(in crate::analysis) fn call_arguments(text: &str, name: &str) -> Option<Vec<String>> {
    let needle = format!("{name}(");
    let start = text.find(&needle)? + name.len();
    let contents = delimited_contents_at(text, start)?;
    Some(split_top_level_args(&contents))
}

fn macro_arguments(text: &str) -> Option<Vec<String>> {
    let start = text.find("!(")? + 1;
    let contents = delimited_contents_at(text, start)?;
    Some(split_top_level_args(&contents))
}

fn split_top_level_args(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in text.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                if let Some(arg) = text.get(start..idx).map(str::trim)
                    && !arg.is_empty()
                {
                    args.push(arg.to_string());
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if let Some(arg) = text.get(start..).map(str::trim)
        && !arg.is_empty()
    {
        args.push(arg.to_string());
    }
    args
}

/// `scalar_values` of a table-row or builder line, skipping every
/// argument that computes its value, the same RIPR-SPEC-0001 rule
/// owner-call arguments follow (#6672). The line is split at top-level
/// commas with full `()`/`[]`/`{}` depth; a char or byte literal (`','`,
/// `b'('`) and a string are one unit, never a delimiter. An argument is
/// computed when the text outside its groups is (`.amount(base.len() +
/// 10)` passes neither 10 nor `base`, `(a + 1) * 2` passes neither 1 nor
/// 2) or when it is an array repeat (`[b'f'; 16]`'s 16 is a length);
/// otherwise its own scalar is read and its groups (`Some(5)`, `(',',
/// true)`, `Case { n: 1 }`) are read as argument lists in turn.
/// A line nested deeper than [`MAX_SPELLED_DEPTH`] yields no values; see
/// [`spelled_line_is_unreadable`].
fn spelled_scalar_values(line: &str) -> Vec<String> {
    if spelled_line_is_unreadable(line) {
        return Vec::new();
    }
    let mut values = Vec::new();
    collect_spelled_values(line, &mut values, 0);
    values.sort();
    values.dedup();
    values
}

/// The deepest `()`/`[]`/`{}` nesting a table-row or builder line may
/// have and still be read. Real rows nest a few levels; the bound keeps a
/// hostile line (`(1, ` repeated thousands of times) from overflowing the
/// stack or re-masking each level.
const MAX_SPELLED_DEPTH: usize = 32;

/// Whether a table-row or builder line nests deeper than
/// [`MAX_SPELLED_DEPTH`]. Its values cannot be read, so a related test
/// holding one leaves the changed boundary unresolved rather than missing
/// an input it may well pass.
fn spelled_line_is_unreadable(line: &str) -> bool {
    // Too few openers to nest that deep: skip the masking scan.
    if line
        .bytes()
        .filter(|byte| matches!(byte, b'(' | b'[' | b'{'))
        .count()
        <= MAX_SPELLED_DEPTH
    {
        return false;
    }
    let mut depth = 0usize;
    for byte in structural_bytes(line) {
        match byte {
            b'(' | b'[' | b'{' => {
                depth += 1;
                if depth > MAX_SPELLED_DEPTH {
                    return true;
                }
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// The reason a changed boundary is unresolved when a related test that
/// may feed the owner from its rows holds a table-row or builder line too
/// deeply nested to read. Only a test that calls the owner (or the helper
/// chain's entry) with an argument that is not an exact value (`score(n)`
/// over a row, `score(req.amount)`) reads its inputs from such lines; a
/// test whose owner calls are all exact (`score(20)`) is read from those
/// calls, so a deep row it feeds elsewhere does not hide its input.
fn unreadable_spelled_line_reason(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
) -> Option<String> {
    let entry_name = helper_chain
        .and_then(|chain| chain.hops.last())
        .map(|hop| hop.caller.name.as_str());
    related_tests
        .iter()
        .filter(|test| {
            test.body_calls().any(|call| {
                (call.name == owner.name || Some(call.name.as_str()) == entry_name)
                    && call_arguments(&call.text, &call.name).is_some_and(|arguments| {
                        arguments
                            .iter()
                            .any(|argument| owner_argument_values(test, argument).is_empty())
                    })
            })
        })
        .flat_map(|test| test.body.lines())
        .map(str::trim)
        .any(|line| {
            (looks_like_table_row(line) || looks_like_builder_method(line))
                && spelled_line_is_unreadable(line)
        })
        .then(|| {
            format!(
                "a related test's table row or builder line nests deeper than {MAX_SPELLED_DEPTH} levels, so ripr cannot read the inputs it passes"
            )
        })
}

fn collect_spelled_values(text: &str, values: &mut Vec<String>, depth: usize) {
    if depth > MAX_SPELLED_DEPTH {
        return;
    }
    let structure = structural_bytes(text);
    for (start, end) in top_level_comma_ranges(&structure) {
        let (Some(argument), Some(argument_structure)) =
            (text.get(start..end), structure.get(start..end))
        else {
            continue;
        };
        if argument.trim().is_empty() {
            continue;
        }
        let shape = argument_shape(argument, argument_structure);
        // Below the line itself, a group read through a call (`x.min(10)`,
        // `parse(10)`, `rows[0]`, a block) computes the argument's value;
        // only a constructor or a bare tuple/array passes its contents
        // through. The line's own groups are its setters and rows.
        if shape.array_repeat
            || (depth > 0 && !shape.all_groups_transparent)
            || is_computed_value_expression(&shape.outside)
        {
            continue;
        }
        values.extend(scalar_values(&shape.outside));
        for group in shape.groups {
            collect_spelled_values(group, values, depth + 1);
        }
    }
}

/// The bytes of `text` with comments, string contents and char/byte
/// literals blanked, so only real delimiters remain. Byte offsets match
/// `text`.
fn structural_bytes(text: &str) -> Vec<u8> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let chars = masked.char_indices().collect::<Vec<_>>();
    let mut bytes = masked.into_bytes();
    let mut idx = 0usize;
    while idx < chars.len() {
        if chars[idx].1 == '\''
            && let Some(close) = char_literal_close(&chars, idx)
        {
            let end = chars[close].0 + 1;
            if let Some(span) = bytes.get_mut(chars[idx].0..end) {
                span.fill(b' ');
            }
            idx = close + 1;
            continue;
        }
        idx += 1;
    }
    bytes
}

/// The index of the quote closing a char literal opened at `open`
/// (`'x'`, `'\n'`, `'\''`, `'\x41'`, `'\u{1F600}'`); `None` for a
/// lifetime (`'a`).
fn char_literal_close(chars: &[(usize, char)], open: usize) -> Option<usize> {
    match chars.get(open + 1)?.1 {
        '\'' => None,
        '\\' => {
            if chars.get(open + 2)?.1 == '\'' {
                return (chars.get(open + 3)?.1 == '\'').then_some(open + 3);
            }
            (open + 3..chars.len().min(open + 13)).find(|&idx| chars[idx].1 == '\'')
        }
        _ => (chars.get(open + 2)?.1 == '\'').then_some(open + 2),
    }
}

/// Byte ranges of the top-level comma-separated arguments of `structure`.
fn top_level_comma_ranges(structure: &[u8]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (offset, byte) in structure.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                ranges.push((start, offset));
                start = offset + 1;
            }
            _ => {}
        }
    }
    ranges.push((start, structure.len()));
    ranges
}

struct ArgumentShape<'a> {
    /// The argument with each top-level group's contents removed
    /// (`Some(base) + 1` → `Some() + 1`).
    outside: String,
    /// The contents of each top-level `()`, `[]` and `{}` group.
    groups: Vec<&'a str>,
    /// A top-level `[value; length]`.
    array_repeat: bool,
    /// Every top-level group passes its contents through as values: see
    /// [`group_is_transparent`].
    all_groups_transparent: bool,
}

/// Whether the group opened by `opener` after `prefix` passes its contents
/// through as values: a bare tuple or array (`(10, true)`, `[1, 2]`), a
/// constructor or variant whose last path segment is UpperCamel
/// (`Some(10)`, `Ok(1)`, `Token::Num(3)`, `Case { n: 1 }`), or `vec![..]`.
/// A method call (`x.min(10)`, `10.min(x)`), a lowercase function or
/// macro (`parse(10)`, `format!(..)`), an index (`rows[0]`), a bare block
/// (`{ x }`) or a call on a call computes its value instead.
fn group_is_transparent(prefix: &str, opener: u8) -> bool {
    let prefix = prefix.trim_end();
    let Some(last) = prefix.chars().last() else {
        return opener != b'{';
    };
    if last == '!' {
        let name = prefix[..prefix.len() - 1]
            .rsplit(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .next()
            .unwrap_or_default();
        return name == "vec" && opener != b'{';
    }
    if !(last.is_ascii_alphanumeric() || last == '_') {
        // `(`, `,`, `&`, `=` before the group: a bare tuple or array. A
        // call on a call (`f(x)(1)`, `rows[0](1)`), a generic call
        // (`f::<T>(1)`) or a bare block is not.
        return !matches!(last, ')' | ']' | '}' | '>' | '?') && opener != b'{';
    }
    let ident_start = prefix
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_ascii_alphanumeric() || *ch == '_')
        .last()
        .map_or(prefix.len(), |(idx, _)| idx);
    let ident = &prefix[ident_start..];
    let method = prefix[..ident_start].trim_end().ends_with('.');
    !method
        && opener != b'['
        && ident
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase())
}

fn argument_shape<'a>(argument: &'a str, structure: &[u8]) -> ArgumentShape<'a> {
    let mut outside = String::new();
    let mut groups = Vec::new();
    let mut array_repeat = false;
    let mut depth = 0usize;
    let mut cursor = 0usize;
    let mut group_start = 0usize;
    let mut opener = b'(';
    let mut all_groups_transparent = true;
    for (offset, byte) in structure.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    all_groups_transparent &=
                        group_is_transparent(argument.get(..offset).unwrap_or_default(), *byte);
                    outside.push_str(argument.get(cursor..=offset).unwrap_or_default());
                    group_start = offset + 1;
                    opener = *byte;
                }
                depth += 1;
            }
            b')' | b']' | b'}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    groups.push(argument.get(group_start..offset).unwrap_or_default());
                    cursor = offset;
                }
            }
            b';' if depth == 1 && opener == b'[' => array_repeat = true,
            _ => {}
        }
    }
    if depth == 0 {
        outside.push_str(argument.get(cursor..).unwrap_or_default());
    } else {
        groups.push(argument.get(group_start..).unwrap_or_default());
    }
    ArgumentShape {
        outside,
        groups,
        array_repeat,
        all_groups_transparent,
    }
}

fn scalar_values(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let chars = text.char_indices().collect::<Vec<_>>();
    let mut idx = 0usize;
    while idx < chars.len() {
        let (byte_idx, ch) = chars[idx];
        if ch == '"' {
            let mut end = byte_idx + ch.len_utf8();
            let mut cursor = idx + 1;
            let mut escaped = false;
            while cursor < chars.len() {
                let (next_byte, next_ch) = chars[cursor];
                end = next_byte + next_ch.len_utf8();
                if escaped {
                    escaped = false;
                } else if next_ch == '\\' {
                    escaped = true;
                } else if next_ch == '"' {
                    break;
                }
                cursor += 1;
            }
            if let Some(value) = text.get(byte_idx..end) {
                values.push(value.to_string());
            }
            idx = cursor.saturating_add(1);
            continue;
        }
        if ch == '\'' {
            // A char literal `'x'` / `'\n'` / `'\''`; a lifetime
            // (`'a`, never closed by a quote on its own) is not a
            // value. #3295: char arguments are exact inputs.
            let closing = if chars
                .get(idx + 1)
                .is_some_and(|(_, next_ch)| *next_ch == '\\')
            {
                chars.get(idx + 3)
            } else {
                chars.get(idx + 2)
            };
            if let Some((end_byte, end_ch)) = closing
                && *end_ch == '\''
                && let Some(value) = text.get(byte_idx..end_byte + end_ch.len_utf8())
            {
                values.push(value.to_string());
                idx = chars
                    .iter()
                    .position(|(scan_byte, _)| *scan_byte == *end_byte)
                    .map_or(idx + 1, |position| position.saturating_add(1));
                continue;
            }
        }
        // Boolean literals are exact inputs too (#3295). Both edges
        // must be identifier boundaries: `is_true`/`true_flag` are
        // identifiers, not booleans (#3295 review).
        for literal in ["true", "false"] {
            if text[byte_idx..].starts_with(literal) {
                let before = text[..byte_idx].chars().next_back();
                let after = text[byte_idx + literal.len()..].chars().next();
                let before_ok = !before
                    .is_some_and(|prev_ch: char| prev_ch.is_ascii_alphanumeric() || prev_ch == '_');
                let after_ok = !after
                    .is_some_and(|next_ch: char| next_ch.is_ascii_alphanumeric() || next_ch == '_');
                if before_ok && after_ok {
                    values.push(literal.to_string());
                    idx += 1;
                    break;
                }
            }
        }
        // Digits inside an identifier or a type suffix (`x1`, the `32` of
        // `99u32`, the `64` of `1.5f64`) are not a separate value: read as
        // one they sort ahead of the real literal and become its boundary.
        let in_identifier = idx
            .checked_sub(1)
            .and_then(|prev| chars.get(prev))
            .is_some_and(|(_, prev_ch)| prev_ch.is_ascii_alphanumeric() || *prev_ch == '_');
        if ch.is_ascii_digit() && in_identifier {
            idx += 1;
            continue;
        }
        if ch.is_ascii_digit()
            || (ch == '-'
                && chars
                    .get(idx + 1)
                    .is_some_and(|(_, next_ch)| next_ch.is_ascii_digit()))
        {
            let mut end = byte_idx + ch.len_utf8();
            let mut cursor = idx + 1;
            // A radix-prefixed integer (`0xFF`, `0b1010`, `0o17`) is one
            // literal, kept as spelled. Reading its leading `0` alone made
            // every such literal the value `0`, so a test input far from a
            // hex boundary compared equal to it (#9164).
            if let Some(radix_end) = radix_literal_end(&chars, idx) {
                if let Some((end_byte, end_ch)) = chars.get(radix_end - 1)
                    && let Some(value) = text.get(byte_idx..end_byte + end_ch.len_utf8())
                    && !is_truncated_by_cast(
                        value,
                        text.get(end_byte + end_ch.len_utf8()..).unwrap_or(""),
                    )
                {
                    values.push(value.to_string());
                }
                idx = radix_end;
                continue;
            }
            let mut seen_fraction = false;
            while cursor < chars.len() {
                let (next_byte, next_ch) = chars[cursor];
                // A fraction (`1.5`) belongs to the literal: stopping at
                // the `.` would read `amount > 1.5` as `amount > 1` (#4271).
                // A `.` not followed by a digit is a range or method call.
                let fraction = next_ch == '.'
                    && !seen_fraction
                    && chars
                        .get(cursor + 1)
                        .is_some_and(|(_, after)| after.is_ascii_digit());
                if next_ch.is_ascii_digit() || next_ch == '_' || fraction {
                    seen_fraction |= fraction;
                    end = next_byte + next_ch.len_utf8();
                    cursor += 1;
                } else {
                    break;
                }
            }
            // A float exponent (`1e5`, `1E-5f64`, `2.5e3`) is part of the
            // literal. Stopping at the `e` read `1e5` as the value `1` and
            // `1E-5f64` as `-5` and `1`, inputs the test never passes (#6912).
            // The spelled value is not folded here, so the literal yields no
            // exact value (fail closed).
            if let Some(exponent_end) = float_exponent_end(&chars, cursor) {
                idx = exponent_end;
                continue;
            }
            if let Some(value) = text.get(byte_idx..end)
                && !is_truncated_by_cast(value, text.get(end..).unwrap_or(""))
            {
                values.push(value.to_string());
            }
            idx = cursor;
            continue;
        }
        idx += 1;
    }
    values.sort();
    values.dedup();
    values
}

/// The index one past a float exponent (`e5`, `E-5`, `e+3`, with `_`
/// separators) that starts at `cursor`, or `None` when the text there is not
/// one. A type suffix (`f64`) is left for the caller's identifier-digit guard.
fn float_exponent_end(chars: &[(usize, char)], cursor: usize) -> Option<usize> {
    if !matches!(chars.get(cursor).map(|(_, ch)| *ch), Some('e' | 'E')) {
        return None;
    }
    let mut digits_at = cursor + 1;
    if matches!(chars.get(digits_at).map(|(_, ch)| *ch), Some('+' | '-')) {
        digits_at += 1;
    }
    // Rust allows separators before the exponent digits (`1.0e_5`).
    while chars.get(digits_at).is_some_and(|(_, ch)| *ch == '_') {
        digits_at += 1;
    }
    if !chars
        .get(digits_at)
        .is_some_and(|(_, ch)| ch.is_ascii_digit())
    {
        return None;
    }
    let mut end = digits_at;
    while chars
        .get(end)
        .is_some_and(|(_, ch)| ch.is_ascii_digit() || *ch == '_')
    {
        end += 1;
    }
    Some(end)
}

/// Whether `literal` is followed by an `as` cast to an integer type that
/// changes its value: a fractional literal truncates, and an integer outside
/// the target's range wraps (`300 as u8` is 44). Such a literal is not the
/// value it is spelled as, so it yields no exact value (#6912). A cast that
/// keeps the value, or a cast to a type this does not know, is left alone.
fn is_truncated_by_cast(literal: &str, rest: &str) -> bool {
    // A type suffix on the literal (`300u16`) and closing parentheses around it
    // (`(300) as u8`) sit between the literal and its first `as`. A closing
    // parenthesis may also end a call (`f(300) as u8` casts the call), which
    // only makes this abstain more: the value is dropped, never kept.
    let mut remaining = rest;
    if remaining.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_') {
        let suffix_len = remaining
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .unwrap_or(remaining.len());
        remaining = &remaining[suffix_len..];
    }
    // The value survives a cast chain (`300 as u16 as u8`) only if it fits
    // every target, so each step is checked against the literal itself.
    loop {
        remaining = remaining.trim_start_matches(|ch: char| ch.is_whitespace() || ch == ')');
        let Some(after_as) = remaining.strip_prefix("as") else {
            return false;
        };
        if !after_as.starts_with(char::is_whitespace) {
            return false;
        }
        let after_as = after_as.trim_start();
        let target_len = after_as
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .unwrap_or(after_as.len());
        if cast_changes_value(literal, &after_as[..target_len]) {
            return true;
        }
        remaining = &after_as[target_len..];
    }
}

/// Whether casting the literal to the named integer type changes its value.
/// A type this does not know (a float, `char`, a user alias) is left alone.
fn cast_changes_value(literal: &str, target: &str) -> bool {
    let (min, max): (i128, i128) = match target {
        "u8" => (0, i128::from(u8::MAX)),
        "i8" => (i128::from(i8::MIN), i128::from(i8::MAX)),
        "u16" => (0, i128::from(u16::MAX)),
        "i16" => (i128::from(i16::MIN), i128::from(i16::MAX)),
        "u32" => (0, i128::from(u32::MAX)),
        "i32" => (i128::from(i32::MIN), i128::from(i32::MAX)),
        "u64" => (0, i128::from(u64::MAX)),
        "i64" => (i128::from(i64::MIN), i128::from(i64::MAX)),
        "usize" => (0, i128::from(u64::MAX)),
        "isize" => (i128::from(i64::MIN), i128::from(i64::MAX)),
        _ => return false,
    };
    // A whole-valued float (`1.0 as u8`) converts without changing; a fractional
    // one truncates, and an out-of-range one saturates.
    if literal.contains('.') {
        return match literal.replace('_', "").parse::<f64>() {
            Ok(value) => value.fract() != 0.0 || value < min as f64 || value > max as f64,
            Err(_) => true,
        };
    }
    match integer_literal_value(literal) {
        Some(value) => value < min || value > max,
        None => true,
    }
}

/// The value of an integer literal spelled in decimal or with a `0x`/`0b`/`0o`
/// prefix, with `_` separators and a leading `-`; `None` when it does not fit
/// or is not one.
fn integer_literal_value(literal: &str) -> Option<i128> {
    let digits = literal.replace('_', "");
    let (negative, body) = match digits.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, digits.as_str()),
    };
    let lowered = body.to_ascii_lowercase();
    let magnitude = if let Some(hex) = lowered.strip_prefix("0x") {
        i128::from_str_radix(hex, 16).ok()?
    } else if let Some(bin) = lowered.strip_prefix("0b") {
        i128::from_str_radix(bin, 2).ok()?
    } else if let Some(oct) = lowered.strip_prefix("0o") {
        i128::from_str_radix(oct, 8).ok()?
    } else {
        lowered.parse::<i128>().ok()?
    };
    Some(if negative { -magnitude } else { magnitude })
}

/// The index one past a radix-prefixed integer literal (`0x1F`, `-0b101`,
/// `0o17`, with `_` separators) that starts at `start` (a digit or a leading
/// `-`), or `None` when the text there is not one. A type suffix (`u8`) is
/// left for the caller's identifier-digit guard.
fn radix_literal_end(chars: &[(usize, char)], start: usize) -> Option<usize> {
    let zero = if chars.get(start).is_some_and(|(_, ch)| *ch == '-') {
        start + 1
    } else {
        start
    };
    if chars.get(zero).map(|(_, ch)| *ch) != Some('0') {
        return None;
    }
    let radix = match chars.get(zero + 1).map(|(_, ch)| *ch)? {
        'x' | 'X' => 16,
        'b' | 'B' => 2,
        'o' | 'O' => 8,
        _ => return None,
    };
    let mut cursor = zero + 2;
    let mut digits = 0usize;
    while let Some((_, ch)) = chars.get(cursor) {
        if ch.is_digit(radix) {
            digits += 1;
        } else if *ch != '_' {
            break;
        }
        cursor += 1;
    }
    (digits > 0).then_some(cursor)
}

fn looks_like_table_row(line: &str) -> bool {
    (line.starts_with('(') || line.starts_with('[') || line.contains("[(")) && line.contains(',')
}

/// The spelled shape of a builder-style setter line, recognised before
/// any value on it is read as an input the test passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuilderPattern {
    /// A call chain that names a `builder` (`Request::builder()`).
    BuilderCall,
    /// A `with_*` setter (`.with_limit(5)`).
    WithSetter,
    /// A known value-setter method such as `.amount(` / `.token(` / `.threshold(`.
    NamedSetter,
}

impl BuilderPattern {
    /// Classify a line; `None` when it is not a method-call line at all.
    fn of(line: &str) -> Option<Self> {
        if !(line.contains('.') && line.contains('(')) {
            return None;
        }
        if line.contains("builder") {
            Some(Self::BuilderCall)
        } else if line.contains("with_") {
            Some(Self::WithSetter)
        } else if [".amount(", ".token(", ".threshold("]
            .iter()
            .any(|setter| line.contains(setter))
        {
            Some(Self::NamedSetter)
        } else {
            None
        }
    }
}

fn looks_like_builder_method(line: &str) -> bool {
    BuilderPattern::of(line).is_some()
}

#[cfg(test)]
mod method_hop_rows;

#[cfg(test)]
mod rebinding_scan;

#[cfg(test)]
mod tests {
    /// #14726: `x == A` to `x == A || x == B` reads the added `x == B`; every
    /// other two-comparison shape keeps no boundary reading (RIPR-SPEC-0158).
    #[test]
    fn an_added_equality_disjunct_is_the_boundary_reading() {
        use super::changed_comparison_conjunct as conjunct;
        let kept = Some("flag == \"-v\"");
        assert_eq!(
            conjunct("flag == \"-v\" || flag == \"--verbose\"", kept),
            Some("flag == \"--verbose\"")
        );
        // Either order, chars and integers.
        assert_eq!(
            conjunct("flag == \"--verbose\" || flag == \"-v\"", kept),
            Some("flag == \"--verbose\"")
        );
        assert_eq!(
            conjunct("c == 'a' || c == 'b'", Some("c == 'a'")),
            Some("c == 'b'")
        );
        assert_eq!(conjunct("n == 1 || n == 2", Some("n == 1")), Some("n == 2"));
        // A field place path names one value too.
        assert_eq!(
            conjunct("self.mode == 1 || self.mode == 2", Some("self.mode == 1")),
            Some("self.mode == 2")
        );
        for (expression, before) in [
            // No pre-edit text, or a pre-edit text that is not kept verbatim.
            ("flag == \"-v\" || flag == \"--verbose\"", None),
            ("flag == \"-x\" || flag == \"--verbose\"", kept),
            // `&&`, a third operand, and a mixed connective.
            ("flag == \"-v\" && flag == \"--verbose\"", kept),
            (
                "flag == \"-v\" || flag == \"-q\" || flag == \"--verbose\"",
                kept,
            ),
            ("flag == \"-v\" || flag == \"--verbose\" && on", kept),
            // Another left side, a non-equality, or a non-literal right side.
            ("flag == \"-v\" || other == \"--verbose\"", kept),
            ("flag == \"-v\" || flag != \"--verbose\"", kept),
            ("flag == \"-v\" || flag == VERBOSE", kept),
            // A left side that may read another value on each evaluation.
            ("it.next() == 1 || it.next() == 2", Some("it.next() == 1")),
            ("xs[i] == 1 || xs[i] == 2", Some("xs[i] == 1")),
            ("f(\"a b\") == 1 || f(\"ab\") == 2", Some("f(\"a b\") == 1")),
            // An escape can spell the kept value again.
            ("s == \"A\" || s == \"\\x41\"", Some("s == \"A\"")),
            ("c == 'a' || c == '\\x61'", Some("c == 'a'")),
            (
                "flag != \"-v\" || flag != \"--verbose\"",
                Some("flag != \"-v\""),
            ),
            // The same literal value spelled again flips nothing.
            ("n == 5 || n == 05", Some("n == 5")),
            ("flag == \"-v\" || flag == \"-v\"", kept),
            // A pre-edit text that already held two comparisons.
            ("a == 1 || a == 2 || a == 3", Some("a == 1 || a == 2")),
        ] {
            assert_eq!(conjunct(expression, before), None, "{expression}");
        }
    }

    #[test]
    fn a_compound_predicate_reads_only_its_one_changed_comparison() {
        use super::changed_comparison_conjunct as conjunct;
        // #9637: the added conjunct, not `s.starts_with('-') && s.len()`.
        assert_eq!(
            conjunct(
                "s.starts_with('-') && s.len() > 1",
                Some("s.starts_with('-')")
            ),
            Some("s.len() > 1")
        );
        assert_eq!(
            conjunct(
                "if label == \"beta\" && on {",
                Some("if label == \"alpha\" && on {")
            ),
            Some("if label == \"beta\"")
        );
        assert_eq!(conjunct("ready || n >= 10", None), Some("n >= 10"));
        // No connective: read whole, exactly as before.
        assert_eq!(
            conjunct("amount >= 100", Some("amount > 100")),
            Some("amount >= 100")
        );
        assert_eq!(conjunct("x | y > 1", None), Some("x | y > 1"));
        // Connectives inside calls, strings and chars do not split.
        assert_eq!(
            conjunct("f(a && b) > 1", Some("f(a && b) >= 1")),
            Some("f(a && b) > 1")
        );
        assert_eq!(conjunct("s == \"a && b\"", None), Some("s == \"a && b\""));
        assert_eq!(
            conjunct("s.ends_with('&') && n > 1", Some("s.ends_with('&')")),
            Some("n > 1")
        );
        assert_eq!(
            conjunct("s.ends_with('\\'') && n > 1", Some("s.ends_with('\\'')")),
            Some("n > 1")
        );
        assert_eq!(
            conjunct("s.ends_with('é') && n > 1", Some("s.ends_with('é')")),
            Some("n > 1")
        );
        assert_eq!(
            conjunct(
                "s.ends_with('\\u{41}') && n > 1",
                Some("s.ends_with('\\u{41}')")
            ),
            Some("n > 1")
        );
        assert_eq!(
            conjunct("f(&&x) > 1", Some("f(&&x) >= 1")),
            Some("f(&&x) > 1")
        );
        // Two comparisons, an unchanged comparison, or an unreadable shape:
        // no single boundary.
        assert_eq!(conjunct("x > 1 && y < 5", None), None);
        assert_eq!(conjunct("x > 1 && b", Some("x > 1 && a")), None);
        assert_eq!(conjunct("x > 1 && b", Some("x  >  1 || a")), None);
        assert_eq!(conjunct("a && b", None), None);
        assert_eq!(conjunct("a && ) > 1", None), None);
        assert_eq!(conjunct("a && s == \"open", None), None);
        assert_eq!(conjunct("&& n > 1", None), None);
        assert_eq!(conjunct("    || n >= 10", None), None);
        assert_eq!(conjunct("x > 1)", None), None);
        // A line comment's connective never splits; a block comment is not read.
        assert_eq!(conjunct("a && n > 1 // b || c", Some("a")), Some("n > 1"));
        assert_eq!(conjunct("n > 1 // a && b", None), Some("n > 1 // a && b"));
        assert_eq!(conjunct("a /* x || y */ && n > 1", None), None);
        // A quoted operator is not a comparison, and whitespace inside a
        // literal is part of its value.
        assert_eq!(
            conjunct(
                "s.starts_with('>') && s.len() > 1",
                Some("s.starts_with('>')")
            ),
            Some("s.len() > 1")
        );
        assert_eq!(
            conjunct("s.contains(\"<\") && n > 1", Some("s.contains(\"<\")")),
            Some("n > 1")
        );
        assert_eq!(
            conjunct("label == \"ab\" && on", Some("label == \"a b\" && on")),
            Some("label == \"ab\"")
        );
        assert_eq!(
            conjunct("label  ==  \"a b\" && on", Some("label == \"a b\" && off")),
            None
        );
    }

    #[test]
    fn observed_value_listing_bounds_count_and_bytes_with_explicit_elision() {
        let values: Vec<String> = (0..100).map(|i| format!("value_{i:03}")).collect();
        let result = super::list_or_unknown(&values);
        assert!(result.len() <= 1100, "{} bytes", result.len());
        assert!(result.contains("84 values elided"), "{result}");
        let huge = vec!["é".repeat(5000)];
        let result = super::list_or_unknown(&huge);
        assert!(result.len() <= 1100, "{} bytes", result.len());
        assert!(result.contains("1 value elided"), "{result}");
        let exactly = "é".repeat(512);
        assert_eq!(
            super::list_or_unknown(std::slice::from_ref(&exactly)),
            exactly
        );
        let over_then_short = vec!["é".repeat(513), "short".to_string()];
        assert_eq!(
            super::list_or_unknown(&over_then_short),
            "(2 values elided)"
        );
        assert_eq!(super::list_or_unknown(&["3", "7"]), "3, 7");
        assert_eq!(super::list_or_unknown(&[] as &[String]), "unknown");
    }

    #[test]
    fn receiver_mode_is_established_only_when_the_signature_says_so() {
        // #12061: guidance names a value to assert on from `Some` only.
        for (body, mode) in [
            ("fn bump(&mut self) {", Some(true)),
            ("fn apply<F: Fn(u32) -> u32>(&mut self, f: F) {", Some(true)),
            ("fn retries(mut self, n: u32) -> Self {", Some(false)),
            ("fn retries(self) -> Self {", Some(false)),
            (
                "fn retries<F: Fn(u32)>(mut self, f: F) -> Self {",
                Some(false),
            ),
            // Typed receivers, no receiver and unreadable signatures are not
            // established either way.
            ("fn retries(self: Box<Self>) -> Self {", None),
            ("fn new(n: u32) -> Self {", None),
            ("fn wrap(selfish: &mut Opts) {", None),
            ("no signature", None),
            ("fn broken", None),
        ] {
            assert_eq!(super::owner_receiver_borrow(body), mode, "{body}");
        }
    }

    #[test]
    fn only_a_borrowed_receiver_writes_the_binding_the_test_reads() {
        // #11398 review: a by-value receiver writes a moved copy.
        for body in [
            "fn bump(&mut self) {",
            "pub fn bump(&self) -> u32 {",
            "fn bump(&'a mut self, n: u32) {",
            "fn bump( & mut self ) {",
            "fn bump(&mut\n    self) {",
            "fn bump(&\n    mut\tself, n: u32) {",
            "fn apply<F: Fn(u32) -> u32>(&mut self, f: F) {",
            "fn apply<'a, T: Into<Vec<(u32, u32)>>>(&'a mut self, t: T) {",
            "fn bump(self: &mut Self, n: u32) {",
            "fn bump(self: &Self) {",
            "#[inline(always)]\nfn bump(&mut self) {",
        ] {
            assert!(super::owner_borrows_receiver(body), "{body}");
        }
        for body in [
            "fn retries(mut self, n: u32) -> Self {",
            "fn retries(self, n: u32) -> Self {",
            "fn retries(self: Self) -> Self {",
            "fn retries(self: Box<Self>) -> Self {",
            "fn new(n: u32) -> Self {",
            "fn wrap(selfish: &mut Opts) {",
            "fn wrap(&mutself) {",
            "no signature",
        ] {
            assert!(!super::owner_borrows_receiver(body), "{body}");
        }
    }

    #[test]
    fn builder_pattern_matches_exactly_the_former_string_predicate() {
        fn legacy(line: &str) -> bool {
            line.contains('.')
                && line.contains('(')
                && (line.contains("builder")
                    || line.contains("with_")
                    || line.contains(".amount(")
                    || line.contains(".token(")
                    || line.contains(".threshold("))
        }
        let lines = [
            "Request::builder().build()",
            ".with_limit(5)",
            ".amount(100)",
            ".token(\"abc\")",
            ".threshold(3)",
            ".build()",
            "amount(100)",
            "with_limit",
            "let x = builder;",
            "(1, 2),",
            "",
        ];
        for line in lines {
            assert_eq!(
                super::looks_like_builder_method(line),
                legacy(line),
                "{line}"
            );
        }
        assert_eq!(
            super::BuilderPattern::of("Request::builder().build()"),
            Some(super::BuilderPattern::BuilderCall)
        );
        assert_eq!(
            super::BuilderPattern::of(".with_limit(5)"),
            Some(super::BuilderPattern::WithSetter)
        );
        assert_eq!(
            super::BuilderPattern::of(".amount(100)"),
            Some(super::BuilderPattern::NamedSetter)
        );
        assert_eq!(super::BuilderPattern::of(".build()"), None);
        assert_eq!(super::BuilderPattern::of("amount(100)"), None);
    }

    #[test]
    fn a_constant_the_file_imports_is_not_read_from_a_same_named_declaration() {
        let source = "mod a { pub const KB: u64 = 1000; }\nmod b {\n    use external::KB;\n}\n";
        assert!(name_imported_in_file(source, "KB"));
        assert!(name_imported_in_file("pub use other::{KB, KIB};", "KIB"));
        assert!(!name_imported_in_file(source, "KIB"));
        // A longer name that merely contains it, and a comment, are not imports.
        assert!(!name_imported_in_file("use external::KBPS;\n", "KB"));
        assert!(!name_imported_in_file("// use external::KB;\n", "KB"));
    }

    #[test]
    fn an_equality_fact_names_the_integer_a_local_evaluated_to() {
        let local = ResolvedOperand::Local(
            "unit".into(),
            "if si { KIB } else { KB }".into(),
            vec![],
            vec![],
        );
        let side =
            |text, value, parameter, resolved| EqualitySide::new(text, value, parameter, resolved);
        // A parameter against an evaluated local reads like the literal
        // comparison, whichever side the local sits on.
        assert_eq!(
            equality_value(
                &side("bytes", "1024", Some("bytes"), None),
                &side("unit", "1024", None, Some(&local)),
            ),
            ("bytes == 1024".to_string(), true)
        );
        assert_eq!(
            equality_value(
                &side("unit", "1024", None, Some(&local)),
                &side("bytes", "1024", Some("bytes"), None),
            ),
            ("bytes == 1024".to_string(), true)
        );
        // A boolean local, or two non-parameter operands, keep their text.
        let open = ResolvedOperand::Local(
            "open".into(),
            "label.starts_with(\"p\")".into(),
            vec![],
            vec![],
        );
        assert_eq!(
            equality_value(
                &side("open", "true", None, Some(&open)),
                &side("want", "true", Some("want"), None),
            ),
            ("open == want".to_string(), false)
        );
        assert_eq!(
            equality_value(
                &side("a", "1", None, Some(&local)),
                &side("b", "1", None, Some(&local)),
            ),
            ("a == b".to_string(), false)
        );
    }

    #[test]
    fn a_duplicate_of_the_initializer_text_cannot_hide_a_flag_rebinding() {
        let init = "if si { KIB } else { KB }";
        let body =
            format!("{{\n let _u0 = {init};\n for si in [false] {{\n let unit = {init};\n }}\n}}");
        let owner = function(&body);
        assert!(name_seen_before(&owner, "si", init));
        let single = function(&format!("{{\n let unit = {init};\n}}"));
        assert!(!name_seen_before(&single, "si", init));
    }

    #[test]
    fn exact_values_compare_plain_decimals_by_digits_only() {
        assert!(exact_values_equal("1024", "1_024"));
        assert!(exact_values_equal("1_000", "1000"));
        assert!(exact_values_equal("\"a\"", "\"a\""));
        // A suffixed, hex, signed or different value is never parsed into
        // equality.
        assert!(!exact_values_equal("1024", "1024u64"));
        assert!(!exact_values_equal("1024", "0x400"));
        assert!(!exact_values_equal("1024", "-1024"));
        assert!(!exact_values_equal("1024", "1_025"));
        assert!(!exact_values_equal("\"1024\"", "1024"));
    }

    #[test]
    fn an_integer_local_meets_only_an_integer_counterpart_cell() {
        let row = |value: &str| {
            vec![ParameterValue {
                parameter: "bytes".to_string(),
                value: value.to_string(),
                line: 1,
                text: String::new(),
                file: None,
            }]
        };
        assert!(counterpart_is_comparable(
            &row("1_024"),
            Some("bytes"),
            "1024"
        ));
        // The literal inside `to_string(parse("128.000 GiB"), true)` is not
        // the compared number.
        assert!(!counterpart_is_comparable(
            &row("\"128.000 GiB\""),
            Some("bytes"),
            "1024"
        ));
        // Nothing to compare against leaves the row as it was.
        assert!(counterpart_is_comparable(&row("\"x\""), None, "1024"));
        assert!(counterpart_is_comparable(
            &row("\"x\""),
            Some("other"),
            "1024"
        ));
        assert!(counterpart_is_comparable(
            &row("\"x\""),
            Some("bytes"),
            "\"y\""
        ));
    }

    #[test]
    fn constructed_field_name_reads_plain_and_shorthand_initializers() {
        assert_eq!(constructed_field_name("retries: 1,"), Some("retries"));
        assert_eq!(constructed_field_name("retries,"), Some("retries"));
        assert_eq!(
            constructed_field_name("ptr: NonNull::from(Box::leak(ptr))"),
            Some("ptr")
        );
        assert_eq!(constructed_field_name("Self::default()"), None);
        assert_eq!(constructed_field_name("a + b"), None);
    }

    #[test]
    fn field_reads_count_only_on_the_owner_result() {
        let body =
            "fn t() {\n    let cfg = default_config();\n    let fallback = Config::fallback();\n";
        let reads = |assertion: &str| {
            reads_owner_result_field(body, assertion, ".retries", "default_config")
        };
        assert!(reads("assert_eq!(cfg.retries, 3);"));
        assert!(reads("assert_eq!(default_config().retries, 3);"));
        // #4428 review: an unrelated value's same-named field is not the
        // constructed field.
        assert!(!reads("assert_eq!(fallback.retries, 3);"));
        assert!(!reads("assert_eq!(cfg.retries_left, 3);"));
        assert!(!reads("assert_eq!(Config::fallback().retries, 3);"));
        // #4428 review: the read must sit on the owner call itself, not on
        // another call in the same assertion.
        assert!(!reads(
            "assert_eq!(other().retries, default_config().timeout_secs);"
        ));
        assert!(!reads("assert_eq!(my_default_config().retries, 3);"));
        assert!(reads(
            "assert_eq!(Config::default_config(\"x\").retries, 3);"
        ));
        assert!(reads("assert_eq!(default_config(load(1)).retries, 3);"));
        // RIPR-SPEC-0225 example 12: a read copied into the expected
        // literal makes the comparison a tautology on that field.
        assert!(!reads(
            "assert_eq!(cfg, Config { retries: cfg.retries, name: \"x\".into() });"
        ));
        assert!(!reads(
            "assert_eq!(cfg, Config { inner: Inner { n: cfg.retries } });"
        ));
        // The same tautology through a call's parentheses (#7066 review).
        assert!(!reads(
            "assert_eq!(cfg, Config::new(cfg.retries, \"x\".into()));"
        ));
        assert!(!reads("assert_eq!(cfg, expected_with(cfg.retries));"));
        assert!(!reads("assert_ne!(expected_with(cfg.retries), &cfg);"));
        assert!(!reads(
            "assert_eq!(default_config(), expected_with(default_config().retries));"
        ));
        assert!(!reads("assert_eq!(cfg.clone(), Config::new(cfg.retries));"));
        assert!(!reads(
            "assert_eq!(Some(cfg), Some(Config::new(cfg.retries)));"
        ));
        assert!(!reads(
            "assert_eq!(&mut cfg, Config::<u8, u8>::new(cfg.retries));"
        ));
        assert!(!reads("assert_eq![cfg, Config::new(cfg.retries)];"));
        assert!(!reads(
            "assert_eq!(Ok(default_config()), Config::new(default_config().retries));"
        ));
        // Compared with something other than the whole result, the read
        // still observes the field.
        assert!(reads("assert_eq!(cfg.retries, fallback.retries);"));
        assert!(reads("assert_eq!(Some(cfg.retries), Some(3));"));
        // A brace in a message string does not open a literal.
        assert!(reads("assert_eq!(cfg.retries, 3, \"{}\", 1);"));
        assert!(reads("assert_eq!(cfg.retries, 3, \"{\");"));
        assert!(!reads_owner_result_field(
            "let e = make();",
            "assert!(e.downcast_ref::<Box<dyn E>>().is_some());",
            ".ptr",
            "make"
        ));
        assert!(reads_owner_result_field(
            "let mut cfg: Config = default_config();",
            "assert_eq!(cfg.retries, 3);",
            ".retries",
            "default_config"
        ));
    }

    /// #15274: a one-letter field (`y`) is no token, so its read on the
    /// owner's result is what confirms it; the same rules hold as for
    /// `.retries`.
    #[test]
    fn a_one_letter_field_read_holds_to_the_owner_result() {
        // The test body holds its assertion, as a parsed test's does.
        let reads = |setup: &str, assertion: &str| {
            let body = format!("{setup}\n{assertion}");
            reads_owner_result_field_value(&body, assertion, ".y", "origin_shift")
        };
        assert!(reads("", "assert_eq!(origin_shift(3).y, 1);"));
        assert!(reads("let p = origin_shift(3);", "assert_eq!(p.y, 1);"));
        assert!(reads("", "assert!(origin_shift(3).y == 1);"));
        assert!(reads("", "assert_ne!(origin_shift(3).y, 0, \"y moved\");"));
        // Another field, a longer name that starts with `y`, and an
        // unrelated value's `y` are not the changed field.
        assert!(!reads("", "assert_eq!(origin_shift(3).x, 3);"));
        assert!(!reads("", "assert_eq!(origin_shift(3).yaw, 1);"));
        // A method of the field's name is not the field.
        assert!(!reads("", "assert_eq!(origin_shift(3).y(), 7);"));
        assert!(!reads("", "assert_eq!(origin_shift(3).y (), 7);"));
        assert!(!reads(
            "let p = origin_shift(3);",
            "assert_eq!(p.y::<i32>(), 7);"
        ));
        assert!(!reads(
            "let q = Point { x: 0, y: 1 };",
            "assert_eq!(q.y, 1);"
        ));
        // A read copied into the expected literal compares the field with
        // itself.
        assert!(!reads(
            "let p = origin_shift(3);",
            "assert_eq!(p, Point { x: 3, y: p.y });"
        ));
        // A read in the failure message never fails the assertion, a comma
        // inside the message string does not shift the operands, and an
        // unread assertion form refuses.
        assert!(!reads(
            "",
            "assert_eq!(origin_shift(3).x, 3, \"y was {}\", origin_shift(3).y);"
        ));
        assert!(!reads(
            "",
            "assert_eq!(origin_shift(3).x, 3, \"a, b {}\", origin_shift(3).y);"
        ));
        assert!(!reads(
            "",
            "assert!(origin_shift(3).x == 3, \"{}\", origin_shift(3).y);"
        ));
        assert!(!reads("", "assert_matches!(origin_shift(3).y, 1);"));
        // A receiver rebound to another value before the assertion no longer
        // holds the owner's result.
        assert!(!reads(
            "let p = origin_shift(3);\nassert_eq!(p.x, 3);\nlet p = Point::default();",
            "assert_eq!(p.y, 0);"
        ));
        assert!(reads(
            "let p = Point::default();\nlet p = origin_shift(3);",
            "assert_eq!(p.y, 1);"
        ));
        // A `mut` receiver can be replaced without a `let` or a field write,
        // so it refuses.
        assert!(!reads(
            "let mut p = origin_shift(3);\nassert_eq!(p.x, 3);\np = Point { x: 0, y: 1 };",
            "assert_eq!(p.y, 1);"
        ));
        assert!(!reads(
            "let mut p = origin_shift(3);\nlet _old = std::mem::replace(&mut p, Point { x: 0, y: 1 });",
            "assert_eq!(p.y, 1);"
        ));
        assert!(!reads(
            "let mut p = origin_shift(3);",
            "assert_eq!(p.y, 1);"
        ));
        // A later binding of the name other than a `let p =` shadows it, and
        // an initializer that only mentions the owner call may hold another
        // value.
        assert!(!reads(
            "let p = origin_shift(3);\nassert_eq!(p.x, 3);\nfor p in [Point { x: 0, y: 1 }] {",
            "assert_eq!(p.y, 1);"
        ));
        assert!(!reads(
            "let p = origin_shift(3);\nlet (p, _n) = (Point { x: 0, y: 1 }, 0);",
            "assert_eq!(p.y, 1);"
        ));
        assert!(!reads(
            "let p = if false { origin_shift(3) } else { Point { x: 0, y: 1 } };",
            "assert_eq!(p.y, 1);"
        ));
        assert!(!reads(
            "let p = origin_shift(3).mirrored();",
            "assert_eq!(p.y, 1);"
        ));
        assert!(reads(
            "let p: Point = crate::origin_shift(3);",
            "assert_eq!(p.y, 1);"
        ));
        assert!(reads(
            "let p = origin_shift(3);\nassert_eq!(p.x, 3);",
            "assert_eq!(p.y, 1);"
        ));
    }

    #[test]
    fn a_field_read_is_foreign_only_on_a_value_the_test_built() {
        // #16551: the last line is the assertion.
        let foreign = |body: &str| {
            let assertion = body.rsplit('\n').next().unwrap_or_default().trim();
            field_read_known_foreign(body, assertion, ".lift", "shift")
        };
        let built = [
            "let q = Point { x: 0, lift: 1 };\n let _s = shift(3);\n assert_eq!(q.lift, 1);",
            "let q = Point::default();\n assert_eq!(q.lift, 0);",
            "let p = shift(3);\n for p in [Point { x: 0, lift: 1 }] {\n assert_eq!(p.lift, 1);",
            "let p = shift(3);\n let (p, _) = (Point { x: 0, lift: 1 }, 0);\n assert_eq!(p.lift, 1);",
            "let mut p = shift(3);\n p = Point { x: 0, lift: 1 };\n assert_eq!(p.lift, 1);",
            "let mut p = shift(3);\n let _ = std::mem::replace(&mut p, Point { x: 0, lift: 1 });\n assert_eq!(p.lift, 1);",
            "let mut p = shift(3);\n p.lift = 1;\n assert_eq!(p.lift, 1);",
            "let p = shift(3);\n if let Some(p) = Some(Point::default()) {\n assert_eq!(p.lift, 0);",
            "let p = shift(3);\n let p = Point { x: 0, lift: 1 };\n assert_eq!(p.lift, 1);",
        ];
        for body in built {
            assert!(foreign(body), "{body}");
        }
        let followed_or_unknown = [
            // The owner's own result, through any binding ripr follows.
            "assert_eq!(shift(3).lift, 1);",
            "let p = shift(3);\n assert_eq!(p.lift, 1);",
            "let p = shift(3);\n let q = p;\n assert_eq!(q.lift, 1);",
            "let p = shift(3);\n let q = &p;\n assert_eq!(q.lift, 1);",
            "for p in [shift(1), shift(2)] {\n assert_eq!(p.lift, 1);",
            "if let Some(p) = wrap(shift(3)) {\n assert_eq!(p.lift, 1);",
            "let mut p = Point::default();\n p = shift(3);\n assert_eq!(p.lift, 1);",
            "let mut p = shift(3);\n let r = &mut p;\n assert_eq!(r.lift, 1);",
            "match wrap(shift(3)) {\n Some(p) =>\n assert_eq!(p.lift, 1);",
            "let p = shift(3);\n let e = Point { x: 3, lift: 1 };\n assert_eq!(e.lift, p.lift);",
            // Values ripr cannot follow keep their credit.
            "let p = make();\n assert_eq!(p.lift, 1);",
            "let (p, n) = (shift(3), 1);\n assert_eq!(p.lift, n);",
            "let check = |p: Point| {\n assert_eq!(p.lift, 1);",
            "let v = vec![shift(3)];\n assert_eq!(v[0].lift, 1);",
            "let mut p = Point::default();\n if c { p = shift(3); }\n assert_eq!(p.lift, 1);",
            // A bare local, an index or a helper may hold the owner's value.
            "let p = shift(3);\n let points = make_points();\n for p in points {\n assert_eq!(p.lift, 1);",
            "let r = make();\n let p = r;\n assert_eq!(p.lift, 1);",
            "let p = pts[0];\n assert_eq!(p.lift, 1);",
            "let p = shift(3);\n let q = &p;\n let p = q;\n assert_eq!(p.lift, 1);",
            // An associated function or method may delegate to the owner.
            "let a = shift(1);\n let p = Point::new(3);\n assert_eq!(a.x + p.lift, 2);",
            "let p = Point::shifted();\n assert_eq!(p.lift, 1);",
            "let p = Point::default().shift();\n assert_eq!(p.lift, 1);",
            // A method of the field's name and a message are not reads.
            "let q = Point::default();\n assert_eq!(q.lift(), 1);",
            "let q = Point::default();\n assert_eq!(shift(3).x, 3, \"{}\", q.lift);",
        ];
        for body in followed_or_unknown {
            assert!(!foreign(body), "{body}");
        }
    }

    #[test]
    fn a_field_overwritten_before_the_assertion_is_not_the_owner_field() {
        let reads = |body: &str, assertion: &str| {
            reads_owner_result_field(body, assertion, ".total", "bundle")
        };
        let withheld = [
            // RIPR-SPEC-0005: credit holds only before shadow or overwrite.
            "let q = bundle(3);\n let q = Quote { total: 99, ..q };\n assert_eq!(q.total, 99);",
            "let mut q = bundle(3);\n q.total = 99;\n assert_eq!(q.total, 99);",
            "let q = Quote { total: 99, ..bundle(3) };\n assert_eq!(q.total, 99);",
            "let q = bundle(3);\n let q = crate::Quote { total: 99, ..q };\n assert_eq!(q.total, 99);",
            "let q = bundle(3);\n let q = Quote::<u8> { total: 99, ..q };\n assert_eq!(q.total, 99);",
            // #7093 review: the turbofish's arguments are type syntax, however
            // they are spelled - a tuple, an array, nested generics.
            "let q = bundle(3);\n let q = Quote::<(u8, Vec<u8>)> { total: 99, ..q };\n assert_eq!(q.total, 99);",
            "let q = bundle(3);\n let q = Quote::<[u8; 4]> { total: 99, ..q };\n assert_eq!(q.total, 99);",
            "let q = bundle(3);\n let q = Quote::<Vec<Vec<u8>>> { total: 99, ..q };\n assert_eq!(q.total, 99);",
            // An assignment after a pass-through update still overwrites.
            "let q = bundle(3);\n let mut q = Quote { items: 4, ..q };\n q.total = 1;\n assert_eq!(q.total, 1);",
            // So does one after a value copied back from the receiver.
            "let q = bundle(3);\n let mut q = Quote { total: q.total, ..q };\n q.total = 99;\n assert_eq!(q.total, 99);",
            // #16551: a binder other than `let q` shadows the owner's value
            // where the read sits inside its scope.
            "let q = bundle(3);\n for q in [Quote::default()] {\n assert_eq!(q.total, 0);",
            "let q = bundle(3);\n for (i, q) in [Quote::default()].into_iter().enumerate() {\n assert_eq!(q.total, 0);",
            "let q = bundle(3);\n let (q, _) = (Quote::default(), 0);\n assert_eq!(q.total, 0);",
            "let q = bundle(3);\n if let Some(q) = Some(Quote::default()) {\n assert_eq!(q.total, 0);",
            "let q = bundle(3);\n while let Some(q) = next() {\n assert_eq!(q.total, 0);",
            "let q = bundle(3);\n match Some(Quote::default()) {\n Some(q) =>\n assert_eq!(q.total, 0);",
            "let q = bundle(3);\n let check = |q: Quote| {\n assert_eq!(q.total, 0);",
            // A whole-value write replaces it wherever it runs.
            "let mut q = bundle(3);\n q = Quote::default();\n assert_eq!(q.total, 0);",
            "let mut q = bundle(3);\n if c { q = Quote::default(); }\n assert_eq!(q.total, 0);",
            "let mut q = bundle(3);\n q += Quote::default();\n assert_eq!(q.total, 0);",
            "let mut q = bundle(3);\n let _ = std::mem::replace(&mut q, Quote::default());\n assert_eq!(q.total, 0);",
            "let mut q = bundle(3);\n std::mem::swap(&mut  q, &mut other);\n assert_eq!(q.total, 0);",
            // A record pattern's braces do not hide its `for`.
            "let q = bundle(3);\n for Wrap { inner: q } in [Wrap { inner: Quote::default() }] {\n assert_eq!(q.total, 0);",
        ];
        for body in withheld {
            let assertion = body.rsplit('\n').next().unwrap_or_default().trim();
            assert!(!reads(body, assertion), "{body}");
        }
        let credited = [
            // A struct update that leaves the field to its base passes it
            // through, as does a value read back from the receiver.
            "let q = bundle(3);\n let q = Quote { items: 4, ..q };\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let q = Quote::<u8> { items: 4, ..q };\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let q = Quote::<(u8, Vec<u8>)> { items: 4, ..q };\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let q = Quote { total: q.total, ..q };\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let total = q.total;\n let q = Quote { total, ..q };\n assert_eq!(q.total, 45);",
            "let mut q = bundle(3);\n q.total = q.total;\n assert_eq!(q.total, 45);",
            // A value copied out of the receiver first is still the owner's.
            "let q = bundle(3);\n let t = q.total;\n let q = Quote { total: t, ..q };\n assert_eq!(q.total, 45);",
            "let mut q = bundle(3);\n let t = q.total;\n let u = t + 0;\n q.total = u;\n assert_eq!(q.total, 45);",
            // Plain assignment and a second owner binding carry the value too.
            "let mut q = bundle(3);\n let mut t = 0;\n t = q.total;\n q.total = t;\n assert_eq!(q.total, 45);",
            "let base = bundle(3);\n let q = bundle(1);\n let q = Quote { total: base.total, ..q };\n assert_eq!(q.total, 45);",
            // A destructuring `let` binds its braced names from the owner.
            "let mut q = bundle(1);\n let Quote { total, .. } = bundle(3);\n q.total = total;\n assert_eq!(q.total, 45);",
            "let mut q = bundle(1);\n let Quote { total: t, .. } = bundle(3);\n q.total = t;\n assert_eq!(q.total, 45);",
            // A char literal quote does not hide a closing brace.
            "let q = bundle(3);\n { let c = '\"'; let q = Quote { total: 1, ..q }; drop((c, q)); }\n assert_eq!(q.total, 45);",
            // Only a statement still in scope at the assertion counts.
            "let q = bundle(3);\n { let q = Quote { total: 1, ..q }; drop(q); }\n assert_eq!(q.total, 45);",
            "let mut q = bundle(3);\n if false { q.total = 0; }\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let _f = |q: Quote| { let q = Quote { total: 0, ..q }; q };\n assert_eq!(q.total, 45);",
            // Comments and strings are not code.
            "let q = bundle(3);\n // let q = Quote { total: 0, ..q };\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let s = \"let q = Quote { total: 0 };\";\n assert_eq!(q.total, 45);",
            "let mut q = bundle(3);\n // q.total = 0;\n assert_eq!(q.total, 45);",
            // Reads before the overwrite, comparisons and other fields.
            "let mut q = bundle(3);\n let ok = q.total == 45;\n assert_eq!(q.total, 45);",
            "let mut q = bundle(3);\n q.total_cap = 1;\n assert_eq!(q.total, 45);",
            // Ambiguous rebinding and positions keep today's credit.
            "let q = bundle(3);\n let q = adjust(q);\n assert_eq!(q.total, 45);",
            // #16551: a binder whose scope closed before the read, a shared
            // borrow, a comparison and a write of another owner result leave
            // the owner's value in place.
            "let q = bundle(3);\n for q in [1] { drop(q); }\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n if let Some(q) = Some(1) { drop(q); }\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let next = |q: u8| q + 1;\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n match Some(1) { Some(q) => drop(q), None => {} }\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n show(&q);\n assert_eq!(q, q.clone());\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let same = q == other || q <= other;\n assert_eq!(q.total, 45);",
            "let mut q = bundle(3);\n q = bundle(4);\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n let r = Wrap { q: 1 };\n assert_eq!(q.total, 45);",
            // A declaration in a closed block binds a new name, and a
            // binder's body that closed leaves the owner's value even when a
            // later block opens or the read sits in the `else` branch.
            "let q = bundle(3);\n { let q = 0; drop(q); }\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n for q in [0] { drop(q); } {\n assert_eq!(q.total, 45);",
            "let q = bundle(3);\n if let Some(q) = Some(Quote::default()) { drop(q); } else {\n assert_eq!(q.total, 45);",
        ];
        for body in credited {
            let assertion = body.rsplit('\n').next().unwrap_or_default().trim();
            assert!(reads(body, assertion), "{body}");
        }
        let before = "let mut q = bundle(3);\n assert_eq!(q.total, 45);\n q.total = 1;";
        assert!(reads(before, "assert_eq!(q.total, 45);"));
        let twice = "let q = bundle(3);\n let q = Quote { total: 9, ..q };\n assert_eq!(q.total, 9);\n assert_eq!(q.total, 9);";
        assert!(reads(twice, "assert_eq!(q.total, 9);"));
    }

    use super::*;
    use crate::analysis::facts::FunctionSourceRole;
    use crate::analysis::rust_index::{CallFact, LiteralFact, OracleFact};
    use std::path::PathBuf;

    #[test]
    fn activation_evidence_records_observed_boundary_equality() {
        let owner = function(
            "pub fn score(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(100, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert!(has_observed_boundary_equality(&activation));
        assert!(activation.missing_discriminators.is_empty());
        assert!(activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "amount == threshold"
        }));
    }

    /// #8389: each equality fact names the test file that holds its call line.
    #[test]
    fn equality_facts_name_the_test_file_holding_their_call() {
        let owner = function(
            "pub fn score(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}",
        );
        let in_file = |file: &str, line: usize, call: &str| {
            let mut test = test_with_call("score_uses_boundary", call);
            test.file = PathBuf::from(file);
            test.start_line = line - 1;
            test.end_line = line + 1;
            test.calls[0].line = line;
            test
        };
        let a = in_file("tests/a.rs", 11, "score(100, 100);");
        let b = in_file("tests/b.rs", 31, "score(100, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&b, &a],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );
        let equality = |line: usize| {
            activation
                .observed_values
                .iter()
                .find(|fact| fact.line == line && fact.value == "amount == threshold")
                .and_then(|fact| fact.file.clone())
        };
        assert_eq!(equality(11), Some(PathBuf::from("tests/a.rs")));
        assert_eq!(equality(31), Some(PathBuf::from("tests/b.rs")));
    }

    /// The equality / helper / constant rows are pushed before the shared
    /// `sort_value_facts` in `activation_evidence`, so they follow the same
    /// identity rule as every other value fact: file is part of the source
    /// location. Two test files calling the owner at the same line with the
    /// same arguments keep two distinct facts (one per file, deterministic
    /// path order, either input order); only exact same-file duplicates
    /// collapse.
    #[test]
    fn same_line_equality_from_two_files_keeps_one_fact_per_file_through_activation_evidence() {
        let owner = function(
            "pub fn score(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}",
        );
        let in_file = |file: &str| {
            let mut test = test_with_call("score_uses_boundary", "score(100, 100);");
            test.file = PathBuf::from(file);
            test.start_line = 10;
            test.end_line = 12;
            test.calls[0].line = 11;
            test
        };
        let a = in_file("tests/a.rs");
        let b = in_file("tests/b.rs");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");
        for order in [[&a, &b], [&b, &a]] {
            let activation = activation_evidence(
                &probe,
                Some(&owner),
                &order,
                &[],
                None,
                &crate::analysis::rust_index::RustIndex::default(),
                false,
            );
            let equalities = activation
                .observed_values
                .iter()
                .filter(|fact| fact.value == "amount == threshold")
                .collect::<Vec<_>>();
            let files = equalities
                .iter()
                .map(|fact| fact.file.as_deref())
                .collect::<Vec<_>>();
            assert_eq!(
                files,
                vec![
                    Some(std::path::Path::new("tests/a.rs")),
                    Some(std::path::Path::new("tests/b.rs")),
                ],
                "{equalities:?}"
            );
        }
    }

    #[test]
    fn sort_value_facts_preserves_files_and_collapses_only_exact_duplicates() {
        let fact = |file: &str| ValueFact {
            file: Some(PathBuf::from(file)),
            ..value_fact(4, "score(1)", "1", ValueContext::FunctionArgument)
        };
        for order in [["tests/b.rs", "tests/a.rs"], ["tests/a.rs", "tests/b.rs"]] {
            let mut facts = order.iter().map(|file| fact(file)).collect::<Vec<_>>();
            facts.extend(facts.clone());
            sort_value_facts(&mut facts);
            assert_eq!(facts, vec![fact("tests/a.rs"), fact("tests/b.rs")]);
        }
    }

    #[test]
    fn sort_value_facts_breaks_same_location_value_ties_by_text() {
        let fact = |text: &str| ValueFact {
            file: Some(PathBuf::from("tests/a.rs")),
            ..value_fact(4, text, "1", ValueContext::FunctionArgument)
        };
        for order in [["zeta", "alpha"], ["alpha", "zeta"]] {
            let mut facts = order.iter().map(|text| fact(text)).collect::<Vec<_>>();
            sort_value_facts(&mut facts);
            assert_eq!(facts, vec![fact("alpha"), fact("zeta")]);
        }
    }

    #[test]
    fn activation_evidence_resolves_direct_local_boundary_operand_alias() {
        let owner = function(
            "pub fn score(raw_amount: i32, threshold: i32) -> bool {\n    let amount = raw_amount;\n    amount >= threshold\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(100, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert!(has_observed_boundary_equality(&activation));
        assert!(activation.missing_discriminators.is_empty());
        assert!(activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "amount == threshold"
        }));
    }

    // #3295 review F2: an identifier argument like `is_true` never
    // yields a boolean exact input.
    #[test]
    fn boolean_extraction_requires_identifier_boundaries() {
        assert!(scalar_values("check(is_true)").is_empty());
        assert!(scalar_values("run(x_false)").is_empty());
        assert_eq!(
            scalar_values("f(true_flag)"),
            Vec::<String>::new(),
            "trailing identifier chars reject the token"
        );
        assert_eq!(scalar_values("check(true)"), vec!["true".to_string()]);
        assert_eq!(scalar_values("check(Some(true))"), vec!["true".to_string()]);
    }

    // #3295 review N4: a local that re-binds a parameter name wins over
    // the raw call argument.
    #[test]
    fn shadowing_local_wins_over_the_parameter_argument() -> Result<(), String> {
        let owner = function(
            "pub fn split_after(input: &str) -> bool {
    let input = input.strip_prefix(\"x\").map_or(\"none\", |s| s);
    input == \"y\"
}",
        );
        let test = test_with_call("boundary", "score(\"xy\");");
        let mut probe = probe(ProbeFamily::Predicate, "input == \"y\"");
        probe.location = SourceLocation::new("src/lib.rs", 3, 1);

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        // strip_prefix("x") over "xy" yields exactly "y": the boundary
        // is observed through the shadowing local, not the raw "xy".
        assert!(
            has_observed_boundary_equality(&activation),
            "observed: {:?}",
            activation.observed_values
        );
        let Some(fact) = activation
            .observed_values
            .iter()
            .find(|fact| fact.value == "input == \"y\"")
        else {
            return Err("boundary fact missing".to_string());
        };
        assert!(
            fact.text.contains("strip_prefix -> map_or"),
            "provenance names the evaluated chain: {}",
            fact.text
        );
        Ok(())
    }

    // #3295: computed local operands resolve through the bounded
    // evaluator over the exact test inputs, so the #3215 equality
    // boundary is observed instead of `unknown`.
    #[test]
    fn activation_evidence_resolves_computed_local_boundary_operands() {
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::split_after".to_string()),
            name: "split_after".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 9,
            body: "pub fn split_after(input: &str, delim: char) -> &str {\n    let end = input.rfind(delim).map_or(1, |idx| idx);\n    let start = delim.len_utf8();\n    if end == start {\n        &input[..end]\n    } else {\n        input\n    }\n}".into(),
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
        };
        let test = TestSummary {
            name: "absent_delimiter_boundary".to_string(),
            file: PathBuf::from("tests/split.rs"),
            start_line: 4,
            end_line: 6,
            body: "split_after(\"ab\", 'x');".into(),
            calls: vec![CallFact {
                name: "split_after".to_string(),
                line: 5,
                text: "split_after(\"ab\", 'x');".to_string().into(),
            }]
            .into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib.rs:predicate:eval".to_string()),
            location: SourceLocation::new("src/lib.rs", 4, 1),
            owner: Some(SymbolId("src/lib.rs::split_after".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if end == start {".to_string()),
            expression: "if end == start {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert!(
            has_observed_boundary_equality(&activation),
            "the exact inputs end=1, start=1 must observe the boundary: {:?}",
            activation.observed_values
        );
        assert!(activation.missing_discriminators.is_empty());
        assert!(activation.observed_values.iter().any(|fact| {
            fact.context == ValueContext::FunctionArgument && fact.value == "end == start"
        }));
        assert_equality_facts_name_file(&activation, "tests/split.rs");
    }

    #[test]
    fn guard_binding_alias_reads_the_signature_to_its_first_brace() {
        // Review on #7811: the signature ends at its first `{`, so a
        // parameter declared on a later signature line is no rebinding,
        // while a statement after the `{` on the signature line is.
        let arms = "\n    match points {\n        p if 100 <= p => 1,\n        _ => 0,\n    }\n}";
        let multiline = format!("fn tier(\n    points: i64,\n) -> u8 {{{arms}");
        let one_line = format!("fn tier(points: i64) -> u8 {{{arms}");
        let same_line_rebind = format!(
            "fn tier(points: i64) -> u8 {{ let points = points - 50; match points {{{}",
            &arms["\n    match points {".len()..]
        );
        assert!(body_contains_guard_binding_alias(&multiline, "p", "points"));
        assert!(body_contains_guard_binding_alias(&one_line, "p", "points"));
        assert!(!body_contains_guard_binding_alias(
            &same_line_rebind,
            "p",
            "points"
        ));
    }

    #[test]
    fn function_parameters_read_a_wrapped_signature_without_widening_patterns() {
        // #7840: a rustfmt-wrapped parameter list is seen, a destructuring
        // pattern keeps its pre-colon text, and a body-only `(` is no list.
        let wrapped =
            function("pub fn tier(\n    points: i64,\n    bonus: u8,\n) -> u8 {\n    0\n}");
        assert_eq!(function_parameters(&wrapped), vec!["points", "bonus"]);
        let one_line = function("pub fn tier(points: i64) -> u8 {\n    0\n}");
        assert_eq!(function_parameters(&one_line), vec!["points"]);
        let destructured =
            function("pub fn total(\n    Input { subtotal }: Input,\n) -> u8 {\n    0\n}");
        assert_eq!(
            function_parameters(&destructured),
            vec!["Input { subtotal }"]
        );
        let no_params = function("pub fn zero() -> u8 {\n    f(1)\n}");
        assert!(function_parameters(&no_params).is_empty());
    }

    #[test]
    fn signature_comments_do_not_shift_parameter_names() {
        // #7840: a trailing comment holding a comma and a colon is not a
        // parameter, for all three signature readers.
        let commented = function(
            "pub fn tier(\n    lo: u8, // lo: a, b: c\n    hi: u8, /* x: y, z: w */\n) -> u8 {\n    0\n}",
        );
        assert_eq!(function_parameters(&commented), vec!["lo", "hi"]);
        assert_eq!(signature_parameters(&commented), vec!["lo", "hi"]);
        assert_eq!(call_parameter_names(&commented), vec!["lo", "hi"]);
    }

    #[test]
    fn same_file_method_chain_owner_call_tracing_covers_activation_alias_helpers() {
        let owner = function(
            "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    if let Some(amount) = raw_amount { amount >= threshold } else { false }\n}",
        );
        let parameters = function_parameters(&owner);

        assert_eq!(
            boundary_local_operand_parameter(&owner, None, &parameters, "amount"),
            Some("raw_amount".to_string())
        );
        assert_eq!(
            boundary_local_operand_parameter(&owner, None, &parameters, ""),
            None
        );
        // #11738: a numeric literal aliases no parameter, even through a
        // literal pattern the alias scans would otherwise read as a binding.
        let literal_patterns = function(
            "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    if let Some(17) = raw_amount { return true; }\n    if let Some(-1) = raw_amount { return false; }\n    if let Some(2u8) = raw_amount { return true; }\n    match raw_amount {\n        Some(17) => true,\n        _ => false,\n    }\n}",
        );
        let literal_parameters = function_parameters(&literal_patterns);
        for literal in ["17", "-1", "2u8"] {
            // Premise: the raw scan reads each literal pattern as an alias,
            // so the answer below is the literal rule, not a missed scan.
            assert!(
                body_contains_wrapped_local_alias(
                    &literal_patterns.body,
                    "Some",
                    literal,
                    "raw_amount"
                ),
                "{literal}"
            );
            assert_eq!(
                boundary_local_operand_parameter(
                    &literal_patterns,
                    None,
                    &literal_parameters,
                    literal
                ),
                None,
                "{literal}"
            );
        }
        assert!(body_contains_wrapped_local_alias(
            &owner.body,
            "Some",
            "amount",
            "raw_amount"
        ));
        let match_body =
            "match raw_amount {\n    Some(amount) => amount >= threshold,\n    None => false,\n}";
        assert!(body_contains_wrapped_local_alias(
            match_body,
            "Some",
            "amount",
            "raw_amount"
        ));
        assert!(body_contains_match_parameter(match_body, "raw_amount"));
        assert!(body_contains_wrapper_pattern(match_body, "Some", "amount"));
        assert!(body_contains_direct_local_alias(
            "let amount = raw_amount;\namount >= threshold",
            "amount",
            "raw_amount"
        ));
        assert!(!body_contains_match_parameter(
            "// match raw_amount { Some(amount) => amount >= threshold }",
            "raw_amount"
        ));
        assert!(!body_contains_wrapper_pattern(
            "// Some(amount) => amount >= threshold",
            "Some",
            "amount"
        ));
        assert!(!body_contains_direct_local_alias(
            "let amount = raw_amount_extra;",
            "amount",
            "raw_amount"
        ));
        assert!(starts_with_identifier_token(
            " raw_amount.required_discriminator()",
            "raw_amount"
        ));
        assert!(!starts_with_identifier_token(
            " raw_amount_extra.required_discriminator()",
            "raw_amount"
        ));
    }

    #[test]
    fn activation_evidence_uses_exact_if_let_parameter_name_for_boundary_operand_alias() {
        let owner = function(
            "pub fn score(raw_amount: Option<i32>, raw_amount_extra: Option<i32>, threshold: i32) -> bool {\n    if let Some(amount) = raw_amount_extra { amount >= threshold } else { false }\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(Some(100), Some(101), 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert!(!has_observed_boundary_equality(&activation));
        assert_eq!(activation.missing_discriminators.len(), 1);
        assert!(
            activation.missing_discriminators[0]
                .reason
                .contains("observed amount values: 101"),
            "prefix parameter matches must not make raw_amount look like amount; got {:?}",
            activation.missing_discriminators
        );
    }

    #[test]
    fn activation_evidence_ignores_commented_match_boundary_operand_alias() {
        let owner = function(
            "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    // match raw_amount { Some(amount) => amount >= threshold, _ => false }\n    let amount = 1;\n    amount >= threshold\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let gathered = boundary_input(&owner, &probe, &[&test]);

        // The operand stays unmapped (no alias to `raw_amount`), so the
        // boundary is unresolved rather than a missing input (#6674).
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "an unmapped operand is not a missing input; got {:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `amount`"),
            "boundary operands must stay unresolved; got {reason:?}"
        );
    }

    #[test]
    fn activation_evidence_ignores_inline_commented_match_boundary_operand_alias() {
        let owner = function(
            "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    let _note = 0; // match raw_amount { Some(amount) => amount >= threshold, _ => false }\n    let amount = 1;\n    amount >= threshold\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let gathered = boundary_input(&owner, &probe, &[&test]);

        // The operand stays unmapped (no alias to `raw_amount`), so the
        // boundary is unresolved rather than a missing input (#6674).
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "an unmapped operand is not a missing input; got {:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `amount`"),
            "boundary operands must stay unresolved; got {reason:?}"
        );
    }

    fn expression_boundary_input(
        signature: &str,
        predicate: &str,
        call: &str,
    ) -> ActivationWithBoundaryInput {
        let owner = function(&format!(
            "{signature} {{\n    if {predicate} {{\n        return 0;\n    }}\n    1\n}}"
        ));
        let test = test_with_call("pins_length", call);
        let probe = probe(ProbeFamily::Predicate, predicate);
        boundary_input(&owner, &probe, &[&test])
    }

    #[test]
    fn literal_text_length_on_the_boundary_is_an_observed_equality() {
        // `"abcd".len()` is 4 = `2 + 2`: every operand comes from literals.
        let gathered = expression_boundary_input(
            "pub fn score(s: &str) -> u32",
            "s.len() < 2 + 2",
            "score(\"abcd\");",
        );

        assert!(has_observed_boundary_equality(&gathered.activation));
        assert_eq!(gathered.unresolved_boundary, None);
    }

    #[test]
    fn literal_text_length_modulo_equality_guard_is_not_credited() {
        // An `==` guard over a closed form is never credited (one row does
        // not discriminate its neighbours).
        let gathered = expression_boundary_input(
            "pub fn score(s: &str) -> u32",
            "s.len() % 2 == 1",
            "score(\"abc\");",
        );

        assert!(!has_observed_boundary_equality(&gathered.activation));
    }

    #[test]
    fn literal_text_length_on_the_wrong_side_is_unresolved_not_credited_or_missing() {
        // Wrong-side negative: `"ab".len()` is 2, never the boundary 4, so no
        // equality is observed, no gap is named, and the stage stays unknown.
        let gathered = expression_boundary_input(
            "pub fn score(s: &str) -> u32",
            "s.len() < 2 + 2",
            "score(\"ab\");",
        );

        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(gathered.activation.missing_discriminators.is_empty());
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(reason.contains("`s.len()"), "{reason:?}");
    }

    #[test]
    fn a_computed_argument_never_resolves_a_length_expression() {
        for call in ["score(&build());", "score(&format!(\"{}\", 1));"] {
            let gathered =
                expression_boundary_input("pub fn score(s: &str) -> u32", "s.len() < 2 + 2", call);
            assert!(
                !has_observed_boundary_equality(&gathered.activation),
                "{call}"
            );
            assert!(
                gathered.activation.missing_discriminators.is_empty(),
                "{call}"
            );
        }
    }

    #[test]
    fn a_length_expression_on_a_non_text_parameter_stays_unresolved() {
        // `.len()` on a generic or slice parameter is not the intrinsic str
        // method the evaluator models.
        for signature in [
            "pub fn score<T: AsRef<[u8]>>(s: T) -> u32",
            "pub fn score(s: &[u8]) -> u32",
        ] {
            let gathered =
                expression_boundary_input(signature, "s.len() < 2 + 2", "score(\"abcd\");");
            assert!(
                !has_observed_boundary_equality(&gathered.activation),
                "{signature}"
            );
        }
    }

    #[test]
    fn a_rebound_text_parameter_never_resolves_a_length_expression() {
        let owner = function(
            "pub fn score(s: &str) -> u32 {\n    let s = s.trim();\n    if s.len() < 2 + 2 {\n        return 0;\n    }\n    1\n}",
        );
        let test = test_with_call("pins_length", "score(\"abcd\");");
        let probe = probe(ProbeFamily::Predicate, "s.len() < 2 + 2");

        let gathered = boundary_input(&owner, &probe, &[&test]);

        assert!(!has_observed_boundary_equality(&gathered.activation));
    }

    #[test]
    fn an_opaque_macro_reaches_the_owner_however_its_bang_is_spaced() {
        let unread = |body: &str| {
            may_reach_owner_unread(
                &test_with_body_call(body, 11, "reason(Some(5))"),
                "reason",
                &std::collections::BTreeMap::new(),
            )
        };
        for spelling in [
            "exercise!()",
            "exercise! ()",
            "exercise !()",
            "exercise ! [x]",
        ] {
            assert!(
                unread(&format!(
                    "fn t() {{\n    assert_eq!(reason(Some(5)), 6);\n    {spelling};\n}}\n"
                )),
                "{spelling}"
            );
        }
        for read in [
            "assert_eq! (reason(Some(5)), 6);",
            "assert!(!(reason(Some(5)) == 0));",
            "if !(reason(Some(5)) == 0) { return; }",
            "assert!(reason(Some(5)) != (0));",
        ] {
            assert!(!unread(&format!("fn t() {{\n    {read}\n}}\n")), "{read}");
        }
    }

    fn test_with_body_call(body: &str, call_line: usize, call: &str) -> TestSummary {
        TestSummary {
            name: "score_boundary".to_string(),
            file: PathBuf::from("tests/score.rs"),
            start_line: 10,
            end_line: 10 + body.lines().count(),
            body: body.into(),
            calls: vec![CallFact {
                name: "score".to_string(),
                line: call_line,
                text: call.to_string().into(),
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

    fn boundary_activation(test: &TestSummary) -> ActivationEvidence {
        let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
        activation_evidence(
            &probe(ProbeFamily::Predicate, "amount > 10"),
            Some(&owner),
            &[test],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        )
    }

    #[test]
    fn let_bound_owner_argument_is_an_owner_input() {
        // `let amount = 10; score(amount)`: the let-bound literal flows
        // into the owner, so it is an input row and reaches the boundary.
        let test = test_with_body_call(
            "fn score_boundary() {\n    let amount = 10;\n    assert!(score(amount));\n}",
            12,
            "assert!(score(amount));",
        );
        let activation = boundary_activation(&test);

        assert!(has_observed_boundary_equality(&activation));
        assert!(activation.missing_discriminators.is_empty());
        assert_eq!(owner_input_values(&activation), vec!["10"]);
        assert_equality_facts_name_file(&activation, "tests/score.rs");
    }

    #[test]
    fn owner_call_outside_the_test_span_binds_no_test_value() {
        // A credited helper's `score(amount)` (#4574) sits on the helper's
        // line; the test's `let amount = 10` binds a different variable.
        let mut test = test_with_body_call(
            "fn score_boundary() {\n    let amount = 10;\n    check(amount + 5);\n}",
            3,
            "score(amount)",
        );
        test.calls[0].line = 3;
        let activation = boundary_activation(&test);

        assert!(owner_input_values(&activation).is_empty());
        assert!(!has_observed_boundary_equality(&activation));
    }

    #[test]
    fn rstest_case_parameter_owner_argument_is_an_owner_input() {
        // `#[case(10, false)] fn t(#[case] amount: i32, ..) { score(amount) }`:
        // each case row's value flows into the owner (#4601).
        let mut test = test_with_body_call(
            "fn score_boundary(#[case] amount: i32, #[case] expected: bool) {\n    assert_eq!(score(amount), expected);\n}",
            11,
            "assert_eq!(score(amount), expected);",
        );
        test.attrs = vec![
            "#[rstest]".to_string(),
            "#[case(10, false)]".to_string(),
            "#[case(11, true)]".to_string(),
        ]
        .into();
        let activation = boundary_activation(&test);

        assert_eq!(owner_input_values(&activation), vec!["10", "11"]);
        assert!(has_observed_boundary_equality(&activation));
    }

    #[test]
    fn rstest_case_parameter_fails_closed_on_mut_or_let_rebinding() {
        for body in [
            "fn score_boundary(#[case] mut amount: i32) {\n    amount += 1;\n    assert!(score(amount));\n}",
            "fn score_boundary(#[case] amount: i32) {\n    let amount = amount + 1;\n    assert!(score(amount));\n}",
            "fn score_boundary(#[case] amount: i32) {\n    let (amount, _) = (amount + 5, 0);\n    assert!(score(amount));\n}",
            "fn score_boundary(#[case] amount: i32) {\n    for amount in [amount + 5] {\n        assert!(score(amount));\n    }\n}",
            "fn score_boundary(#[case] amount: i32) {\n    if let Some(amount) = Some(amount + 5) {\n        assert!(score(amount));\n    }\n}",
            "fn score_boundary(#[case] amount: i32) {\n    let run = |amount: i32| score(amount);\n    assert!(run(amount + 5));\n    assert!(score(amount));\n}",
            "fn score_boundary(#[case] amount: i32) {\n    fn far(amount: i32) -> bool { score(amount) }\n    assert!(far(amount + 100));\n}",
        ] {
            let mut test = test_with_body_call(body, 12, "assert!(score(amount));");
            test.attrs = vec!["#[rstest]".to_string(), "#[case(10)]".to_string()].into();
            if body.contains("fn far") {
                test.nested_fn_names = vec!["far".to_string()].into();
            }
            let activation = boundary_activation(&test);

            assert!(
                owner_input_values(&activation).is_empty(),
                "`{body}` must not bind a case value to the owner"
            );
        }
    }

    #[test]
    fn let_bound_owner_argument_fails_closed_on_mut_shadowed_or_computed_bindings() {
        for body in [
            "fn score_boundary() {\n    let mut amount = 10;\n    assert!(score(amount));\n}",
            "fn score_boundary() {\n    let amount = 10;\n    let amount = amount + 1;\n    assert!(score(amount));\n}",
            "fn score_boundary() {\n    let amount = base() + 10;\n    assert!(score(amount));\n}",
            "fn score_boundary() {\n    let amount = \"10\";\n    assert!(score(amount));\n}",
        ] {
            let call_line = 10
                + body
                    .lines()
                    .position(|line| line.contains("score(amount)"))
                    .unwrap_or_default();
            let test = test_with_body_call(body, call_line, "assert!(score(amount));");
            let activation = boundary_activation(&test);

            assert!(
                !has_observed_boundary_equality(&activation),
                "`{body}` must not bind an exact owner input"
            );
            assert!(
                owner_input_values(&activation).is_empty(),
                "`{body}` must not yield an owner input; got {:?}",
                activation.observed_values
            );
        }
    }

    #[test]
    fn owner_input_values_exclude_assertion_expected_values() {
        // The owner call's argument is an input; the expected value of an
        // assertion on another function is an oracle value.
        let mut test = test_with_call("score_boundary", "assert!(score(5));");
        test.body = "assert!(score(5));\nassert_eq!(tax_bps(\"EU\"), 10);".into();
        test.assertions = vec![oracle_fact(
            "assert_eq!(tax_bps(\"EU\"), 10);",
            OracleKind::ExactValue,
        )];
        let activation = boundary_activation(&test);

        assert_eq!(owner_input_values(&activation), vec!["5"]);
        assert!(
            activation.observed_values.iter().any(|fact| {
                fact.value == "10" && fact.context == ValueContext::AssertionArgument
            })
        );
    }

    #[test]
    fn activation_evidence_ignores_commented_match_wrapper_pattern() {
        let owner = function(
            "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    let _seen = match raw_amount { _ => false };\n    // Some(amount)\n    let amount = 1;\n    amount >= threshold\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let gathered = boundary_input(&owner, &probe, &[&test]);

        // The operand stays unmapped (no alias to `raw_amount`), so the
        // boundary is unresolved rather than a missing input (#6674).
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "an unmapped operand is not a missing input; got {:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `amount`"),
            "boundary operands must stay unresolved; got {reason:?}"
        );
    }

    #[test]
    fn activation_evidence_ignores_inline_commented_match_wrapper_pattern() {
        let owner = function(
            "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    let _seen = match raw_amount { _ => false }; // Some(amount)\n    let amount = 1;\n    amount >= threshold\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let gathered = boundary_input(&owner, &probe, &[&test]);

        // The operand stays unmapped (no alias to `raw_amount`), so the
        // boundary is unresolved rather than a missing input (#6674).
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "an unmapped operand is not a missing input; got {:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `amount`"),
            "boundary operands must stay unresolved; got {reason:?}"
        );
    }

    #[test]
    fn activation_evidence_keeps_computed_local_boundary_operand_unresolved() {
        let owner = function(
            "pub fn score(raw_amount: i32, threshold: i32) -> bool {\n    let amount = raw_amount + 1;\n    amount >= threshold\n}",
        );
        let test = test_with_call("score_uses_boundary", "score(100, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

        let gathered = boundary_input(&owner, &probe, &[&test]);

        // The operand stays unmapped (no alias to `raw_amount`), so the
        // boundary is unresolved rather than a missing input (#6674).
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "an unmapped operand is not a missing input; got {:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `amount`"),
            "boundary operands must stay unresolved; got {reason:?}"
        );
    }

    // RIPR-SPEC-0158 case 5: a row the evaluator refuses may sit on the
    // boundary, so the rows it does evaluate cannot claim "no test uses it".
    #[test]
    fn activation_evidence_keeps_a_partially_evaluated_local_operand_unresolved() {
        let owner = function(
            "pub fn hit(input: &str, delim: char) -> bool {\n    let floor = input.len().min(1);\n    let end = input.rfind(delim).map_or(floor, |idx| idx);\n    let start = delim.len_utf8();\n    end >= start\n}",
        );
        let present = test_with_call("present_row", "hit(\"xab\", 'x');");
        let absent = test_with_call("absent_row", "hit(\"ab\", 'x');");
        let probe = probe(ProbeFamily::Predicate, "end >= start");

        let gathered = boundary_input(&owner, &probe, &[&present, &absent]);

        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "an unevaluated row is not a missing input; got {:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("`end`"),
            "the partially evaluated operand must stay unresolved; got {reason:?}"
        );
    }

    fn constant_boundary_activation(
        constant_source: &str,
        calls: &[&str],
    ) -> (ActivationEvidence, Vec<TestSummary>) {
        constant_boundary_activation_with_test_file(constant_source, "use app::score;", calls)
    }

    fn constant_boundary_activation_with_test_file(
        constant_source: &str,
        test_file_source: &str,
        calls: &[&str],
    ) -> (ActivationEvidence, Vec<TestSummary>) {
        constant_boundary_activation_for_owner(
            "pub fn score(amount: i32) -> bool {\n    amount > LIMIT\n}",
            constant_source,
            test_file_source,
            calls,
        )
    }

    fn constant_boundary_activation_for_owner(
        owner_body: &str,
        constant_source: &str,
        test_file_source: &str,
        calls: &[&str],
    ) -> (ActivationEvidence, Vec<TestSummary>) {
        let owner = function(owner_body);
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.insert_file_only(
            PathBuf::from("src/lib.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: format!("{constant_source}\n{}", owner.body).into(),
                ..Default::default()
            },
        );
        index.insert_file_only(
            PathBuf::from("tests/score.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("tests/score.rs"),
                source: test_file_source.into(),
                ..Default::default()
            },
        );
        let tests = calls
            .iter()
            .map(|call| test_with_call("score_boundary", call))
            .collect::<Vec<_>>();
        let related = tests.iter().collect::<Vec<_>>();
        let activation = activation_evidence(
            &probe(ProbeFamily::Predicate, "amount > LIMIT"),
            Some(&owner),
            &related,
            &[],
            None,
            &index,
            false,
        );
        (activation, tests)
    }

    #[test]
    fn same_file_constant_boundary_is_observed_at_its_literal_value() {
        let (activation, _) =
            constant_boundary_activation("const LIMIT: i32 = 10;", &["score(5);", "score(10);"]);
        assert!(has_observed_boundary_equality(&activation));
        assert!(activation.missing_discriminators.is_empty());

        let (off_boundary, _) =
            constant_boundary_activation("const LIMIT: i32 = 10;", &["score(5);", "score(11);"]);
        assert!(!has_observed_boundary_equality(&off_boundary));
        assert_eq!(off_boundary.missing_discriminators.len(), 1);
        assert_eq!(
            off_boundary.missing_discriminators[0].value,
            "amount == LIMIT"
        );
        assert!(
            off_boundary.missing_discriminators[0]
                .reason
                .ends_with("target LIMIT value: 10"),
            "{:?}",
            off_boundary.missing_discriminators
        );
    }

    #[test]
    fn given_field_assignment_to_named_constant_then_reversed_predicate_credits_boundary() {
        // #6671: `CURRENT > manifest.version` with field assignments to
        // `CURRENT - 1` and `CURRENT` observes the named-constant boundary.
        let mut owner = function(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
        );
        owner.name = "is_stale".to_string();
        let mut test = test_with_body_calls(
            "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 6;\n\
             is_stale(&manifest);\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
            &[(13, "is_stale(&manifest);"), (15, "is_stale(&manifest);")],
        );
        for call in &mut test.calls {
            call.name = "is_stale".into();
        }
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.insert_file_only(
            PathBuf::from("src/lib.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: format!(
                    "pub struct Manifest {{ pub version: u32, }}\n\
                     impl Default for Manifest {{\n\
                         fn default() -> Self {{ Self {{ version: 0 }} }}\n\
                     }}\n\
                     pub const CURRENT: u32 = 7;\n{}",
                    owner.body
                )
                .into(),
                ..Default::default()
            },
        );
        index.insert_file_only(
            PathBuf::from("tests/score.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("tests/score.rs"),
                source: std::sync::Arc::from(test.body.as_ref()),
                ..Default::default()
            },
        );
        let gathered = activation_and_boundary_input(
            &probe(ProbeFamily::Predicate, "CURRENT > manifest.version"),
            Some(&owner),
            &[&test],
            &[],
            None,
            &index,
            false,
            None,
        );
        assert!(
            has_observed_boundary_equality(&gathered.activation),
            "{:?}",
            gathered.activation.observed_values
        );
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "{:?}",
            gathered.activation.missing_discriminators
        );
        assert_eq!(gathered.unresolved_boundary, None);
    }

    fn field_named_constant_boundary_gathered(
        owner_body: &str,
        test_body: &str,
        calls: &[(usize, &str)],
        test_file_prefix: &str,
    ) -> super::ActivationWithBoundaryInput {
        let mut owner = function(owner_body);
        owner.name = "is_stale".to_string();
        owner.end_line = owner.start_line + owner.body.lines().count().saturating_sub(1);
        let probe_line = owner
            .body
            .lines()
            .enumerate()
            .find_map(|(offset, line)| {
                line.contains("CURRENT > manifest.version")
                    .then_some(owner.start_line + offset)
            })
            .unwrap_or(owner.end_line);
        let mut test = test_with_body_calls(test_body, calls);
        for call in &mut test.calls {
            call.name = "is_stale".into();
        }
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.insert_file_only(
            PathBuf::from("src/lib.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: format!(
                    "pub struct Manifest {{ pub version: u32, }}\n\
                     impl Default for Manifest {{\n\
                         fn default() -> Self {{ Self {{ version: 0 }} }}\n\
                     }}\n\
                     pub const CURRENT: u32 = 7;\n{}",
                    owner.body
                )
                .into(),
                ..Default::default()
            },
        );
        index.insert_file_only(
            PathBuf::from("tests/score.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("tests/score.rs"),
                source: format!("{test_file_prefix}{}", test.body.as_ref()).into(),
                ..Default::default()
            },
        );
        activation_and_boundary_input(
            &Probe {
                before_condition: None,
                id: ProbeId("probe:src/lib.rs:field-boundary".to_string()),
                location: SourceLocation::new("src/lib.rs", probe_line, 5),
                owner: None,
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: None,
                after: Some("CURRENT > manifest.version".to_string()),
                expression: "CURRENT > manifest.version".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            Some(&owner),
            &[&test],
            &[],
            None,
            &index,
            false,
            None,
        )
    }

    #[test]
    fn owner_rebinds_field_assignment_before_comparison() {
        let owner = function(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    manifest.version = 6;\n    CURRENT > manifest.version\n}",
        );
        let probe_line = owner.start_line + 2;
        assert!(owner_rebinds_boundary_field(
            &owner, "manifest", "version", probe_line
        ));
    }

    #[test]
    fn given_field_assignment_boundary_then_wrong_object_owner_write_or_shadow_do_not_credit() {
        let positive = field_named_constant_boundary_gathered(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
            "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
            &[(13, "is_stale(&manifest);")],
            "",
        );
        assert!(has_observed_boundary_equality(&positive.activation));

        let wrong_object = field_named_constant_boundary_gathered(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
            "{\n\
             let mut manifest = Manifest::default();\n\
             let mut other = Manifest::default();\n\
             manifest.version = 7;\n\
             other.version = 6;\n\
             is_stale(&other);\n\
             }\n",
            &[(15, "is_stale(&other);")],
            "",
        );
        assert!(!has_observed_boundary_equality(&wrong_object.activation));

        let owner_write = field_named_constant_boundary_gathered(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n\
                 manifest.version = 6;\n\
                 CURRENT > manifest.version\n\
             }",
            "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
            &[(13, "is_stale(&manifest);")],
            "",
        );
        assert!(!has_observed_boundary_equality(&owner_write.activation));

        let shadowed = field_named_constant_boundary_gathered(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
            "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = CURRENT;\n\
             is_stale(&manifest);\n\
             }\n",
            &[(13, "is_stale(&manifest);")],
            "const CURRENT: u32 = 8;\n",
        );
        assert!(!has_observed_boundary_equality(&shadowed.activation));
    }

    #[test]
    fn given_owner_rebinds_the_base_parameter_then_field_boundary_is_not_credited() {
        // The comparison reads the owner's own `manifest`, not the caller's:
        // a shadowing `let` or a plain reassignment before it must refuse the
        // caller's field value, the same as a direct field write does.
        for (label, body) in [
            (
                "let shadow",
                "pub fn is_stale(manifest: &Manifest) -> bool {\n    let manifest = &Manifest { version: 6 };\n    CURRENT > manifest.version\n}",
            ),
            (
                "reassignment",
                "pub fn is_stale(manifest: &Manifest) -> bool {\n    manifest = &Manifest { version: 6 };\n    CURRENT > manifest.version\n}",
            ),
        ] {
            let owner = function(body);
            assert!(
                owner_rebinds_boundary_field(&owner, "manifest", "version", owner.start_line + 2),
                "{label}"
            );
            let gathered = field_named_constant_boundary_gathered(
                body,
                "{\n\
                 let mut manifest = Manifest::default();\n\
                 manifest.version = 7;\n\
                 is_stale(&manifest);\n\
                 }\n",
                &[(13, "is_stale(&manifest);")],
                "",
            );
            assert!(
                !has_observed_boundary_equality(&gathered.activation),
                "{label}: {:?}",
                gathered.activation.observed_values
            );
            // The owner's own `manifest` is read: the caller's row credits
            // nothing, the same as a direct owner write (no claim either way).
            assert!(
                gathered.activation.observed_values.is_empty(),
                "{label}: {:?}",
                gathered.activation.observed_values
            );
        }
    }

    #[test]
    fn given_test_shadows_the_constant_then_a_literal_field_assignment_still_credits() {
        // The owner constant is 7. The shadowing `CURRENT = 8` in the test
        // file matters only to a credit that rests on the name `CURRENT`; an
        // explicit `manifest.version = 7` is the boundary value on its own.
        let gathered = field_named_constant_boundary_gathered(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
            "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
            &[(13, "is_stale(&manifest);")],
            "const CURRENT: u32 = 8;\n",
        );
        assert!(
            has_observed_boundary_equality(&gathered.activation),
            "{:?}",
            gathered.activation.observed_values
        );
        assert!(gathered.activation.missing_discriminators.is_empty());
    }

    #[test]
    fn given_test_shadows_the_constant_then_a_named_field_assignment_keeps_the_missing_boundary() {
        // `manifest.version = CURRENT` names the test file's own `CURRENT`
        // (8), so it neither credits the boundary nor erases the gap.
        let gathered = field_named_constant_boundary_gathered(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
            "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = CURRENT;\n\
             is_stale(&manifest);\n\
             }\n",
            &[(13, "is_stale(&manifest);")],
            "const CURRENT: u32 = 8;\n",
        );
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert_eq!(
            gathered.activation.missing_discriminators.len(),
            1,
            "{:?}",
            gathered.activation.missing_discriminators
        );
    }

    #[test]
    fn given_field_assignment_off_boundary_then_missing_boundary_is_reported() {
        let gathered = field_named_constant_boundary_gathered(
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
            "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 6;\n\
             is_stale(&manifest);\n\
             }\n",
            &[(13, "is_stale(&manifest);")],
            "",
        );
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert_eq!(gathered.activation.missing_discriminators.len(), 1);
        assert_eq!(
            gathered.activation.missing_discriminators[0].value,
            "manifest.version == CURRENT"
        );
    }

    #[test]
    fn given_constant_minus_offset_boundary_then_boundary_is_the_offset_value_not_the_offset() {
        // #6671: `LIMIT - 2` with `const LIMIT: i32 = 10;` compares against
        // 8, never the literal 2, and naming LIMIT itself is not the
        // boundary by identity once an offset applies.
        let owner = function("pub fn score(amount: i32) -> bool {\n    amount > LIMIT - 2\n}");
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.insert_file_only(
            PathBuf::from("src/lib.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: format!("const LIMIT: i32 = 10;\n{}", owner.body).into(),
                ..Default::default()
            },
        );
        let run = |calls: &[&str]| {
            let tests = calls
                .iter()
                .map(|call| test_with_call("score_boundary", call))
                .collect::<Vec<_>>();
            let related = tests.iter().collect::<Vec<_>>();
            activation_and_boundary_input(
                &probe(ProbeFamily::Predicate, "amount > LIMIT - 2"),
                Some(&owner),
                &related,
                &[],
                None,
                &index,
                false,
                None,
            )
        };

        let on_boundary = run(&["score(8);", "score(9);"]);
        assert!(has_observed_boundary_equality(&on_boundary.activation));
        assert!(on_boundary.activation.missing_discriminators.is_empty());

        for calls in [
            &["score(2);", "score(20);"][..],
            &["score(LIMIT);", "score(20);"][..],
        ] {
            let off = run(calls);
            assert!(
                !has_observed_boundary_equality(&off.activation),
                "{calls:?}"
            );
            assert_eq!(off.unresolved_boundary, None);
            assert_eq!(off.activation.missing_discriminators.len(), 1, "{calls:?}");
            assert!(
                off.activation.missing_discriminators[0]
                    .reason
                    .ends_with("target LIMIT - 2 value: 8"),
                "{:?}",
                off.activation.missing_discriminators
            );
        }
    }

    #[test]
    fn argument_naming_the_constant_is_the_boundary_by_identity() {
        let (activation, _) = constant_boundary_activation(
            "const LIMIT: i32 = 5 * 2;",
            &["score(5);", "score(crate::LIMIT);"],
        );
        assert!(has_observed_boundary_equality(&activation));
        assert!(activation.missing_discriminators.is_empty());
        // The `argument names constant` witness names its test file (#8389).
        assert!(
            activation.observed_values.iter().any(|fact| {
                fact.text.contains("argument names constant LIMIT")
                    && fact.file.as_deref() == Some(std::path::Path::new("tests/score.rs"))
            }),
            "{:?}",
            activation.observed_values
        );

        // Opaque value and no argument naming it: the missing boundary is
        // honest about what ripr cannot see.
        let (opaque, _) =
            constant_boundary_activation("const LIMIT: i32 = 5 * 2;", &["score(5);", "score(10);"]);
        assert!(!has_observed_boundary_equality(&opaque));
        assert_eq!(opaque.missing_discriminators.len(), 1);
        assert!(
            opaque.missing_discriminators[0]
                .reason
                .contains("ripr cannot see the value of constant LIMIT statically"),
            "{:?}",
            opaque.missing_discriminators
        );
    }

    #[test]
    fn a_rebound_parameter_does_not_make_a_constant_argument_the_boundary() {
        // #9197 with #10199's file provenance: `score(LIMIT)` names the
        // constant, but the owner rebinds `amount` before the comparison, so
        // the argument is not the compared value and no "argument names
        // constant" fact (with its test file) is listed. The unrebound owner
        // is the positive control and keeps the fact.
        let calls = ["score(5);", "score(crate::LIMIT);"];
        let names_constant = |owner: &str| {
            let (activation, _) = constant_boundary_activation_for_owner(
                owner,
                "const LIMIT: i32 = 5 * 2;",
                "use app::score;",
                &calls,
            );
            activation.observed_values.iter().any(|fact| {
                fact.text.contains("argument names constant LIMIT")
                    && fact.file.as_deref() == Some(std::path::Path::new("tests/score.rs"))
            })
        };
        assert!(names_constant(
            "pub fn score(amount: i32) -> bool {\n    amount > LIMIT\n}"
        ));
        assert!(names_constant(
            "pub fn score(amount: i32) -> bool {\n    let other = 1; amount > LIMIT\n}"
        ));
        for rebinding in [
            "let amount = amount + 1;",
            "let mut amount = amount; amount += 1;",
        ] {
            assert!(
                !names_constant(&format!(
                    "pub fn score(amount: i32) -> bool {{\n    {rebinding} amount > LIMIT\n}}"
                )),
                "{rebinding}"
            );
        }
    }

    #[test]
    fn argument_naming_a_test_file_constant_of_the_same_name_is_not_the_boundary() {
        // `tests/score.rs` declares its own `LIMIT = 3`; `score(LIMIT)` there
        // passes 3, not the owner's boundary, so identity must not credit it.
        let (shadowed, _) = constant_boundary_activation_with_test_file(
            "const LIMIT: i32 = 5 * 2;",
            "use app::score;\nconst LIMIT: i32 = 3;\n",
            &["score(5);", "score(LIMIT);"],
        );
        assert!(!has_observed_boundary_equality(&shadowed));
        assert_eq!(shadowed.missing_discriminators.len(), 1);

        // The same call from a test file that only imports the owner's
        // constant is still the boundary by identity.
        let (imported, _) = constant_boundary_activation_with_test_file(
            "const LIMIT: i32 = 5 * 2;",
            "use app::{score, LIMIT};\n",
            &["score(5);", "score(LIMIT);"],
        );
        assert!(has_observed_boundary_equality(&imported));
        assert!(imported.missing_discriminators.is_empty());
    }

    #[test]
    fn constant_not_pinned_to_the_owner_file_fails_closed() {
        for constant_source in [
            "use crate::config::LIMIT;",
            "mod eu { pub const LIMIT: i32 = 10; }\nmod us { pub const LIMIT: i32 = 20; }",
        ] {
            let (activation, _) =
                constant_boundary_activation(constant_source, &["score(5);", "score(LIMIT);"]);
            assert!(
                !has_observed_boundary_equality(&activation),
                "`{constant_source}` must not credit the boundary"
            );
            assert!(
                activation.missing_discriminators.is_empty(),
                "`{constant_source}` must not name an unconfirmable repair: {:?}",
                activation.missing_discriminators
            );
        }
    }

    #[test]
    fn activation_evidence_reports_missing_boundary_discriminator() {
        let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
        let test = test_with_call("score_uses_adjacent_value", "score(9);");
        // A changed comparison (`>= 10` to `> 10`), not a pure insertion:
        // an inserted guard names its domain instead (#12414).
        let mut probe = probe(ProbeFamily::Predicate, "amount > 10");
        probe.before = Some("amount >= 10".to_string());
        let flow_sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "amount > 10".to_string(),
            line: 2,
            owner: None,
        }];

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &flow_sinks,
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert_eq!(activation.missing_discriminators.len(), 1);
        assert_eq!(activation.missing_discriminators[0].value, "amount == 10");
        assert!(
            activation.missing_discriminators[0]
                .reason
                .contains("observed amount values: 9")
        );
        assert_eq!(
            activation.missing_discriminators[0]
                .flow_sink
                .as_ref()
                .map(|sink| &sink.kind),
            Some(&FlowSinkKind::ReturnValue)
        );
    }

    /// #12414: a pure insertion whose changed line is itself a predicate
    /// names the inserted guard's activating domain, not the equality point
    /// that passes on both sides of the insertion.
    #[test]
    fn inserted_guard_predicate_names_the_guard_domain() {
        let owner = function(
            "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount < 0 {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
        );
        let below = test_with_call("below_threshold", "score(50, 100);");
        let above = test_with_call("far_above", "score(10_000, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount < 0");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&below, &above],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert_eq!(activation.missing_discriminators.len(), 1);
        let fact = &activation.missing_discriminators[0];
        assert_eq!(fact.value, "if amount < 0");
        assert_eq!(fact.shape, DiscriminatorShape::GuardDomain);
        assert!(
            fact.reason
                .starts_with(crate::domain::GUARD_UNENTERED_REASON_PREFIX)
        );
        assert!(
            fact.reason
                .contains("observed `amount` values: `10_000`, `50`")
        );
        assert!(!fact.reason.contains("amount == 0"));
    }

    /// #12414: the non-strict insertion is read the same way; the equality
    /// point alone never names the region that runs the changed line.
    #[test]
    fn inserted_non_strict_guard_predicate_names_the_guard_domain() {
        let owner = function(
            "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount <= 0 {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
        );
        let below = test_with_call("below_threshold", "score(50, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount <= 0");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&below],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert_eq!(activation.missing_discriminators.len(), 1);
        let fact = &activation.missing_discriminators[0];
        assert_eq!(fact.value, "if amount <= 0");
        assert_eq!(fact.shape, DiscriminatorShape::GuardDomain);
    }

    /// #12414: a flipped-operator diff (`before` present) is not an
    /// insertion, so the flipped-comparison equality convention and its
    /// goldens stay.
    #[test]
    fn a_flipped_operator_diff_keeps_the_equality_boundary() {
        let owner = function(
            "pub fn score(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        amount - 10
    } else {
        amount
    }
}",
        );
        let below = test_with_call("below_threshold", "score(50, 100);");
        let above = test_with_call("far_above", "score(10_000, 100);");
        let mut probe = probe(ProbeFamily::Predicate, "amount > threshold");
        probe.before = Some("amount < threshold".to_string());

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&below, &above],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert_eq!(activation.missing_discriminators.len(), 1);
        let fact = &activation.missing_discriminators[0];
        assert_eq!(fact.value, "amount == threshold");
        assert_eq!(fact.shape, DiscriminatorShape::Boundary);
    }

    /// #12414: a bound outside the parsed shape (a parameter bound, a call)
    /// declines the guard reading and keeps the boundary reading below.
    #[test]
    fn an_inserted_predicate_with_an_unread_bound_keeps_the_boundary_reading() {
        let owner = function(
            "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount < discount_threshold {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
        );
        let below = test_with_call("below_threshold", "score(50, 100);");
        let above = test_with_call("far_above", "score(10_000, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount < discount_threshold");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&below, &above],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert_eq!(activation.missing_discriminators.len(), 1);
        let fact = &activation.missing_discriminators[0];
        assert_eq!(fact.value, "amount == discount_threshold");
        assert_eq!(fact.shape, DiscriminatorShape::Boundary);
    }

    /// #12414: a readable test input that enters the inserted guard already
    /// activates the change, so no missing input is named for the seam.
    #[test]
    fn a_test_input_entering_the_inserted_guard_suppresses_the_fact() {
        let owner = function(
            "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount < 0 {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
        );
        let negative = test_with_call("enters_the_guard", "score(-1, 100);");
        let probe = probe(ProbeFamily::Predicate, "amount < 0");

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&negative],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert!(activation.missing_discriminators.is_empty());
    }

    #[test]
    fn activation_evidence_omits_missing_error_variant_when_exact_assertion_exists() {
        let test = test_with_assertion(
            "rejects_revoked",
            "assert_eq!(err, AuthError::RevokedToken);",
            OracleKind::ExactErrorVariant,
        );
        let probe = probe(
            ProbeFamily::ErrorPath,
            "return Err(AuthError::RevokedToken);",
        );
        let flow_sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::ErrorVariant,
            text: "Result::Err(AuthError::RevokedToken)".to_string(),
            line: 2,
            owner: None,
        }];

        let activation = activation_evidence(
            &probe,
            None,
            &[&test],
            &flow_sinks,
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );

        assert!(activation.missing_discriminators.is_empty());
    }

    #[test]
    fn activation_evidence_sorts_multiple_missing_discriminators() {
        let owner = function(
            "pub fn score(amount: i32) -> Result<bool, AuthError> {\n    if amount > 10 { return Err(AuthError::Bad); }\n    Ok(true)\n}",
        );
        let test = test_with_call("score_uses_adjacent_value", "score(9);");
        // A changed comparison (`>= 10` to `> 10`), not a pure insertion:
        // an inserted guard names its domain instead (#12414).
        let mut probe = probe(ProbeFamily::Predicate, "amount > 10");
        probe.before = Some("amount >= 10".to_string());
        let flow_sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::ErrorVariant,
            text: "Result::Err(AuthError::Bad)".to_string(),
            line: 2,
            owner: None,
        }];

        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &flow_sinks,
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );
        let values = activation
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect::<Vec<_>>();

        assert_eq!(values, vec!["AuthError::Bad", "amount == 10"]);
    }

    #[test]
    fn value_facts_for_test_preserves_table_builder_and_assertion_contexts() {
        let test = TestSummary {
            name: "table_and_builder".to_string(),
            file: PathBuf::from("tests/value.rs"),
            start_line: 10,
            end_line: 16,
            body: r#"let rows = [(99, 100), (100, 100)];
let input = Request::builder().amount(100).token("abc").build();
assert_eq!(input.amount, 100);"#
                .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: vec![oracle_fact(
                "assert_eq!(input.amount, 100);",
                OracleKind::ExactValue,
            )],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };

        let facts = value_facts_for_test(
            &test,
            None,
            crate::analysis::classify::argument_fold::FoldScope::default(),
            None,
        );

        assert!(
            facts
                .iter()
                .any(|fact| fact.context == ValueContext::TableRow && fact.value == "99")
        );
        assert!(
            facts
                .iter()
                .any(|fact| fact.context == ValueContext::BuilderMethod && fact.value == "100")
        );
        assert!(
            facts
                .iter()
                .any(|fact| fact.context == ValueContext::BuilderMethod && fact.value == "\"abc\"")
        );
        assert!(
            facts
                .iter()
                .any(|fact| fact.context == ValueContext::AssertionArgument && fact.value == "100")
        );
    }

    /// #5357: `crate::KIB` and `u64::MAX` were reported as "enum variant"
    /// values. The path's own spelling decides; real variants keep the
    /// label.
    #[test]
    fn value_facts_for_test_labels_path_constants_apart_from_enum_variants() {
        let assertion = "assert_eq!(size.as_whole_units(crate::KIB), u64::MAX, Mode::Fast);";
        let test = TestSummary {
            name: "constants".to_string(),
            file: PathBuf::from("tests/value.rs"),
            start_line: 10,
            end_line: 12,
            body: assertion.to_string().into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: vec![oracle_fact(assertion, OracleKind::ExactValue)],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };

        let facts = value_facts_for_test(
            &test,
            None,
            crate::analysis::classify::argument_fold::FoldScope::default(),
            None,
        );
        let context_of = |value: &str| {
            facts
                .iter()
                .find(|fact| fact.value == value)
                .map(|fact| fact.context.clone())
        };

        assert_eq!(context_of("crate::KIB"), Some(ValueContext::Constant));
        assert_eq!(context_of("u64::MAX"), Some(ValueContext::Constant));
        assert_eq!(context_of("Mode::Fast"), Some(ValueContext::EnumVariant));
    }

    /// #8999: a call through a local alias reads the alias call's own
    /// arguments, never a target-looking quoted substring on the same line.
    #[test]
    fn value_facts_for_test_reads_alias_call_arguments_not_quoted_owner_text() {
        let owner = function("pub fn score(limit: u32) -> bool {\n    limit > 5\n}");
        let body = "let f = crate::gate::score;\nassert_eq!(f(7), \"score(100)\");";
        let test = TestSummary {
            name: "alias_call".to_string(),
            file: PathBuf::from("tests/value.rs"),
            start_line: 1,
            end_line: 3,
            body: body.into(),
            calls: crate::analysis::extract::extract_call_facts(body, 1).into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };

        let facts = value_facts_for_test(
            &test,
            Some(&owner),
            crate::analysis::classify::argument_fold::FoldScope::default(),
            None,
        );
        let values: Vec<&str> = facts.iter().map(|fact| fact.value.as_str()).collect();

        assert!(
            values.iter().any(|value| value.ends_with("7")),
            "{values:?}"
        );
        assert!(
            !values.iter().any(|value| value.contains("100")),
            "{values:?}"
        );
    }

    #[test]
    fn value_facts_for_test_filters_non_owner_calls_and_reads_enum_call_arguments() {
        let owner = function(
            "pub fn score(error: AuthError) -> Result<(), AuthError> {\n    Err(error)\n}",
        );
        let test = TestSummary {
            name: "enum_call".to_string(),
            file: PathBuf::from("tests/value.rs"),
            start_line: 10,
            end_line: 12,
            body: "other(AuthError::Ignored);\nscore(AuthError::RevokedToken);".into(),
            calls: vec![
                CallFact {
                    line: 11,
                    name: "other".to_string(),
                    text: "other(AuthError::Ignored);".to_string().into(),
                },
                CallFact {
                    line: 12,
                    name: "score".to_string(),
                    text: "score(AuthError::RevokedToken);".to_string().into(),
                },
                CallFact {
                    line: 13,
                    name: "score".to_string(),
                    text: "score;".to_string().into(),
                },
            ]
            .into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };

        let facts = value_facts_for_test(
            &test,
            Some(&owner),
            crate::analysis::classify::argument_fold::FoldScope::default(),
            None,
        );

        assert!(
            facts
                .iter()
                .any(|fact| fact.value == "AuthError::RevokedToken")
        );
        assert!(!facts.iter().any(|fact| fact.value == "AuthError::Ignored"));
    }

    /// The run-scoped memo answers every (test, owner) query exactly as a
    /// fresh `value_facts_for_test` does, on the first (computing) query and
    /// every later (cached) one; owners that differ only in their parameter
    /// names get different facts, and a test or index the memo is not bound
    /// to is computed fresh without being cached.
    #[test]
    fn test_value_facts_memo_matches_fresh_facts_for_every_test_and_owner() -> Result<(), String> {
        let call = |line: usize, text: &str| CallFact {
            line,
            name: "score".to_string(),
            text: text.to_string().into(),
        };
        let test = |name: &str, body: &str, calls: Vec<CallFact>| TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/value.rs"),
            start_line: 10,
            end_line: 14,
            body: body.into(),
            calls: calls.into(),
            assertions: vec![oracle_fact(
                "assert_eq!(total, 100);",
                OracleKind::ExactValue,
            )],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };
        let index = crate::analysis::rust_index::RustIndex::from_owned(
            crate::analysis::facts::OwnedRustIndex {
                tests: vec![
                    test(
                        "enum_call",
                        "score(AuthError::RevokedToken);",
                        vec![call(11, "score(AuthError::RevokedToken);")],
                    ),
                    test(
                        "literal_call",
                        "let rows = [(99, 100)];\nscore(7);",
                        vec![call(12, "score(7);")],
                    ),
                ],
                functions: vec![
                    function("pub fn score(error: AuthError) -> u32 {\n    0\n}"),
                    function("pub fn score(code: AuthError) -> u32 {\n    0\n}"),
                ],
                ..Default::default()
            },
        );
        let memo = TestValueFacts::default();
        let owners = [
            None,
            Some(index.functions().at(0)),
            Some(index.functions().at(1)),
        ];
        for round in 0..2 {
            for test in &index.tests() {
                for owner in owners {
                    assert_eq!(
                        memo.facts_for(&index, test, owner),
                        value_facts_for_test(
                            test,
                            owner,
                            crate::analysis::classify::argument_fold::FoldScope::default(),
                            Some(&index)
                        ),
                        "round {round}: {} / {:?}",
                        test.name,
                        owner.map(|owner| owner.body.as_str())
                    );
                }
            }
        }
        assert_ne!(
            memo.facts_for(&index, index.tests().at(1), owners[1]),
            memo.facts_for(&index, index.tests().at(1), owners[2]),
            "the owner's parameter names are part of the facts"
        );
        let cached = memo.by_slot.borrow().len();
        assert_eq!(cached, index.tests().len() * owners.len());

        let detached = index.tests()[0].clone();
        assert_eq!(
            memo.facts_for(&index, &detached, owners[1]),
            value_facts_for_test(
                &detached,
                owners[1],
                crate::analysis::classify::argument_fold::FoldScope::default(),
                Some(&index)
            )
        );
        let other_index = index.clone();
        assert_eq!(
            memo.facts_for(&other_index, other_index.tests().at(0), None),
            value_facts_for_test(
                other_index.tests().at(0),
                None,
                crate::analysis::classify::argument_fold::FoldScope::default(),
                Some(&other_index)
            )
        );
        assert_eq!(memo.by_slot.borrow().len(), cached);

        // Membership reordering can leave the arena allocations at the same
        // addresses. A surviving memo must compute uncached after the revision
        // changes rather than reinterpret its old flat ordinal keys.
        let mut reordered = index;
        let before = reordered.storage_identity();
        reordered.reverse_flat_membership()?;
        let after = reordered.storage_identity();
        assert_eq!((before.0, before.1), (after.0, after.1));
        assert_ne!(before.2, after.2);
        for test in reordered.tests() {
            for owner in reordered.functions() {
                assert_eq!(
                    memo.facts_for(&reordered, test, Some(owner)),
                    value_facts_for_test(
                        test,
                        Some(owner),
                        crate::analysis::classify::argument_fold::FoldScope::default(),
                        Some(&reordered)
                    )
                );
            }
        }
        assert_eq!(memo.by_slot.borrow().len(), cached);
        Ok(())
    }

    // #4228: a reversed literal (`100 < amount`) and a local boundary
    // (`let limit = 100;`) close at the boundary input and stay open one
    // step off it; a local no row can evaluate names no repair at all.
    #[test]
    fn reversed_and_local_boundaries_close_only_at_the_boundary_value() {
        enum Expect {
            Closed,
            Missing(&'static str),
            NoRepair,
        }
        let cases = [
            (
                "    100 < amount",
                "100 < amount",
                2,
                "score(100);",
                Expect::Closed,
            ),
            (
                "    100 < amount",
                "100 < amount",
                2,
                "score(101);",
                Expect::Missing("amount == 100"),
            ),
            (
                "    100 <= amount",
                "100 <= amount",
                2,
                "score(100);",
                Expect::Closed,
            ),
            (
                "    100 <= amount",
                "100 <= amount",
                2,
                "score(99);",
                Expect::Missing("amount == 100"),
            ),
            (
                "    -100 < amount",
                "-100 < amount",
                2,
                "score(-100);",
                Expect::Closed,
            ),
            (
                "    -100 < amount",
                "-100 < amount",
                2,
                "score(-99);",
                Expect::Missing("amount == -100"),
            ),
            (
                "    let limit = 100;\n    amount > limit",
                "amount > limit",
                3,
                "score(100);",
                Expect::Closed,
            ),
            (
                "    let limit = 100;\n    amount > limit",
                "amount > limit",
                3,
                "score(101);",
                Expect::Missing("amount == limit"),
            ),
            (
                "    let limit = 100;\n    amount >= limit",
                "amount >= limit",
                3,
                "score(100);",
                Expect::Closed,
            ),
            (
                "    let limit = 100;\n    limit < amount",
                "limit < amount",
                3,
                "score(100);",
                Expect::Closed,
            ),
            (
                "    let limit = 100;\n    limit < amount",
                "limit < amount",
                3,
                "score(101);",
                Expect::Missing("limit == amount"),
            ),
            // #4271: a decimal boundary and a decimal test argument are
            // read whole, so `1` does not hit the boundary `1.5`.
            (
                "    amount > 1.5",
                "amount > 1.5",
                2,
                "score(1.5);",
                Expect::Closed,
            ),
            (
                "    amount > 1.5",
                "amount > 1.5",
                2,
                "score(1.0);",
                Expect::Missing("amount == 1.5"),
            ),
            (
                "    1.5 < amount",
                "1.5 < amount",
                2,
                "score(1.2);",
                Expect::Missing("amount == 1.5"),
            ),
            (
                "    amount > 1.5f64",
                "amount > 1.5f64",
                2,
                "score(1.0);",
                Expect::Missing("amount == 1.5f64"),
            ),
            // A type suffix is not a second literal: `9.5f64` is 9.5, not
            // 64, and `99u32` is 99, not 32.
            (
                "    amount > 9.5f64",
                "amount > 9.5f64",
                2,
                "score(64.0);",
                Expect::Missing("amount == 9.5f64"),
            ),
            (
                "    amount > 99u32",
                "amount > 99u32",
                2,
                "score(32);",
                Expect::Missing("amount == 99u32"),
            ),
            (
                "    amount > 99u32",
                "amount > 99u32",
                2,
                "score(99);",
                Expect::Closed,
            ),
            // The evaluator cannot fold these initializers, so a test at
            // 100 could never close them: no repair is named.
            (
                "    let limit = 100; amount > limit",
                "amount > limit",
                2,
                "score(100);",
                Expect::NoRepair,
            ),
            // #9637: a local folded from the literal input by exact integer
            // arithmetic closes only through an observed equality row
            // (`100 / 2 + 50` is 100); off the boundary it never names a gap.
            (
                "    let limit = amount / 2 + 50;\n    amount > limit",
                "amount > limit",
                3,
                "score(100);",
                Expect::Closed,
            ),
            (
                "    let limit = amount / 2 + 50;\n    amount > limit",
                "amount > limit",
                3,
                "score(70);",
                Expect::NoRepair,
            ),
        ];
        for (body, predicate, line, call, expect) in cases {
            // Decimal cases compare a real `f64` input.
            let ty = if predicate.contains('.') {
                "f64"
            } else {
                "i32"
            };
            let owner = function(&format!(
                "pub fn score(amount: {ty}) -> bool {{\n{body}\n}}"
            ));
            let test = test_with_call("score_boundary", call);
            let mut probe = probe(ProbeFamily::Predicate, predicate);
            probe.location = SourceLocation::new("src/lib.rs", line, 5);
            let activation = activation_evidence(
                &probe,
                Some(&owner),
                &[&test],
                &[],
                None,
                &crate::analysis::rust_index::RustIndex::default(),
                false,
            );
            let missing: Vec<&str> = activation
                .missing_discriminators
                .iter()
                .map(|fact| fact.value.as_str())
                .collect();
            match expect {
                Expect::Closed => assert!(
                    has_observed_boundary_equality(&activation) && missing.is_empty(),
                    "`{predicate}` with {call} must close; missing {missing:?}"
                ),
                Expect::Missing(value) => assert!(
                    !has_observed_boundary_equality(&activation) && missing == [value],
                    "`{predicate}` with {call} must name {value}; missing {missing:?}"
                ),
                Expect::NoRepair => assert!(
                    !has_observed_boundary_equality(&activation) && missing.is_empty(),
                    "`{predicate}` ({body}) with {call} must not credit or name a repair; missing {missing:?}"
                ),
            }
        }
    }

    // #4270: a commented `match` alias does not bind `amount`; the live
    // `let amount = 1;` does. `check` compares `threshold` against 1, the
    // same contract grip holds (`test_grip_evidence` commented-alias
    // tests): `raw_amount == threshold` never closes, `threshold == 1` does.
    #[test]
    fn commented_alias_leaves_the_local_boundary_in_charge() {
        let bodies = [
            "    // match raw_amount { Some(amount) => if amount >= threshold { amount - 10 } else { amount }, _ => 0 }\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
            "    let _note = 0; // match raw_amount { Some(amount) => if amount >= threshold { amount - 10 } else { amount }, _ => 0 }\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
            "    let _seen = match raw_amount { _ => false };\n    // Some(amount)\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
            "    let _seen = match raw_amount { _ => false }; // Some(amount)\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
        ];
        for body in bodies {
            let mut owner = function(&format!(
                "pub fn score(raw_amount: Option<i32>, threshold: i32) -> i32 {{\n{body}\n}}"
            ));
            owner.end_line = owner.body.lines().count();
            // The predicate is the body's last line, after the signature.
            let line = 1 + body.lines().count();
            let mut probe = probe(ProbeFamily::Predicate, "amount >= threshold");
            probe.location = SourceLocation::new("src/lib.rs", line, 5);
            for (call, closes) in [
                ("score(Some(50), 50);", false),
                ("score(Some(50), 1);", true),
            ] {
                let test = test_with_call("score_boundary", call);
                let activation = activation_evidence(
                    &probe,
                    Some(&owner),
                    &[&test],
                    &[],
                    None,
                    &crate::analysis::rust_index::RustIndex::default(),
                    false,
                );
                let missing: Vec<&str> = activation
                    .missing_discriminators
                    .iter()
                    .map(|fact| fact.value.as_str())
                    .collect();
                if closes {
                    assert!(
                        has_observed_boundary_equality(&activation) && missing.is_empty(),
                        "{call} hits the local boundary 1 ({body:?}); missing {missing:?}"
                    );
                } else {
                    assert!(
                        !has_observed_boundary_equality(&activation)
                            && missing == ["amount == threshold"],
                        "{call} must leave the local boundary open ({body:?}); missing {missing:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn missing_boundary_handles_missing_left_and_nonliteral_target() {
        let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
        let test = test_with_call("score_uses_other_value", "score(9);");
        let probe = probe(ProbeFamily::Predicate, "threshold > limit");

        let gathered = boundary_input(&owner, &probe, &[&test]);

        // Neither operand maps to an input row, so no row says which side
        // of the boundary the test reaches: unresolved, not a missing
        // `threshold == limit` input (CodeRabbit review on #6796).
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "{:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operands `threshold` and `limit`"),
            "got {reason:?}"
        );
    }

    #[test]
    fn owner_call_parameter_values_handles_empty_inputs_and_skips_other_calls() {
        let test = TestSummary {
            name: "mixed_calls".to_string(),
            file: PathBuf::from("tests/value.rs"),
            start_line: 10,
            end_line: 12,
            body: "other(1);\nscore(2);".into(),
            calls: vec![
                CallFact {
                    line: 11,
                    name: "other".to_string(),
                    text: "other(1);".to_string().into(),
                },
                CallFact {
                    line: 12,
                    name: "score".to_string(),
                    text: "score(2);".to_string().into(),
                },
                CallFact {
                    line: 13,
                    name: "score".to_string(),
                    text: "score;".to_string().into(),
                },
            ]
            .into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };

        assert!(
            owner_call_parameter_values(&[&test], "", false, &["amount".to_string()]).is_empty()
        );
        assert!(owner_call_parameter_values(&[&test], "score", false, &[]).is_empty());

        let rows = owner_call_parameter_values(&[&test], "score", false, &["amount".to_string()]);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0].value, "2");
    }

    #[test]
    fn text_helpers_handle_braces_escapes_negative_numbers_and_dedup_contexts() {
        let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
        let non_comparison_probe = probe(ProbeFamily::ReturnValue, "amount");
        assert!(
            observed_discriminator_values(
                &non_comparison_probe,
                Some(&owner),
                &[],
                None,
                &crate::analysis::rust_index::RustIndex::default(),
                false,
            )
            .is_empty()
        );
        assert!(
            observed_discriminator_values(
                &probe(ProbeFamily::Predicate, "amount > 10"),
                None,
                &[],
                None,
                &crate::analysis::rust_index::RustIndex::default(),
                false,
            )
            .is_empty()
        );
        assert_eq!(
            comparison_operands("if amount > 10 {"),
            Some(("amount".to_string(), "10".to_string()))
        );
        assert_eq!(comparison_operands("> 10"), None);
        assert_eq!(
            call_arguments(r#"score("a\",b", -12)"#, "score"),
            Some(vec![r#""a\",b""#.to_string(), "-12".to_string()])
        );
        assert_eq!(
            scalar_values(r#""a\"b" -12"#),
            vec!["\"a\\\"b\"".to_string(), "-12".to_string()]
        );
        // #4271: a fraction is part of the literal; a range or a method
        // call on an integer is not.
        assert_eq!(
            scalar_values("f(1.5, -0.25, 1_000.5)"),
            vec![
                "-0.25".to_string(),
                "1.5".to_string(),
                "1_000.5".to_string()
            ]
        );
        assert_eq!(
            scalar_values("f(99u32, 9.5f64, x1, 100_u8)"),
            vec!["100_".to_string(), "9.5".to_string(), "99".to_string()]
        );
        assert_eq!(
            scalar_values("f(0..5, 2.max(3), 1.2.3)"),
            vec![
                "0".to_string(),
                "1.2".to_string(),
                "2".to_string(),
                "3".to_string(),
                "5".to_string()
            ]
        );

        let mut facts = vec![
            value_fact(1, "score(1)", "1", ValueContext::FunctionArgument),
            value_fact(1, "score(1)", "1", ValueContext::AssertionArgument),
        ];

        sort_value_facts(&mut facts);

        assert_eq!(facts.len(), 2);
    }

    #[test]
    fn scalar_values_read_a_float_exponent_as_no_exact_value() {
        // #6912: `1e5` was read as `1` and `1E-5f64` as `-5` and `1`, inputs the
        // test never passes. The exponent form yields no exact value.
        for spelled in [
            "score(1e5)",
            "score(1E-5f64)",
            "score(2.5e3)",
            "score(1e+5)",
            "score(1e5_f32)",
            "score(1_0e1_0)",
            "score(1.0e_5)",
            "score(1.0e-_5)",
        ] {
            assert!(scalar_values(spelled).is_empty(), "{spelled}");
        }
        // Another argument beside the exponent literal is still read.
        assert_eq!(scalar_values("f(1e5, 7)"), vec!["7".to_string()]);
        // Controls: no exponent keeps its reading, and an `e` that is part of
        // an identifier or not followed by a digit is not an exponent.
        assert_eq!(scalar_values("f(1.5)"), vec!["1.5".to_string()]);
        assert_eq!(scalar_values("f(1_000)"), vec!["1_000".to_string()]);
        assert_eq!(scalar_values("f(1.5f64)"), vec!["1.5".to_string()]);
        assert_eq!(scalar_values("f(2e)"), vec!["2".to_string()]);
        assert!(scalar_values("f(x1e5)").is_empty());
        assert_eq!(scalar_values("f(0xE5)"), vec!["0xE5".to_string()]);
    }

    #[test]
    fn scalar_values_read_a_value_changing_cast_as_no_exact_value() {
        // #6912: `300 as u8` is 44, not 300.
        for spelled in [
            "score(300 as u8)",
            "score(-1 as u32)",
            "score(128 as i8)",
            "score(1.5 as u8)",
            "score(70_000 as u16)",
            "score(0x100 as u8)",
            "score(0b1_0000_0000 as u8)",
            "score(-0x81 as i8)",
            "score(1.5e0 as u8)",
            "score(300u16 as u8)",
            "score((300) as u8)",
            "score(300 as u16 as u8)",
            "score(300_u16 as u8)",
            "score(0x100u16 as u8)",
        ] {
            assert!(scalar_values(spelled).is_empty(), "{spelled}");
        }
        // Controls: a cast that keeps the value, a widening cast, a float
        // target and a non-cast `as`-prefixed word keep the reading.
        assert_eq!(scalar_values("score(255 as u8)"), vec!["255".to_string()]);
        assert_eq!(scalar_values("score(300 as u64)"), vec!["300".to_string()]);
        assert_eq!(scalar_values("score(-1 as i32)"), vec!["-1".to_string()]);
        assert_eq!(scalar_values("score(3 as f64)"), vec!["3".to_string()]);
        // A whole-valued float and an in-range radix literal convert unchanged.
        assert_eq!(scalar_values("score(1.0 as u8)"), vec!["1.0".to_string()]);
        assert_eq!(scalar_values("score(0.0 as i32)"), vec!["0.0".to_string()]);
        assert_eq!(scalar_values("score(0xFF as u8)"), vec!["0xFF".to_string()]);
        assert_eq!(
            scalar_values("score(0x100 as u16)"),
            vec!["0x100".to_string()]
        );
        assert_eq!(scalar_values("score(300 assert)"), vec!["300".to_string()]);
    }

    #[test]
    fn scalar_values_read_a_radix_prefixed_integer_as_one_literal() {
        // #9164: `0xFF` was read as `0` (the leading digit), so `is_big(0x10)`
        // against a `0xFF` boundary compared equal and read as the boundary.
        assert_eq!(scalar_values("is_big(0xFF)"), vec!["0xFF".to_string()]);
        assert_eq!(scalar_values("f(0b1010)"), vec!["0b1010".to_string()]);
        assert_eq!(scalar_values("f(0o17)"), vec!["0o17".to_string()]);
        assert_eq!(scalar_values("f(-0x10)"), vec!["-0x10".to_string()]);
        assert_eq!(scalar_values("f(0xE000_u32)"), vec!["0xE000_".to_string()]);
        assert_eq!(
            scalar_values("f(0xE000, 0xD7FF)"),
            vec!["0xD7FF".to_string(), "0xE000".to_string()]
        );
        for spelled in ["f(0xFF)", "f(0b1010)", "f(0o17)", "f(-0x10)"] {
            assert!(
                !scalar_values(spelled).contains(&"0".to_string()),
                "{spelled} must not read as the value 0"
            );
        }
        // Two different hex inputs stay different values.
        assert_ne!(scalar_values("f(0x10)"), scalar_values("f(0xFF)"));
        assert_eq!(literal_operand_value("0xFF"), Some("0xFF".to_string()));
    }

    #[test]
    fn scalar_values_leave_non_radix_zero_prefixed_text_alone() {
        // Negative controls: a plain zero, a range, a float and an
        // identifier that merely contains `0b`/`0x` keep their old reading.
        assert_eq!(scalar_values("f(0)"), vec!["0".to_string()]);
        assert_eq!(scalar_values("f(0.5)"), vec!["0.5".to_string()]);
        assert!(scalar_values("f(x0b1, y0x1F)").is_empty());
        assert_eq!(
            scalar_values("f(0..5)"),
            vec!["0".to_string(), "5".to_string()]
        );
        // A radix marker with no digits after it is not a radix literal.
        assert_eq!(scalar_values("f(0x)"), vec!["0".to_string()]);
    }

    #[test]
    fn scalar_values_radix_literal_spellings_never_collapse_to_zero() {
        // #9164 adversarial spellings: suffixes, separators, case, sign.
        let cases = [
            ("f(0xFFu8)", "0xFF"),
            ("f(0b1010_1010)", "0b1010_1010"),
            ("f(0o77)", "0o77"),
            ("f(0XFF)", "0XFF"),
            ("f(0B101)", "0B101"),
            ("f(0O17)", "0O17"),
            ("f(0xdead_beef)", "0xdead_beef"),
            ("f(-0b11)", "-0b11"),
            ("f(0b1010u8)", "0b1010"),
        ];
        for (text, expected) in cases {
            assert_eq!(scalar_values(text), vec![expected.to_string()], "{text}");
        }
        // The suffix digits are not a separate value that could read as a boundary.
        assert!(!scalar_values("f(0xFFu8)").contains(&"8".to_string()));
        // Distinct spellings stay distinct.
        assert_ne!(scalar_values("f(0b1010)"), scalar_values("f(0b1011)"));
        // Decimal and float reading is unchanged; an exponent literal yields no
        // exact value (#6912, it was read as its mantissa digits).
        assert_eq!(scalar_values("f(100)"), vec!["100".to_string()]);
        assert_eq!(scalar_values("f(1_000)"), vec!["1_000".to_string()]);
        assert_eq!(scalar_values("f(-5)"), vec!["-5".to_string()]);
        assert_eq!(scalar_values("f(0.5f32)"), vec!["0.5".to_string()]);
        assert!(scalar_values("f(1e5)").is_empty());
        assert_eq!(scalar_values("f(99u32)"), vec!["99".to_string()]);
        assert!(scalar_values("f(a0, b1x, c0o7)").is_empty());
        // Non-radix letter after a zero is not a radix literal.
        assert_eq!(scalar_values("f(0xg)"), vec!["0".to_string()]);
        assert_eq!(scalar_values("f(0b2)"), vec!["0".to_string()]);
        assert_eq!(scalar_values("f(0o8)"), vec!["0".to_string()]);
    }

    fn probe(family: ProbeFamily, expression: &str) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId("probe:src/lib.rs:2:score".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 5),
            owner: None,
            family,
            delta: DeltaKind::Control,
            before: None,
            after: Some(expression.to_string()),
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        }
    }

    /// #10304: only a bare `left == literal` line on both sides of the edit
    /// names the constant the edit replaced.
    #[test]
    fn replaced_equality_constant_needs_a_bare_literal_swap() {
        let replaced = |before: &str, after: &str| {
            let mut p = probe(ProbeFamily::Predicate, after);
            p.before = Some(before.to_string());
            replaced_literal_swap(&p).map(|c| c.text)
        };
        assert_eq!(
            replaced("if label == \"alpha\" {", "if label == \"beta\" {"),
            Some("\"alpha\"".to_string())
        );
        assert_eq!(
            replaced("if n == 5 {", "if n == 6 {"),
            Some("5".to_string())
        );
        assert_eq!(
            replaced("if label != \"alpha\" {", "if label != \"beta\" {"),
            Some("\"alpha\"".to_string())
        );
        // The same value spelled twice is no swap.
        assert_eq!(replaced("if n == 5 {", "if n == 05 {"), None);
        assert_eq!(
            replaced("if n == 5 {", "if n == 5_0 {"),
            Some("5".to_string())
        );
        assert!(same_literal_value("\"a\"", "a"));
        assert!(!same_literal_value("\"a_b\"", "\"ab\""));
        // A compound predicate, a changed operand or operator, a named or
        // computed constant, an unchanged literal and a missing `before`
        // all keep the missing equality.
        for (before, after) in [
            ("label == \"alpha\" && on", "label == \"beta\" && on"),
            ("a == \"x\"", "b == \"x\""),
            ("a == \"x\"", "a != \"y\""),
            ("n == LIMIT", "n == OTHER"),
            ("n == 5", "n == 5 + 1"),
            ("a == \"x\"", "a == \"x\""),
            ("n >= 5", "n >= 6"),
            ("a == \"x == y\"", "a == \"x == z\" || b"),
        ] {
            assert_eq!(replaced(before, after), None, "{before} -> {after}");
        }
        let mut no_before = probe(ProbeFamily::Predicate, "n == 6");
        no_before.before = None;
        assert!(replaced_literal_swap(&no_before).is_none());
    }

    /// #10856: an earlier branch, loop or early exit can take a row away from
    /// the changed predicate.
    #[test]
    fn a_row_is_only_credited_when_nothing_decides_before_the_changed_line() {
        let first = |src: &str, line: usize| changed_line_is_first_decision(1, src, line, false);
        let plain = "fn f(n: u32) -> u32 {\n    let m = n + 1;\n    if m == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
        assert!(first(plain, 3));
        let chain = "fn f(n: u32) -> u32 {\n    if n >= 3 {\n        7\n    } else if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
        assert!(!first(chain, 4));
        let early = "fn f(n: u32) -> u32 {\n    if n > 3 {\n        return 9;\n    }\n    if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
        assert!(!first(early, 5));
        let tried = "fn f(n: &str) -> Option<u32> {\n    let k = n.parse::<u32>().ok()?;\n    if k == 5 {\n        Some(1)\n    } else {\n        None\n    }\n}\n";
        assert!(!first(tried, 3));
        let looped = "fn f(n: u32) -> u32 {\n    for i in 0..n {\n        if i == 5 {\n            return 1;\n        }\n    }\n    0\n}\n";
        assert!(!first(looped, 3));
        // A keyword inside a string or comment is not control flow.
        let quoted = "fn f(n: u32) -> u32 {\n    let s = \"if x { return }\"; // else\n    if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
        assert!(first(quoted, 3));
        assert!(!first("", 3));
        // Whole words only: `elsewhere` and `format` are not control flow.
        let words = "fn f(n: u32) -> u32 {\n    let elsewhere = format!(\"{n}\");\n    if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
        assert!(first(words, 3));
    }

    /// #10856: on a match arm only the enclosing `match` is not a diversion.
    #[test]
    fn a_match_arm_is_diverted_by_an_earlier_arm_or_statement() {
        let arm = |src: &str, line: usize| changed_line_is_first_decision(1, src, line, true);
        let first_arm = "fn f(n: u32) -> u32 {\n    match n {\n        x if x == 5 => 1,\n        _ => 0,\n    }\n}\n";
        assert!(arm(first_arm, 3));
        let later_arm = "fn f(n: u32) -> u32 {\n    match n {\n        x if x > 3 => 9,\n        x if x == 5 => 1,\n        _ => 0,\n    }\n}\n";
        assert!(!arm(later_arm, 4));
        let after_return = "fn f(n: u32) -> u32 {\n    if n > 3 {\n        return 9;\n    }\n    match n {\n        x if x == 5 => 1,\n        _ => 0,\n    }\n}\n";
        assert!(!arm(after_return, 6));
    }

    /// #9116: an explicit `return` normalises only to a top-level comparison.
    #[test]
    fn explicit_return_normalises_only_a_top_level_comparison() {
        let view = |before: &str, after: &str| {
            let mut p = probe(ProbeFamily::ReturnValue, after);
            p.before = Some(before.to_string());
            returned_comparison_view(&p).map(|v| (v.expression, v.before))
        };
        assert_eq!(
            view("return x > 100", "return x > 101;"),
            Some(("x > 101".to_string(), Some("x > 100".to_string())))
        );
        assert_eq!(
            view("x > 100", "x > 101").map(|v| v.0),
            Some("x > 101".to_string())
        );
        assert_eq!(view("return f(x > 100)", "return f(x > 101)"), None);
        assert_eq!(view("return v[x > 1]", "return v[x > 2]"), None);
        assert_eq!(
            view("return x.parse::<i32>() > 5", "return x.parse::<i32>() > 6"),
            None
        );
        assert_eq!(view("return x > 1 && y", "return x > 2 && y"), None);
        assert_eq!(view("return x == 100", "return x > 101"), None);
        // Implicit tails need the same top-level operator: a turbofish
        // arithmetic rewrite (`sum::<u64>() + 50` -> `.. + 25 * 2`) or a
        // nested comparison is not a returned bare comparison.
        assert_eq!(
            view(
                "lines.iter().map(|l| l.cents).sum::<u64>() + 50",
                "lines.iter().map(|l| l.cents).sum::<u64>() + 25 * 2"
            ),
            None
        );
        assert_eq!(view("f(x > 100)", "f(x > 101)"), None);
        assert_eq!(view("v[x > 1]", "v[x > 2]"), None);
        assert_eq!(view("x.parse::<i32>() > 5", "x.parse::<i32>() > 6"), None);
    }

    /// #9145 keyword boundary: `return` is stripped before any whitespace, never
    /// inside an identifier.
    #[test]
    fn explicit_return_keyword_needs_a_whitespace_boundary() {
        let strip = |text: &str| strip_explicit_return(text);
        assert_eq!(strip("return x > 1;"), ("x > 1".to_string(), true));
        assert_eq!(strip("return\tx > 1;"), ("x > 1".to_string(), true));
        assert_eq!(strip("return\nx > 1;"), ("x > 1".to_string(), true));
        for identifier in ["returnx > 1", "return_x > 1", "returned > 1", "return"] {
            assert_eq!(strip(identifier), (identifier.to_string(), false));
        }
        let view = |before: &str, after: &str| {
            let mut p = probe(ProbeFamily::ReturnValue, after);
            p.before = Some(before.to_string());
            returned_comparison_view(&p).map(|v| v.expression)
        };
        assert_eq!(
            view("return\tx > 100", "return\tx > 101;"),
            Some("x > 101".to_string())
        );
        assert_eq!(
            view("returned > 100", "returned > 101"),
            Some("returned > 101".to_string())
        );
    }

    /// #9145 literals: brackets and operators inside string or char literals do
    /// not change depth or count as the comparison; lifetimes are not literals.
    #[test]
    fn top_level_comparison_skips_string_and_char_literals() {
        assert!(is_top_level_comparison(r#"s == ")""#));
        assert!(is_top_level_comparison(r#"s == "(""#));
        assert!(is_top_level_comparison(r#"s == "a\"(" "#.trim()));
        assert!(is_top_level_comparison("c == ')'"));
        assert!(is_top_level_comparison("c == '('"));
        assert!(is_top_level_comparison("c == '\\''"));
        assert!(is_top_level_comparison("c == '\\n'"));
        // Operators inside a literal are not the comparison.
        assert!(!is_top_level_comparison(r#""a<b""#));
        assert!(!is_top_level_comparison(r#"f("x", y > 1)"#));
        // A bracket in a literal does not hide a real nested comparison.
        assert!(!is_top_level_comparison(r#"f(")", a > 1)"#));
        // Unterminated strings and raw strings fail closed.
        assert!(!is_top_level_comparison(r#"s == "abc"#));
        assert!(!is_top_level_comparison(r##"s == r#"a"#"##));
        // Lifetimes keep the plain scan.
        assert!(is_top_level_comparison("p(&'a x) > 1"));
        assert!(!is_top_level_comparison("f(&'a str, a > 1)"));
    }

    #[test]
    fn top_level_comparison_declines_arm_and_closure_expressions() {
        for expression in [
            "None => 601,",
            "|n| n > 101",
            "move |n| n > 101",
            "async |n| n > 101",
            "async move |n| n > 101",
            "move/* comment */|n| n > 101",
            "async|n| n > 101",
        ] {
            assert!(!is_top_level_comparison(expression), "{expression}");
        }
        for expression in [
            "x >= 101",
            "x == 101",
            "x != 101",
            "(a | b) > 101",
            r#"s == "=>""#,
        ] {
            assert!(is_top_level_comparison(expression), "{expression}");
        }
    }

    /// RIPR-SPEC-0228 keyed reads: argument `i` of a method call is call
    /// parameter `i`, receiver excluded.
    #[test]
    fn call_parameter_names_follow_argument_positions() {
        let names = |signature: &str| call_parameter_names(&function(signature));
        assert_eq!(
            names("pub fn ship(&mut self, sku: &str, qty: u32) -> u32 { 0 }"),
            ["sku", "qty"]
        );
        assert_eq!(names("fn f(self: Box<Self>, mut a: u8) {}"), ["a"]);
        assert_eq!(names("fn f(mut self, a: u8) {}"), ["a"]);
        assert_eq!(names("fn f<F: Fn(u8)>(f: F, b: u8) {}"), ["f", "b"]);
        // A pattern binding two names or none keeps its position, unnamed.
        assert_eq!(
            names("fn f((a, b): (u8, u8), _: u8, c: u8) {}"),
            ["", "", "c"]
        );
        assert_eq!(names("fn f(a: HashMap<String, u8>, c: u8) {}"), ["a", "c"]);
    }

    fn function(body: &str) -> FunctionSummary {
        FunctionSummary {
            id: SymbolId("src/lib.rs::score".to_string()),
            name: "score".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 3,
            body: body.into(),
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

    /// #8389: every observed equality fact (the boundary witnesses) names the
    /// test file its call was read from, so human evidence can point at it.
    fn assert_equality_facts_name_file(activation: &ActivationEvidence, file: &str) {
        let files = activation
            .observed_values
            .iter()
            .filter(|fact| fact.value.contains(" == "))
            .map(|fact| fact.file.clone())
            .collect::<Vec<_>>();
        assert!(
            !files.is_empty()
                && files
                    .iter()
                    .all(|found| found.as_deref() == Some(std::path::Path::new(file))),
            "{file}: {files:?}"
        );
    }

    fn scanner_left(value: &str) -> ExactOperand {
        ExactOperand {
            value: value.to_string(),
            provenance: format!(
                "scan = {value} via helper return of `scan` over bound inputs (1 hop)"
            ),
        }
    }

    // RIPR-SPEC-0163 example 2 (#10108): the variant operand reads as the
    // quoted token the scanner returns, and only beside such a token.
    #[test]
    fn scanner_state_path_operand_reads_a_variant_beside_a_path_state() {
        let lefts = [scanner_left("\"Scan::Word\"")];
        let operand = scanner_state_path_operand(" Scan::Word ", &lefts);
        assert_eq!(
            operand.map(|operand| operand.value),
            Some("\"Scan::Word\"".to_string())
        );
        // A prefixed spelling can never equal the scanner's token.
        assert!(scanner_state_path_operand("crate::Scan::Word", &lefts).is_none());
    }

    #[test]
    fn scanner_state_path_operand_stays_unresolved_without_a_path_state_left() {
        // No left, an integer, a plain string state and an unquoted path
        // are not scanner path states: the operand keeps its old reading.
        for left in ["", "7", "\"word\"", "Scan::Word", "\"error: a::b\""] {
            let lefts = if left.is_empty() {
                Vec::new()
            } else {
                vec![scanner_left(left)]
            };
            assert!(
                scanner_state_path_operand("Scan::Word", &lefts).is_none(),
                "left {left:?}"
            );
        }
    }

    #[test]
    fn scanner_state_path_operand_needs_a_helper_returned_left() {
        // #10308: a quoted call argument or literal that looks like a path is
        // not a scanner state, whatever the right operand spells.
        for provenance in [
            "exact input input = \"Scan::Word\"",
            "state = \"Scan::Word\" (exact literal)",
        ] {
            let lefts = [ExactOperand {
                value: "\"Scan::Word\"".to_string(),
                provenance: provenance.to_string(),
            }];
            assert!(
                scanner_state_path_operand("Scan::Word", &lefts).is_none(),
                "{provenance}"
            );
        }
    }

    #[test]
    fn scanner_state_path_operand_refuses_constants_and_non_paths() {
        let lefts = [scanner_left("\"Scan::Word\"")];
        for operand in [
            "Word",
            "u64::MAX",
            "limits::MAX",
            "Scan::Word()",
            "a + Scan::Word",
            "Scan::",
        ] {
            assert!(
                scanner_state_path_operand(operand, &lefts).is_none(),
                "operand {operand:?}"
            );
        }
    }

    fn test_with_call(name: &str, call: &str) -> TestSummary {
        TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/score.rs"),
            start_line: 10,
            end_line: 12,
            body: call.into(),
            calls: vec![CallFact {
                name: "score".to_string(),
                line: 11,
                text: call.to_string().into(),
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

    fn test_with_assertion(name: &str, assertion: &str, kind: OracleKind) -> TestSummary {
        TestSummary {
            name: name.to_string(),
            file: PathBuf::from("tests/score.rs"),
            start_line: 10,
            end_line: 12,
            body: assertion.into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: vec![oracle_fact(assertion, kind)],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    /// #14407: reveal's short-field credit needs an owner whose only touch of
    /// the field is the changed write.
    #[test]
    fn only_a_single_plain_field_write_admits_the_owner() {
        for kept in [
            "pub fn reset(&mut self) {\n    self.n = 1;\n}",
            "pub fn reset(&mut self) {\n    self.m = 0;\n    self.n += 2;\n}",
        ] {
            assert!(owner_writes_field_only_at_probe(kept, "n"), "{kept}");
        }
        for refused in [
            "pub fn reset(&mut self) {\n    self.n = 1 + 0;\n    self.n = 1;\n}",
            "pub fn reset(&mut self) {\n    self.n = self.n + 1;\n}",
            "pub fn reset(&mut self) {\n    self.seed();\n    self.n = 1;\n}",
            "pub fn reset(&mut self) {\n    let s = &mut *self;\n    s.n = 1;\n    self.n = 1;\n}",
            "pub fn reset(&mut self) {\n    Self::seed(self);\n    self.n = 1;\n}",
            "pub fn reset(&mut self) {\n    self.m = 0;\n}",
            "pub fn reset(&mut self) {\n    self.r#n = 1;\n    self.n = 1;\n}",
        ] {
            assert!(!owner_writes_field_only_at_probe(refused, "n"), "{refused}");
        }
        assert!(!owner_writes_field_only_at_probe(
            "pub fn reset(&mut self) {\n    self.inner.n = 1;\n}",
            "inner.n"
        ));
    }

    /// #14407: only one plain `self.<field> = <value>;` names the value the
    /// owner writes; a compound write or a second write names none.
    #[test]
    fn only_a_single_plain_literal_write_names_the_written_value() {
        assert_eq!(
            owner_plain_written_value("pub fn reset(&mut self) {\n    self.n = 1;\n}", "n")
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            owner_plain_written_value(
                "pub fn reset(&mut self) {\n    self.name = \"a; b\";\n}",
                "name"
            )
            .as_deref(),
            Some("\"a; b\"")
        );
        for none in [
            "pub fn reset(&mut self) {\n    self.n += 1;\n}",
            "pub fn reset(&mut self) {\n    self.n = 1;\n    self.n = 2;\n}",
            "pub fn reset(&mut self) {\n    self.nn = 1;\n}",
            "pub fn reset(&mut self) {\n    if self.n == 1 {}\n}",
        ] {
            assert_eq!(owner_plain_written_value(none, "n"), None, "{none}");
        }
    }

    /// #14407: reveal's short-field credit needs a receiver built by one
    /// visible struct literal.
    #[test]
    fn only_a_struct_literal_receiver_has_a_visible_seed() {
        let visible = |lines: &[&str]| {
            let body = lines.join("\n");
            let assertion = lines.last().copied().unwrap_or_default().trim();
            let test = TestSummary {
                start_line: 10,
                end_line: 10 + lines.len(),
                body: body.as_str().into(),
                ..test_with_assertion("reference", assertion, OracleKind::ExactValue)
            };
            let fact = OracleFact {
                line: 10 + lines.len() - 1,
                ..oracle_fact(assertion, OracleKind::ExactValue)
            };
            assigned_field_seed_is_visible(&test, "reset", "n", Some("1"), &fact)
        };
        for kept in [
            &[
                "let mut c = probe::Counter { n: 5 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ][..],
            &[
                "let mut c = Counter { n: 5 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 0u32, m: 7 };",
                "c.reset();",
                "c.reset();",
                "assert_eq!(1, c.n);",
            ],
        ] {
            assert!(visible(kept), "{kept:?}");
        }
        for refused in [
            &[
                "let mut c = probe::Counter::new();",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ][..],
            &[
                "let mut c = Counter::default();",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &["let mut c = make();", "c.reset();", "assert_eq!(c.n, 1);"],
            &[
                "let mut c = Counter { n: 5 }.clone();",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &["c.reset();", "assert_eq!(c.n, 1);"],
            &[
                "let mut c = Counter::new();",
                "let mut c = Counter { n: 5 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            // A seed equal to the expected value by value, not by spelling,
            // or an expected operand that is not a plain literal.
            &[
                "let mut c = Counter { n: ONE };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 0 + 1 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 1u32 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let expected = 1;",
                "let mut c = Counter { n: 5 };",
                "c.reset();",
                "assert_eq!(c.n, expected);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "let d = Counter { n: 1 };",
                "c.reset();",
                "assert_eq!(c.n, d.n);",
            ],
            // Float literals compare as `f64` (#14407 F6).
            &[
                "let mut c = Counter { n: 0.1 };",
                "c.reset();",
                "assert_eq!(c.n, 0.10000000149011612);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "c.reset();",
                "assert_eq!(c.n, 1f32);",
            ],
            &[
                "let mut c = Counter { n: 5, ..Default::default() };",
                "let mut c2 = Counter { ..c };",
                "c2.reset();",
                "assert_eq!(c2.n, 1);",
            ],
            // Any other pre-call use of the binding may seed the field.
            &[
                "let mut c = Counter { n: 5 };",
                "c.set_n(1);",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "c = Counter { n: 1 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "let r = &mut c;",
                "r.n = 1;",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "std::mem::replace(&mut c.n, 1);",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "c . n = 1;",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "if flag { c.reset().set_n(1); }",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
        ] {
            assert!(!visible(refused), "{refused:?}");
        }
    }

    /// #14407: a field the test seeded with the expected value before the
    /// owner call cannot tell a deleted or changed write from a kept one.
    #[test]
    fn a_read_restating_the_seeded_field_value_is_refused() {
        // The body's first line is file line 10; the assertion is on the
        // last line, line 10 + (lines - 1).
        let restates = |lines: &[&str]| {
            let body = lines.join("\n");
            let assertion = lines.last().copied().unwrap_or_default().trim();
            let test = TestSummary {
                start_line: 10,
                end_line: 10 + lines.len(),
                body: body.as_str().into(),
                ..test_with_assertion("reference", assertion, OracleKind::ExactValue)
            };
            let fact = OracleFact {
                line: 10 + lines.len() - 1,
                ..oracle_fact(assertion, OracleKind::ExactValue)
            };
            assertion_restates_seeded_field(&test, "n", &fact)
        };
        // A different seed, or a constructor this scan does not read, keeps
        // the credit.
        for kept in [
            &[
                "let mut c = probe::Counter { n: 5 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ][..],
            &[
                "let mut c = Counter { m: 1, n: 5 };",
                "c.reset();",
                "assert_eq!(1, c.n);",
            ],
            &[
                "let mut c = Counter::new();",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { n: 5 };",
                "c.n = 7;",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
        ] {
            assert!(!restates(kept), "{kept:?}");
        }
        for refused in [
            // The literal seeds the expected value, under any spelling.
            &[
                "let mut c = probe::Counter { n: 1 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ][..],
            &[
                "let mut c = Counter { n: 1u32 };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { m: 0, n : 1 };",
                "c.reset();",
                "assert_eq!(1, c.n);",
            ],
            // Shorthand and a functional update hide the seeded value.
            &[
                "let n = 1;",
                "let mut c = Counter { n };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            &[
                "let mut c = Counter { ..base };",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
            // A plain assignment seeds it before the call.
            &[
                "let mut c = Counter { n: 5 };",
                "c.n = 1;",
                "c.reset();",
                "assert_eq!(c.n, 1);",
            ],
        ] {
            assert!(restates(refused), "{refused:?}");
        }
    }

    fn oracle_fact(assertion: &str, kind: OracleKind) -> OracleFact {
        OracleFact {
            kind,
            strength: OracleStrength::Strong,
            line: 11,
            text: assertion.to_string(),
            observed_tokens: Vec::new(),
            ok_value_observed: None,
        }
    }

    fn value_fact(line: usize, text: &str, value: &str, context: ValueContext) -> ValueFact {
        ValueFact {
            file: None,
            line,
            text: text.to_string(),
            value: value.to_string(),
            context,
        }
    }

    fn boundary_input(
        owner: &FunctionSummary,
        probe: &Probe,
        tests: &[&TestSummary],
    ) -> ActivationWithBoundaryInput {
        activation_and_boundary_input(
            probe,
            Some(owner),
            tests,
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
            None,
        )
    }

    fn test_with_body_calls(body: &str, calls: &[(usize, &str)]) -> TestSummary {
        TestSummary {
            name: "boundary_inputs".to_string(),
            file: PathBuf::from("tests/score.rs"),
            start_line: 10,
            end_line: 10 + body.lines().count(),
            body: body.to_string().into(),
            calls: calls
                .iter()
                .map(|(line, text)| CallFact {
                    name: "score".to_string(),
                    line: *line,
                    text: (*text).to_string().into(),
                })
                .collect(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }
    }

    #[test]
    fn a_constant_row_table_feeds_one_input_row_per_table_row() {
        let body = "fn table() {\n    let cases = [(4_999, false), (5_000, true)];\n    for (cents, want) in cases {\n        assert_eq!(score(cents, 7), want);\n    }\n}";
        let test = test_with_body_calls(body, &[(13, "score(cents, 7)")]);
        assert_eq!(
            owner_argument_values(&test, "cents"),
            vec!["4_999".to_string(), "5_000".to_string()]
        );
        let rows = owner_call_parameter_values(
            &[&test],
            "score",
            false,
            &["amount".to_string(), "rate".to_string()],
        );
        let cells = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| format!("{} = {}", cell.parameter, cell.value))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            cells,
            vec![
                vec!["amount = 4_999".to_string(), "rate = 7".to_string()],
                vec!["amount = 5_000".to_string(), "rate = 7".to_string()],
            ]
        );
        // A row cell ripr cannot read as one scalar drops the whole column:
        // a partial column would hide the rows it cannot see.
        for unreadable in [
            "fn table() {\n    for (cents, want) in [(5_000, true), (\"x\", false)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
            "fn table() {\n    for (cents, want) in [(5_000, true), (Some(1), false)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
            // Not a table the loop is known to iterate.
            "fn table() {\n    for (cents, want) in rows() {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
            // A second binding of the name.
            "fn table() {\n    for (cents, want) in [(5_000, true)] {\n        for cents in [1] {\n            assert_eq!(score(cents, 7), want);\n        }\n    }\n}",
            // A row of another arity.
            "fn table() {\n    for (cents, want) in [(5_000, true), (1, false, 2)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
            // A nested pattern.
            "fn table() {\n    for ((cents, _), want) in [((5_000, 1), true)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
            // A jump after the call: only the first row reaches it.
            "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        assert_eq!(score(cents, 7), want);\n        break;\n    }\n}",
            "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        assert_eq!(score(cents, 7), want);\n        return;\n    }\n}",
            // A row-dependent branch skips the assertion for some rows.
            "fn table() {\n    for (cents, want) in [(4_999, None), (5_000, Some(true))] {\n        if let Some(want) = want {\n            assert_eq!(score(cents, 7), want);\n        }\n    }\n}",
            "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        match cents {\n            5_000 => assert_eq!(score(cents, 7), want),\n            _ => {}\n        }\n    }\n}",
            // A short-circuit skips the call for some rows.
            "fn table() {\n    for cents in [4_999, 5_000] {\n        let _ = cents != 5_000 && score(cents, 7);\n    }\n}",
            // A closure inside the macro rebinds the name the parser cannot see.
            "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        assert_eq!([1].map(|cents| score(cents, 7)), [want]);\n    }\n}",
        ] {
            let test = test_with_body_calls(unreadable, &[(12, "score(cents, 7)")]);
            assert!(
                owner_argument_values(&test, "cents").is_empty(),
                "{unreadable}"
            );
        }
        // An rstest column drops the cases it cannot read, so its values no
        // longer line up with rows: `LOW` leaves `amount` one value, which
        // must not be spread into a `(100, 100)` row no case runs.
        let mut cases = test_with_body_calls(
            "fn t(#[case] amount: u32, #[case] limit: u32, #[case] want: bool) {\n    assert_eq!(score(amount, limit), want);\n}",
            &[(11, "score(amount, limit)")],
        );
        cases.attrs = vec![
            "#[rstest]".to_string(),
            "#[case(100, 7, true)]".to_string(),
            "#[case(LOW, 100, false)]".to_string(),
        ]
        .into();
        assert_eq!(owner_argument_values(&cases, "amount"), vec!["100"]);
        assert_eq!(owner_argument_values(&cases, "limit"), vec!["7", "100"]);
        let rows = owner_call_parameter_values(
            &[&cases],
            "score",
            false,
            &["amount".to_string(), "rate".to_string()],
        );
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0]
                .iter()
                .all(|cell| cell.value != "100" || cell.parameter == "amount"),
            "{rows:?}"
        );
        let whole = "fn table() {\n    for cents in [4_999, 5_000] {\n        assert!(score(cents, 7) > 0);\n    }\n}";
        let test = test_with_body_calls(whole, &[(12, "score(cents, 7)")]);
        assert_eq!(
            owner_argument_values(&test, "cents"),
            vec!["4_999".to_string(), "5_000".to_string()]
        );
    }

    #[test]
    fn rstest_case_rows_cross_constant_table_rows_for_owner_call_inputs() {
        // #7127: each `#[case]` run executes every constant-row loop row, so
        // activation must pair every case value with every table value.
        let body = "fn t(#[case] left: u32) {\n    for right in [99, 100] {\n        assert_eq!(eq(left, right), left == right);\n    }\n}";
        let mut test = test_with_body_calls(body, &[(13, "eq(left, right)")]);
        test.calls[0].name = "eq".into();
        test.attrs = vec![
            "#[rstest]".to_string(),
            "#[case(100)]".to_string(),
            "#[case(99)]".to_string(),
        ]
        .into();
        let rows = owner_call_parameter_values(
            &[&test],
            "eq",
            false,
            &["left".to_string(), "right".to_string()],
        );
        let pairs = rows
            .iter()
            .map(|row| {
                (
                    row.iter()
                        .find(|cell| cell.parameter == "left")
                        .map(|cell| cell.value.as_str())
                        .unwrap_or(""),
                    row.iter()
                        .find(|cell| cell.parameter == "right")
                        .map(|cell| cell.value.as_str())
                        .unwrap_or(""),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(pairs.len(), 4);
        assert!(pairs.contains(&("100", "99")));
        assert!(pairs.contains(&("100", "100")));
        assert!(pairs.contains(&("99", "99")));
        assert!(pairs.contains(&("99", "100")));
    }

    #[test]
    fn rstest_case_columns_stay_correlated_without_inventing_cross_pairs() {
        // #7127 negative control: columns of one `#[case(a, b, c)]` row zip
        // together; ripr must not invent `(1, 1)` or `(2, 2)`.
        let body = "fn correlated_cases(\n    #[case] left: u32,\n    #[case] right: u32,\n    #[case] expected: bool,\n) {\n    assert_eq!(less(left, right), expected);\n}";
        let mut test = test_with_body_calls(body, &[(15, "less(left, right)")]);
        test.calls[0].name = "less".into();
        test.attrs = vec![
            "#[rstest]".to_string(),
            "#[case(1, 2, true)]".to_string(),
            "#[case(2, 1, false)]".to_string(),
        ]
        .into();
        let rows = owner_call_parameter_values(
            &[&test],
            "less",
            false,
            &["left".to_string(), "right".to_string()],
        );
        let pairs = rows
            .iter()
            .map(|row| {
                (
                    row.iter()
                        .find(|cell| cell.parameter == "left")
                        .map(|cell| cell.value.as_str())
                        .unwrap_or(""),
                    row.iter()
                        .find(|cell| cell.parameter == "right")
                        .map(|cell| cell.value.as_str())
                        .unwrap_or(""),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(pairs, vec![("1", "2"), ("2", "1")]);
    }

    #[test]
    fn rstest_case_zip_uses_original_row_index_not_compressed_columns() {
        // When one case cell is unreadable, do not zip surviving literals from
        // different original case rows (#7127 / Devin review).
        let body = "fn t(#[case] left: u32, #[case] right: u32) {\n    assert_eq!(eq(left, right), left == right);\n}";
        let mut test = test_with_body_calls(body, &[(13, "eq(left, right)")]);
        test.calls[0].name = "eq".into();
        test.attrs = vec![
            "#[rstest]".to_string(),
            "#[case(1, 2)]".to_string(),
            "#[case(UNKNOWN, 4)]".to_string(),
            "#[case(4, UNKNOWN)]".to_string(),
            "#[case(5, 6)]".to_string(),
        ]
        .into();
        let rows = owner_call_parameter_values(
            &[&test],
            "eq",
            false,
            &["left".to_string(), "right".to_string()],
        );
        let pairs = rows
            .iter()
            .map(|row| {
                (
                    row.iter()
                        .find(|cell| cell.parameter == "left")
                        .map(|cell| cell.value.as_str())
                        .unwrap_or(""),
                    row.iter()
                        .find(|cell| cell.parameter == "right")
                        .map(|cell| cell.value.as_str())
                        .unwrap_or(""),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(pairs, vec![("1", "2"), ("5", "6")]);
    }

    #[test]
    fn computed_value_expressions_are_told_apart_from_spelled_values() {
        for computed in [
            "base + 1",
            "CURRENT - 2",
            "2 + 2",
            "n * 2",
            "x / 2",
            "x % 2",
            "flags | 1",
            "flags & 1",
            "flags ^ 1",
            "s.len() - 1",
            "Some(base + 1)",
            "&[b'f'; 16]",
            "[0u8; 4]",
            // A literal suffix or hex digit `e`/`E` is not a float exponent.
            "16usize - 1",
            "16usize-1",
            "2isize + 1",
            "0xFE - 1",
            "0x1E-1",
            "x? + 1",
            "parse(s)? - 1",
            "{ x } + 1",
            "1 << 4",
            "x >> 1",
        ] {
            assert!(
                is_computed_value_expression(computed),
                "`{computed}` computes its value"
            );
        }
        for spelled in [
            "10",
            "-5",
            "f(x, -1)",
            "Some(-5)",
            "&x",
            "*x",
            "\"a + b\"",
            "'+'",
            "b'-'",
            "1e-5",
            "1.5E+3",
            "a && b",
            "a || b",
            "[1, 2, 3]",
            "Vec::<u8>::new()",
            "base",
        ] {
            assert!(
                !is_computed_value_expression(spelled),
                "`{spelled}` spells its value"
            );
        }
    }

    #[test]
    fn computed_owner_argument_yields_no_exact_input_value() {
        // #6672: `score(base + 1)` passes neither `1` nor `base`; an
        // array-repeat length (`[b'f'; 16]`) is not an element value.
        let test = test_with_body_calls("let base = 9;", &[]);
        assert!(owner_argument_values(&test, "base + 1").is_empty());
        assert!(owner_argument_values(&test, "&[b'f'; 16]").is_empty());
        assert_eq!(owner_argument_values(&test, "base"), vec!["9"]);
        assert_eq!(owner_argument_values(&test, "Some(10)"), vec!["10"]);
        assert_eq!(owner_argument_values(&test, "-5"), vec!["-5"]);
        assert_eq!(literal_operand_value("2 + 2"), None);
        assert_eq!(literal_operand_value("CURRENT - 2"), None);
        assert_eq!(literal_operand_value("10"), Some("10".to_string()));
    }

    #[test]
    fn a_literal_inside_a_call_chain_is_not_the_argument() {
        // #10484: `std::env::var("WHO").unwrap_or_default()` passes whatever
        // the variable holds, not `"WHO"`.
        let test = test_with_body_calls("", &[]);
        for chain in [
            r#"&std::env::var("WHO").unwrap_or_default()"#,
            r#"&std::env::var ("WHO").unwrap_or_default ()"#,
            r#"&make_name("Bob")"#,
            r#"&make_name::<u8>("Bob")"#,
            r#"&(make_name)("Bob")"#,
            r#"&format!("{}", "Bob")"#,
            r#"name_for("Bob").as_str()"#,
            r#"Some(load("Bob"))"#,
            r#"&"Bob".repeat(3)"#,
            r#"7.max(load(2))"#,
        ] {
            assert!(
                owner_row_argument_values(
                    &test,
                    chain,
                    false,
                    crate::analysis::classify::argument_fold::FoldScope::default()
                )
                .is_empty(),
                "`{chain}` holds a literal inside a call and passes none"
            );
        }
    }

    #[test]
    fn a_literal_behind_a_value_preserving_wrapper_is_still_the_argument() {
        let test = test_with_body_calls("", &[]);
        for (spelled, expected) in [
            ("\"Bob\"", "\"Bob\""),
            ("&\"Bob\"", "\"Bob\""),
            ("\"Bob\".to_string()", "\"Bob\""),
            ("\"Bob\".to_owned()", "\"Bob\""),
            ("\"Bob\".into()", "\"Bob\""),
            ("String::from(\"Bob\")", "\"Bob\""),
            ("String :: from (\"Bob\")", "\"Bob\""),
            ("\"Bob\".to_string ()", "\"Bob\""),
            ("\"Bob\" . into ( )", "\"Bob\""),
            ("&String::from(\"Bob\")", "\"Bob\""),
            ("Some(10)", "10"),
            ("Some(\"Bob\")", "\"Bob\""),
            ("(10, true)", "10"),
            ("-5", "-5"),
        ] {
            assert_eq!(
                owner_row_argument_values(
                    &test,
                    spelled,
                    false,
                    crate::analysis::classify::argument_fold::FoldScope::default()
                )
                .first()
                .map(String::as_str),
                Some(expected),
                "`{spelled}` is the literal it spells"
            );
        }
    }

    #[test]
    fn given_computed_argument_for_compared_parameter_then_boundary_is_unresolved_not_missing() {
        // #6672: `score(base + 1)` with `let base = 9` is 10, the boundary.
        // Arithmetic over the test's own literal bindings is read (RIPR-SPEC-0158
        // example 21), so both rows are definite inputs and nothing is missing.
        let owner = function("pub fn score(amount: u32) -> bool {\n    10 <= amount\n}");
        let test = test_with_body_calls(
            "let base = 9;\nassert!(score(base + 1));\nassert!(!score(base));",
            &[
                (11, "assert!(score(base + 1));"),
                (12, "assert!(!score(base));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "10 <= amount"),
            &[&test],
        );
        assert!(gathered.activation.missing_discriminators.is_empty());
        assert_eq!(gathered.unresolved_boundary, None);
        let mut values = owner_input_values(&gathered.activation);
        values.sort();
        assert_eq!(values, vec!["10", "9"]);

        // An operand the fold cannot read keeps the argument computed: the
        // bare `score(base)` row stays, the boundary is unresolved, not missing.
        let unread = test_with_body_calls(
            "let base = 9;\nassert!(score(base + 1u32));\nassert!(!score(base));",
            &[
                (11, "assert!(score(base + 1u32));"),
                (12, "assert!(!score(base));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "10 <= amount"),
            &[&unread],
        );

        assert!(gathered.activation.missing_discriminators.is_empty());
        assert_eq!(owner_input_values(&gathered.activation), vec!["9"]);
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("computed argument for `amount`"),
            "got {reason:?}"
        );

        // A computation over a value ripr cannot bind (the loop variable
        // in `score(age + 1)`) is no more readable than the bare variable:
        // it is not a definite input, so the exact rows keep the missing
        // input (grid-boundary-property in the verdict corpus).
        let looped = test_with_body_calls(
            "for age in 0..120 {\n    if score(age) {\n        assert!(score(age + 1));\n    }\n}\nassert!(!score(0));\nassert!(score(119));",
            &[
                (11, "if score(age) {"),
                (12, "assert!(score(age + 1));"),
                (15, "assert!(!score(0));"),
                (16, "assert!(score(119));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "10 <= amount"),
            &[&looped],
        );
        assert_eq!(gathered.unresolved_boundary, None);
        assert_eq!(gathered.activation.missing_discriminators.len(), 1);
    }

    #[test]
    fn call_built_boundary_inputs_are_unresolved_not_missing() {
        // #6615 / RIPR-SPEC-0032: `score(big_order())` and
        // `score(small_order())` feed the compared parameter through
        // calls ripr does not evaluate; the only literals are expected
        // values, so no missing `amount == 999` is named.
        let owner = function(
            "pub fn score(amount: u64) -> u64 {\n    if amount > 999 { 25 } else { 0 }\n}",
        );
        let predicate = probe(ProbeFamily::Predicate, "amount > 999");
        let helpers = test_with_body_calls(
            "assert_eq!(score(big_order()), 25);\nassert_eq!(score(small_order()), 0);",
            &[
                (10, "assert_eq!(score(big_order()), 25);"),
                (11, "assert_eq!(score(small_order()), 0);"),
            ],
        );
        let gathered = boundary_input(&owner, &predicate, &[&helpers]);
        assert!(gathered.activation.missing_discriminators.is_empty());
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("passes `amount` the result of a call (`big_order()`)"),
            "got {reason:?}"
        );

        // Turbofish, path and method calls are call inputs too, read from
        // the syntax tree (a comma inside the generics does not split).
        for argument in [
            "build::<Order, u8>()",
            "fixtures::order()",
            "order.amount()",
        ] {
            let line = format!("assert_eq!(score({argument}), 25);");
            let test = test_with_body_calls(&line, &[(10, line.as_str())]);
            let gathered = boundary_input(&owner, &predicate, &[&test]);
            assert!(gathered.activation.missing_discriminators.is_empty());
            assert!(
                gathered
                    .unresolved_boundary
                    .as_deref()
                    .is_some_and(|reason| reason.contains(&format!("(`{argument}`)"))),
                "{argument}: {:?}",
                gathered.unresolved_boundary
            );
        }

        // The call feeding another parameter says nothing about `amount`
        // when no row reads `amount` either (a call in its slot does).
        let two = function(
            "pub fn score(amount: u64, rate: u64) -> u64 {\n    if amount > 999 { rate } else { 0 }\n}",
        );
        let compared = test_with_body_calls(
            "assert_eq!(score(big(), 3), 3);",
            &[(10, "assert_eq!(score(big(), 3), 3);")],
        );
        let gathered = boundary_input(&two, &predicate, &[&compared]);
        assert!(gathered.activation.missing_discriminators.is_empty());
        assert!(gathered.unresolved_boundary.is_some());

        // Control: with the literal row alone the same boundary names its
        // missing input, so the guard (not a failed parse) holds it back.
        let literal_only = test_with_body_calls(
            "assert!(score(\"123\"));",
            &[(11, "assert!(score(\"123\"));")],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "s.len() < 4"),
            &[&literal_only],
        );
        assert!(
            gathered.unresolved_boundary.is_some()
                || !gathered.activation.missing_discriminators.is_empty()
        );
    }

    #[test]
    fn visible_boundary_inputs_keep_their_gap_beside_call_built_inputs() {
        let owner = function(
            "pub fn score(amount: u64) -> u64 {\n    if amount > 999 { 25 } else { 0 }\n}",
        );
        // A changed comparison (`>= 999` to `> 999`), not a pure insertion:
        // an inserted guard names its domain instead (#12414).
        let mut predicate = probe(ProbeFamily::Predicate, "amount > 999");
        predicate.before = Some("amount >= 999".to_string());
        let gap = |body: &str, lines: &[(usize, &str)]| {
            let test = test_with_body_calls(body, lines);
            let gathered = boundary_input(&owner, &predicate, &[&test]);
            (
                gathered.unresolved_boundary,
                gathered
                    .activation
                    .missing_discriminators
                    .iter()
                    .map(|fact| fact.value.clone())
                    .collect::<Vec<_>>(),
            )
        };
        let missing = vec!["amount == 999".to_string()];
        // A one-sided literal input stays the missing equality.
        assert_eq!(
            gap(
                "assert_eq!(score(5000), 25);",
                &[(10, "assert_eq!(score(5000), 25);")]
            ),
            (None, missing.clone())
        );
        // A literal inside a call is that call's operand, not the input the
        // owner received (#10484): `order(5000)` may return 999, so no
        // `amount == 999` gap is claimed from it; the boundary is unresolved
        // as for any call-built input. The reading used to take `5000` as a
        // visible literal.
        let (unresolved, missing_for_call) = gap(
            "assert_eq!(score(order(5000)), 25);",
            &[(10, "assert_eq!(score(order(5000)), 25);")],
        );
        assert!(
            unresolved
                .as_deref()
                .is_some_and(|reason| reason.contains("result of a call (`order(5000)`)")),
            "{unresolved:?}"
        );
        assert!(missing_for_call.is_empty(), "{missing_for_call:?}");
        // A visible one-sided literal beside a call-built input keeps the
        // missing equality: the visible row already names the boundary.
        assert_eq!(
            gap(
                "assert_eq!(score(5000), 25);\nassert_eq!(score(big_order()), 25);",
                &[
                    (10, "assert_eq!(score(5000), 25);"),
                    (11, "assert_eq!(score(big_order()), 25);"),
                ]
            ),
            (None, missing.clone())
        );
        // Call-shaped text in a string literal or a macro is not a call
        // input, so nothing unresolves the boundary.
        for argument in [r#""big_order()""#, "amount!()", "base() + 1"] {
            let line = format!("assert_eq!(score({argument}), 25);");
            let (unresolved, _) = gap(&line, &[(10, line.as_str())]);
            assert!(
                unresolved
                    .as_deref()
                    .is_none_or(|reason| !reason.contains("result of a call")),
                "{argument}: {unresolved:?}"
            );
        }
    }

    #[test]
    fn suffixed_or_shifted_arguments_are_computed_end_to_end() {
        // Review on #6796: `5usize - 1` once read as the literal 1 (the
        // `e` of `usize` passed for a float exponent), which credited the
        // boundary `1 <= amount` with an input the test never passes.
        let owner = function("pub fn score(amount: u32) -> bool {\n    1 <= amount\n}");
        let credit = test_with_body_calls(
            "assert!(score(5usize - 1));\nassert!(score(1 << 4));",
            &[
                (10, "assert!(score(5usize - 1));"),
                (11, "assert!(score(1 << 4));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "1 <= amount"),
            &[&credit],
        );
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(
            owner_input_values(&gathered.activation).is_empty(),
            "{:?}",
            gathered.activation.observed_values
        );
        assert!(
            gathered
                .unresolved_boundary
                .as_deref()
                .is_some_and(|reason| reason.contains("computed argument for `amount`")),
            "{:?}",
            gathered.unresolved_boundary
        );

        // The false-gap half: `16usize - 1` is 15, the boundary; it is a
        // definite unreadable input, so the boundary is unresolved rather
        // than missing beside the exact off-boundary row 20.
        let owner = function("pub fn score(amount: u32) -> bool {\n    15 <= amount\n}");
        let gap = test_with_body_calls(
            "assert!(score(16usize - 1));\nassert!(score(20));",
            &[
                (10, "assert!(score(16usize - 1));"),
                (11, "assert!(score(20));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "15 <= amount"),
            &[&gap],
        );
        assert!(gathered.activation.missing_discriminators.is_empty());
        assert!(gathered.unresolved_boundary.is_some());
    }

    #[test]
    fn table_and_builder_lines_skip_computed_arguments() {
        // Review on #6796: `.amount(base + 10)` passes neither 10 nor
        // `base`, and `[b'f'; 16]`'s 16 is a length.
        assert!(spelled_scalar_values(".amount(base + 10)").is_empty());
        assert!(spelled_scalar_values("(&[b'f'; 16], true),").contains(&"true".to_string()));
        assert!(!spelled_scalar_values("(&[b'f'; 16], true),").contains(&"16".to_string()));
        assert_eq!(
            spelled_scalar_values("(10, Some(-5), \"a, b\"),"),
            scalar_values("(10, Some(-5), \"a, b\"),")
        );
        assert_eq!(spelled_scalar_values(".amount(10)"), vec!["10".to_string()]);

        // Exact-head review on #6796: a char literal is one unit, never a
        // delimiter.
        let strings = |values: &[&str]| values.iter().map(|v| (*v).to_string()).collect::<Vec<_>>();
        assert_eq!(
            spelled_scalar_values("(',', true),"),
            strings(&["','", "true"])
        );
        assert_eq!(
            spelled_scalar_values("('(', Token::LParen),"),
            strings(&["'('"])
        );
        assert_eq!(spelled_scalar_values("('{', 1),"), strings(&["'{'", "1"]));
        assert_eq!(
            spelled_scalar_values("(b')', '\\''),"),
            // `scalar_values` reads the byte literal `b')'` as its char.
            strings(&["')'", "'\\''"])
        );

        // A binary operator after a group computes the argument: none of
        // its literals is a passed value.
        for computed in [
            ".amount(base.len() + 10)",
            ".amount(f(x) - 1)",
            ".amount((a + 1) * 2)",
            ".amount(parse(s)? - 1)",
            ".amount({ x } + 1)",
        ] {
            assert!(spelled_scalar_values(computed).is_empty(), "{computed}");
        }
        assert_eq!(spelled_scalar_values("(x.len() - 1, 9),"), strings(&["9"]));
        assert_eq!(
            spelled_scalar_values("(Some(base) + 1, 7),"),
            strings(&["7"])
        );
        assert_eq!(
            spelled_scalar_values("Case { input: 5, expected: Some(-3) },"),
            strings(&["-3", "5"])
        );
        assert_eq!(
            spelled_scalar_values("[(1, true), (2, false)],"),
            strings(&["1", "2", "false", "true"])
        );

        // Devin review on #6796: a group read through a call computes the
        // argument; only constructors and bare tuples/arrays pass through.
        for computed in [
            ".amount(x.min(10))",
            ".amount(base.saturating_add(10))",
            ".amount(parse(10))",
            ".amount(format!(\"{}\", 10))",
            ".amount(rows[10])",
            ".amount({ 10 })",
        ] {
            assert!(spelled_scalar_values(computed).is_empty(), "{computed}");
        }
        assert_eq!(spelled_scalar_values("(10.min(x), 3),"), strings(&["3"]));
        assert_eq!(spelled_scalar_values(".amount(Some(10))"), strings(&["10"]));
        assert_eq!(
            spelled_scalar_values("(10, true),"),
            strings(&["10", "true"])
        );
        assert_eq!(
            spelled_scalar_values("(Case { n: 1 }, 2),"),
            strings(&["1", "2"])
        );
        assert_eq!(
            spelled_scalar_values("(Ok(4), Token::Num(5)),"),
            strings(&["4", "5"])
        );
        assert_eq!(
            spelled_scalar_values(".with_items(vec![6, 7])"),
            strings(&["6", "7"])
        );
    }

    #[test]
    fn deeply_nested_table_line_is_unreadable_not_a_crash() {
        // Exact-head review on #6796: the recursive split once had no depth
        // bound, so one hostile line overflowed the stack.
        let line = format!("{}{}", "(1, ".repeat(5000), ")".repeat(5000));
        assert!(spelled_line_is_unreadable(&line));
        assert!(spelled_scalar_values(&line).is_empty());
        let shallow = format!(
            "{}{}",
            "(1, ".repeat(MAX_SPELLED_DEPTH),
            ")".repeat(MAX_SPELLED_DEPTH)
        );
        assert!(!spelled_line_is_unreadable(&shallow));
        assert_eq!(spelled_scalar_values(&shallow), vec!["1".to_string()]);

        // A test that feeds the owner from its rows (`score(n)`) cannot be
        // read past the deep line, so the boundary is unresolved.
        let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
        let gap = probe(ProbeFamily::Predicate, "amount > 10");
        let body =
            format!("let rows = [\n{line},\n];\nfor (n, _) in rows {{ assert!(score(n)); }}");
        let test =
            test_with_body_calls(&body, &[(13, "for (n, _) in rows { assert!(score(n)); }")]);
        let gathered = boundary_input(&owner, &gap, &[&test]);
        assert!(gathered.activation.missing_discriminators.is_empty());
        assert!(
            gathered
                .unresolved_boundary
                .as_deref()
                .is_some_and(|reason| reason.contains("nests deeper than")),
            "{:?}",
            gathered.unresolved_boundary
        );

        // Devin review on #6796: a deep row feeding something else does not
        // hide exact owner calls. `score(10)` stays credited ...
        let body = format!("let rows = [\n{line},\n];\nother(rows);\nassert!(score(10));");
        let test = test_with_body_calls(&body, &[(14, "assert!(score(10));")]);
        let gathered = boundary_input(&owner, &gap, &[&test]);
        assert!(
            gathered.unresolved_boundary.is_none(),
            "{:?}",
            gathered.unresolved_boundary
        );
        assert!(has_observed_boundary_equality(&gathered.activation));
        assert!(gathered.activation.missing_discriminators.is_empty());

        // ... and `score(20)` keeps its missing equality discriminator.
        let body = format!("let rows = [\n{line},\n];\nother(rows);\nassert!(score(20));");
        let test = test_with_body_calls(&body, &[(14, "assert!(score(20));")]);
        let gathered = boundary_input(&owner, &gap, &[&test]);
        assert!(
            gathered.unresolved_boundary.is_none(),
            "{:?}",
            gathered.unresolved_boundary
        );
        assert!(
            gathered
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value.contains("==")),
            "{:?}",
            gathered.activation.missing_discriminators
        );
    }

    #[test]
    fn char_literal_table_rows_are_owner_inputs_end_to_end() {
        // Exact-head review on #6796: `(',', true)` once split inside the
        // char literal, lost `','`, and read the boundary as present only
        // outside the owner's inputs.
        let owner = function("pub fn is_comma(ch: char) -> bool {\n    ch == ','\n}");
        let body = "let rows = [\n(',', true),\n('x', false),\n];\nfor (ch, expected) in rows { assert_eq!(is_comma(ch), expected); }";
        let mut test = test_with_body_calls(body, &[]);
        test.literals = ["','", "'x'", "true", "false"]
            .iter()
            .map(|value| LiteralFact {
                line: 11,
                value: (*value).to_string(),
            })
            .collect();
        let probe = probe(ProbeFamily::Predicate, "ch == ','");
        let gathered = boundary_input(&owner, &probe, &[&test]);
        let infection = super::super::infection::infection_evidence_with_boundary_input(
            &probe,
            &[&test],
            &gathered.activation,
            gathered.unresolved_boundary.as_deref(),
        );
        assert_eq!(infection.state, StageState::Yes, "{}", infection.summary);
    }

    #[test]
    fn computed_builder_argument_is_not_credited_end_to_end() {
        // Exact-head review on #6796: `.amount(name.len() + 10)` passes
        // no 10, so the boundary `amount > 10` is not credited.
        let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
        let body = "let request = Request::builder()\n.amount(name.len() + 10)\n.build();\nassert!(score(request.amount));";
        let mut test = test_with_body_calls(body, &[]);
        test.literals = vec![LiteralFact {
            line: 11,
            value: "10".to_string(),
        }]
        .into();
        let probe = probe(ProbeFamily::Predicate, "amount > 10");
        let gathered = boundary_input(&owner, &probe, &[&test]);
        assert!(owner_input_values(&gathered.activation).is_empty());
        let infection = super::super::infection::infection_evidence_with_boundary_input(
            &probe,
            &[&test],
            &gathered.activation,
            gathered.unresolved_boundary.as_deref(),
        );
        assert_ne!(infection.state, StageState::Yes, "{}", infection.summary);
    }

    #[test]
    fn free_identifiers_name_only_the_variables_an_expression_reads() {
        assert_eq!(free_identifiers("base + 1"), vec!["base"]);
        assert_eq!(free_identifiers("&[b'f'; 16]"), Vec::<String>::new());
        assert_eq!(free_identifiers("cfg.limit + 1"), vec!["cfg"]);
        assert_eq!(free_identifiers("len(x) * 2u32"), vec!["x"]);
        assert_eq!(free_identifiers("n as u64 + LIMIT"), vec!["n", "LIMIT"]);
        assert!(deterministic_computed_argument("LIMIT - 1", |_| false));
        assert!(deterministic_computed_argument("2 + 2", |_| false));
        assert!(!deterministic_computed_argument("age + 1", |_| false));
        assert!(deterministic_computed_argument("age + 1", |name| name == "age"));
        assert!(!deterministic_computed_argument("age", |_| true));
    }

    #[test]
    fn given_computed_helper_hop_argument_then_boundary_is_unresolved_not_missing() {
        // CodeRabbit review on #6796: the test calls `entry(9)` with a
        // literal, `entry` forwards to `inner(x)`, and `inner` calls the
        // owner as `score(y + 1)`. Row transfer stops at `y + 1`, so the
        // compared parameter is unreadable, not missing.
        let owner = function("pub fn score(amount: u32) -> bool {\n    10 <= amount\n}");
        let mut inner = function("pub fn inner(y: u32) -> bool {\n    score(y + 1)\n}");
        inner.name = "inner".to_string();
        let mut entry = function("pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
        entry.name = "entry".to_string();
        let chain_with = |owner_argument: &str| super::super::helper_transfer::HelperChain {
            hops: vec![
                super::super::helper_transfer::HelperHop {
                    caller: inner.clone(),
                    call_text: format!("score({owner_argument})"),
                    arguments: vec![owner_argument.to_string()],
                    receiver: None,
                    through_macro: false,
                    multi_site: false,
                    module_qualified: false,
                    crate_qualifier: None,
                    transparent_macros_rebound: false,
                    verified_macro_roots: Vec::new(),
                    diverging_handlers: Vec::new(),
                },
                super::super::helper_transfer::HelperHop {
                    caller: entry.clone(),
                    call_text: "inner(x)".to_string(),
                    arguments: vec!["x".to_string()],
                    receiver: None,
                    through_macro: false,
                    multi_site: false,
                    module_qualified: false,
                    crate_qualifier: None,
                    transparent_macros_rebound: false,
                    verified_macro_roots: Vec::new(),
                    diverging_handlers: Vec::new(),
                },
            ],
            stop_above: None,
        };
        let mut test = test_with_call("entry_boundary", "assert!(entry(9));");
        test.calls[0].name = "entry".to_string();
        // The #6780 shadow authority fails closed unless the entry caller is
        // unique in the workspace index, and a resolved chain always lives in
        // that index, so the setup registers the chain's three functions.
        let index = crate::analysis::rust_index::RustIndex::from_owned(
            crate::analysis::facts::OwnedRustIndex {
                functions: vec![owner.clone(), inner.clone(), entry.clone()],
                ..Default::default()
            },
        );
        let run = |chain: &super::super::helper_transfer::HelperChain, test: &TestSummary| {
            activation_and_boundary_input(
                &probe(ProbeFamily::Predicate, "10 <= amount"),
                Some(&owner),
                &[test],
                &[],
                Some(chain),
                &index,
                false,
                None,
            )
        };

        // RIPR-SPEC-0159 computed chain-edge argument: `y + 1` over the
        // caller's own `u32` parameter folds exactly (9 + 1 = 10), so the
        // owner holds a row on the boundary and nothing is unresolved.
        let folded = run(&chain_with("y + 1"), &test);
        assert_eq!(folded.unresolved_boundary, None);
        assert!(folded.activation.missing_discriminators.is_empty());

        // A constant the fold does not read keeps the computed argument
        // unreadable.
        let computed = run(&chain_with("y + LIMIT"), &test);
        assert!(computed.activation.missing_discriminators.is_empty());
        let reason = computed.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("computed argument for `amount`"),
            "got {reason:?}"
        );

        // Negative control: a straight pass-through binds the literal row,
        // so the off-boundary input keeps the actionable missing input.
        let straight = run(&chain_with("y"), &test);
        assert_eq!(straight.unresolved_boundary, None);
        assert_eq!(straight.activation.missing_discriminators.len(), 1);

        // A chain no related test enters says nothing about computed
        // arguments: the computed hop is out of scope.
        let mut unrelated = test.clone();
        unrelated.calls[0].name = "other".to_string();
        let unentered = run(&chain_with("y + LIMIT"), &unrelated);
        assert_eq!(unentered.unresolved_boundary, None);
    }

    fn helper_hop(
        caller: FunctionSummary,
        call_text: &str,
        arguments: &[&str],
    ) -> super::super::helper_transfer::HelperHop {
        super::super::helper_transfer::HelperHop {
            caller,
            call_text: call_text.to_string(),
            arguments: arguments
                .iter()
                .map(|argument| argument.to_string())
                .collect(),
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        }
    }

    fn named_function(name: &str, body: &str) -> FunctionSummary {
        let mut function = function(body);
        function.name = name.to_string();
        function
    }

    fn two_hop_chain(
        owner: &FunctionSummary,
        inner: FunctionSummary,
        entry: FunctionSummary,
        owner_argument: &str,
        inner_argument: &str,
    ) -> super::super::helper_transfer::HelperChain {
        super::super::helper_transfer::HelperChain {
            hops: vec![
                helper_hop(
                    inner,
                    &format!("{}({owner_argument})", owner.name),
                    &[owner_argument],
                ),
                helper_hop(
                    entry,
                    &format!("inner({inner_argument})"),
                    &[inner_argument],
                ),
            ],
            stop_above: None,
        }
    }

    fn entry_call_index(
        owner: FunctionSummary,
        inner: FunctionSummary,
        entry: FunctionSummary,
        call: &str,
    ) -> (crate::analysis::rust_index::RustIndex, TestSummary) {
        let mut test = test_with_call("entry_fold", call);
        test.calls[0].name = "entry".to_string();
        let index = crate::analysis::rust_index::RustIndex::from_owned(
            crate::analysis::facts::OwnedRustIndex {
                functions: vec![owner, inner, entry],
                ..Default::default()
            },
        );
        (index, test)
    }

    fn transferred_owner_values(
        owner: &FunctionSummary,
        chain: &super::super::helper_transfer::HelperChain,
        test: &TestSummary,
        index: &crate::analysis::rust_index::RustIndex,
    ) -> Vec<Vec<(String, String)>> {
        helper_transferred_rows(&function_parameters(owner), chain, &[test], index)
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| (cell.parameter, cell.value))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn chain_row_transfer_stop_names_the_real_row_failure_not_a_synthetic_zero_divide() {
        // #12000: `items / items` folds at 3 and divides by zero at 0. The
        // stop-reason probe must use the real entry row; a synthetic `"0"`
        // row misnames this argument even though transfer actually stops on
        // the next hop's unreadable `y + LIMIT`.
        let owner = named_function(
            "score",
            "pub fn score(amount: u32) -> bool {\n    amount > 0\n}",
        );
        let inner = named_function(
            "inner",
            "pub fn inner(y: u32) -> bool {\n    score(y + LIMIT)\n}",
        );
        let entry = named_function(
            "entry",
            "pub fn entry(items: u32) -> bool {\n    inner(items / items)\n}",
        );
        let chain = two_hop_chain(
            &owner,
            inner.clone(),
            entry.clone(),
            "y + LIMIT",
            "items / items",
        );
        let (index, test) = entry_call_index(owner.clone(), inner, entry, "assert!(entry(3));");

        assert!(
            helper_transferred_rows(&function_parameters(&owner), &chain, &[&test], &index)
                .is_empty(),
            "transfer still fails on `y + LIMIT`; only the named reason should move"
        );
        assert_eq!(
            chain_row_transfer_stop(&owner, &[&test], &chain, &index).as_deref(),
            Some("y + LIMIT")
        );

        // Control: the same real row folds `items / items` to 1 and binds
        // through a straight `y`, so the probe is silent.
        let inner_ok = named_function("inner", "pub fn inner(y: u32) -> bool {\n    score(y)\n}");
        let entry_ok = named_function(
            "entry",
            "pub fn entry(items: u32) -> bool {\n    inner(items / items)\n}",
        );
        let ok = two_hop_chain(
            &owner,
            inner_ok.clone(),
            entry_ok.clone(),
            "y",
            "items / items",
        );
        let (ok_index, ok_test) =
            entry_call_index(owner.clone(), inner_ok, entry_ok, "assert!(entry(3));");
        assert_eq!(
            transferred_owner_values(&owner, &ok, &ok_test, &ok_index),
            vec![vec![("amount".to_string(), "1".to_string())]]
        );
        assert_eq!(
            chain_row_transfer_stop(&owner, &[&ok_test], &ok, &ok_index),
            None
        );
    }

    #[test]
    fn hoisted_fold_screening_keeps_multi_row_chain_values() {
        // #12000: signature parse and body mask run once per hop, not per
        // row; the bound values stay the pre-hoist reading.
        let owner = named_function(
            "score",
            "pub fn score(amount: u32) -> bool {\n    amount > 0\n}",
        );
        let inner = named_function(
            "inner",
            "pub fn inner(y: u32) -> bool {\n    score(y + 1)\n}",
        );
        let entry = named_function("entry", "pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
        let chain = two_hop_chain(&owner, inner.clone(), entry.clone(), "y + 1", "x");
        let mut test = test_with_body_calls(
            "assert!(entry(9));\nassert!(entry(4));",
            &[(11, "assert!(entry(9));"), (12, "assert!(entry(4));")],
        );
        test.calls[0].name = "entry".to_string();
        test.calls[1].name = "entry".to_string();
        let index = crate::analysis::rust_index::RustIndex::from_owned(
            crate::analysis::facts::OwnedRustIndex {
                functions: vec![owner.clone(), inner, entry],
                ..Default::default()
            },
        );
        assert_eq!(
            transferred_owner_values(&owner, &chain, &test, &index),
            vec![
                vec![("amount".to_string(), "10".to_string())],
                vec![("amount".to_string(), "5".to_string())],
            ]
        );
    }

    #[test]
    fn mut_pattern_parameter_binds_a_plain_value_and_does_not_fold() {
        // #12000: `parameter_cell` matches `function_parameters` by exact
        // string; `parameter_type_text` strips a leading `mut `. A
        // `items: &mut u64` parameter therefore binds `items` and never
        // folds. A `mut items: u64` pattern is the same fail-closed
        // reading for both the plain hop and a fold (the cell misses).
        let owner = named_function(
            "score",
            "pub fn score(amount: u64) -> bool {\n    amount > 0\n}",
        );
        let bind_inner = named_function(
            "inner",
            "pub fn inner(items: &mut u64) -> bool {\n    score(items)\n}",
        );
        let bind_entry = named_function(
            "entry",
            "pub fn entry(items: &mut u64) -> bool {\n    inner(items)\n}",
        );
        let bind_chain = two_hop_chain(
            &owner,
            bind_inner.clone(),
            bind_entry.clone(),
            "items",
            "items",
        );
        let (bind_index, bind_test) =
            entry_call_index(owner.clone(), bind_inner, bind_entry, "assert!(entry(3));");
        assert_eq!(
            transferred_owner_values(&owner, &bind_chain, &bind_test, &bind_index),
            vec![vec![("amount".to_string(), "3".to_string())]]
        );

        let fold_inner = named_function(
            "inner",
            "pub fn inner(items: &mut u64) -> bool {\n    score(items + 1)\n}",
        );
        let fold_entry = named_function(
            "entry",
            "pub fn entry(items: &mut u64) -> bool {\n    inner(items)\n}",
        );
        let fold_chain = two_hop_chain(
            &owner,
            fold_inner.clone(),
            fold_entry.clone(),
            "items + 1",
            "items",
        );
        let (fold_index, fold_test) =
            entry_call_index(owner.clone(), fold_inner, fold_entry, "assert!(entry(3));");
        assert!(transferred_owner_values(&owner, &fold_chain, &fold_test, &fold_index).is_empty());

        let mut_inner = named_function(
            "inner",
            "pub fn inner(mut items: u64) -> bool {\n    score(items)\n}",
        );
        let mut_entry = named_function(
            "entry",
            "pub fn entry(mut items: u64) -> bool {\n    inner(items)\n}",
        );
        let mut_chain = two_hop_chain(
            &owner,
            mut_inner.clone(),
            mut_entry.clone(),
            "items",
            "items",
        );
        assert_eq!(function_parameters(&mut_inner), ["mut items"]);
        assert_eq!(
            parameter_type_text(&mut_inner, "items").as_deref(),
            Some("u64")
        );
        assert_eq!(parameter_type_text(&mut_inner, "mut items"), None);
        let (mut_index, mut_test) =
            entry_call_index(owner.clone(), mut_inner, mut_entry, "assert!(entry(3));");
        assert!(transferred_owner_values(&owner, &mut_chain, &mut_test, &mut_index).is_empty());
    }

    #[test]
    fn rebound_caller_parameter_still_blocks_the_fold_after_hoist() {
        // #12000: the hoisted foldable set must still refuse a parameter
        // the caller rebinds before the hop.
        let owner = named_function(
            "score",
            "pub fn score(amount: u32) -> bool {\n    amount > 0\n}",
        );
        let inner = named_function(
            "inner",
            "pub fn inner(y: u32) -> bool {\n    let y = y * 2;\n    score(y + 1)\n}",
        );
        let entry = named_function("entry", "pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
        let chain = two_hop_chain(&owner, inner.clone(), entry.clone(), "y + 1", "x");
        let (index, test) = entry_call_index(owner.clone(), inner, entry, "assert!(entry(9));");
        assert!(transferred_owner_values(&owner, &chain, &test, &index).is_empty());

        let inner_ok = named_function(
            "inner",
            "pub fn inner(y: u32) -> bool {\n    score(y + 1)\n}",
        );
        let entry_ok = named_function("entry", "pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
        let ok = two_hop_chain(&owner, inner_ok.clone(), entry_ok.clone(), "y + 1", "x");
        let (ok_index, ok_test) =
            entry_call_index(owner.clone(), inner_ok, entry_ok, "assert!(entry(9));");
        assert_eq!(
            transferred_owner_values(&owner, &ok, &ok_test, &ok_index),
            vec![vec![("amount".to_string(), "10".to_string())]]
        );
    }

    #[test]
    fn given_both_boundary_operands_unreadable_then_boundary_is_unresolved_not_missing() {
        // CodeRabbit review on #6796: exact rows exist, but neither
        // `out.count_ones()` nor `data.count_ones() / 2` folds from them,
        // so no row says which side of the boundary a test reaches.
        let owner = function(
            "pub fn score(out: u32, data: u32) -> bool {\n    out.count_ones() != data.count_ones() / 2\n}",
        );
        let test = test_with_call("score_boundary", "assert!(score(4, 8));");
        let gathered = boundary_input(
            &owner,
            &probe(
                ProbeFamily::Predicate,
                "out.count_ones() != data.count_ones() / 2",
            ),
            &[&test],
        );

        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "{:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operands `out.count_ones()` and `data.count_ones() / 2`"),
            "got {reason:?}"
        );
    }

    #[test]
    fn given_offset_of_opaque_constant_then_boundary_is_unresolved_not_missing() {
        // #6671 with gemini's review on #6796: `LIMIT - 2` over a
        // suffixed or hex `LIMIT` has no visible value. It is neither
        // read as 2 nor parsed from a guess, and since naming `LIMIT` is
        // not the offset boundary by identity, no missing input is named.
        for declaration in ["const LIMIT: i32 = 10i32;", "const LIMIT: i32 = 0x10;"] {
            let owner = function("pub fn score(amount: i32) -> bool {\n    amount > LIMIT - 2\n}");
            let mut index = crate::analysis::rust_index::RustIndex::default();
            index.insert_file_only(
                PathBuf::from("src/lib.rs"),
                crate::analysis::facts::FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: format!("{declaration}\n{}", owner.body).into(),
                    ..Default::default()
                },
            );
            let tests = [
                test_with_call("score_boundary", "score(2);"),
                test_with_call("score_boundary", "score(LIMIT);"),
            ];
            let related = tests.iter().collect::<Vec<_>>();
            let gathered = activation_and_boundary_input(
                &probe(ProbeFamily::Predicate, "amount > LIMIT - 2"),
                Some(&owner),
                &related,
                &[],
                None,
                &index,
                false,
                None,
            );
            assert!(
                !has_observed_boundary_equality(&gathered.activation),
                "{declaration}"
            );
            assert!(
                gathered.activation.missing_discriminators.is_empty(),
                "{declaration}: {:?}",
                gathered.activation.missing_discriminators
            );
            let reason = gathered.unresolved_boundary.unwrap_or_default();
            assert!(
                reason.contains("offsets constant `LIMIT`"),
                "{declaration}: got {reason:?}"
            );
        }
    }

    #[test]
    fn given_literal_inputs_off_the_boundary_then_missing_boundary_is_still_reported() {
        // Negative control: exact inputs on one side keep the actionable gap.
        let owner = function("pub fn score(amount: u32) -> bool {\n    10 <= amount\n}");
        let test = test_with_body_calls(
            "assert!(score(20));\nassert!(!score(5));",
            &[(10, "assert!(score(20));"), (11, "assert!(!score(5));")],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "10 <= amount"),
            &[&test],
        );

        assert_eq!(gathered.unresolved_boundary, None);
        assert_eq!(gathered.activation.missing_discriminators.len(), 1);
        assert_eq!(
            gathered.activation.missing_discriminators[0].value,
            "amount == 10"
        );
        assert!(
            gathered.activation.missing_discriminators[0]
                .reason
                .contains("observed amount values: 20, 5")
        );
    }

    #[test]
    fn given_local_accumulator_boundary_then_boundary_is_unresolved_not_missing() {
        // #6674: `count` grows once per input byte; no row maps it to a
        // test input, so "observed count values: unknown" is not a gap.
        let mut owner = function(
            "pub fn score(hex: &[u8]) -> bool {\n    let mut count = 0;\n    for _ in hex {\n        count += 1;\n        if 16 < count {\n            return true;\n        }\n    }\n    false\n}",
        );
        owner.end_line = 10;
        let mut predicate = probe(ProbeFamily::Predicate, "16 < count");
        predicate.location.line = 5;
        let test = test_with_body_calls(
            "assert!(!score(b\"ff\"));\nassert!(!score(&[b'f'; 16]));\nassert!(score(&[b'f'; 17]));",
            &[
                (10, "assert!(!score(b\"ff\"));"),
                (11, "assert!(!score(&[b'f'; 16]));"),
                (12, "assert!(score(&[b'f'; 17]));"),
            ],
        );
        let gathered = boundary_input(&owner, &predicate, &[&test]);

        assert!(gathered.activation.missing_discriminators.is_empty());
        assert!(
            !owner_input_values(&gathered.activation).contains(&"16"),
            "an array-repeat length is not an input value: {:?}",
            gathered.activation.observed_values
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `count`"),
            "got {reason:?}"
        );

        // With only computed arguments there is no row at all: no missing
        // input is named. `hex` is not a compared operand, so the
        // computed-argument reason stays out of scope, but the compared
        // local `count` is still unreadable (Devin review on #6796).
        let computed_only = test_with_body_calls(
            "assert!(!score(&[b'f'; 16]));",
            &[(10, "assert!(!score(&[b'f'; 16]));")],
        );
        let gathered = boundary_input(&owner, &predicate, &[&computed_only]);
        assert!(gathered.activation.missing_discriminators.is_empty());
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `count`"),
            "got {reason:?}"
        );
    }

    #[test]
    fn given_length_of_string_input_boundary_then_boundary_is_observed_only_when_a_row_lands_on_it()
    {
        // #6693 abstained on `s.len() < 4`; #9637 folds the length of a
        // literal text argument. "1234" is exactly 4 long, so the boundary
        // equality is observed; with only "123" and "12" no row lands on it
        // and the boundary stays unresolved (never a named gap).
        let owner = function("pub fn score(s: &str) -> bool {\n    s.len() < 4\n}");
        let on_boundary = test_with_body_calls(
            "assert!(!score(\"1234\"));\nassert!(score(\"123\"));",
            &[
                (10, "assert!(!score(\"1234\"));"),
                (11, "assert!(score(\"123\"));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "s.len() < 4"),
            &[&on_boundary],
        );
        assert!(has_observed_boundary_equality(&gathered.activation));
        assert!(gathered.activation.missing_discriminators.is_empty());

        let wrong_side = test_with_body_calls(
            "assert!(score(\"12\"));\nassert!(score(\"123\"));",
            &[
                (10, "assert!(score(\"12\"));"),
                (11, "assert!(score(\"123\"));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "s.len() < 4"),
            &[&wrong_side],
        );
        assert!(!has_observed_boundary_equality(&gathered.activation));
        assert!(gathered.activation.missing_discriminators.is_empty());
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `s.len()`"),
            "got {reason:?}"
        );
    }

    #[test]
    fn given_narrow_integer_parameter_arithmetic_then_boundary_stays_unresolved() {
        // `n * 1000` with n = 200 is exact 200000 here but overflows u8 at
        // runtime, so a narrow parameter never resolves a closed form.
        // The u32 control proves the same source and call do credit, so the
        // u8 negatives are not vacuous.
        for (ty, expr, bound, arg, credited) in [
            ("u8", "n * 1000", "5", "200", false),
            ("u8", "n + 100", "300", "200", false),
            ("u32", "n + 100", "300", "200", true),
        ] {
            let source = format!("pub fn score(n: {ty}) -> bool {{\n    {expr} < {bound}\n}}");
            let owner = function(&source);
            let call = format!("assert!(score({arg}));");
            let t = test_with_body_calls(&call, &[(10, &call)]);
            let gathered = boundary_input(
                &owner,
                &probe(ProbeFamily::Predicate, &format!("{expr} < {bound}")),
                &[&t],
            );
            assert_eq!(
                has_observed_boundary_equality(&gathered.activation),
                credited,
                "{source}"
            );
            assert!(gathered.activation.missing_discriminators.is_empty());
        }
    }

    #[test]
    fn given_rebound_parameter_in_local_initializer_then_boundary_is_not_credited() {
        for (source, predicate, call, line, credited) in [
            // Controls: the same shapes without the earlier rebinding credit.
            (
                "pub fn score(x: usize) -> u32 {\n    let y = x * 2;\n    if y == 40 {\n        return 0;\n    }\n    1\n}",
                "y == 40",
                "score(20)",
                3,
                true,
            ),
            (
                "pub fn score(s: &str) -> u32 {\n    let n = s.chars().count();\n    if n == 5 {\n        return 0;\n    }\n    1\n}",
                "n == 5",
                "score(\"abcde\")",
                3,
                true,
            ),
            (
                "pub fn score(mut x: usize) -> u32 {\n    x += 5;\n    let y = x * 2;\n    if y == 12 {\n        return 0;\n    }\n    1\n}",
                "y == 12",
                "score(1)",
                4,
                false,
            ),
            (
                "pub fn score(mut x: usize) -> u32 {\n    x = 10;\n    let y = x * 2;\n    if y == 4 {\n        return 0;\n    }\n    1\n}",
                "y == 4",
                "score(2)",
                4,
                false,
            ),
            (
                "pub fn score(x: usize) -> u32 {\n    let mut t = 0;\n    for x in 0..3 {\n        t += x;\n    }\n    let y = x * 2;\n    if y == 4 {\n        return 0;\n    }\n    1\n}",
                "y == 4",
                "score(2)",
                7,
                false,
            ),
            (
                "pub fn score(x: usize) -> u32 {\n    let x = x + 10;\n    let y = x * 2;\n    if y == 40 {\n        return 0;\n    }\n    1\n}",
                "y == 40",
                "score(20)",
                4,
                false,
            ),
            (
                "pub fn score(s: &str) -> u32 {\n    let s = s.replace(\" \", \"\");\n    let n = s.chars().count();\n    if n == 5 {\n        return 0;\n    }\n    1\n}",
                "n == 5",
                "score(\"a b c d e\")",
                4,
                false,
            ),
            (
                "pub fn score(s: &str) -> u32 {\n    let s = s.trim();\n    let n = s.len();\n    if n == 3 {\n        return 0;\n    }\n    1\n}",
                "n == 3",
                "score(\"  abc \")",
                4,
                false,
            ),
        ] {
            let mut owner = function(source);
            owner.end_line = 12;
            let mut predicate = probe(ProbeFamily::Predicate, predicate);
            predicate.location.line = line;
            let body = format!("assert_eq!({call}, 0);");
            let test = test_with_body_calls(&body, &[(10, &body)]);
            let gathered = boundary_input(&owner, &predicate, &[&test]);
            assert_eq!(
                has_observed_boundary_equality(&gathered.activation),
                credited,
                "{source}"
            );
        }
    }

    #[test]
    fn given_identical_initializer_text_with_rebinding_between_then_boundary_is_not_credited() {
        // Both `let y = x * 2;` statements share text. The second reads the
        // rebound `x` (real y = 6 for score(2)), so `y == 4` must not credit
        // whichever statement the text lookup lands on.
        let mut owner = function(
            "pub fn score(x: usize) -> u32 {\n    let y = x * 2;\n    if y == 9 {\n        return 0;\n    }\n    let x = x + 1;\n    let y = x * 2;\n    if y == 4 {\n        return 1;\n    }\n    2\n}",
        );
        owner.end_line = 12;
        let mut predicate = probe(ProbeFamily::Predicate, "y == 4");
        predicate.location.line = 8;
        let body = "assert_eq!(score(2), 1);".to_string();
        let test = test_with_body_calls(&body, &[(10, &body)]);
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        assert!(!has_observed_boundary_equality(&gathered.activation));
    }

    /// Whether a boundary row is credited for `score(20)` against `m == 40`
    /// when `prefix` is spliced before `let m = n * 2;` (#9774).
    fn rebind_shape_credits(prefix: &str) -> Result<bool, String> {
        let source = format!(
            "pub fn score(n: usize) -> u32 {{\n    {prefix}let m = n * 2;\n    if m == 40 {{\n        return 0;\n    }}\n    1\n}}"
        );
        let mut owner = function(&source);
        owner.end_line = 12;
        let line = 1 + source
            .find("if m == 40")
            .map_or(0, |at| source[..at].matches('\n').count());
        let mut predicate = probe(ProbeFamily::Predicate, "m == 40");
        predicate.location.line = line;
        let body = "assert_eq!(score(20), 0);".to_string();
        let test = test_with_body_calls(&body, &[(10, &body)]);
        // Subject first: the parsed owner holds the prefix and the declaration.
        if !owner.body.contains("let m = n * 2;") || !owner.body.contains(prefix.trim()) {
            return Err(format!("owner did not parse the subject: {source}"));
        }
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        Ok(has_observed_boundary_equality(&gathered.activation))
    }

    #[test]
    fn given_pattern_position_rebinding_of_parameter_then_boundary_is_not_credited()
    -> Result<(), String> {
        // Each pair shares one shape: the rebinding names `n`, the control
        // names an unrelated `a`. The control must credit (so the subject is
        // parsed and the credit path is live) and the rebinding must not.
        assert!(rebind_shape_credits("")?, "empty prefix");
        // Same line as the declaration: the end-to-end resolver does not read a
        // second `let` on one line at all (abstains), so the guard is pinned
        // directly with a positive control of the same shape.
        for (prefix, rebound) in [("let n = 1; ", true), ("let a = 1; ", false)] {
            let source =
                format!("pub fn score(n: usize) -> u32 {{\n    {prefix}let m = n * 2;\n    m\n}}");
            let owner = function(&source);
            assert!(owner.body.contains(&format!("{prefix}let m = n * 2;")));
            assert_eq!(
                parameter_rebound_before(&owner, "n", 2, "n * 2"),
                rebound,
                "{source}"
            );
        }
        for (rebinding, control) in [
            ("let (n, _) = (7, 0);\n    ", "let (a, _) = (7, 0);\n    "),
            (
                "let Some(n) = Some(7) else {\n        return 0;\n    };\n    ",
                "let Some(a) = Some(7) else {\n        return 0;\n    };\n    ",
            ),
            (
                "let Foo { n, .. } = foo;\n    ",
                "let Foo { a, .. } = foo;\n    ",
            ),
            ("let &n = &7;\n    ", "let &a = &7;\n    "),
            (
                "if let (0..=9, n) = t {\n        drop(n);\n    }\n    ",
                "if let (0..=9, a) = t {\n        drop(a);\n    }\n    ",
            ),
            (
                "let Some((1..=5, n)) = opt else {\n        return 0;\n    };\n    ",
                "let Some((1..=5, a)) = opt else {\n        return 0;\n    };\n    ",
            ),
            (
                "let f = |(n, m)| n + m;\n    ",
                "let f = |(a, b)| a + b;\n    ",
            ),
            ("let f = |&n| n;\n    ", "let f = |&a| a;\n    "),
            (
                "let f = |(Either::Left(n) | Either::Right(n))| n;\n    ",
                "let f = |(Either::Left(a) | Either::Right(a))| a;\n    ",
            ),
            (
                "let f = |Foo { n }| { n };\n    ",
                "let f = |Foo { a }| { a };\n    ",
            ),
            (
                "let f = |(b, n): (u8, [u8; 2])| b;\n    ",
                "let f = |(b, a): (u8, [u8; 2])| b;\n    ",
            ),
            ("let f = |n| n + 1;\n    ", "let f = |a| a + 1;\n    "),
            (
                "match k {\n        Some(n)\n            => 1,\n        None => 2,\n    };\n    ",
                "match k {\n        Some(a)\n            => 1,\n        None => 2,\n    };\n    ",
            ),
            (
                "match k {\n        Some(Foo { n, .. })\n            => 1,\n        None => 2,\n    };\n    ",
                "match k {\n        Some(Foo { a, .. })\n            => 1,\n        None => 2,\n    };\n    ",
            ),
            (
                "match k {\n        Some(Foo {\n            n,\n            ..\n        })\n            => 1,\n        None => 2,\n    };\n    ",
                "match k {\n        Some(Foo {\n            a,\n            ..\n        })\n            => 1,\n        None => 2,\n    };\n    ",
            ),
            (
                "match k {\n        None => { drop(1); }\n        Some(Foo { n, .. })\n            => 1,\n    };\n    ",
                "match k {\n        None => { drop(1); }\n        Some(Foo { a, .. })\n            => 1,\n    };\n    ",
            ),
            (
                "match (x, c) {\n        Some(n)\n            if c == ';' => 1,\n        _ => 2,\n    };\n    ",
                "match (x, c) {\n        Some(a)\n            if c == ';' => 1,\n        _ => 2,\n    };\n    ",
            ),
            (
                "if let ('=', n) = pair {\n        drop(n);\n    }\n    ",
                "if let ('=', a) = pair {\n        drop(a);\n    }\n    ",
            ),
            (
                "match k { Some(n) => 1, None => 2 };\n    ",
                "match k { Some(a) => 1, None => 2 };\n    ",
            ),
            (
                "if let Some(n) = Some(7) {\n        drop(n);\n    }\n    ",
                "if let Some(a) = Some(7) {\n        drop(a);\n    }\n    ",
            ),
            (
                "while let Some(n) = it.next() {\n        drop(n);\n    }\n    ",
                "while let Some(a) = it.next() {\n        drop(a);\n    }\n    ",
            ),
            (
                "for (n, _) in v {\n        drop(n);\n    }\n    ",
                "for (a, _) in v {\n        drop(a);\n    }\n    ",
            ),
            (
                "{\n        let n = 7;\n        drop(n);\n    }\n    ",
                "{\n        let a = 7;\n        drop(a);\n    }\n    ",
            ),
        ] {
            assert!(
                rebind_shape_credits(control)?,
                "control must credit: {control:?}"
            );
            assert!(
                !rebind_shape_credits(rebinding)?,
                "rebinding must not credit: {rebinding:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn given_identical_initializer_text_without_rebinding_then_boundary_is_credited() {
        // Positive control for the duplicate-text negative: the same two
        // `let y = x * 2;` statements with no rebinding between them.
        let mut owner = function(
            "pub fn score(x: usize) -> u32 {\n    let y = x * 2;\n    if y == 9 {\n        return 0;\n    }\n    let y = x * 2;\n    if y == 4 {\n        return 1;\n    }\n    2\n}",
        );
        owner.end_line = 12;
        let mut predicate = probe(ProbeFamily::Predicate, "y == 4");
        predicate.location.line = 7;
        let body = "assert_eq!(score(2), 1);".to_string();
        let test = test_with_body_calls(&body, &[(10, &body)]);
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        assert!(has_observed_boundary_equality(&gathered.activation));
    }

    #[test]
    fn given_literal_row_and_computed_row_then_expression_boundary_is_not_credited() {
        // The `all` guard: one on-boundary literal row plus one computed
        // argument row must stay unresolved (the computed row may sit on
        // the other side).
        let owner = function("pub fn score(s: &str) -> bool {\n    s.len() < 4\n}");
        let test = test_with_body_calls(
            "let word = make();\nassert!(score(\"123\"));\nassert!(score(&word));",
            &[
                (11, "assert!(score(\"123\"));"),
                (12, "assert!(score(&word));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "s.len() < 4"),
            &[&test],
        );
        // The literal row is off the boundary; the computed row may sit on
        // it, so no missing input is named and the boundary stays unresolved.
        assert!(gathered.activation.missing_discriminators.is_empty());
        assert!(gathered.unresolved_boundary.is_some());
    }

    #[test]
    fn given_equality_guard_on_expression_operand_then_boundary_is_not_credited() {
        // `text.len() == 0` tested only with "": the `< 2` neighbour survives
        // (idiom-result-empty-guard), so an equality guard never credits.
        let owner = function("pub fn score(s: &str) -> bool {\n    s.len() == 0\n}");
        let test = test_with_body_calls("assert!(score(\"\"));", &[(10, "assert!(score(\"\"));")]);
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "s.len() == 0"),
            &[&test],
        );
        assert!(!has_observed_boundary_equality(&gathered.activation));

        // Control: the ordering form of the same guard does credit.
        let ordering = function("pub fn score(s: &str) -> bool {\n    s.len() < 1\n}");
        let one = test_with_body_calls("assert!(score(\"a\"));", &[(10, "assert!(score(\"a\"));")]);
        let gathered = boundary_input(
            &ordering,
            &probe(ProbeFamily::Predicate, "s.len() < 1"),
            &[&one],
        );
        assert!(has_observed_boundary_equality(&gathered.activation));
    }

    #[test]
    fn given_reversed_expression_operands_then_boundary_is_credited() {
        let owner = function("pub fn score(s: &str) -> bool {\n    2 + 2 > s.len()\n}");
        let test = test_with_body_calls(
            "assert!(!score(\"1234\"));\nassert!(score(\"123\"));",
            &[
                (10, "assert!(!score(\"1234\"));"),
                (11, "assert!(score(\"123\"));"),
            ],
        );
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, "2 + 2 > s.len()"),
            &[&test],
        );
        assert!(has_observed_boundary_equality(&gathered.activation));
    }

    #[test]
    fn given_empty_input_for_counted_local_then_zero_boundary_is_observed() {
        let mut owner = function(
            "pub fn initials(name: &str) -> String {\n    let letters = name.split_whitespace().count();\n    if letters == 0 {\n        return String::new();\n    }\n    name.to_string()\n}",
        );
        owner.end_line = 7;
        owner.name = "initials".to_string();
        let mut predicate = probe(ProbeFamily::Predicate, "letters == 0");
        predicate.location.line = 3;
        let mut test = test_with_body_calls(
            "assert_eq!(initials(\"\"), \"\");\nassert_eq!(initials(\"Ada Lovelace\"), \"AL\");",
            &[
                (10, "assert_eq!(initials(\"\"), \"\");"),
                (11, "assert_eq!(initials(\"Ada Lovelace\"), \"AL\");"),
            ],
        );
        for call in &mut test.calls {
            call.name = "initials".to_string();
        }
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        assert!(has_observed_boundary_equality(&gathered.activation));
    }

    #[test]
    fn given_counted_local_boundary_then_boundary_is_unresolved_not_missing() {
        // #6693's counted-local shape: `letters` counts the input's words.
        // Tests that pass "Ada Lovelace" and "Grace Hopper" never count zero
        // words, so no row lands on `letters == 0`: ripr abstains instead of
        // naming a missing `letters == 0` input. (A test passing "" would now
        // observe that equality, #9637.)
        let mut owner = function(
            "pub fn initials(name: &str) -> String {\n    let letters = name.split_whitespace().count();\n    if letters == 0 {\n        return String::new();\n    }\n    name.to_string()\n}",
        );
        owner.end_line = 7;
        let mut predicate = probe(ProbeFamily::Predicate, "letters == 0");
        predicate.location.line = 3;
        let test = test_with_body_calls(
            "assert_eq!(initials(\"Grace Hopper\"), \"GH\");\nassert_eq!(initials(\"Ada Lovelace\"), \"AL\");",
            &[
                (10, "assert_eq!(initials(\"Grace Hopper\"), \"GH\");"),
                (11, "assert_eq!(initials(\"Ada Lovelace\"), \"AL\");"),
            ],
        );
        let mut test = test;
        for call in &mut test.calls {
            call.name = "initials".to_string();
        }
        owner.name = "initials".to_string();
        let gathered = boundary_input(&owner, &predicate, &[&test]);

        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "{:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("boundary operand `letters`"),
            "got {reason:?}"
        );
    }

    #[test]
    fn computed_only_call_with_local_counter_boundary_is_unknown_not_weak() {
        // Devin review on #6796: the only owner call passes a computed
        // array (`&[b'f'; 16]`), so no row exists, and the compared `count`
        // is a local counter. The stray length literal 16 must not read as
        // a weak boundary gap: the boundary is unresolved, infection unknown.
        let mut owner = function(
            "pub fn too_long(hex: &[u8]) -> bool {\n    let mut count = 0;\n    for _ in hex {\n        count += 1;\n    }\n    16 < count\n}",
        );
        owner.name = "too_long".to_string();
        owner.end_line = 7;
        let mut predicate = probe(ProbeFamily::Predicate, "16 < count");
        predicate.location.line = 6;
        let mut test = test_with_body_calls(
            "assert!(!too_long(&[b'f'; 16]));",
            &[(10, "assert!(!too_long(&[b'f'; 16]));")],
        );
        for call in &mut test.calls {
            call.name = "too_long".to_string();
        }
        test.literals = vec![LiteralFact {
            line: 10,
            value: "16".to_string(),
        }]
        .into();
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        assert!(gathered.activation.missing_discriminators.is_empty());
        assert!(
            gathered
                .unresolved_boundary
                .as_deref()
                .is_some_and(|reason| reason.contains("boundary operand `count`")),
            "{:?}",
            gathered.unresolved_boundary
        );
        let infection = super::super::infection::infection_evidence_with_boundary_input(
            &predicate,
            &[&test],
            &gathered.activation,
            gathered.unresolved_boundary.as_deref(),
        );
        assert_eq!(
            infection.state,
            StageState::Unknown,
            "{}",
            infection.summary
        );

        // Control: with no owner call at all the operand rule does not
        // fire (no call says the inputs exist but are unreadable).
        let mut uncalled = test.clone();
        uncalled.calls.clear();
        let gathered = boundary_input(&owner, &predicate, &[&uncalled]);
        assert!(
            gathered.unresolved_boundary.is_none(),
            "{:?}",
            gathered.unresolved_boundary
        );
    }

    #[test]
    fn method_call_builder_argument_is_not_credited_end_to_end() {
        // Devin review on #6796 (#6918 case a): `.amount(x.min(10))`
        // passes no 10, so `amount > 10` is not credited.
        let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
        let body = "let request = Request::builder()\n.amount(x.min(10))\n.build();\nassert!(score(request.amount));";
        let mut test = test_with_body_calls(body, &[]);
        test.literals = vec![LiteralFact {
            line: 11,
            value: "10".to_string(),
        }]
        .into();
        let probe = probe(ProbeFamily::Predicate, "amount > 10");
        let gathered = boundary_input(&owner, &probe, &[&test]);
        assert!(owner_input_values(&gathered.activation).is_empty());
        let infection = super::super::infection::infection_evidence_with_boundary_input(
            &probe,
            &[&test],
            &gathered.activation,
            gathered.unresolved_boundary.as_deref(),
        );
        assert_ne!(infection.state, StageState::Yes, "{}", infection.summary);
    }

    /// RIPR-SPEC-0265 rule 1: the boundary reading of a closure binding
    /// over the owner's literal-sequence test inputs.
    fn adaptor_boundary(
        tail: &str,
        expression: &str,
        calls: &[&str],
    ) -> ActivationWithBoundaryInput {
        let mut owner = function(&format!(
            "pub fn score(xs: &[i64]) -> usize {{\n    {tail}\n}}"
        ));
        owner.item.has_body = true;
        let body = calls.join("\n");
        let lines = calls
            .iter()
            .enumerate()
            .map(|(offset, call)| (10 + offset, *call))
            .collect::<Vec<_>>();
        let test = test_with_body_calls(&body, &lines);
        boundary_input(&owner, &probe(ProbeFamily::Predicate, expression), &[&test])
    }

    fn missing_values(gathered: &ActivationWithBoundaryInput) -> Vec<(String, String)> {
        gathered
            .activation
            .missing_discriminators
            .iter()
            .map(|fact| (fact.value.clone(), fact.reason.clone()))
            .collect()
    }

    /// #8389: each element-run fact names the test file of its own run.
    #[test]
    fn element_run_facts_name_the_file_of_their_run() {
        let mut owner = function(
            "pub fn score(xs: &[i64]) -> usize {\n    xs.iter().filter(|&&x| x > 0).count()\n}",
        );
        owner.item.has_body = true;
        let in_file = |file: &str, line: usize, call: &str| {
            let mut test = test_with_body_calls(call, &[(line, call)]);
            test.file = PathBuf::from(file);
            test.start_line = line - 1;
            test.end_line = line + 1;
            test
        };
        let a = in_file("tests/a.rs", 11, "assert_eq!(score(&[-1, 0, 3]), 1);");
        let b = in_file("tests/b.rs", 41, "assert_eq!(score(&[0, 7]), 1);");
        let gathered = boundary_input(&owner, &probe(ProbeFamily::Predicate, "x > 0"), &[&b, &a]);
        let file_at = |line: usize| {
            gathered
                .activation
                .observed_values
                .iter()
                .find(|fact| fact.line == line && fact.value == "x == 0")
                .and_then(|fact| fact.file.clone())
        };
        assert_eq!(file_at(11), Some(PathBuf::from("tests/a.rs")));
        assert_eq!(file_at(41), Some(PathBuf::from("tests/b.rs")));
    }

    /// A boundary that is not one whole plain decimal literal (`0x10`,
    /// `1e3`, `10u8`) and not a same-file constant stays unresolved: its
    /// leading digits (`0`, `1`, `10`) are not its value.
    #[test]
    fn adaptor_non_decimal_boundary_stays_unresolved() {
        for (owner, expression, call) in [
            (
                "xs.iter().filter(|&&x| x > 0x10).count()",
                "x > 0x10",
                "assert_eq!(score(&[0, 20]), 1);",
            ),
            (
                "xs.iter().filter(|&&x| x > 0x7f).count()",
                "x > 0x7f",
                "assert_eq!(score(&[0, 200]), 1);",
            ),
            (
                "xs.iter().filter(|&&x| x > 1e3).count()",
                "x > 1e3",
                "assert_eq!(score(&[1, 2000]), 1);",
            ),
            (
                "xs.iter().filter(|&&x| x > 10u8).count()",
                "x > 10u8",
                "assert_eq!(score(&[10, 20]), 1);",
            ),
        ] {
            let gathered = adaptor_boundary(owner, expression, &[call]);
            assert!(
                !has_observed_boundary_equality(&gathered.activation),
                "{expression}"
            );
            assert!(missing_values(&gathered).is_empty(), "{expression}");
        }
        // The decimal control on the same shape is observed.
        let decimal = adaptor_boundary(
            "xs.iter().filter(|&&x| x > 16).count()",
            "x > 16",
            &["assert_eq!(score(&[16, 20]), 1);"],
        );
        assert!(has_observed_boundary_equality(&decimal.activation));
    }

    #[test]
    fn adaptor_element_at_the_boundary_is_an_observed_input() {
        let filter = "xs.iter().filter(|&&x| x > 0).count()";
        let gathered =
            adaptor_boundary(filter, "x > 0", &["assert_eq!(score(&[-1, 0, 3, 7]), 2);"]);
        assert_eq!(gathered.unresolved_boundary, None);
        assert!(missing_values(&gathered).is_empty());
        assert!(has_observed_boundary_equality(&gathered.activation));
        assert_equality_facts_name_file(&gathered.activation, "tests/score.rs");
        // `**x` under `|x|` is the same element.
        let deref = adaptor_boundary(
            "xs.iter().filter(|x| **x > 0).count()",
            "**x > 0",
            &["assert_eq!(score(&[0]), 0);"],
        );
        assert!(has_observed_boundary_equality(&deref.activation));
    }

    #[test]
    fn adaptor_elements_off_the_boundary_keep_the_missing_discriminator() {
        let filter = "xs.iter().filter(|&&x| x > 0).count()";
        let off = adaptor_boundary(filter, "x > 0", &["assert_eq!(score(&[3, 7]), 2);"]);
        assert_eq!(off.unresolved_boundary, None);
        assert!(!has_observed_boundary_equality(&off.activation));
        let missing = missing_values(&off);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].0, "x == 0");
        assert!(
            missing[0].1.contains("observed x values: 3, 7"),
            "{}",
            missing[0].1
        );
        // An empty slice never runs the closure: still a missing input.
        let empty = adaptor_boundary(filter, "x > 0", &["assert_eq!(score(&[]), 0);"]);
        let missing = missing_values(&empty);
        assert_eq!(missing.len(), 1);
        assert!(missing[0].1.contains("empty sequence"), "{}", missing[0].1);
    }

    #[test]
    fn adaptor_boundary_with_an_unreadable_call_stays_unresolved() {
        let filter = "xs.iter().filter(|&&x| x > 0).count()";
        for unreadable in [
            "assert_eq!(score(&v), 2);",
            "assert_eq!(score(&vec![0; n]), 0);",
            "assert_eq!(score(&[0, n]), 1);",
            // Two owner calls on one line: the `&v` call must not read the
            // first call's `[0]`.
            "assert_eq!(score(&[0]), score(&v));",
        ] {
            let gathered = adaptor_boundary(
                filter,
                "x > 0",
                &["assert_eq!(score(&[0, 3]), 1);", unreadable],
            );
            assert!(
                gathered.unresolved_boundary.is_some(),
                "{unreadable}: pre-0265 reading expected"
            );
            assert!(
                !has_observed_boundary_equality(&gathered.activation),
                "{unreadable}"
            );
            assert!(missing_values(&gathered).is_empty(), "{unreadable}");
        }
        // The same readable call observes `x == 0` on the admitted shape,
        // and nothing outside it: a short-circuit `&&` body, and `map` +
        // `count`, which ignores the closure value.
        let observed = |owner: &str| {
            has_observed_boundary_equality(
                &adaptor_boundary(owner, "x > 0", &["assert_eq!(score(&[0]), 0);"]).activation,
            )
        };
        assert!(observed(filter));
        assert!(!observed("xs.iter().filter(|&&x| x > 0 && x < 9).count()"));
        assert!(!observed("xs.iter().map(|&x| x > 0).count()"));
    }

    #[test]
    fn adaptor_short_circuit_counts_a_boundary_element_only_when_it_decides() {
        let any = "xs.iter().any(|&d| d > 30)";
        // `any` stops at 31: 30 never decides the result.
        let stopped = adaptor_boundary(any, "d > 30", &["assert!(score(&[31, 30]));"]);
        assert!(!has_observed_boundary_equality(&stopped.activation));
        let missing = missing_values(&stopped);
        assert_eq!(missing.len(), 1);
        assert!(missing[0].1.contains("never decides"), "{}", missing[0].1);
        // Every other element is false, so 30 decides.
        let decides = adaptor_boundary(any, "d > 30", &["assert!(!score(&[30, 2]));"]);
        assert!(has_observed_boundary_equality(&decides.activation));
        // `all` stops at the first false element.
        let all = "xs.iter().all(|&d| d > 30)";
        let after_false = adaptor_boundary(all, "d > 30", &["assert!(!score(&[2, 30]));"]);
        assert!(!has_observed_boundary_equality(&after_false.activation));
        let decides = adaptor_boundary(all, "d > 30", &["assert!(!score(&[40, 30]));"]);
        assert!(has_observed_boundary_equality(&decides.activation));
    }

    #[test]
    fn owner_result_field_read_after_a_multibyte_character_does_not_panic() {
        let assertion = "assert_eq!(\n    \"before with spaces/前\".len() , r.total)";
        // The read follows a multi-byte character; it must classify, not panic.
        let _ = reads_owner_result_field(assertion, assertion, ".total", "price");
        let tight = "assert_eq!(前.total, 1)";
        let _ = reads_owner_result_field(tight, tight, ".total", "price");
    }

    #[test]
    fn unicode_identifier_boundaries_on_the_owner_result_read_path() {
        let reads = |body: &str, assertion: &str| {
            reads_owner_result_field(body, assertion, ".total", "price")
        };
        // A Unicode-prefixed name is one identifier: `前r` is not `r`.
        let unrelated = "let r = price();
 let 前r = Quote { total: 7 };
 let _ = r;";
        assert!(!reads(unrelated, "assert_eq!(前r.total, 7);"));
        assert!(!reads(unrelated, "assert_eq!(r前.total, 7);"));
        // The same shape in ASCII is the control.
        let ascii = "let r = price();
 let q = Quote { total: 7 };
 let _ = r;";
        assert!(!reads(ascii, "assert_eq!(q.total, 7);"));
        // A Unicode-named receiver bound from the owner credits like ASCII.
        let bound = "let 前r = price();";
        assert!(reads(bound, "assert_eq!(前r.total, 101);"));
        assert!(reads("let r = price();", "assert_eq!(r.total, 101);"));
        // `let` boundary and mention checks use the same identifier rule.
        assert!(!reads("let 前r = price();", "assert_eq!(r.total, 101);"));
        assert!(!reads("let r前 = price();", "assert_eq!(r.total, 101);"));
        // CJK adjacent text does not panic.
        let cjk = "assert_eq!(\"前\".len() + 後.total, 1)";
        let _ = reads(cjk, cjk);
    }

    #[test]
    fn every_mention_but_a_header_or_plain_use_path_is_unread() {
        for (source, count) in [
            ("use crate::add as push_big;", 1),
            ("use crate::{add as push_big, other};", 1),
            ("pub static BIG: fn(&mut Vec<u32>, u32) = add;", 1),
            ("pub const OPS: [fn(&mut Vec<u32>, u32); 1] = [add];", 1),
            ("fn t() { apply(&mut v, add); }", 1),
            ("fn t() { let f = add; }", 1),
            ("fn t() { xs.iter().map(Self::add); }", 1),
            ("fn drop(&mut self) { add(&mut self.0, 20); }", 1),
            ("fn t() { add(&mut v, 4); crate::add (&mut v, 5); }", 2),
            ("use crate::add;", 0),
            ("use crate::{add, other};\nuse std::fmt;", 0),
            ("pub fn add(v: &mut Vec<u32>, x: u32) {}", 0),
            (
                "fn t() { adder(1); add_all(); } // add(v, 1) as push_big",
                0,
            ),
            ("fn t() { let s = \"add(v, 20)\"; }", 0),
            ("#[test]\nfn add() {}", 0),
        ] {
            assert_eq!(unread_mentions(source, "add"), count, "{source}");
        }
    }

    #[test]
    fn a_receiver_call_mutates_only_a_mut_parameter() {
        // #9197: `x.add_assign(5)` changes a `mut` parameter in place, so the
        // name no longer holds the test's input; on an immutable parameter the
        // same shape (`x.abs()`, `x.min(3)`) is a read and keeps the credit.
        // This is the pin for the `receiver_call` guard: it fails with the guard
        // disabled. (Publicly a `mut x` parameter is already unmapped, so the
        // guard is defense-in-depth should `mut` parameters become mappable.)
        let credited = |signature: &str, prelude: &str| {
            let owner = function(&format!(
                "pub fn thr({signature}) -> bool {{\n{prelude}\n    x > 102\n}}"
            ));
            let parameters = vec!["x".to_string()];
            let line = 2 + prelude.lines().count();
            credited_parameter(&owner, &parameters, "x", &Some("x".to_string()), line).is_some()
        };
        for prelude in [
            "    x.add_assign(5);",
            "    x .add_assign (5);",
            "    x\n        .add_assign(5);",
            "    x.saturating_add_assign::<i32>(5);",
        ] {
            assert!(!credited("mut x: i32", prelude), "{prelude}");
            assert!(!credited("mut  x : i32", prelude), "{prelude}");
            // Not mutable: the call cannot change the parameter.
            assert!(credited("x: i32", prelude), "{prelude}");
        }
        for prelude in [
            "    let _ = x.abs();",
            "    let _ = x.min(3);",
            "    let _ = self.x.add(1);",
        ] {
            assert!(credited("x: i32", prelude), "{prelude}");
        }
        // A `mut` parameter read by a method that cannot be a mutation is
        // still declined (fail-closed: the scan does not know the method).
        assert!(!credited("mut x: i32", "    let _ = x.abs();"));
        // A different `mut` parameter does not make `x` mutable.
        assert!(credited("mut y: i32, x: i32", "    x.add_assign(5);"));
    }

    #[test]
    fn a_rebound_or_mutated_parameter_is_not_the_compared_value() {
        // #9197: the operand name matches the parameter, but the owner
        // rebinds or mutates it before line 3, so no input row is its value.
        let rebound = |prelude: &str| {
            let owner = function(&format!(
                "pub fn thr(x: i32) -> bool {{\n{prelude}\n    x > 102\n}}"
            ));
            let parameters = function_parameters(&owner);
            let line = 2 + prelude.lines().count();
            credited_parameter(&owner, &parameters, "x", &Some("x".to_string()), line)
        };
        for prelude in [
            "    let x = x * 2;",
            "    let mut x = x;",
            "    x += 5;",
            "    x = x + 5;",
            "    for x in 0..3 { let _ = x; }",
            "    let (x, _) = (x + 5, 0);",
            "    if let Some(x) = Some(1) { let _ = x; }",
            "    let _ = Some(1).map(|x| x + 5);",
            "    let _ = match Some(1) { Some(x) => x, None => 0 };",
            "    let _ = matches!(Some(1), Some(x) if x > 0);",
            "    let _ = foo(&mut x);",
            "    let _ = match Some(1) { Some(x) if x > 0 => x, _ => 0 };",
            "    (x, y) = (y, x);",
            "    match y {\n        0 => a + 1,\n        x => 1,\n    };",
            "    match y {\n        0 => -1,\n        x => 1,\n    };",
            "    match y {\n        0 => a * b,\n        x => 1,\n    };",
            "    match y {\n        0 => !a,\n        x => 1,\n    };",
            "    match y {\n        0 => a < b,\n        x => 1,\n    };",
            "    match y {\n        0 => a == b,\n        x => 1,\n    };",
            "    match y {\n        0 => f(a)?,\n        x => 1,\n    };",
            "    match y {\n        0 => a.b,\n        x => 1,\n    };",
            "    match y {\n        0 => 1.5,\n        x => 1,\n    };",
            "    match y {\n        0 => 1_u8..2,\n        x => 1,\n    };",
            "    match y {\n        0 => vec![1],\n        x => 1,\n    };",
            "    match y {\n        0 => return,\n        x => 1,\n    };",
            "    match y {\n        0 => if a { 1 } else { 2 },\n        x => 1,\n    };",
            "    match y {\n        0 => 5 - 1,\n        x => 1,\n    };",
            "    match y {\n        0 => match z {\n            Z => 1,\n            _ => 2,\n        },\n        x => 1,\n    };",
            "    match y {\n        0 => match z { Z => 1, _ => 2 },\n        x => 1,\n    };",
            "    match y {\n        0 => a + 1\n        ,\n        x => 1,\n    };",
            "    match y {\n        Some(x) if x == 3 =>",
            "    match y {\n        Some(x) if x >= 3 =>",
            "    match y {\n        Some(\n            x\n        ) if y != 3 =>",
            "    match y {\n        (a, x) if a == 1 =>",
            "    match y {\n        Some(x)\n            if a == 1 =>",
            "    match y {\n        x @ 1..=5 =>",
            "    match y {\n        Some(x @ 1..=5) =>",
            "    match y {\n        S { f: x } =>",
            "    match y {\n        S { x } =>",
            "    match y {\n        S { x, .. } =>",
            "    match y {\n        Foo::Bar { x: 1, y: x } =>",
            "    match y {\n        Or(x)\n            if x == 3 =>",
            "    match y {\n        A => 1,\n        Some(x) if foo(x, 1) =>",
            "    match y {\n        A => { 1 }\n        x =>",
            "    let _ = x;\n    match (y, 0) {\n        (\n            x,\n            _\n        )\n        => {",
            "    let _ = x;\n    match [y, 0] {\n        [\n            x,\n            _\n        ]\n        => {",
            "    let _q = b'\"';\n    let mut x = x;\n    x += 5;",
            "    let _ = match y {\n        x\n        => {\n            x > 101\n        }\n    };",
            "    let _q = '\"';\n    let x = x + 5;",
            "    [x, ..] = [1, 2];",
            "    let _ = match x { 0 => 1, _ => 2 };\n    let _ = match o {\n        x => x > 101,\n    };",
        ] {
            assert_eq!(rebound(prelude), None, "{prelude}");
        }
        // Controls: unrelated names, fields, comparisons and a path segment
        // do not decline the parameter.
        for prelude in [
            // A bare first-arm binder of the scrutinee's own name binds the same value.
            "    let _ = match x {\n        x if 0 > x => -1,\n        _ => 1,\n    };",
            "    let y = 7;",
            "    let point = (1, 2);\n    let _ = point.0 <= 3 && x <= 3;",
            "    let _ = self.x;",
            "    let _ = m::x();",
            "    let _ = x == 3;",
            "    let _ = Foo { x: x };",
            "    let _ = x >= y;",
            "    match y {\n        _ => x + 1,\n    };",
            "    match y {\n        0 => a + 1,\n        _ => x * 2,\n    };",
            "    match y {\n        0 => a,\n        _ => foo(a, x),\n    };",
            "    match y {\n        Some(v) if v > x =>",
            "    match y {\n        Some(v) if foo(x, 1) =>",
            "    match y {\n        A => x,\n        B =>",
            "    match y {\n        A => foo(x, 1),\n        B =>",
            "    match y {\n        A => {\n            x\n        }\n        B if y =>",
            "    let _ = match o {\n        Some(v) => x\n            + v,\n        None => 0,\n    };",
            "    let _s = \"let x = 1;\"; // let x = 2",
            "    let _ = match x { 0 => 1, _ => 2 };",
            "    let _ = match o { Some(v) => x, None => 0 };",
            "    let _ = match o {\n        Some(v) => x + v,\n        None => x,\n    };",
        ] {
            assert_eq!(rebound(prelude), Some("x".to_string()), "{prelude}");
        }
        // A rebinding after the compared line is not before it.
        let later = function("pub fn thr(x: i32) -> bool {\n    x > 102\n    let x = 1;\n}");
        let parameters = function_parameters(&later);
        assert_eq!(
            credited_parameter(&later, &parameters, "x", &Some("x".to_string()), 2),
            Some("x".to_string())
        );
    }

    #[test]
    fn rebound_answers_are_reused_per_requested_name_set() {
        // #10977: the whole-index rebound scan is memoized per
        // requested name set, so repeated probes of one analysis share
        // the first scan instead of walking the corpus per probe.
        use crate::analysis::classify::macro_names_rebound;
        let mut index = crate::analysis::rust_index::RustIndex::default();
        for (number, source) in [
            "pub fn score(amount: i32) -> bool {\n    amount > 10\n}\n",
            "#[test]\nfn score_boundary() {\n    assert!(score(20));\n    assert!(!score(5));\n}\n",
        ]
        .iter()
        .enumerate()
        {
            index.insert_file_only(
                PathBuf::from(format!("src/file{number}.rs")),
                crate::analysis::facts::FileFacts {
                    path: PathBuf::from(format!("src/file{number}.rs")),
                    source: (*source).into(),
                    ..Default::default()
                },
            );
        }
        let scans = || index.call_identity_memos.rebound_scan_count();
        assert_eq!(scans(), 0);
        // The first query scans; repeats, probe-scale repeats and a
        // reordered spelling of the same set all reuse the one scan.
        let rebound = ["assert", "assert_eq", "assert_ne"];
        assert!(!macro_names_rebound(&index, &rebound));
        assert_eq!(scans(), 1);
        for _ in 0..8 {
            assert!(!macro_names_rebound(&index, &rebound));
        }
        assert!(!macro_names_rebound(
            &index,
            &["assert_ne", "assert_eq", "assert"]
        ));
        assert_eq!(scans(), 1, "repeated probes must not rescan");
        // A different requested set is its own entry: one more scan,
        // then reuse again.
        assert!(!macro_names_rebound(
            &index,
            &["assert", "assert_eq", "assert_ne", "println"]
        ));
        assert_eq!(scans(), 2);
        assert!(!macro_names_rebound(
            &index,
            &["println", "assert_ne", "assert_eq", "assert"]
        ));
        assert_eq!(scans(), 2);
    }

    #[test]
    fn rebound_memo_keeps_binding_detection_behavior() {
        // #10977: the memoized answer reports the same binding a fresh
        // scan would: a `macro_rules!` rebinding the name is rebound,
        // and replacing the file on the same index (a rebuilt analysis)
        // clears the memo and recomputes.
        use crate::analysis::classify::macro_names_rebound;
        let mut index = crate::analysis::rust_index::RustIndex::default();
        let insert = |index: &mut crate::analysis::rust_index::RustIndex, source: &str| {
            index.insert_file_only(
                PathBuf::from("src/lib.rs"),
                crate::analysis::facts::FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: source.into(),
                    ..Default::default()
                },
            );
        };
        insert(&mut index, "macro_rules! assert {\n    () => {};\n}\n");
        assert!(macro_names_rebound(&index, &["assert"]));
        assert!(macro_names_rebound(&index, &["assert"]));
        assert_eq!(index.call_identity_memos.rebound_scan_count(), 1);
        // Replacing the file clears the memo, so the same index recomputes
        // instead of serving the rebound answer for the clean sources.
        // The counter reaching 1 proves the clear reset the memo (a stale
        // entry would skip the scan and stay at 0); the clean `false` value
        // proves the post-replacement query recomputed on the new sources
        // (a stale entry would still answer `true`). The repeat query then
        // proves reuse-after-recompute holds at 1. The clean-index control
        // in the reuse test above reads the same macro-free shape as
        // unbound, fixing the expected value.
        insert(&mut index, "pub fn score() -> bool {\n    1 > 0\n}\n");
        assert!(!macro_names_rebound(&index, &["assert"]));
        assert_eq!(index.call_identity_memos.rebound_scan_count(), 1);
        assert!(!macro_names_rebound(&index, &["assert"]));
        assert_eq!(index.call_identity_memos.rebound_scan_count(), 1);
    }
}
