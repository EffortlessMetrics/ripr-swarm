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
use crate::analysis::seams::RepoSeam;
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
    let settled = settled_owner_call_views(owner_fn, related_tests, index);
    let settled_refs = settled.iter().map(AsRef::as_ref).collect::<Vec<_>>();
    let related_tests = settled_refs.as_slice();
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

/// #19638: each related test as the activation readers see it. For an owner
/// declared in an `impl` or `trait` block, a captured call of the owner's
/// name counts as an owner call only where every spelling of that name on its
/// line settles on the owner
/// ([`text_calls_only_owner`](super::call_identity::text_calls_only_owner):
/// a method call, or a type path that names the owner's self type). A bare `check(10)` of the test file's own `fn check`,
/// or `L::check(10)` on another type, names another function, so its
/// arguments are no input of the owner. Such calls are dropped from that
/// test's view; a test with none is borrowed unchanged. Free and local owners
/// keep today's reading (their bare and module-qualified spellings have their
/// own identity rules), as does an owner whose container is not established.
fn settled_owner_call_views<'t>(
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&'t TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<std::borrow::Cow<'t, TestSummary>> {
    use crate::analysis::facts::FunctionContainer;
    let owner = owner_fn.filter(|owner| {
        !owner.name.is_empty()
            && matches!(
                owner.item.container,
                FunctionContainer::Inherent { .. }
                    | FunctionContainer::TraitImpl { .. }
                    | FunctionContainer::Trait { .. }
            )
    });
    related_tests
        .iter()
        .map(|&test| {
            let Some(owner) = owner else {
                return std::borrow::Cow::Borrowed(test);
            };
            let unsettled = |call: &crate::analysis::facts::CallFact| {
                call.name == owner.name
                    && (!super::call_identity::text_calls_only_owner(
                        index, owner, test, &call.text,
                    ) || super::related_tests::method_calls_name_a_rival_receiver(
                        index, owner, &call.text,
                    ))
            };
            // #19634: a test whose every owner-named call goes through one
            // renaming import of the owner's type reads as its spelled twin.
            if !test.body_calls().any(unsettled)
                || super::call_identity::renamed_type_call_names_owner(index, owner, test)
            {
                return std::borrow::Cow::Borrowed(test);
            }
            let mut view = test.clone();
            view.calls = crate::analysis::facts::SharedFactSlice::from_vec(
                test.calls
                    .iter()
                    .filter(|call| {
                        !(test.start_line..=test.end_line).contains(&call.line) || !unsettled(call)
                    })
                    .cloned()
                    .collect(),
            );
            std::borrow::Cow::Owned(view)
        })
        .collect()
}

/// #19595: the lines of `test`'s assertions that follow a root statement that
/// unconditionally ends the run (a `panic!`, an exit, an exiting helper),
/// among those `wanted` selects. A line that also holds an assertion the test
/// does run is not one. An assertion a branch, loop or closure may skip is
/// not read: whether it runs depends on a value ripr does not evaluate.
fn unreached_assertion_lines(
    test: &TestSummary,
    pin_syntax: &super::owner_pin::OwnerPinSyntax,
    index: &crate::analysis::rust_index::RustIndex,
    wanted: impl Fn(usize) -> bool,
) -> std::collections::BTreeSet<usize> {
    let lines: std::collections::BTreeSet<usize> = test
        .assertions
        .iter()
        .map(|assertion| assertion.line)
        .filter(|line| (test.start_line..=test.end_line).contains(line) && wanted(*line))
        .collect();
    lines
        .into_iter()
        .filter(|line| {
            test.assertions
                .iter()
                .filter(|assertion| assertion.line == *line)
                .all(|assertion| {
                    pin_syntax.assertion_follows_unconditional_exit(test, assertion, index)
                })
        })
        .collect()
}

/// #20277: whether the one owner call `assertion_text` compares (or, #23526,
/// matches against a pattern) is shown,
/// by its literal arguments, to leave `owner` through an earlier return or
/// an untaken branch before any code on `line` runs. Such a call returns a
/// value the changed line never produced, so the assertion's pin cannot
/// observe that line. `false` whenever the call, its arguments or the
/// owner's control flow is not read.
pub(in crate::analysis) fn assertion_call_leaves_before_line(
    owner: &FunctionSummary,
    line: usize,
    test: &TestSummary,
    assertion_text: &str,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let qualified = super::own_crate_qualified_owner_path(index, test, owner);
    // #23526: a `matches!` pin reads one call too, as its scrutinee.
    let Some(arguments) = crate::analysis::test_grip_evidence::compared_owner_call_arguments(
        owner,
        assertion_text,
        qualified.as_deref(),
        test,
    )
    .or_else(|| {
        crate::analysis::test_grip_evidence::matched_owner_call_arguments(
            owner,
            assertion_text,
            qualified.as_deref(),
            test,
        )
    }) else {
        return false;
    };
    let owner_source = index
        .files()
        .get(&owner.file)
        .map(|facts| &*facts.data().source);
    earlier_exit::call_leaves_before_line(
        owner,
        owner_source,
        line,
        (&arguments, &test.file),
        &index.member_crates,
    )
}

/// #23587: whether a call of `owner` with these arguments, `None` where not
/// known, is shown to run the code that starts on `line`.
pub(in crate::analysis) fn owner_call_surely_reaches_line(
    owner: &FunctionSummary,
    line: usize,
    test: &TestSummary,
    arguments: &[Option<String>],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let owner_source = index
        .files()
        .get(&owner.file)
        .map(|facts| &*facts.data().source);
    earlier_exit::call_surely_reaches_line(
        owner,
        owner_source,
        line,
        (arguments, &test.file),
        &index.member_crates,
    )
}

/// #23587: whether a result of `expected` shows `owner` ran the returned
/// value on `line`.
pub(in crate::analysis) fn owner_result_comes_from_line(
    owner: &FunctionSummary,
    line: usize,
    expected: &str,
) -> bool {
    earlier_exit::result_comes_from_line(owner, line, expected)
}

/// #23587: what keeps the code on `line` of `owner` from being read at all.
pub(in crate::analysis) fn owner_line_gate(owner: &FunctionSummary, line: usize) -> LineGate {
    earlier_exit::line_gate(owner, line)
}

/// #23587: whether `name` is a macro this reading takes to fall through.
pub(in crate::analysis) fn is_falls_through_macro_name(name: &str) -> bool {
    earlier_exit::FALLS_THROUGH_MACROS.contains(&name)
}

/// #23587: the macros a function body invokes.
pub(in crate::analysis) fn owner_invoked_macros(
    text: &str,
) -> Option<Vec<earlier_exit::InvokedMacro>> {
    earlier_exit::invoked_macros(text)
}

/// #23587: whether `source` renames an `extern crate` to `name`.
pub(in crate::analysis) fn file_renames_extern_crate(source: &str, name: &str) -> bool {
    earlier_exit::renames_extern_crate(source, name)
}

/// #23587: how the owner's module scope may bind the crate name `name`.
pub(in crate::analysis) fn owner_module_binding(
    source: &str,
    owner: &FunctionSummary,
    name: &str,
) -> Option<earlier_exit::ScopeBinding> {
    earlier_exit::owner_scope_binding(source, owner, name)
}

/// #23587: whether `source` binds `name` to something of its own.
pub(in crate::analysis) fn file_rebinds_crate_name(source: &str, name: &str) -> bool {
    earlier_exit::rebinds_crate_name(source, name)
}

pub(in crate::analysis) use earlier_exit::LineGate;

/// `test` as [`reached_test_views`] read it: its view when it has one.
pub(in crate::analysis) fn reached_view_of<'a>(
    tests: &[&'a TestSummary],
    views: &'a [Option<TestSummary>],
    test: &'a TestSummary,
) -> &'a TestSummary {
    tests
        .iter()
        .position(|candidate| std::ptr::eq(*candidate, test))
        .and_then(|at| views.get(at)?.as_ref())
        .unwrap_or(test)
}

/// #19595: each test as the activation and infect stages should read it,
/// `None` when it is unchanged. The facts read the whole test text, so a
/// boundary literal pinned in an assertion after an unconditional exit (a
/// `panic!`, a process exit, an exiting helper) would stand for an input the
/// test never feeds. That assertion is
/// removed from the view's assertions, blanked in its body, and its calls and
/// literals are dropped. A test whose unreached assertion cannot be told
/// apart in the body (the same text twice) is kept whole.
pub(in crate::analysis) fn reached_test_views(
    tests: &[&TestSummary],
    pin_syntax: &super::owner_pin::OwnerPinSyntax,
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<Option<TestSummary>> {
    tests
        .iter()
        .map(|test| {
            let lines = unreached_assertion_lines(test, pin_syntax, index, |_| true);
            if lines.is_empty() {
                return None;
            }
            let mut body = test.body.as_str().to_string();
            let mut kept = Vec::new();
            for assertion in &test.assertions {
                if !lines.contains(&assertion.line) {
                    kept.push(assertion.clone());
                    continue;
                }
                if body.matches(assertion.text.as_str()).count() != 1 {
                    return None;
                }
                let blank: String = assertion
                    .text
                    .chars()
                    .map(|ch| if ch == '\n' { '\n' } else { ' ' })
                    .collect();
                body = body.replacen(assertion.text.as_str(), &blank, 1);
            }
            let mut view = (**test).clone();
            view.body = crate::analysis::facts::SourceText::owned(body);
            view.assertions = kept;
            view.calls = crate::analysis::facts::SharedFactSlice::from_vec(
                test.calls
                    .iter()
                    .filter(|call| !lines.contains(&call.line))
                    .cloned()
                    .collect(),
            );
            view.literals = crate::analysis::facts::SharedFactSlice::from_vec(
                test.literals
                    .iter()
                    .filter(|literal| !lines.contains(&literal.line))
                    .cloned()
                    .collect(),
            );
            Some(view)
        })
        .collect()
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
/// A repeated name alone does not establish that two receivers have the same
/// type, so a method's further calls count only on the same receiver (#22962).
fn owner_call_argument_rows(text: &str, name: &str, free_owner: bool) -> Vec<Vec<String>> {
    if !free_owner {
        let mut rows: Vec<_> = call_arguments(text, name).into_iter().collect();
        rows.extend(further_method_call_rows(text, name));
        return rows;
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

/// #17961: the parts of `argument` that carry `parameter`'s input values:
/// the read fields' initializers when it is a record literal the owner
/// reads only through named fields, else the whole argument.
fn record_field_parts(
    owner: Option<&FunctionSummary>,
    parameter: &str,
    argument: &str,
) -> Vec<String> {
    owner
        .and_then(|owner| parameter_fields_read(owner, parameter))
        .and_then(|fields| record_argument_fields(argument, &fields))
        .unwrap_or_else(|| vec![argument.to_string()])
}

/// #16114: the initializer a record literal `argument` writes for
/// `parameter.field`, when `owner` reads `parameter` only through named
/// fields, `field` is one of them, and the literal writes it explicitly (no
/// `..base` spread). Fail-closed: any other shape gives `None`.
pub(in crate::analysis) fn record_field_argument(
    owner: &FunctionSummary,
    parameter: &str,
    field: &str,
    argument: &str,
) -> Option<String> {
    let read = parameter_fields_read(owner, parameter)?;
    if !read.contains(field) {
        return None;
    }
    let only = std::iter::once(field.to_string()).collect();
    let mut values = record_argument_fields(argument, &only)?;
    (values.len() == 1).then(|| values.remove(0))
}

/// #17961: the fields of `parameter` that `owner`'s body reads, when it
/// reads the parameter only as `parameter.field`. Any other use (passed on,
/// matched, borrowed whole, a shorthand `W { p }` field, named inside a
/// macro's tokens) or no field read at all gives `None`, and the argument keeps all
/// its values.
/// Whether `field` may be written rather than only read: after unwrapping
/// parentheses, indexing and nested field access, the place is the target of
/// an assignment or compound assignment, is borrowed `&mut`, or is the
/// receiver of a method call (which may take `&mut self`, `add_assign`).
/// Fail-closed: a read-only method receiver (`p.age.max(3)`) counts too.
fn field_is_written(field: &ra_ap_syntax::ast::FieldExpr) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let mut place = field.syntax().clone();
    loop {
        let Some(parent) = place.parent() else {
            return false;
        };
        let wraps_place = ast::ParenExpr::cast(parent.clone()).is_some()
            || ast::IndexExpr::cast(parent.clone())
                .and_then(|index| index.base())
                .is_some_and(|base| base.syntax() == &place)
            || ast::FieldExpr::cast(parent.clone())
                .and_then(|outer| outer.expr())
                .is_some_and(|base| base.syntax() == &place);
        if wraps_place {
            place = parent;
            continue;
        }
        if let Some(binary) = ast::BinExpr::cast(parent.clone()) {
            return binary.lhs().is_some_and(|lhs| lhs.syntax() == &place)
                && matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. }));
        }
        if let Some(call) = ast::MethodCallExpr::cast(parent.clone()) {
            return call
                .receiver()
                .is_some_and(|receiver| receiver.syntax() == &place);
        }
        return ast::RefExpr::cast(parent).is_some_and(|reference| reference.mut_token().is_some());
    }
}

fn parameter_fields_read(
    owner: &FunctionSummary,
    parameter: &str,
) -> Option<std::collections::BTreeSet<String>> {
    use ra_ap_syntax::{AstNode, ast};
    let parse = crate::analysis::syntax::parse_clean_source_file(&owner.body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body = function.body()?;
    let mut fields = std::collections::BTreeSet::new();
    for node in body.syntax().descendants() {
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            let tokens = call
                .token_tree()
                .map(|tree| tree.syntax().text().to_string())
                .unwrap_or_default();
            if super::reveal::contains_as_whole_word(&tokens, parameter) {
                return None;
            }
            continue;
        }
        let Some(path) = ast::PathExpr::cast(node) else {
            continue;
        };
        let Some(path_inner) = path.path() else {
            continue;
        };
        if path_inner.qualifier().is_some()
            || path_inner
                .segment()
                .and_then(|segment| segment.name_ref())
                .is_none_or(|name| name.text().trim_start_matches("r#") != parameter)
        {
            continue;
        }
        let field_expr = path
            .syntax()
            .parent()
            .and_then(ast::FieldExpr::cast)
            .filter(|field| {
                field
                    .expr()
                    .is_some_and(|expr| expr.syntax() == path.syntax())
            })?;
        // #16114 review: a field the owner writes (`p.age = 30;`,
        // `p.age += 1`) or lends mutably (`&mut p.age`) no longer carries the
        // argument's value, so the argument's initializer is not its input.
        if field_is_written(&field_expr) {
            return None;
        }
        let field = field_expr.name_ref()?;
        fields.insert(field.text().trim_start_matches("r#").to_string());
    }
    // No field read seen (a destructured or unused parameter) says nothing
    // about which values reach the owner: keep the whole argument.
    if fields.is_empty() {
        return None;
    }
    Some(fields)
}

/// #17961: the initializer texts of the fields in `read` when `argument` is a
/// record literal (`&P { age: 40, score: 18 }` -> `40` for `{age}`), a
/// shorthand field giving its name. `None` when it is not one, when it has
/// a `..base` spread (a read field's value may come from the base, which
/// this text does not show), or when a read field has no written
/// initializer.
pub(super) fn record_argument_fields(
    argument: &str,
    read: &std::collections::BTreeSet<String>,
) -> Option<Vec<String>> {
    use ra_ap_syntax::{AstNode, ast};
    let mut expr = super::owner_value_sink::parse_expression(argument.trim())?;
    while let ast::Expr::RefExpr(reference) = &expr {
        expr = reference.expr()?;
    }
    let ast::Expr::RecordExpr(record) = expr else {
        return None;
    };
    let list = record.record_expr_field_list()?;
    if list.spread().is_some() || list.dotdot_token().is_some() {
        return None;
    }
    let mut written = std::collections::BTreeSet::new();
    let mut values = Vec::new();
    for field in list.fields() {
        let Some(name) = field.field_name() else {
            continue;
        };
        let name = name.text().trim_start_matches("r#").to_string();
        if !read.contains(&name) {
            continue;
        }
        values.push(match field.expr() {
            Some(value) => value.syntax().text().to_string(),
            None => name.clone(),
        });
        written.insert(name);
    }
    // Every read field must carry its own written value; otherwise keep the
    // whole argument rather than drop an input that does reach the owner.
    if !read.is_subset(&written) {
        return None;
    }
    Some(values)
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
                // #17961: a record literal passed to a parameter the owner
                // reads only through named fields carries just those
                // fields' values (`score: 18` is no input of `p.age > 18`).
                let parts = match parameters.get(idx) {
                    Some(parameter) => record_field_parts(owner_fn, parameter, argument),
                    None => vec![argument.to_string()],
                };
                for value in parts
                    .iter()
                    .flat_map(|part| owner_row_argument_values(test, part, false, scope))
                {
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

    // Groups still open inside a multi-line array passed to an opaque call
    // (`check_all(&[` ... `]);`): its rows feed that call, not the owner.
    let mut opaque_span = 0isize;
    for (offset, line) in test.body.lines().enumerate() {
        let line_number = test.start_line + offset;
        let trimmed = line.trim();
        let in_opaque_array = if opaque_span > 0 {
            opaque_span = (opaque_span + net_open_groups(trimmed)).max(0);
            true
        } else if trimmed.contains('[') && scan_row_arrays(trimmed).opens_opaque_array {
            opaque_span = net_open_groups(trimmed).max(0);
            true
        } else {
            false
        };
        if !in_opaque_array && looks_like_table_row(trimmed) {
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

/// Provenance marker of a [`receiver_constructor_boundary_facts`] row; same-test
/// pairing reads it to admit the call the row was read from (#17810, #20375).
pub(in crate::analysis::classify) const RECEIVER_CONSTRUCTOR_MARKER: &str =
    " | receiver constructor stores ";

/// #17810, #20375: a predicate over a field of the receiver (`self.0 == 0` in
/// `fn is_zero(&self)`, `n > self.limit`) is reached by the value the test's
/// receiver stores in that field (`ByteSize::b(0).is_zero()`,
/// `Quota { limit: 2 }.over(2)`). The receiver is the owner's input here, not an
/// argument, so no argument row carries it.
///
/// Fail closed: the owner is an inherent method taking `self` or `&self`; one
/// side of the comparison is exactly a field of `self`. The other is a plain
/// decimal literal, a constant the owner's file declares once with a plain
/// integer value (#9637), or one of the owner's integer parameters, whose
/// argument every call gives as a plain integer. The stored value is read only
/// by the shared receiver-value authority: a tuple field from a same-crate tuple
/// struct declared once or its unique `const fn` constructor, a field of a struct
/// of the owner's file through [`super::helper_transfer::RecordType`]. The receiver is written in the
/// call or bound by one immutable `let`. The comparison (`==`, or since #9637 any
/// of `!=`, `<`, `<=`, `>`, `>=` whose pre-edit form answers differently at
/// equality) must be the owner's whole body, because the generic diversion rule
/// declines a one-line owner. A constructor that transforms the argument is
/// evaluated, so `kib(1)` stores `1024` and credits only a `1024` boundary. A fact
/// is recorded only when the stored value equals the boundary exactly, and only
/// for a line that carries exactly one owner call: a second owner call on the
/// same physical line (two assertions, `a || b`) cannot be told apart from the
/// first, so the line is refused.
fn receiver_constructor_boundary_facts(
    owner: &FunctionSummary,
    left: &str,
    right: &str,
    before: Option<&str>,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<ValueFact> {
    let stored_field = |text: &str| {
        text.trim()
            .strip_prefix("self.")
            .filter(|field| {
                !field.is_empty()
                    && field.chars().all(|ch| {
                        crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_'
                    })
            })
            .map(str::to_string)
    };
    let (field, boundary) = match (stored_field(left), stored_field(right)) {
        (Some(field), None) => (field, right.trim()),
        (None, Some(field)) => (field, left.trim()),
        _ => return Vec::new(),
    };
    let field = field.as_str();
    let tuple_field = field.chars().all(|ch| ch.is_ascii_digit());
    let Some(boundary) = ReceiverBoundary::read(owner, boundary, index) else {
        return Vec::new();
    };
    // The comparison is the owner's whole body: no earlier branch, return or
    // `?` can take a receiver away from it.
    let masked_body = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let compact = |text: &str| text.split_whitespace().collect::<String>();
    let Some(inner) = masked_body
        .split_once('{')
        .and_then(|(_, rest)| rest.trim_end().strip_suffix('}'))
        .map(compact)
    else {
        return Vec::new();
    };
    let (left_compact, right_compact) = (compact(left), compact(right));
    let Some(holds_at_boundary) =
        comparison_holds_at_equality(&inner, &left_compact, &right_compact)
    else {
        return Vec::new();
    };
    // #9637: the stored value sits exactly on the boundary, so it tells the
    // old comparison from the new one only when exactly one of them holds at
    // equality (`>` against `>=`, `==` against `!=`). A relational comparison
    // therefore needs its pre-edit text, over the same two operands; an
    // equality keeps the #17810 reading when no such text is known, and is
    // refused when the known old comparison held at equality too (`>= 0` to
    // `== 0`).
    let old_holds = before.and_then(|before| {
        let masked = crate::analysis::language::mask_rust_comments_and_strings(before);
        let old = compact(&masked);
        let old = old.rsplit_once('{').map_or(old.as_str(), |(_, body)| body);
        let old = old.strip_suffix('}').unwrap_or(old);
        let old = old.strip_suffix(';').unwrap_or(old);
        comparison_holds_at_equality(old, &left_compact, &right_compact)
    });
    let equality = inner.contains("==");
    match old_holds {
        Some(old_holds) if old_holds == holds_at_boundary => return Vec::new(),
        None if !equality || !tuple_field || boundary.is_parameter() => return Vec::new(),
        _ => {}
    }
    let plain_self = signature_parameter_texts(owner)
        .first()
        .is_some_and(|first| matches!(first.trim(), "self" | "&self"));
    if !owner.item.has_self_param || !plain_self {
        return Vec::new();
    }
    let crate::analysis::facts::FunctionContainer::Inherent { self_ty } = &owner.item.container
    else {
        return Vec::new();
    };
    let record = super::helper_transfer::RecordType::read(index, &owner.file, self_ty, field);
    if record.is_none() && !tuple_field {
        return Vec::new();
    }
    let mut facts = Vec::new();
    for test in related_tests {
        let let_bound = |name: &str| {
            crate::analysis::value_resolution::test_let_initializer(&test.body, name)
                .filter(|_| let_governs_every_use(&test.body, name))
        };
        let binding = |name: &str| super::helper_transfer::integer_literal(&let_bound(name)?);
        for call in test.body_calls() {
            if call.name != owner.name {
                continue;
            }
            // The type of the receiver is read below, so another type's method
            // of the same name is no rival (#23400).
            if super::helper_transfer::typed_method_call_is_shadowed(index, test, owner, call.line)
            {
                continue;
            }
            let owner_calls_on_line =
                super::boundary_pairing::line_owner_call_count(test, call.line, owner);
            if owner_calls_on_line != 1 {
                continue;
            }
            let Some((receiver, arguments)) = super::helper_transfer::entry_receiver_and_arguments(
                index, test, owner, &call.text, &let_bound,
            ) else {
                continue;
            };
            // A tuple struct built in another file is read by the older reader.
            let stored = record
                .as_ref()
                .and_then(|record| record.stored_value(&receiver, &binding))
                .or_else(|| {
                    tuple_field.then_some(())?;
                    super::helper_transfer::receiver_tuple_field(
                        index, test, &receiver, field, &binding,
                    )
                });
            let Some(boundary_value) = boundary.value_at(&arguments, &binding) else {
                continue;
            };
            if stored.as_ref() == Some(&boundary_value) {
                facts.push(ValueFact {
                    file: Some(test.file.clone()),
                    line: call.line,
                    text: format!("{}{RECEIVER_CONSTRUCTOR_MARKER}{boundary_value}", call.text),
                    value: format!("{left} == {right}"),
                    context: ValueContext::FunctionArgument,
                });
            }
        }
    }
    facts
}

/// Drops the rows of [`receiver_constructor_boundary_facts`] when the diff also
/// changes something else the old answer depended on (#20375).
///
/// Those rows hold the value and the boundary the new code has. The old
/// comparison ran on the value the old code stored, behind whatever the old
/// owner did first. So the rows stay only when the owner's file, put back to its
/// old text, builds and compares the receiver the same way
/// ([`super::helper_transfer::ReceiverSides`]). A comparison with no old text
/// of its own keeps the reading it had.
pub(in crate::analysis) fn drop_receivers_built_by_changed_code(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    changed: Option<(
        &crate::analysis::diff::ChangedFile,
        &super::ChangedRustFiles,
    )>,
    index: &crate::analysis::rust_index::RustIndex,
    activation: &mut ActivationEvidence,
) {
    let built = |fact: &ValueFact| fact.text.contains(RECEIVER_CONSTRUCTOR_MARKER);
    let (Some(owner), Some(before)) = (owner_fn, &probe.before) else {
        return;
    };
    if !activation.observed_values.iter().any(built) {
        return;
    }
    let mut sides = changed.and_then(|(changed, files)| {
        let line = probe.location.line;
        super::helper_transfer::ReceiverSides::read(index, owner, changed, files, line, before)
    });
    let tests = index.tests();
    activation.observed_values.retain(|fact| {
        !built(fact)
            || sides.as_mut().is_some_and(|sides| {
                tests
                    .iter()
                    .find(|test| {
                        fact.file.as_ref() == Some(&test.file)
                            && (test.start_line..=test.end_line).contains(&fact.line)
                    })
                    .is_some_and(|test| {
                        sides.owner_is_called_from(index, &test.file) && sides.agree_for(&test.body)
                    })
            })
    });
}

/// Whether `text` is exactly one comparison of the two compacted operands, in
/// either order, and whether that comparison holds when they are equal
/// (`==`, `>=`, `<=` do; `!=`, `>`, `<` do not). Equality is symmetric, so the
/// operand order does not change the answer.
fn comparison_holds_at_equality(text: &str, left: &str, right: &str) -> Option<bool> {
    [
        ("==", true),
        (">=", true),
        ("<=", true),
        ("!=", false),
        (">", false),
        ("<", false),
    ]
    .into_iter()
    .find(|(operator, _)| {
        text == format!("{left}{operator}{right}") || text == format!("{right}{operator}{left}")
    })
    .map(|(_, holds)| holds)
}

/// The operand a receiver's field is compared with.
enum ReceiverBoundary {
    /// A literal or a constant, the same for every call.
    Value(String),
    /// #20375: the owner's own integer parameter at this argument position.
    Parameter(usize),
}

impl ReceiverBoundary {
    fn read(
        owner: &FunctionSummary,
        operand: &str,
        index: &crate::analysis::rust_index::RustIndex,
    ) -> Option<Self> {
        let parameters = signature_parameter_texts(owner);
        let parameter = parameters.iter().skip(1).position(|parameter| {
            parameter.split_once(':').is_some_and(|(name, declared)| {
                name.trim() == operand && super::helper_transfer::is_integer_type(declared.trim())
            })
        });
        match parameter {
            // A `cfg` may drop a parameter, so a position names no argument.
            Some(_) if parameters.iter().any(|text| text.trim().starts_with('#')) => None,
            Some(position) => Some(Self::Parameter(position)),
            None => receiver_boundary_value(owner, operand, index).map(Self::Value),
        }
    }

    fn is_parameter(&self) -> bool {
        matches!(self, Self::Parameter(_))
    }

    /// The boundary at a call with these arguments, unless one of them may leave
    /// the test before the call (`full(return)`). A parameter needs every
    /// argument to be an integer literal, or a name `binding` reads as one.
    fn value_at(
        &self,
        arguments: &[String],
        binding: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let leaves = |argument: &String| {
            argument
                .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
                .any(|word| matches!(word, "return" | "break" | "continue" | "yield"))
        };
        if arguments.iter().any(leaves) {
            return None;
        }
        let position = match self {
            Self::Value(value) => return Some(value.clone()),
            Self::Parameter(position) => *position,
        };
        let values = arguments
            .iter()
            .map(|argument| {
                super::helper_transfer::integer_literal(argument).or_else(|| binding(argument))
            })
            .collect::<Option<Vec<String>>>()?;
        values.get(position).cloned()
    }
}

/// The decimal value of a receiver-field comparison's other operand (#9637):
/// a plain decimal literal as written, or a constant the owner's own file
/// declares exactly once with a plain integer value (`KIB` with
/// `pub const KIB: u64 = 1_024;`), through the shared named-constant lookup.
/// A computed operand, an offset, an ambiguous or opaque constant and a
/// constant declared in another file have no value here.
fn receiver_boundary_value(
    owner: &FunctionSummary,
    boundary: &str,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    let plain = |text: &str| !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit());
    if plain(boundary) {
        return Some(boundary.to_string());
    }
    crate::analysis::value_resolution::constant_operand_name(boundary)?;
    let constant = boundary_constant(owner, boundary, index)?;
    if constant.offset != 0 || !constant.lookup.is_declared_once() {
        return None;
    }
    let value = visible_operand(boundary, Some(&constant))?
        .value
        .replace('_', "");
    plain(&value).then_some(value)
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
            GuardedReading::AwayFromBoundary { .. }
            | GuardedReading::Unreached(_)
            | GuardedReading::Unread => Vec::new(),
        };
    }
    // #20206: no call of the owner makes this `||` comparison decide.
    if super::disjunction_boundary::boundary_no_call_decides(
        probe,
        owner,
        index,
        workspace_complete,
    )
    .is_some()
    {
        return Vec::new();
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
    let text_cells = equality_guard_operand(probe, &left, &right).is_some();
    let call_values = call_values_for_owner(
        owner,
        &parameters,
        related_tests,
        helper_chain,
        index,
        text_cells,
    );
    // #17955: a call whose literal arguments take an earlier return never
    // evaluates the changed comparison, so it is no boundary row.
    let call_values =
        earlier_exit::reaching_rows(owner, owner_source, probe.location.line, call_values, index);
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
    // #21839: nor does a row on a limit where both sides give one result.
    if equality_line_may_be_diverted(probe, owner, owner_source)
        || (super::sides_agree_at_the_limit(owner.body.as_str(), &probe.expression)
            && !past_the_limit::both_sides_are_tested(
                probe,
                owner,
                related_tests,
                helper_chain,
                index,
            ))
    {
        facts.retain(|fact| !fact.value.contains(" == "));
    }
    // #17810: the receiver-field reading carries its own whole-body guard
    // (the comparison is the owner's only expression), so it is added after
    // the diversion rule above, which declines a one-line owner outright.
    facts.extend(receiver_constructor_boundary_facts(
        owner,
        &left,
        &right,
        probe.before.as_deref(),
        related_tests,
        index,
    ));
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

/// Whether two decimal integer spellings are the same number: `0100` is
/// `100`, and `-0` is `0`.
fn same_plain_integer(left: &str, right: &str) -> bool {
    let canonical = |value: &str| {
        let value = value.trim().replace('_', "");
        is_plain_integer(&value).then(|| {
            let digits = value.trim_start_matches('-').trim_start_matches('0');
            let negative = value.starts_with('-') && !digits.is_empty();
            (negative, digits.to_string())
        })
    };
    canonical(left).is_some_and(|left| canonical(right) == Some(left))
}

/// Whether a guarded comparison row spells the compared parameter with a
/// value ripr can read for the away-from-boundary weak reading (#18044).
pub(in crate::analysis) fn guarded_boundary_argument_resolved(
    owner: &FunctionSummary,
    _parameter: &str,
    boundary: &str,
    index: &crate::analysis::rust_index::RustIndex,
    value: &str,
) -> bool {
    let trimmed = value.trim();
    if is_plain_integer(trimmed) || is_plain_integer(&trimmed.replace('_', "")) {
        return true;
    }
    if crate::analysis::value_resolution::argument_names_constant(trimmed, boundary) {
        return true;
    }
    boundary_constant(owner, boundary, index).is_some_and(|constant| {
        crate::analysis::value_resolution::argument_names_constant(trimmed, &constant.name)
    })
}

/// Whether a related-test argument names or spells the guarded boundary value
/// (#18044 review): a constant passed by name must not read as away-from-boundary.
pub(in crate::analysis) fn guarded_boundary_argument_on_boundary(
    owner: &FunctionSummary,
    boundary: &str,
    boundary_value: &str,
    index: &crate::analysis::rust_index::RustIndex,
    value: &str,
) -> bool {
    let trimmed = value.trim();
    if comparable_value(trimmed) == comparable_value(boundary_value)
        || same_plain_integer(trimmed, boundary_value)
    {
        return true;
    }
    if crate::analysis::value_resolution::argument_names_constant(trimmed, boundary) {
        return true;
    }
    boundary_constant(owner, boundary, index).is_some_and(|constant| {
        crate::analysis::value_resolution::argument_names_constant(trimmed, &constant.name)
    })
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
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
            .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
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
    if names.iter().any(foreign) {
        return None;
    }
    // #12771: a byte-slice view of the caller's value (`data: T` with
    // `T: AsRef<[u8]>` behind `let data = data.as_ref();`) has the byte
    // length of the literal the test passes, and that length is all such an
    // operand may read.
    let (bytes_read, plain_read): (Vec<&String>, Vec<&String>) = parameters_read
        .iter()
        .partition(|name| as_ref_bytes_view(owner, name, predicate_line, index));
    if !bytes_read.is_empty() && !reads_only_lengths(text, &bytes_read) {
        return None;
    }
    if plain_read
        .iter()
        .any(|name| parameter_may_be_rebound(owner, name, predicate_line))
        || intrinsic_parameter_types(owner, &plain_read, index)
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

/// Whether every token of each name in `text` is the receiver of `.len()`.
fn reads_only_lengths(text: &str, names: &[&String]) -> bool {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    names.iter().all(|name| {
        text.match_indices(name.as_str())
            .filter(|(start, _)| {
                !text[..*start].chars().next_back().is_some_and(is_word)
                    && !text[start + name.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_word)
            })
            .all(|(start, _)| text[start + name.len()..].starts_with(".len()"))
    })
}

/// Whether parameter `name` is, at the predicate, the byte-slice view of the
/// caller's own value: the owner declares one inline type parameter bound
/// `AsRef<[u8]>` and nothing else, `name` has that type, and the only thing
/// the body does with `name` before the predicate is the one statement
/// `let name = name.as_ref();`. Any other bound, a `where` clause, a `mut`
/// binding, a second mention before the predicate, or an `AsRef` the file
/// declares or imports itself keeps the unknown reading.
fn as_ref_bytes_view(
    owner: &FunctionSummary,
    name: &str,
    predicate_line: usize,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasGenericParams, HasName, HasTypeBounds},
    };
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&owner.body) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    if function.async_token().is_some() || function.where_clause().is_some() {
        return false;
    }
    let Some(generics) = function.generic_param_list() else {
        return false;
    };
    let compact =
        |text: String| -> String { text.chars().filter(|ch| !ch.is_whitespace()).collect() };
    let mut type_parameters = generics.generic_params();
    let (Some(ast::GenericParam::TypeParam(type_parameter)), None) =
        (type_parameters.next(), type_parameters.next())
    else {
        return false;
    };
    let Some(type_name) = type_parameter.name().map(|name| name.text().to_string()) else {
        return false;
    };
    if type_parameter.default_type().is_some()
        || type_parameter
            .type_bound_list()
            .is_none_or(|bounds| compact(bounds.syntax().text().to_string()) != "AsRef<[u8]>")
    {
        return false;
    }
    let Some(params) = function.param_list() else {
        return false;
    };
    let declared = params.params().any(|param| {
        let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
            return false;
        };
        pattern.mut_token().is_none()
            && pattern.ref_token().is_none()
            && pattern.at_token().is_none()
            && pattern.name().is_some_and(|found| found.text() == name)
            && param
                .ty()
                .is_some_and(|ty| compact(ty.syntax().text().to_string()) == type_name)
    });
    if !declared {
        return false;
    }
    let source_facts = index.files().get(&owner.file);
    let (source, start_line) = source_facts
        .as_ref()
        .map_or((owner.body.as_str(), 1), |facts| {
            (facts.source.as_ref(), owner.start_line)
        });
    if crate::analysis::syntax::fn_signature::TypeNameBindings::for_owner(
        source,
        &owner.name,
        start_line,
    )
    .shadows("AsRef")
    {
        return false;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let tokens = |text: &str| {
        text.match_indices(name)
            .filter(|(start, _)| {
                !text[..*start].chars().next_back().is_some_and(is_word)
                    && !text[start + name.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_word)
            })
            .count()
    };
    let Some(body_start) = masked.find('{').map(|at| at + 1) else {
        return false;
    };
    let probe_index = predicate_line.saturating_sub(owner.start_line);
    let before_probe = masked
        .lines()
        .take(probe_index)
        .collect::<Vec<_>>()
        .join("\n");
    if before_probe.len() <= body_start {
        return false;
    }
    let prelude = &before_probe[body_start..];
    let shadow = format!("let {name} = {name}.as_ref();");
    let shadows = prelude.lines().filter(|line| line.trim() == shadow).count();
    if shadows != 1 || tokens(prelude) != 2 {
        return false;
    }
    // After the shadow the name is immutable; an assignment anywhere means
    // the body is not the shape read here.
    !masked.match_indices(name).any(|(start, _)| {
        name_assigned_or_mut(&masked, name, start) && {
            let line_start = masked[..start].rfind('\n').map_or(0, |at| at + 1);
            let line_end = masked[start..]
                .find('\n')
                .map_or(masked.len(), |at| start + at);
            masked[line_start..line_end].trim() != shadow
        }
    })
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

/// The closed-form operand and the literal of an equality guard: the changed
/// condition is the one comparison `text.len() == 0`, `text.len() != 0`,
/// `text.len() % K == R` or `text.len() % K != R` (either orientation) and
/// nothing else. A compound condition, an ordering operator, a length compared
/// with a literal other than `0`, a modulus below 2 and a remainder the
/// modulus cannot produce are not one.
fn equality_guard_operand<'a>(
    probe: &Probe,
    left: &'a str,
    right: &'a str,
) -> Option<(&'a str, u64)> {
    let expression = probe.expression.as_str();
    let equality_operators = expression.matches("==").count() + expression.matches("!=").count();
    if equality_operators != 1
        || ["&&", "||", "<", ">"]
            .iter()
            .any(|operator| expression.contains(operator))
    {
        return None;
    }
    let guard = |operand: &'a str, literal: &str| {
        let operand = operand.trim();
        let literal = literal.trim();
        if operand.ends_with(".len()") {
            return (literal == "0").then_some((operand, 0));
        }
        // #12771: a remainder guard (`data.len() % 2 != 0`). The length is
        // one receiver's `.len()`, with no arithmetic of its own, and both
        // the modulus and the remainder are plain decimal literals.
        let (length, modulus) = operand.split_once('%')?;
        let plain_decimal =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let (length, modulus) = (length.trim(), modulus.trim());
        if !length
            .strip_suffix(".len()")
            .is_some_and(is_plain_identifier)
            || !plain_decimal(modulus)
            || !plain_decimal(literal)
        {
            return None;
        }
        let modulus = modulus.parse::<u64>().ok()?;
        let remainder = literal.parse::<u64>().ok()?;
        (modulus >= 2 && remainder < modulus).then_some((operand, remainder))
    };
    guard(left, right).or_else(|| guard(right, left))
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
/// the unknown reading. Rows shown to expect one value (#19477) are
/// withheld: every row on the guard's literal and every row off it has an
/// `assert_eq!` expected operand that is a literal, and they are one value
/// however spelled; an expected value that is no literal, or cannot be
/// located, is not shown equal and keeps the credit. Rows reach this through
/// the same call-value reader as every other boundary input, so a literal
/// table loop counts row by row.
///
/// A remainder guard, `text.len() % K == R` or `!= R` (#12771), is admitted
/// on the same terms: some row's remainder is `R` and some row's is not, so
/// the rows separate the guard from its negation and from either constant.
/// Another modulus or remainder (`% 4 == 0` against rows of length 2 and 3)
/// is a neighbour these rows do not separate, and is not claimed. The
/// same-value withholding applies to it alike.
fn admits_closed_form(
    owner: &FunctionSummary,
    probe: &Probe,
    left: &str,
    right: &str,
    related_tests: &[&TestSummary],
    call_values: &[Vec<ParameterValue>],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    closed_form_reading(owner, probe, left, right, related_tests, call_values, index)
        == ClosedFormReading::Admitted
}

/// How [`admits_closed_form`] read a closed-form guard's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClosedFormReading {
    /// The rows separate the guard; the closed-form operand is credited.
    Admitted,
    /// Rows sit on both sides of the guard, but every row on one side is
    /// shown to expect what every row on the other side expects (#19477),
    /// so the credit is withheld and the unknown names that agreement.
    RowsAgree,
    /// Anything else: not a closed-form guard, or rows that do not separate
    /// it.
    Withheld,
}

fn closed_form_reading(
    owner: &FunctionSummary,
    probe: &Probe,
    left: &str,
    right: &str,
    related_tests: &[&TestSummary],
    call_values: &[Vec<ParameterValue>],
    index: &crate::analysis::rust_index::RustIndex,
) -> ClosedFormReading {
    if ordering_predicate(&probe.expression) {
        return ClosedFormReading::Admitted;
    }
    let Some((guarded, literal)) = equality_guard_operand(probe, left, right) else {
        return ClosedFormReading::Withheld;
    };
    let Some(resolved @ ResolvedOperand::Expression(..)) = resolve_boundary_operand(
        owner,
        (guarded, &literal.to_string()),
        probe.location.line,
        &function_parameters(owner),
        index,
        true,
        true,
    ) else {
        return ClosedFormReading::Withheld;
    };
    let every_call_pinned = related_tests
        .iter()
        .filter(|test| test.body_calls().any(|call| call.name == owner.name))
        .all(|test| {
            // A smoke check (`decode(b"6b").unwrap();`) pins no value; its
            // row is read below as an unasserted one (#12771).
            test.assertions
                .iter()
                .any(|assertion| matches!(assertion.strength, OracleStrength::Strong))
                && test.assertions.iter().all(|assertion| {
                    matches!(
                        assertion.strength,
                        OracleStrength::Strong | OracleStrength::Smoke
                    )
                })
        });
    if !every_call_pinned {
        return ClosedFormReading::Withheld;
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
            return ClosedFormReading::Withheld;
        }
        // Several owner calls in one test: counting rows against calls cannot
        // tell an unreadable direct call beside a two-row table (two rows, two
        // calls) from two readable ones, so each call must read a row itself.
        if calls > 1 && !every_owner_call_reads_a_row(owner, test, index) {
            return ClosedFormReading::Withheld;
        }
        // The cell reader takes a literal it finds inside a call chain as the
        // argument (#10484), so a call that runs one is no row even when it
        // is the test's only owner call.
        if !every_owner_call_argument_is_plain(owner, test) {
            return ClosedFormReading::Withheld;
        }
    }
    // Every row must sit on a line that carries a strong assertion, so an
    // unasserted call (`let _ = initial("")`) is not an input row. A row on a
    // continuation line of a wrapped `assert_eq!` counts when the opening line
    // is strongly asserted (#19887).
    type StrongAssertionCoverage<'a> = Vec<(
        &'a TestSummary,
        Vec<(&'a OracleFact, std::ops::RangeInclusive<usize>)>,
    )>;
    let strong_assertion_coverage: StrongAssertionCoverage<'_> = related_tests
        .iter()
        .map(|test| {
            let coverage = test
                .assertions
                .iter()
                .filter(|assertion| matches!(assertion.strength, OracleStrength::Strong))
                .map(|assertion| {
                    (
                        assertion,
                        super::boundary_pairing::assertion_physical_span(test, assertion),
                    )
                })
                .collect();
            (*test, coverage)
        })
        .collect();
    let asserted = |row: &[ParameterValue]| {
        row.iter().all(|cell| {
            strong_assertion_coverage.iter().any(|(test, coverage)| {
                cell.file.as_deref().is_none_or(|file| test.file == file)
                    && coverage.iter().any(|(assertion, span)| {
                        super::boundary_pairing::strong_assertion_covers_line(assertion, cell.line)
                            || span.contains(&cell.line)
                    })
            })
        })
    };
    // An associated owner's rows are found by name alone. Keep the ones
    // spelled on the owner's own type and decline any spelling that could
    // be another type's method of that name (#12771).
    let Some(owner_rows) = owner_spelled_rows(owner, related_tests, call_values, index) else {
        return ClosedFormReading::Withheld;
    };
    let call_values = owner_rows.as_slice();
    let expected = row_expected_operands(owner, related_tests, call_values);
    // #12771: an unasserted row (`decode("6b").unwrap();`) is evidence for
    // neither side, and it takes nothing from the asserted rows beside it.
    // It must still be read, so no call hides an input ripr cannot place.
    let (mut on_literal, mut off_literal) = (false, false);
    // The expected operand of every row on the guard's literal and of every
    // row off it.
    let (mut on_expected, mut off_expected) = (Vec::new(), Vec::new());
    for (position, row) in call_values.iter().enumerate() {
        let inputs: super::value_transfer::ExactInputs = row
            .iter()
            .map(|cell| (cell.parameter.clone(), cell.value.clone()))
            .collect();
        // One unreadable row may be the input that sits on a neighbour of the
        // guard, so it withholds the credit rather than being skipped.
        let Some(exact) = exact_operand_for_row(&resolved, row, &inputs, index, true) else {
            return ClosedFormReading::Withheld;
        };
        let operand = expected.get(position).cloned().flatten();
        let counts = asserted(row);
        match exact.value.trim().parse::<u64>() {
            Ok(value) if value == literal => {
                if counts {
                    on_literal = true;
                    on_expected.push(operand);
                }
            }
            Ok(_) => {
                if counts {
                    off_literal = true;
                    off_expected.push(operand);
                }
            }
            Err(_) => return ClosedFormReading::Withheld,
        }
    }
    if !(on_literal && off_literal) {
        return ClosedFormReading::Withheld;
    }
    // Rows that agree on both sides of the guard (`initial("")` and
    // `initial("?a")` both `'?'`) do not show which branch ran, so the credit
    // is withheld when every row on the guard's literal is shown to expect
    // what every row off it expects (#19477); a remainder guard (#12771) is
    // read alike. Agreement is read from the asserted values only, so it may
    // also withhold rows whose fall-through would compute another value. An
    // expected value that cannot be located, or that is not shown equal,
    // keeps the credit.
    let rows_agree = on_expected.iter().all(|on_value| {
        off_expected.iter().all(|off_value| {
            matches!(
                (on_value, off_value),
                (Some(left), Some(right)) if left.shown_equal_to(right)
            )
        })
    });
    if rows_agree {
        ClosedFormReading::RowsAgree
    } else {
        ClosedFormReading::Admitted
    }
}

/// What one input row's strong `assert_eq!` expects: its operand read as a
/// literal with one certain value, or nothing when it is anything else.
#[derive(Clone, Debug)]
struct ExpectedOperand {
    literal: Option<ExpectedLiteral>,
}

impl ExpectedOperand {
    fn read(text: &str) -> Self {
        Self {
            literal: ExpectedLiteral::parse(text),
        }
    }

    /// Whether the two expected operands are shown to be one value: both are
    /// literals and they normalise to the same value however spelled. A
    /// path, a constant, a local or a call is never shown equal, even when
    /// both rows spell it alike: one spelling can hold two values (a `let`
    /// in a loop body, a constant of one name in two tests, a `&mut` alias).
    fn shown_equal_to(&self, other: &Self) -> bool {
        matches!((&self.literal, &other.literal), (Some(left), Some(right)) if left == right)
    }
}

/// Whether two texts are literals of one value, however each is spelled.
pub(in crate::analysis) fn are_one_literal(left: &str, right: &str) -> bool {
    ExpectedOperand::read(left).shown_equal_to(&ExpectedOperand::read(right))
}

/// Whether two texts are literals of one kind and of different values.
pub(in crate::analysis) fn are_two_literals(left: &str, right: &str) -> bool {
    match (ExpectedLiteral::parse(left), ExpectedLiteral::parse(right)) {
        (Some(left), Some(right)) => {
            std::mem::discriminant(&left) == std::mem::discriminant(&right) && left != right
        }
        _ => false,
    }
}

/// A literal with one certain value, however it is spelled.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ExpectedLiteral {
    Char(char),
    Text(String),
    Integer(i128),
    Bool(bool),
}

impl ExpectedLiteral {
    /// Reads `text` as a char or string literal (escapes decoded; a raw
    /// string, hashed or not, read verbatim; a bare delimiter quote inside, a raw string
    /// holding a quote and a line continuation are not read), an integer
    /// literal in any radix (an integer type suffix is dropped), or
    /// `true`/`false`, in balanced parentheses or
    /// not. Anything else, including floats, is `None`: it shows no value.
    fn parse(text: &str) -> Option<Self> {
        let mut text = text.trim();
        while let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            if !parentheses_balanced(inner) {
                break;
            }
            text = inner.trim();
        }
        match text {
            "true" => return Some(Self::Bool(true)),
            "false" => return Some(Self::Bool(false)),
            _ => {}
        }
        if let Some(inner) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
            let decoded = decode_literal_escapes(inner, '\'')?;
            let mut chars = decoded.chars();
            return match (chars.next(), chars.next()) {
                (Some(ch), None) => Some(Self::Char(ch)),
                _ => None,
            };
        }
        if let Some(inner) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
            return decode_literal_escapes(inner, '"').map(Self::Text);
        }
        if let Some(raw) = text.strip_prefix('r') {
            let hashes = raw.chars().take_while(|ch| *ch == '#').count();
            let fence = "#".repeat(hashes);
            let body = raw[hashes..]
                .strip_prefix('"')?
                .strip_suffix(fence.as_str())?
                .strip_suffix('"')?;
            return (!body.contains('"')).then(|| Self::Text(body.to_string()));
        }
        let unsuffixed = [
            "usize", "isize", "u128", "i128", "u16", "u32", "u64", "i16", "i32", "i64", "u8", "i8",
        ]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))
        .map(|rest| rest.trim_end_matches('_'))
        .unwrap_or(text);
        unsuffixed
            .trim_start_matches('-')
            .starts_with(|ch: char| ch.is_ascii_digit())
            .then(|| integer_literal_value(unsuffixed))
            .flatten()
            .map(Self::Integer)
    }
}

/// Whether the parentheses of `text` pair up without closing early.
fn parentheses_balanced(text: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let mut depth = 0_usize;
    for ch in masked.chars() {
        match ch {
            '(' => depth += 1,
            ')' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// The value of the inside of a char or string literal: the simple escapes,
/// `\xNN` and `\u{..}` decoded. `None` for a bare `delimiter`, a line-continuing
/// backslash or an escape it does not know.
fn decode_literal_escapes(inner: &str, delimiter: char) -> Option<String> {
    let mut decoded = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        match ch {
            // Only the literal's own delimiter cannot stand bare inside it:
            // `"don't"` and `'"'` are valid, `"a"b"` is no one literal.
            ch if ch == delimiter => return None,
            '\\' => match chars.next()? {
                'n' => decoded.push('\n'),
                'r' => decoded.push('\r'),
                't' => decoded.push('\t'),
                '0' => decoded.push('\0'),
                '\\' => decoded.push('\\'),
                '\'' => decoded.push('\''),
                '"' => decoded.push('"'),
                'x' => {
                    let digits: String = chars.by_ref().take(2).collect();
                    let value = u8::from_str_radix(&digits, 16).ok().filter(u8::is_ascii)?;
                    decoded.push(char::from(value));
                }
                'u' => {
                    if chars.next()? != '{' {
                        return None;
                    }
                    let digits: String = chars.by_ref().take_while(|ch| *ch != '}').collect();
                    decoded.push(char::from_u32(
                        u32::from_str_radix(&digits.replace('_', ""), 16).ok()?,
                    )?);
                }
                _ => return None,
            },
            other => decoded.push(other),
        }
    }
    Some(decoded)
}

/// The two top-level operands of a `assert_eq!(left, right, ..)` text, split
/// on commas outside every string, char literal and bracket.
pub(in crate::analysis) fn assert_eq_operands(text: &str) -> Option<(String, String)> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let open = masked.find("!(")? + 1;
    let mut depth = 0_usize;
    let mut commas = Vec::new();
    for (at, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    commas.push(at);
                    break;
                }
            }
            b',' if depth == 1 => commas.push(at),
            _ => {}
        }
    }
    let [first, second, ..] = commas.as_slice() else {
        return None;
    };
    let left = text.get(open + 1..*first)?.trim();
    let right = text.get(first + 1..*second)?.trim();
    // Generic arguments and closure parameters carry commas of their own.
    let unsplittable = |operand: &str| operand.contains("::<") || operand.contains('|');
    (!left.is_empty() && !right.is_empty() && !unsplittable(left) && !unsplittable(right))
        .then(|| (left.to_string(), right.to_string()))
}

/// What each input row's strong `assert_eq!` expects, aligned with `rows`;
/// `None` where the expected side cannot be located. A direct call reads the
/// operand beside the call. A constant-table loop row reads the expected
/// column's cell at the row's position, only when the rows of that call line
/// number as many as the column's cells; otherwise the operand text stands.
fn row_expected_operands(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    rows: &[Vec<ParameterValue>],
) -> Vec<Option<ExpectedOperand>> {
    let site = |row: &[ParameterValue]| row.first().map(|cell| (cell.file.clone(), cell.line));
    let mut ordinals: std::collections::BTreeMap<(Option<std::path::PathBuf>, usize), usize> =
        std::collections::BTreeMap::new();
    rows.iter()
        .map(|row| {
            let key = site(row)?;
            let in_site = rows
                .iter()
                .filter(|other| site(other).as_ref() == Some(&key))
                .count();
            let ordinal = *ordinals
                .entry(key.clone())
                .and_modify(|n| *n += 1)
                .or_insert(0);
            let (file, line) = key;
            let test = related_tests.iter().find(|test| {
                file.as_deref().is_none_or(|file| test.file == file)
                    && test.assertions.iter().any(|assertion| {
                        super::boundary_pairing::assertion_line_is_strongly_asserted(
                            test, assertion, line,
                        )
                    })
            })?;
            let matching: Vec<_> = test
                .assertions
                .iter()
                .filter(|assertion| {
                    super::boundary_pairing::assertion_line_is_strongly_asserted(
                        test, assertion, line,
                    )
                })
                .collect();
            let assertion = matching.first()?;
            if matching.len() > 1 || !matches!(assertion.strength, OracleStrength::Strong) {
                return None;
            }
            let mut source = assertion.text.trim();
            source = source.strip_prefix("debug_").unwrap_or(source);
            if !source.starts_with("assert_eq!") {
                return None;
            }
            let (left, right) = assert_eq_operands(source).or_else(|| {
                assert_eq_operands(
                    super::boundary_pairing::physical_assertion_text(test, assertion).trim(),
                )
            })?;
            let call = format!("{}(", owner.name);
            let expected = match (left.contains(&call), right.contains(&call)) {
                (true, false) => right,
                (false, true) => left,
                _ => return None,
            };
            let name = crate::analysis::syntax::dereferenced_identifier(&expected);
            if crate::analysis::syntax::is_row_access(name)
                && in_site >= 2
                && let Some(column) =
                    crate::analysis::syntax::constant_table_column(&test.body, name)
                && column.len() == in_site
            {
                return Some(ExpectedOperand::read(column.get(ordinal)?));
            }
            Some(ExpectedOperand::read(&expected))
        })
        .collect()
}

/// How one call of an associated owner's name is spelled in a test line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnerSpelling {
    /// `Head::name(..)`, `Head::<..>::name(..)` or `<SelfTy as Trait>::name(..)`.
    Own,
    /// `<[u8; 6] as Trait>::name(..)` where the owner's type is a named one:
    /// a bracketed, tuple or reference type cannot be an alias of it.
    AnotherType,
    /// A method call, a bare call, `Self::`, another head (which may be an
    /// alias) or a longer path.
    Unread,
}

/// The spelling of each call of `name` in `text` against the owner's self
/// type `self_ty` whose leading identifier is `head`.
fn owner_spellings(text: &str, name: &str, self_ty: &str, head: &str) -> Vec<OwnerSpelling> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let compact =
        |text: &str| -> String { text.chars().filter(|ch| !ch.is_whitespace()).collect() };
    let trailing_word = |text: &str| -> String {
        let reversed: String = text.chars().rev().take_while(|ch| is_word(*ch)).collect();
        reversed.chars().rev().collect()
    };
    masked
        .match_indices(name)
        .filter(|(start, _)| {
            !masked[..*start].chars().next_back().is_some_and(is_word)
                && masked[start + name.len()..].trim_start().starts_with('(')
        })
        .map(|(start, _)| {
            let Some(path) = masked[..start].trim_end().strip_suffix("::") else {
                return OwnerSpelling::Unread;
            };
            let path = path.trim_end();
            let Some(inner_end) = path.strip_suffix('>') else {
                let word = trailing_word(path);
                let before = path[..path.len() - word.len()].trim_end();
                return if word == head && !before.ends_with(':') {
                    OwnerSpelling::Own
                } else {
                    OwnerSpelling::Unread
                };
            };
            let mut depth = 1usize;
            let mut open = None;
            for (at, ch) in inner_end.char_indices().rev() {
                match ch {
                    '>' => depth += 1,
                    '<' => {
                        depth -= 1;
                        if depth == 0 {
                            open = Some(at);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(open) = open else {
                return OwnerSpelling::Unread;
            };
            let before = inner_end[..open].trim_end();
            if let Some(generic_head) = before.strip_suffix("::") {
                let word = trailing_word(generic_head.trim_end());
                let ahead = generic_head.trim_end();
                let ahead = ahead[..ahead.len() - word.len()].trim_end();
                return if word == head && !ahead.ends_with(':') {
                    OwnerSpelling::Own
                } else {
                    OwnerSpelling::Unread
                };
            }
            if before.chars().next_back().is_some_and(is_word) {
                return OwnerSpelling::Unread;
            }
            let inner = &inner_end[open + 1..];
            let ty = compact(inner.split(" as ").next().unwrap_or(inner));
            if ty == compact(self_ty) {
                OwnerSpelling::Own
            } else if ty.starts_with(['[', '(', '&'])
                && !self_ty.trim_start().starts_with(['[', '(', '&'])
            {
                OwnerSpelling::AnotherType
            } else {
                OwnerSpelling::Unread
            }
        })
        .collect()
}

/// Whether an `impl`'s self type may be one of its own type parameters
/// (`impl<T: Bound> Half for T`), which also gives the owner's type the
/// method: a bare identifier that its file does not declare as a type.
fn may_be_a_type_parameter(
    self_ty: &str,
    file: &std::path::Path,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let name = self_ty.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
    {
        return false;
    }
    index.files().get(file).is_none_or(|facts| {
        let masked = crate::analysis::language::mask_rust_comments_and_strings(&facts.source);
        !["struct", "enum", "union", "type"].iter().any(|keyword| {
            masked.match_indices(keyword).any(|(at, _)| {
                !masked[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                    && masked[at + keyword.len()..]
                        .strip_prefix(char::is_whitespace)
                        .map(str::trim_start)
                        .and_then(|rest| rest.strip_prefix(name))
                        .is_some_and(|rest| {
                            !rest
                                .chars()
                                .next()
                                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                        })
            })
        })
    })
}

/// The rows that are the owner's own. A free owner keeps every row: its call
/// identity was settled where the rows were read. An associated owner keeps
/// the rows spelled on its own type, drops rows spelled on a type that cannot
/// be it, and yields `None` when any call of its name is spelled another way,
/// when its type is not a plain named one, when another `impl` on a type of
/// the same name or on a type parameter declares the method too, or when a
/// test in another file
/// declares or imports that type name itself.
fn owner_spelled_rows(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    call_values: &[Vec<ParameterValue>],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<Vec<Vec<ParameterValue>>> {
    use crate::analysis::facts::FunctionContainer;
    let self_ty = match &owner.item.container {
        FunctionContainer::Free => return Some(call_values.to_vec()),
        FunctionContainer::Inherent { self_ty } | FunctionContainer::TraitImpl { self_ty, .. } => {
            self_ty.as_str()
        }
        FunctionContainer::Unknown | FunctionContainer::Local | FunctionContainer::Trait { .. } => {
            return None;
        }
    };
    let head: String = self_ty
        .trim()
        .chars()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
        .collect();
    let rest = self_ty.trim()[head.len()..].trim_start();
    if head.is_empty() || head == "Self" || !(rest.is_empty() || rest.starts_with('<')) {
        return None;
    }
    let same_head = |candidate: &str| {
        let candidate = candidate.trim();
        candidate.strip_prefix(head.as_str()).is_some_and(|rest| {
            !rest
                .chars()
                .next()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        })
    };
    let rival = index.functions().into_iter().any(|function| {
        function.name == owner.name
            && !(function.file == owner.file && function.start_line == owner.start_line)
            && match &function.item.container {
                FunctionContainer::Inherent { self_ty }
                | FunctionContainer::TraitImpl { self_ty, .. } => {
                    same_head(self_ty.as_str())
                        || may_be_a_type_parameter(self_ty, &function.file, index)
                }
                _ => false,
            }
    });
    if rival {
        return None;
    }
    for test in related_tests {
        let calls: Vec<_> = test
            .body_calls()
            .filter(|call| call.name == owner.name)
            .collect();
        if calls.is_empty() {
            continue;
        }
        // In the owner's own file a second type of this name with the
        // method is the rival found above. Another file must not bind the
        // name itself.
        if test.file != owner.file
            && index.files().get(&test.file).is_none_or(|facts| {
                crate::analysis::syntax::fn_signature::shadows_type_name(&facts.source, &head)
            })
        {
            return None;
        }
        for call in calls {
            let spellings = owner_spellings(&call.text, &owner.name, self_ty, &head);
            if spellings.is_empty()
                || spellings.contains(&OwnerSpelling::Unread)
                || spellings.windows(2).any(|pair| pair[0] != pair[1])
            {
                return None;
            }
        }
    }
    Some(
        call_values
            .iter()
            .filter(|row| {
                row.first().is_some_and(|cell| {
                    owner_spellings(&cell.text, &owner.name, self_ty, &head)
                        .first()
                        .is_some_and(|spelling| *spelling == OwnerSpelling::Own)
                })
            })
            .cloned()
            .collect(),
    )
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
            let constant = crate::analysis::value_resolution::owner_scoped_constant(
                &owner.file,
                &facts.source,
                &name,
                owner.start_line,
                crate::analysis::value_resolution::ConstantSpelling::of(&name, initializer),
            );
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
                    .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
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
                } else {
                    let cell = owner_parameters
                        .iter()
                        .position(|parameter| parameter.as_str() == argument.trim())
                        .and_then(|position| row.get(position))?;
                    cell.value.clone()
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
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && operand
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_');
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
                    .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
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
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && operand
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_');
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
        .split(|ch| !(crate::analysis::is_name_letter(ch) || *ch == '_'))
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
    text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
    // #20375: a receiver the test built on the boundary is such a call. The
    // reader below sees only arguments, so it cannot know.
    let built_on_boundary = |fact: &MissingDiscriminatorFact| {
        observed_values.iter().any(|observed| {
            observed.value == fact.value && observed.text.contains(RECEIVER_CONSTRUCTOR_MARKER)
        })
    };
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
        && !built_on_boundary(&fact)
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
        && !built_on_boundary(&fact)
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
    if let Some(fact) = missing_guard_entry_discriminator(
        probe,
        owner_fn,
        related_tests,
        flow_sinks,
        index,
        workspace_complete,
        UnreadItems::Refuse,
    ) {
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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

/// What the related tests' input rows say about an operator edit whose two
/// operators agree when the operands are equal (#18641).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum OperatorEditRows {
    /// A row evaluates the old and the new comparison differently; the text
    /// names its operand values.
    Separates(String),
    /// No readable row tells the two comparisons apart.
    Unseparated,
}

/// A single comparison `left OP right` with exactly one comparison operator
/// and no `&&`/`||`, as (operator, left, right).
pub(super) fn single_comparison(expression: &str) -> Option<(&'static str, String, String)> {
    let text = expression.trim();
    if text.contains("&&") || text.contains("||") {
        return None;
    }
    let operators = [">=", "<=", "==", "!=", ">", "<"];
    let mut found = None;
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let rest = &text[index..];
        if let Some(operator) = operators
            .iter()
            .find(|operator| rest.starts_with(**operator))
        {
            // `->`, `=>`, `<<`, `>>` and generics are not comparisons; any of
            // them makes the shape unreadable.
            let previous = index.checked_sub(1).map(|at| bytes[at]);
            let next = bytes.get(index + operator.len()).copied();
            if matches!(previous, Some(b'-' | b'=' | b'<' | b'>' | b'!'))
                || matches!(next, Some(b'=' | b'<' | b'>'))
                || found.is_some()
            {
                return None;
            }
            found = Some((index, *operator));
            index += operator.len();
            continue;
        }
        index += rest.chars().next().map_or(1, char::len_utf8);
    }
    let (at, operator) = found?;
    let left = clean_operand(&text[..at]);
    let right = clean_operand(&text[at + operator.len()..]);
    if left.is_empty() || right.is_empty() {
        return None;
    }
    Some((operator, left, right))
}

/// #18641: `left == right` edited to `left <= right` changes the result only
/// where `left < right`; both operators hold when the operands are equal, so
/// an input at equality does not reach the edit. When the edit keeps both
/// operands and swaps between two operators that agree at equality, read the
/// owner-call input rows (rstest case rows, constant-row tables, literals)
/// and report whether any row evaluates the old and new comparison
/// differently. `None` for every other shape, which keeps the existing
/// boundary reading.
pub(in crate::analysis) fn operator_edit_rows_at_equality(
    view: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
) -> Option<OperatorEditRows> {
    fn integer(text: &str) -> Option<i128> {
        let digits = text.trim().replace('_', "");
        let unsigned = digits.strip_prefix('-').unwrap_or(&digits);
        if unsigned.is_empty() || !unsigned.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok()
    }
    let (old_operator, old_left, old_right) = single_comparison(view.before.as_deref()?)?;
    let (new_operator, new_left, new_right) = single_comparison(&view.expression)?;
    if old_operator == new_operator || old_left != new_left || old_right != new_right {
        return None;
    }
    let at_equality = |operator: &str| matches!(operator, ">=" | "<=" | "==");
    if at_equality(old_operator) != at_equality(new_operator) {
        return None;
    }
    let parameters = function_parameters(owner);
    // An operand that is neither a parameter nor an integer literal (a local
    // computed from the inputs) is not read row by row here; such a shape
    // keeps the existing reading.
    let readable_operand = |operand: &str| {
        parameters.iter().any(|parameter| parameter == operand) || integer(operand).is_some()
    };
    if !readable_operand(&new_left) || !readable_operand(&new_right) {
        return None;
    }
    let operand_value = |row: &[ParameterValue], operand: &str| {
        if parameters.iter().any(|parameter| parameter == operand) {
            if parameter_may_be_rebound(owner, operand, view.location.line) {
                return None;
            }
            return parameter_value(row, operand).and_then(|cell| integer(&cell.value));
        }
        integer(operand)
    };
    let call_pattern = format!("{}(", owner.name);
    let rows = owner_call_parameter_values_where(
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
    );
    let readable_rows = rows
        .iter()
        .filter_map(|row| {
            Some((
                operand_value(row, &new_left)?,
                operand_value(row, &new_right)?,
            ))
        })
        .collect::<Vec<_>>();
    // Every row must be read in full: an unread row (a constant, a call)
    // might be the one that separates, and with no rows the boundary fact
    // came from elsewhere. Either way this reader has nothing to say.
    if readable_rows.is_empty() || readable_rows.len() < rows.len() {
        return None;
    }
    Some(
        readable_rows
            .into_iter()
            .find(|&(left, right)| {
                comparison_holds(old_operator, left, right)
                    != comparison_holds(new_operator, left, right)
            })
            .map_or(OperatorEditRows::Unseparated, |(left, right)| {
                OperatorEditRows::Separates(format!("{new_left} = {left}, {new_right} = {right}"))
            }),
    )
}

/// Whether related tests' owner-call rows separate the old comparison read
/// with the old constant from the new comparison read with the new one
/// (#20541, #20914).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum MovedConstantRows {
    /// A related test names the constant, feeds the owner indirectly, or
    /// leaves a call unread, so this reading declines.
    Unreadable,
    /// Every read row agrees across the two versions.
    AllAgree,
    /// Some read row in some related test disagrees across the versions.
    Separates,
}

/// #20541: the constant one side of a changed comparison names, whose own
/// declaration the same diff moves to another integer (`CAP` from 10 to 20
/// beside `n > CAP` to `n >= CAP`). The source on hand holds only the new
/// value, so a reading that takes it for both versions misreads the old side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct MovedConstant {
    /// The operand as the comparison spells it (`CAP`, `Self::CAP`).
    operand: String,
    before: i128,
    after: i128,
}

impl MovedConstant {
    pub(in crate::analysis) fn of_comparison(
        probe: &Probe,
        owner: &FunctionSummary,
        changed: &super::ChangedConsts,
        index: &crate::analysis::rust_index::RustIndex,
    ) -> Option<Self> {
        if !matches!(
            probe.family,
            ProbeFamily::Predicate | ProbeFamily::ReturnValue
        ) {
            return None;
        }
        let (_, left, right) = single_comparison(&probe.expression)?;
        let parameters = function_parameters(owner);
        [left, right].into_iter().find_map(|operand| {
            let name = crate::analysis::value_resolution::constant_operand_name(&operand)?;
            if parameters.iter().any(|parameter| parameter == name) {
                return None;
            }
            let (before, after) = changed.moved_integer(&owner.file, name)?;
            // The branch value may use it as well (`n - CAP`).
            let body = crate::analysis::extract::mask_comments_and_strings(&owner.body);
            if words_named(&body, name) != 1 {
                return None;
            }
            // Another item or local of the name may be the one compared.
            let source = &index.files().get(&owner.file)?.source;
            if !declared_once(source, name)
                || !names_the_declared_constant(source, owner, probe.location.line, &operand, name)
            {
                return None;
            }
            Some(Self {
                operand: operand.clone(),
                before,
                after,
            })
        })
    }

    /// Reads each related test's owner-call rows with the old comparison at
    /// the old constant and the new comparison at the new constant.
    pub(in crate::analysis) fn row_reading(
        &self,
        view: &Probe,
        owner: &FunctionSummary,
        related_tests: &[&TestSummary],
    ) -> MovedConstantRows {
        let name = self.operand.rsplit("::").next().unwrap_or(&self.operand);
        let comparisons = || {
            Some((
                single_comparison(view.before.as_deref()?)?,
                single_comparison(&view.expression)?,
            ))
        };
        let Some(((old_operator, old_left, old_right), (new_operator, new_left, new_right))) =
            comparisons()
        else {
            return MovedConstantRows::Unreadable;
        };
        if old_left != new_left
            || old_right != new_right
            || related_tests.iter().any(|test| {
                // `any(over)` and `let f = over;` pass values no call shows.
                let body = crate::analysis::extract::mask_comments_and_strings(&test.body);
                super::contains_as_whole_word(&test.body, name)
                    || words_named(&body, &owner.name) != owner_calls_written(&body, &owner.name)
            })
        {
            return MovedConstantRows::Unreadable;
        }
        let parameters = function_parameters(owner);
        let tested = if new_left == self.operand {
            &new_right
        } else {
            &new_left
        };
        if !parameters.iter().any(|parameter| parameter == tested)
            || parameter_may_be_rebound(owner, tested, view.location.line)
        {
            return MovedConstantRows::Unreadable;
        }
        let holds = |operator: &str, tested: i128, constant: i128| {
            if new_left == self.operand {
                comparison_holds(operator, constant, tested)
            } else {
                comparison_holds(operator, tested, constant)
            }
        };
        // Both sides change value only at the two constants, so these inputs
        // stand for every integer. A move that cancels the operator change
        // (`n > 10` to `n >= 11`) is an equivalent rewrite, and an exact pin
        // on one keeps its reading (#17309), as its literal form does.
        if [self.before, self.after]
            .into_iter()
            .flat_map(|constant| {
                [
                    constant.saturating_sub(1),
                    constant,
                    constant.saturating_add(1),
                ]
            })
            .all(|value| {
                holds(old_operator, value, self.before) == holds(new_operator, value, self.after)
            })
        {
            return MovedConstantRows::Unreadable;
        }
        let classify_integer = |value: &str| -> Option<bool> {
            let value = plain_integer(value)?;
            Some(holds(old_operator, value, self.before) == holds(new_operator, value, self.after))
        };
        let Some(position) = parameters.iter().position(|parameter| parameter == tested) else {
            return MovedConstantRows::Unreadable;
        };
        let mut calls = related_tests
            .iter()
            .flat_map(|test| test.calls.iter())
            .filter(|call| call.name == owner.name)
            .peekable();
        if calls.peek().is_none() {
            return MovedConstantRows::Unreadable;
        }
        let mut separates = false;
        // Call by call, so a call the row reader leaves out (`over(7 + 8)`)
        // counts as unread instead of vanishing.
        for call in calls {
            // The call facts of one line share its text, so each of its
            // calls is read by itself and has to pass a plain integer.
            let written = owner_calls_written(&call.text, &owner.name);
            let read = owner_call_argument_rows(&call.text, &owner.name, is_free(owner));
            if written > 1 {
                if read.len() != written {
                    return MovedConstantRows::Unreadable;
                }
                for row in &read {
                    let Some(cell) = row.get(position) else {
                        return MovedConstantRows::Unreadable;
                    };
                    match classify_integer(cell) {
                        None => return MovedConstantRows::Unreadable,
                        Some(true) => {}
                        Some(false) => separates = true,
                    }
                }
            } else {
                let rows = owner_call_parameter_values_where(
                    related_tests,
                    &owner.name,
                    is_free(owner),
                    &parameters,
                    |_, seen| std::ptr::eq(seen, call),
                    &ReceiverParameters::none(),
                );
                // A `#[case(..)]` row the reader cannot read is left out of
                // `rows`, so the ones that remain are not all inputs. A loop
                // in the test repeats each row that is read, so their number
                // alone does not show it.
                let reads_every_case = related_tests
                    .iter()
                    .filter(|test| test.calls.iter().any(|seen| std::ptr::eq(seen, call)))
                    .all(|test| {
                        let cases = crate::analysis::value_resolution::rstest_case_row_count(test);
                        rows.len() >= cases
                            && read.iter().flatten().all(|argument| {
                                let readable = (0..cases)
                                    .filter(|&at| test_case_scalar_at(test, argument, at).is_some())
                                    .count();
                                readable == 0 || readable == cases
                            })
                    });
                if rows.is_empty() || !reads_every_case {
                    return MovedConstantRows::Unreadable;
                }
                for row in &rows {
                    let Some(cell) = parameter_value(row, tested) else {
                        return MovedConstantRows::Unreadable;
                    };
                    match classify_integer(&cell.value) {
                        None => return MovedConstantRows::Unreadable,
                        Some(true) => {}
                        Some(false) => separates = true,
                    }
                }
            }
        }
        if separates {
            MovedConstantRows::Separates
        } else {
            MovedConstantRows::AllAgree
        }
    }

    /// Whether every owner call of the related tests is read and none of
    /// them evaluates the old comparison at the old value and the new one at
    /// the new value differently, although some integer would. A test that
    /// names the constant may feed the moved value to the owner, so it leaves
    /// the reading unchanged.
    pub(in crate::analysis) fn no_row_separates(
        &self,
        view: &Probe,
        owner: &FunctionSummary,
        related_tests: &[&TestSummary],
    ) -> bool {
        matches!(
            self.row_reading(view, owner, related_tests),
            MovedConstantRows::AllAgree
        )
    }

    /// Whether an admitted assertion's owner call separates the old and new
    /// comparisons, including `rstest` `#[case]` rows when plain literals are
    /// not spelled in the call text (#20914).
    /// rows for each owner call the admitted assertion executes (#20914).
    pub(in crate::analysis) fn assertion_call_separates_in_test(
        &self,
        view: &Probe,
        owner: &FunctionSummary,
        test: &TestSummary,
        call_text: &str,
        line: usize,
        restrict_call_line: bool,
    ) -> bool {
        let Some(context) = self.separator_context(view, owner) else {
            return false;
        };
        if self.plain_owner_call_separates(view, owner, call_text) {
            return true;
        }
        let parameters = function_parameters(owner);
        let related = [test];
        test.calls
            .iter()
            .filter(|call| {
                call.name == owner.name
                    && call_text.contains(call.text.as_ref())
                    && (!restrict_call_line || call.line == line)
            })
            .any(|call| {
                owner_call_parameter_values_where(
                    &related,
                    &owner.name,
                    is_free(owner),
                    &parameters,
                    |_, seen| std::ptr::eq(seen, call),
                    &ReceiverParameters::none(),
                )
                .iter()
                .filter_map(|row| parameter_value(row, &context.tested))
                .filter_map(|cell| plain_integer(&cell.value))
                .any(|value| self.integer_input_separates(&context, value))
            })
    }

    fn separator_context(
        &self,
        view: &Probe,
        owner: &FunctionSummary,
    ) -> Option<MovedConstantSeparatorContext<'_>> {
        let comparisons = || {
            Some((
                single_comparison(view.before.as_deref()?)?,
                single_comparison(&view.expression)?,
            ))
        };
        let ((old_operator, old_left, old_right), (new_operator, new_left, new_right)) =
            comparisons()?;
        if old_left != new_left || old_right != new_right {
            return None;
        }
        let parameters = function_parameters(owner);
        let tested = if new_left == self.operand {
            new_right.clone()
        } else {
            new_left.clone()
        };
        if !parameters.iter().any(|parameter| parameter == &tested)
            || parameter_may_be_rebound(owner, &tested, view.location.line)
        {
            return None;
        }
        Some(MovedConstantSeparatorContext {
            old_operator,
            new_operator,
            new_left,
            tested,
            before: self.before,
            after: self.after,
        })
    }

    fn integer_input_separates(
        &self,
        context: &MovedConstantSeparatorContext<'_>,
        value: i128,
    ) -> bool {
        let holds = |operator: &str, tested: i128, constant: i128| {
            if context.new_left == self.operand {
                comparison_holds(operator, constant, tested)
            } else {
                comparison_holds(operator, tested, constant)
            }
        };
        holds(context.old_operator, value, context.before)
            != holds(context.new_operator, value, context.after)
    }

    fn plain_owner_call_separates(
        &self,
        view: &Probe,
        owner: &FunctionSummary,
        call_text: &str,
    ) -> bool {
        let Some(context) = self.separator_context(view, owner) else {
            return false;
        };
        let Some(position) = function_parameters(owner)
            .iter()
            .position(|parameter| parameter == &context.tested)
        else {
            return false;
        };
        let masked = crate::analysis::extract::mask_comments_and_strings(call_text);
        let needle = format!("{}(", owner.name);
        let mut calls = masked.match_indices(&needle);
        let (Some((start, _)), None) = (calls.next(), calls.next()) else {
            return false;
        };
        if masked[..start]
            .chars()
            .next_back()
            .is_some_and(|ch| ch == ':' || ch == '.' || ch == '_' || ch.is_alphanumeric())
        {
            return false;
        }
        call_arguments(call_text, &owner.name)
            .and_then(|arguments| arguments.get(position).cloned())
            .and_then(|text| plain_integer(&text))
            .is_some_and(|value| self.integer_input_separates(&context, value))
    }
}

struct MovedConstantSeparatorContext<'a> {
    old_operator: &'a str,
    new_operator: &'a str,
    new_left: String,
    tested: String,
    before: i128,
    after: i128,
}

/// How often the masked source `text` writes the word `name`.
fn words_named(text: &str, name: &str) -> usize {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| *word == name)
        .count()
}

/// How many calls of a function named `name` the line `text` writes.
fn owner_calls_written(text: &str, name: &str) -> usize {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
            !masked[..*at].ends_with(is_word)
                && masked[at + name.len()..]
                    .trim_start()
                    .starts_with(['(', ':'])
        })
        .count()
}

/// Whether `operand` in the function of `owner` that covers `line` is the
/// constant `name` that `source` declares: an item of the function's own
/// module, or for `Self::NAME` an item of an `impl` of the same type there. A
/// module that imports another `NAME` declares none itself, and a `use` in
/// the function's body may bring one in.
fn names_the_declared_constant(
    source: &str,
    owner: &FunctionSummary,
    line: usize,
    operand: &str,
    name: &str,
) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasName};
    let module = |node: &SyntaxNode| {
        node.ancestors().skip(1).find(|node| {
            ast::ItemList::can_cast(node.kind()) || ast::SourceFile::can_cast(node.kind())
        })
    };
    let implemented = |node: &SyntaxNode| {
        let self_type = ast::Impl::cast(node.parent()?.parent()?)?.self_ty()?;
        Some(self_type.syntax().text().to_string())
    };
    let read = || {
        let parse = crate::analysis::syntax::parse_clean_source_file_memoized(source)?;
        let root = parse.tree().syntax().clone();
        let covers_the_line = |node: &SyntaxNode| {
            let range = node.text_range();
            let line_at = |end: usize| source.get(..end).map(|text| text.matches('\n').count() + 1);
            line_at(range.start().into()).is_some_and(|first| first <= line)
                && line_at(range.end().into()).is_some_and(|last| line <= last)
        };
        let function = root
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                function
                    .name()
                    .is_some_and(|bound| bound.text() == owner.name)
                    && covers_the_line(function.syntax())
            })
            .last()?;
        let constant = root
            .descendants()
            .filter_map(ast::Const::cast)
            .find(|constant| constant.name().is_some_and(|bound| bound.text() == name))?;
        let (function, constant) = (function.syntax(), constant.syntax());
        let same_scope = if operand.starts_with("Self::") {
            implemented(function)? == implemented(constant)?
        } else {
            constant.parent() == module(constant)
        };
        (same_scope
            && module(function) == module(constant)
            && !function
                .descendants()
                .any(|node| ast::Use::can_cast(node.kind())))
        .then_some(())
    };
    read().is_some()
}

/// Whether `source` declares `name` as a `const`, `static` or `let` once.
fn declared_once(source: &str, name: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let mut words = masked
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty())
        .peekable();
    let mut declared = 0;
    while let Some(word) = words.next() {
        if matches!(word, "const" | "static" | "let") && words.peek() == Some(&name) {
            declared += 1;
        }
    }
    declared == 1
}

fn comparison_holds(operator: &str, left: i128, right: i128) -> bool {
    match operator {
        ">=" => left >= right,
        "<=" => left <= right,
        "==" => left == right,
        "!=" => left != right,
        ">" => left > right,
        _ => left < right,
    }
}

fn plain_integer(text: &str) -> Option<i128> {
    let digits = text.trim().replace('_', "");
    let unsigned = digits.strip_prefix('-').unwrap_or(&digits);
    if unsigned.is_empty() || !unsigned.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The compared parameter's position and a reader of whether an exact integer
/// input of it separates the old and new returned comparison, when only the
/// integer-literal threshold moved. Fail-closed: any shape this cannot read
/// exactly returns `None`.
fn threshold_move_separator(
    view: &Probe,
    owner: &FunctionSummary,
) -> Option<(usize, impl Fn(i128) -> bool)> {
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
    let before = view.before.as_deref()?;
    let (Some((old_op, old_left, old_threshold)), Some((new_op, new_left, new_threshold))) =
        (parts(before), parts(&view.expression))
    else {
        return None;
    };
    let parameters = function_parameters(owner);
    if old_left != new_left
        || !parameters.contains(&new_left)
        || parameter_may_be_rebound(owner, &new_left, view.location.line)
    {
        return None;
    }
    let position = parameters.iter().position(|name| *name == new_left)?;
    Some((position, move |value: i128| {
        holds(old_op, value, old_threshold) != holds(new_op, value, new_threshold)
    }))
}

/// Whether the assertion's one unqualified owner call passes a literal input
/// of the compared parameter that separates the old and new returned
/// comparison of an integer threshold move (`thr(101)` for `x > 100` to
/// `x > 102`). The input and the asserted call are the same text, so another
/// call in the same test cannot lend its input to this oracle.
pub(in crate::analysis) fn assertion_call_separates_threshold_move(
    view: &Probe,
    owner: &FunctionSummary,
    assertion_text: &str,
) -> bool {
    let Some((position, separates)) = threshold_move_separator(view, owner) else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(assertion_text);
    let needle = format!("{}(", owner.name);
    let mut calls = masked.match_indices(&needle);
    let (Some((start, _)), None) = (calls.next(), calls.next()) else {
        return false;
    };
    if masked[..start].chars().next_back().is_some_and(|ch| {
        ch == ':' || ch == '.' || ch == '_' || crate::analysis::is_name_letter(ch)
    }) {
        return false;
    }
    call_arguments(assertion_text, &owner.name)
        .and_then(|arguments| arguments.get(position).cloned())
        .and_then(|text| plain_integer(&text))
        .is_some_and(separates)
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
    let (position, separates) = match threshold_move_separator(view, owner) {
        Some(found) => found,
        None => return false,
    };
    let parameters = function_parameters(owner);
    let new_left = parameters[position].clone();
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
    .any(separates)
}

/// The exact integer inputs of the compared parameter, read from unqualified
/// owner calls in the related tests, that the old and the new comparison
/// treat differently. Empty when the left operand is not an owner parameter
/// or may be rebound before the comparison.
fn observed_separating_inputs(
    moved: &moved_threshold::ThresholdMove,
    view: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    qualified: bool,
) -> Vec<i128> {
    let new_left = moved.left.clone();
    let parameters = function_parameters(owner);
    if !parameters.contains(&new_left)
        || parameter_may_be_rebound(owner, &new_left, view.location.line)
    {
        return Vec::new();
    }
    // Only unqualified owner calls count: `rival::thr(101)` or `x.thr(101)`
    // may be another function, so a qualified call is never a separating
    // input unless the caller checks the callee itself. Helper-transferred
    // rows are not read.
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
                    .is_some_and(|ch| (ch == ':' && !qualified) || ch == '.')
            })
        },
        &ReceiverParameters::none(),
    )
    .iter()
    .filter_map(|row| parameter_value(row, &new_left))
    .filter_map(|cell| moved_threshold::plain_integer(&cell.value))
    .filter(|value| moved.separates(*value))
    .collect()
}

/// The inputs at which one condition of a compound predicate and its version
/// before the edit differ, when only its limit moved (#21176): the ones that
/// the related tests pass, or else the one that
/// [`moved_threshold::ThresholdMove::separating_input`] names. `None` for any
/// other edit of the condition.
pub(super) fn moved_limit_inputs(
    new: &str,
    old: &str,
    probe: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
) -> Option<Vec<String>> {
    let moved = moved_threshold::ThresholdMove::read(old, new)?;
    let named = moved.separating_input()?;
    // The caller keeps only the values that the activation reading took for
    // inputs of this owner, so `app::f('a', 6)` is read too.
    let mut inputs = observed_separating_inputs(&moved, probe, owner, related_tests, true);
    if inputs.is_empty() {
        inputs.push(named);
    }
    Some(inputs.iter().map(i128::to_string).collect())
}

/// What a moved threshold's boundary is read from.
pub(in crate::analysis) enum MovedThreshold {
    /// The comparison at an input where the two versions differ.
    ReadAt(Box<Probe>),
    /// The branches the comparison picks between return the same value at
    /// every input it now decides differently (`if n >= 11 { return 10; } n`
    /// moved from 10), so no input tells the versions apart (#20308).
    NoInputDiffers,
}

/// The probe to read a moved threshold's boundary from (#19067): the new
/// comparison with its threshold replaced by an input the old and the new
/// line treat differently, so the equality reading asks for a row that
/// tells them apart instead of a row at the new threshold. When a related
/// test already calls the owner with a separating input, the smallest such
/// input is the value read; otherwise it is the one
/// [`moved_threshold::ThresholdMove::separating_input`] names.
///
/// `old_line` and `new_line` are the owner's only changed line as the diff
/// gives it. The reading applies only when that line differs in the
/// comparison alone: with any other edit on the line or in the owner
/// (`if t > 200 { return t / 5; }`), the branches may agree on a separating
/// input, so an input that separates the comparisons proves nothing.
///
/// None unless the probe is a predicate, the left operand is an owner
/// parameter that is not rebound, and the edit is a moved threshold. An
/// operator-only edit and a rewrite that agrees on every integer
/// (`amount >= 100` -> `amount > 99`) keep the equality reading.
pub(in crate::analysis) fn moved_threshold_boundary_probe(
    probe: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    old_line: &str,
    new_line: &str,
) -> Option<MovedThreshold> {
    if !matches!(probe.family, ProbeFamily::Predicate) {
        return None;
    }
    let before = probe.before.as_deref()?;
    let (old_comparison, new_comparison) = (before.trim(), probe.expression.trim());
    let only_comparison_changed = !old_comparison.is_empty()
        && old_line.matches(old_comparison).count() == 1
        && old_line.replacen(old_comparison, new_comparison, 1) == new_line;
    // #22578: a returned `10 <= v` reaches here as `v >= 10`, which the line
    // does not spell. The line is then compared as a whole.
    let returns_only = |line: &str, comparison: &str| {
        let (returned, _) = strip_explicit_return(line);
        mirrored_comparison::literal_on_the_right(returned.trim()) == comparison
    };
    if !only_comparison_changed
        && !(returns_only(old_line, old_comparison) && returns_only(new_line, new_comparison))
    {
        return None;
    }
    // #21839: `clamp_boundary_probe` reads a clamp past its limit.
    if super::sides_agree_at_the_limit(owner.body.as_str(), &probe.expression) {
        return None;
    }
    let moved = moved_threshold::ThresholdMove::read(before, &probe.expression)?;
    if !function_parameters(owner).contains(&moved.left)
        || parameter_may_be_rebound(owner, &moved.left, probe.location.line)
    {
        return None;
    }
    // #20308: an input where the two branches the comparison picks between
    // return the same value does not tell the versions apart.
    let agreement =
        branch_agreement::BranchAgreement::read(owner, probe.location.line, &moved.left);
    let differs = |value: i128| !agreement.as_ref().is_some_and(|read| read.agrees_at(value));
    // An edit whose comparisons agree everywhere keeps the equality reading.
    moved.separating_input()?;
    let Some(named) = moved.separating_input_where(differs) else {
        return Some(MovedThreshold::NoInputDiffers);
    };
    let value = observed_separating_inputs(&moved, probe, owner, related_tests, false)
        .into_iter()
        .filter(|value| differs(*value))
        .min()
        .unwrap_or(named);
    let mut stand_in = probe.clone();
    stand_in.expression = moved.comparison_at(value);
    Some(MovedThreshold::ReadAt(Box::new(stand_in)))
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
    // #18002: a call whose case-by-table expansion passed the budget fed the
    // owner inputs ripr did not read. Reading the remaining rows alone could
    // name a boundary test as missing when the dropped rows held it, so the
    // boundary is unresolved and the reason names the budget.
    if case_table_budget_exhausted(owner, related_tests, helper_chain, index) {
        *unresolved = Some(case_table_budget_reason());
        return None;
    }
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
    // reported as unresolved with the guard named when no guard-holding row
    // spells a resolved away-from-boundary operand (#18044). A guarded shape
    // this reading declines is unresolved too; neither falls through to the
    // compound reading (#9637), which ignores the guards. Every shape that
    // is not guarded keeps the reading below unchanged.
    let Some(guarded) = guarded_comparison(probe, owner) else {
        let missing = legacy(unresolved);
        // #20206: the reading above takes a boundary row for an observed
        // boundary. When no call of the owner makes this `||` comparison
        // decide, that row settles nothing. A boundary value the tests lack,
        // or a reason already named, stands as it is.
        if missing.is_none() && unresolved.is_none() {
            *unresolved = super::disjunction_boundary::boundary_no_call_decides(
                probe,
                owner,
                index,
                workspace_complete,
            );
        }
        return missing;
    };
    match guarded.reading(probe, owner, related_tests, helper_chain, index) {
        GuardedReading::Reached(_) => None,
        GuardedReading::AwayFromBoundary {
            parameter,
            boundary,
            boundary_value,
            observed,
        } => Some(guarded.away_from_boundary_fact(
            &parameter,
            &boundary,
            &boundary_value,
            &observed,
            flow_sinks,
        )),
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
    /// Every row that holds the guards passes a resolved boundary operand away
    /// from the equality point (#18044).
    AwayFromBoundary {
        parameter: String,
        boundary: String,
        boundary_value: String,
        observed: Vec<String>,
    },
    /// Rows are readable, but none that holds the guards sits on the boundary
    /// and the away-from-boundary weak reading does not apply.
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
            let guarded: Vec<_> = guarded_rows().collect();
            if guarded.is_empty() {
                return GuardedReading::Unreached(self.unreached_reason(
                    &parameter,
                    &boundary,
                    &boundary_value.value,
                ));
            }
            // A call ripr reads no input from may sit on the boundary, and it
            // leaves no row to say so.
            if !every_boundary_call_supplies_input(owner, related_tests, helper_chain, index) {
                return GuardedReading::Unreached(self.unreached_reason(
                    &parameter,
                    &boundary,
                    &boundary_value.value,
                ));
            }
            for row in &rows {
                if self.holds(row) {
                    continue;
                }
                let Some(cell) = parameter_value(row, &parameter) else {
                    return GuardedReading::Unreached(self.unreached_reason(
                        &parameter,
                        &boundary,
                        &boundary_value.value,
                    ));
                };
                // A call that passes the boundary operand without holding every
                // guard does not witness the boundary and must not unlock the
                // away-from-boundary weak reading (#18044 / repo grip).
                if guarded_boundary_argument_on_boundary(
                    owner,
                    &boundary,
                    &boundary_value.value,
                    index,
                    cell.value.trim(),
                ) {
                    return GuardedReading::Unreached(self.unreached_reason(
                        &parameter,
                        &boundary,
                        &boundary_value.value,
                    ));
                }
                if !self.row_has_provably_failing_guard(row) {
                    return GuardedReading::Unreached(self.unreached_reason(
                        &parameter,
                        &boundary,
                        &boundary_value.value,
                    ));
                }
            }
            let mut observed: Vec<String> = Vec::new();
            for row in guarded {
                let Some(cell) = parameter_value(row, &parameter) else {
                    return GuardedReading::Unreached(self.unreached_reason(
                        &parameter,
                        &boundary,
                        &boundary_value.value,
                    ));
                };
                if !guarded_boundary_argument_resolved(
                    owner,
                    &parameter,
                    &boundary,
                    index,
                    cell.value.trim(),
                ) {
                    return GuardedReading::Unreached(self.unreached_reason(
                        &parameter,
                        &boundary,
                        &boundary_value.value,
                    ));
                }
                if guarded_boundary_argument_on_boundary(
                    owner,
                    &boundary,
                    &boundary_value.value,
                    index,
                    cell.value.trim(),
                ) {
                    return GuardedReading::Unreached(self.unreached_reason(
                        &parameter,
                        &boundary,
                        &boundary_value.value,
                    ));
                }
                let value = cell.value.trim().to_string();
                if !observed
                    .iter()
                    .any(|seen| comparable_value(seen) == comparable_value(&value))
                {
                    observed.push(value);
                }
            }
            return GuardedReading::AwayFromBoundary {
                parameter,
                boundary,
                boundary_value: boundary_value.value,
                observed,
            };
        }
        GuardedReading::Reached(facts)
    }

    fn away_from_boundary_fact(
        &self,
        parameter: &str,
        boundary: &str,
        boundary_value: &str,
        observed: &[String],
        flow_sinks: &[FlowSinkFact],
    ) -> MissingDiscriminatorFact {
        let boundary_display = if boundary == boundary_value {
            format!("`{boundary_value}`")
        } else {
            format!("`{boundary}` (`{boundary_value}`)")
        };
        let reason = format!(
            "No related test call with {} passes `{parameter}` equal to the boundary value {boundary_display}; observed `{parameter}` values with {}: {}",
            self.guard_list(),
            self.guard_list(),
            list_or_unknown(observed),
        );
        MissingDiscriminatorFact {
            value: format!("{parameter} == {boundary}"),
            reason,
            flow_sink: first_visible_flow_sink(flow_sinks).cloned(),
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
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

    /// A non-guard-holding row must spell at least one guard as the literal
    /// that leaves it outside the guarded region; unresolved-only guard inputs
    /// on such a row cannot support the away-from-boundary weak reading.
    fn row_has_provably_failing_guard(&self, row: &[ParameterValue]) -> bool {
        self.guards.iter().any(|(parameter, required)| {
            parameter_value(row, parameter).is_some_and(|cell| {
                matches!(
                    (cell.value.trim(), *required),
                    ("false", true) | ("true", false)
                )
            })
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
    // #21839: a clamp gives its limit on both sides there, so the equality is
    // no input a test can check the comparison with, and none is asked for.
    if super::sides_agree_at_the_limit(owner.body.as_str(), &probe.expression)
        && !past_the_limit::both_sides_are_tested(probe, owner, related_tests, helper_chain, index)
    {
        *unresolved = Some(format!(
            "`{}` {}",
            probe.expression.trim(),
            super::SIDES_AGREE_AT_THE_LIMIT
        ));
        return None;
    }
    // #17955: the only rows on the boundary value belong to calls that take
    // an earlier return, so no observed input reaches the comparison. That is
    // not a missing input a new row would be told apart from.
    if let Some(reason) = earlier_exit::boundary_rows_leave_first(
        probe,
        (owner, owner_source),
        (&left, &right),
        related_tests,
        helper_chain,
        index,
        workspace_complete,
    ) {
        *unresolved = Some(reason);
        return None;
    }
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
    let text_cells = equality_guard_operand(probe, &left, &right).is_some();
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
                            UnresolvedBoundaryOperands {
                                unknown: &unknown_operands,
                                parameters: [None, None],
                                predicate_body_line: probe
                                    .location
                                    .line
                                    .saturating_sub(owner.start_line),
                            },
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

    let closed_form_rows = closed_form_reading(
        owner,
        probe,
        &left,
        &right,
        related_tests,
        &call_values,
        index,
    );
    let closed_form = closed_form_rows == ClosedFormReading::Admitted;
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
    // #19477: rows on both sides of a closed-form guard that all expect one
    // value withhold the credit, and the operand stays unknown. Name that
    // agreement instead of asking for inputs the tests already pass. With an
    // unknown operand the reason below is always given, so only its words
    // change, never the reading.
    if closed_form_rows == ClosedFormReading::RowsAgree && !unknown_operands.is_empty() {
        *unresolved = Some(format!(
            "the related tests pass inputs on both sides of `{}`, but every one asserts the same expected value, so no assertion tells the two branches apart; a row on one side whose expected value differs would let ripr decide",
            probe.expression
        ));
        return None;
    }
    if let Some(reason) = unresolved_boundary_input(
        owner,
        &parameters,
        related_tests,
        helper_chain,
        index,
        UnresolvedBoundaryOperands {
            unknown: &unknown_operands,
            parameters: [left_parameter.as_deref(), right_parameter.as_deref()],
            predicate_body_line: probe.location.line.saturating_sub(owner.start_line),
        },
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
    .then(|| UNRESOLVED_CALL_IDENTITY.to_string())
}

/// The reason when a call may be another function's.
pub(super) const UNRESOLVED_CALL_IDENTITY: &str =
    "call identity does not resolve to the owner, so ripr cannot establish the boundary inputs";

struct UnresolvedBoundaryOperands<'a> {
    unknown: &'a [&'a str],
    parameters: [Option<&'a str>; 2],
    /// Zero-based line in `owner.body` for the changed comparison.
    predicate_body_line: usize,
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
    operands: UnresolvedBoundaryOperands<'_>,
) -> Option<String> {
    let UnresolvedBoundaryOperands {
        unknown: unknown_operands,
        parameters: operand_parameters,
        predicate_body_line,
    } = operands;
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
            // #20297: a loop makes this value anew on each pass, so no
            // literal test input sits on either side of the boundary.
            [unmapped]
                if loop_operand::operand_is_loop_bound(
                    &owner.body,
                    unmapped,
                    predicate_body_line,
                ) =>
            {
                format!(
                    "boundary operand `{unmapped}` is {} in `{}` and changes on each pass, which ripr does not follow, so it cannot tell which side of the boundary a test reaches",
                    loop_operand::LOOP_BOUND_MARK,
                    owner.name
                )
            }
            _ if unknown_operands.iter().any(|operand| {
                loop_operand::operand_is_loop_bound(&owner.body, operand, predicate_body_line)
            }) =>
            {
                format!(
                    "boundary operands {} read a value {} in `{}` that changes on each pass, which ripr does not follow, so it cannot tell which side of the boundary a test reaches",
                    unknown_operands
                        .iter()
                        .map(|operand| format!("`{operand}`"))
                        .collect::<Vec<_>>()
                        .join(" and "),
                    loop_operand::LOOP_BOUND_MARK,
                    owner.name
                )
            }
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

/// Whether `owner`'s parameter list starts with a `self` receiver.
fn owner_takes_self_receiver(owner: &FunctionSummary) -> bool {
    let Some(arguments) = signature_arguments(owner) else {
        return false;
    };
    split_top_level_args(&arguments)
        .first()
        .is_some_and(|first| {
            let first = first.trim();
            let first = first.strip_prefix('&').unwrap_or(first).trim_start();
            // `&'a self` / `&'a mut self`: step past the lifetime.
            let first = match first.strip_prefix('\'') {
                Some(rest) => rest
                    .trim_start_matches(|ch: char| ch == '_' || crate::analysis::is_name_letter(ch))
                    .trim_start(),
                None => first,
            };
            let first = first.strip_prefix("mut ").unwrap_or(first).trim_start();
            first == "self" || first.starts_with("self:")
        })
}

/// The `(` opening the owner call's argument list in `text`, with how many
/// leading call arguments are the receiver rather than a declared
/// parameter. The owner name must sit at an identifier boundary (so
/// `rescore(` is not `score(`) and be followed by `(`. A free owner is a
/// bare call (the caller already trimmed `text` to it). An associated owner
/// is reached through a receiver (`x.score(a)`: no receiver argument) or a
/// path (`Type::score(x, a)`: the receiver is argument 0 when the owner
/// takes `self`); a bare same-named call cannot be the method, and any
/// other spelling is unresolved (#18005). An owner whose item context is
/// not established (lexical fallback, generic impls) keeps every spelling
/// except a bare call of a `self`-taking owner. Masked text locates the site so a
/// quoted or commented mention is skipped; the offset indexes the raw text.
fn owner_call_open(
    text: &str,
    name: &str,
    context: &crate::analysis::facts::FunctionImplContext,
    owner_takes_receiver: bool,
) -> Option<(usize, usize)> {
    use crate::analysis::facts::FunctionImplContext;
    let qualified_may_be_owner = !matches!(context, FunctionImplContext::Free);
    let bare_may_be_owner = match context {
        FunctionImplContext::Free => true,
        FunctionImplContext::Impl { .. } => false,
        FunctionImplContext::Unknown => !owner_takes_receiver,
    };
    if name.is_empty() {
        return None;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    masked.match_indices(name).find_map(|(at, _)| {
        let end = at + name.len();
        if !super::related_tests::ident_boundary(&masked, at, end)
            || !masked[end..].starts_with('(')
        {
            return None;
        }
        let before = masked[..at].trim_end();
        if before.ends_with('.') && !before.ends_with("..") {
            return qualified_may_be_owner.then_some((end, 0));
        }
        if before.ends_with("::") {
            return qualified_may_be_owner.then_some((end, usize::from(owner_takes_receiver)));
        }
        bare_may_be_owner.then_some((end, 0))
    })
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
    let owner_takes_receiver = owner_takes_self_receiver(owner);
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
                    let (open, receiver_argument) =
                        owner_call_open(text, &call.name, &owner.impl_context, owner_takes_receiver)?;
                    let contents = delimited_contents_at(text, open)?;
                    let arguments =
                        crate::analysis::syntax::fn_signature::call_argument_facts(&contents)?;
                    let argument = arguments.get(position + receiver_argument)?;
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
/// change: the probe is [`repo_seam_arm_probe`]. The index is read as
/// complete. That holds for the workspace inventories `repair`,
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
    seam: &RepoSeam,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<UnselectedArm> {
    let probe = repo_seam_arm_probe(seam, owner, index)?;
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

/// The probe a repo `match_arm` seam reads as, an arm whose pattern did not
/// change. The parser's pattern start and arrow offset tell apart the arms
/// that share a line (#15629). An arm that opens its line and is the only one
/// there reads the whole line, as [`repo_line_arm_probe`] does.
fn repo_seam_arm_probe(
    seam: &RepoSeam,
    owner: &FunctionSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<Probe> {
    let file = seam.file();
    let line = seam.display_line();
    // A `match` header seam is not an arm head: its line is read, which
    // keeps the reading of a header that opens inside an arm
    // (`0 => match y {`).
    let Some(seam_pattern) = seam.expression().strip_suffix("=>") else {
        return repo_line_arm_probe(file, line, owner);
    };
    let relative = line.checked_sub(owner.start_line)?;
    let owner_line = owner.body.lines().nth(relative)?;
    let span = match seam.span() {
        Some(span) if span.start_line == line => span,
        // A head split over several lines has no readable pattern on the
        // arrow's line.
        Some(_) => return None,
        None => return repo_line_arm_probe(file, line, owner),
    };
    let source = &index.files().get(file)?.source;
    let arrow = seam.byte_offset();
    let (before, after) = source.split_at_checked(arrow)?;
    let prefix = before.rsplit('\n').next()?;
    let rest = after.split('\n').next()?;
    let source_line = source.get(arrow - prefix.len()..arrow + rest.len())?;
    let (pattern, _) = source_line
        .char_indices()
        .nth(span.start_column.checked_sub(1)?)?;
    let head = source_line.get(pattern..prefix.len() + 2)?;
    if !head
        .strip_suffix("=>")?
        .split_whitespace()
        .eq(seam_pattern.split_whitespace())
    {
        return None;
    }
    // Parser function text starts at the fn keyword. On its first line the
    // file may also have visibility, attributes or another item. Subsequent
    // lines start at the same byte in both texts.
    let owner_start = if relative == 0 {
        let mut matches = source_line.match_indices(owner_line);
        let (start, _) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        start
    } else {
        0
    };
    let owner_prefix = source_line.get(owner_start..pattern)?;
    if !owner_line.strip_prefix(owner_prefix)?.starts_with(head) {
        return None;
    }
    let column = owner_prefix.chars().count() + 1;
    if !owner_prefix.trim().is_empty() {
        return Some(line_arm_probe(file, line, column, owner, head.to_string()));
    }
    // A second arm after this one makes the whole line unreadable.
    let whole = owner_line.trim();
    let one_arm = crate::analysis::classify::reveal::find_fat_arrow(whole).is_some_and(|at| {
        crate::analysis::classify::reveal::find_fat_arrow(&whole[at + 2..]).is_none()
    });
    let expression = if one_arm { whole } else { head };
    Some(line_arm_probe(
        file,
        line,
        column,
        owner,
        expression.to_string(),
    ))
}

/// The owner's own source line `line` read as an arm, for the readings that
/// hold a line and no seam span.
fn repo_line_arm_probe(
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
    // Column 0: this probe names its line, not a position on it.
    Some(line_arm_probe(file, line, 0, owner, source_line))
}

fn line_arm_probe(
    file: &std::path::Path,
    line: usize,
    column: usize,
    owner: &FunctionSummary,
    expression: String,
) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!(
            "{}{}:{line}:{column}",
            super::arm_selection::REPO_SEAM_ARM_PROBE_ID_PREFIX,
            file.display()
        )),
        location: SourceLocation::new(file, line, column),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::MatchArm,
        delta: DeltaKind::Control,
        before: None,
        after: Some(expression.clone()),
        expression,
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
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
    seam: &RepoSeam,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
    pin_syntax: &super::OwnerPinSyntax,
) -> bool {
    repo_seam_arm_probe(seam, owner, index)
        .is_some_and(|probe| arm_probe_selected(&probe, owner, related_tests, index, pin_syntax))
}

/// [`repo_seam_arm_selected`] for an arm already read as a probe.
fn arm_probe_selected(
    probe: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
    pin_syntax: &super::OwnerPinSyntax,
) -> bool {
    let Some(selector) = super::arm_selection::ArmSelector::establish(probe, owner) else {
        return false;
    };
    let Some(unique) = arm_reading_owner_identity(owner, index) else {
        return false;
    };
    // RIPR-SPEC-0229 decision 7: a constant-row table's cells select the
    // arm the way a literal input does (#5328), as in `check`.
    let selector = selector
        .in_workspace(index, related_tests.iter().map(|test| test.file.as_path()))
        .with_table_rows(related_tests.iter().copied());
    // #18029: a method owner also reads the UFCS call and a constructor-call
    // receiver; `arm_reading_test_names_owner` below ties each one to the
    // owner's own impl type before any call counts.
    let selector = match super::helper_transfer::impl_self_type(owner) {
        Some(entry_type) if owner.item.has_self_param => {
            selector.with_method_call_forms(&entry_type)
        }
        _ => selector,
    };
    // The caller's body cannot establish a receiver inside a borrowed helper.
    // Admit only free-function loans here. Ordinary inline assertions do not
    // need the helper syntax lookup.
    let selector = if matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Free
    ) {
        selector.with_helper_loans(
            related_tests.iter().copied().filter(|test| {
                test.assertions
                    .iter()
                    .any(|assertion| !(test.start_line..=test.end_line).contains(&assertion.line))
            }),
            pin_syntax,
            index,
        )
    } else {
        selector
    };
    let context =
        super::context::ProbeContext::new(probe, Some(owner), Vec::new(), false, index, true);
    related_tests.iter().any(|test| {
        // #16942: a default `cargo test` never runs an `#[ignore]`d test, so
        // its inputs select no arm.
        !test_may_be_ignored(test)
            && arm_reading_test_names_owner(&context, index, owner, test, unique, true)
            && (selector.some_call_selects(test)
                || test
                    .assertions
                    .iter()
                    .any(|assertion| selector.lent_selects(test, assertion)))
    })
}

/// The repair-start view of the shared arm reading: for each related test,
/// whether one of its direct owner calls passes an input the arm reading
/// ([`super::arm_selection::ArmSelector`]) reads as selecting the
/// `match_arm` seam on `line` of `owner`. Unlike [`repo_seam_arm_selected`],
/// an input lent by a helper or a table row is not read: a repair start
/// names a test whose own call runs the arm. The arm's result must be the
/// owner's return value (a tail `match` the owner always reaches, not
/// consumed before it returns), so an exact assertion on the call's result
/// reads this arm's value. `None` when the arm cannot be read that way, so
/// the caller withholds; an `#[ignore]`d test or one whose owner name may
/// resolve elsewhere reads `false`.
pub(in crate::analysis) fn repo_seam_arm_direct_selections(
    file: &std::path::Path,
    line: usize,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<(String, Vec<bool>)> {
    let probe = repo_line_arm_probe(file, line, owner)?;
    let selector = super::arm_selection::ArmSelector::establish(&probe, owner)?;
    if !selector.match_is_tail() || selector.result_remapped() {
        return None;
    }
    let unique = arm_reading_owner_identity(owner, index)?;
    let selector =
        selector.in_workspace(index, related_tests.iter().map(|test| test.file.as_path()));
    let context =
        super::context::ProbeContext::new(&probe, Some(owner), Vec::new(), false, index, true);
    let selections = related_tests
        .iter()
        .map(|test| {
            !test_may_be_ignored(test)
                && arm_reading_test_names_owner(&context, index, owner, test, unique, false)
                && selector.some_call_selects(test)
        })
        .collect();
    Some((selector.scrutinee().to_string(), selections))
}

/// #15401: whether every `match` arm holding `line` of `owner` is read as
/// selected by some related test, so a seam inside the arm (a `return`
/// value, a field, an error variant) runs under it. A line in no arm is
/// `true`: the owner's call reaches it as before. An arm is selected when
/// the shared reading ([`repo_seam_arm_selected`]'s) says so at its head, or,
/// for a `match (a.is_empty(), b.is_empty())` over string parameters, when a
/// related test's literal arguments make that arm the first to match. An arm
/// neither reading selects reads `false`: a call runs the `match`, not every
/// arm of it.
pub(in crate::analysis) fn repo_seam_enclosing_arms_selected(
    file: &std::path::Path,
    line: usize,
    column: Option<usize>,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
    pin_syntax: &super::OwnerPinSyntax,
) -> bool {
    super::arm_selection::enclosing_arms(owner, line, column)
        .into_iter()
        .all(|arm| {
            if arm.stripped {
                return false;
            }
            // The shared reading reads the head line's first pattern, so an
            // arm after another on its line (`true => 1, false => 2,`) takes
            // only the emptiness reading below (#16945).
            if arm.first_on_head_line
                && repo_line_arm_probe(file, arm.head_line, owner).is_some_and(|probe| {
                    arm_probe_selected(&probe, owner, related_tests, index, pin_syntax)
                })
            {
                return true;
            }
            let Some(emptiness) = &arm.emptiness else {
                return false;
            };
            let Some(unique) = arm_reading_owner_identity(owner, index) else {
                return false;
            };
            let Some(probe) = repo_line_arm_probe(file, arm.head_line, owner) else {
                return false;
            };
            let roots = super::arm_selection::owner_local_roots(owner, &index.package_names);
            let context = super::context::ProbeContext::new(
                &probe,
                Some(owner),
                Vec::new(),
                false,
                index,
                true,
            );
            related_tests.iter().any(|test| {
                // #16942: an `#[ignore]`d test never runs by default.
                !test_may_be_ignored(test)
                    && arm_reading_test_names_owner(&context, index, owner, test, unique, false)
                    && !test_file_may_rebind_assertions(index, test)
                    // A `#[should_panic]` test passes when an earlier
                    // statement panics, so a later call may never run.
                    && !test.attrs.iter().any(|attr| attr.contains("should_panic"))
                    && emptiness.some_call_selects(owner, &roots, test)
            })
        })
}

/// What the related tests' direct owner calls show about the `if` block a
/// repo seam sits in, when every one of them leaves it unentered (#18636).
#[derive(Debug)]
pub(in crate::analysis) struct UnenteredIfBlock {
    /// The block as a reader names it (`if rate > 0.5`, `else of if x > 10`).
    pub(in crate::analysis) block: String,
    /// The guarded owner parameter.
    pub(in crate::analysis) parameter: String,
    /// The literal inputs the tests pass at that parameter, sorted and
    /// deduplicated.
    pub(in crate::analysis) inputs: Vec<String>,
    /// The seam follows an early-returning `if` that every input takes
    /// (#18657), rather than sitting inside an unentered block.
    pub(in crate::analysis) after_early_return: bool,
}

/// #18636: the `if` twin of [`repo_seam_enclosing_arms_selected`]. A seam on
/// a line inside an `if` block runs only when the owner's condition selects
/// that block, so a call to the owner is no activation of it. When the
/// innermost block around `line` of `owner` is one the shared guard reading
/// ([`super::arm_selection::GuardEntry::establish_enclosing_branch`]) reads
/// (the `then` block, or the plain `else`, of one comparison between an
/// unchanged owner parameter and a numeric literal or integer `const`), and
/// every related test that names the owner by the arm readings' identity
/// rule passes, in every call, a literal that leaves the block unentered,
/// this answers that block and those inputs. A test that may not run by
/// default (`#[ignore]`) or may stop before a later call (`#[should_panic]`)
/// carries no input. Any call input the reading cannot resolve, any call
/// that enters the block, no test naming the owner, a related test that may
/// reach the owner through a helper, an owner that may run again from inside
/// its own call or is named outside the related tests' calls, or an unread
/// block shape answers `None`: the seam keeps the activation the owner call
/// gave it. #18657 reads a seam after `if <condition> { return ..; }` in the
/// same block the same way, through
/// [`super::arm_selection::GuardEntry::establish_after_early_return`]: every
/// call input must take that return.
pub(in crate::analysis) fn repo_seam_enclosing_if_unentered(
    file: &std::path::Path,
    line: usize,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<UnenteredIfBlock> {
    let probe = repo_line_arm_probe(file, line, owner)?;
    // The cheap text reads first: most seams sit in no readable `if` block
    // and follow no readable early return.
    let resolve = |name: &str| super::arm_selection::named_integer_bound(index, owner, name);
    let guards = [
        super::arm_selection::GuardEntry::establish_enclosing_branch(&probe, owner, resolve),
        // #18657: a seam after `if <condition> { return ..; }` in the same
        // block runs only when the condition does not hold.
        super::arm_selection::GuardEntry::establish_after_early_return(&probe, owner, resolve),
    ];
    if guards.iter().all(Option::is_none) {
        return None;
    }
    let unique = arm_reading_owner_identity(owner, index)?;
    let context =
        super::context::ProbeContext::new(&probe, Some(owner), Vec::new(), false, index, true);
    let read_guard = |guard: &super::arm_selection::GuardEntry| {
        let mut inputs = Vec::new();
        let mut read_any = false;
        for test in related_tests {
            if test_may_be_ignored(test)
                || test.attrs.iter().any(|attr| attr.contains("should_panic"))
                || !arm_reading_test_names_owner(&context, index, owner, test, unique, false)
            {
                continue;
            }
            // #22622: a call spelled through the package's own library path
            // is read as the bare call.
            let spelled = package_path_call::spelled_bare(index, owner, test);
            inputs.extend(guard.unentered_inputs(spelled.as_ref().unwrap_or(test))?);
            read_any = true;
        }
        (read_any && !inputs.is_empty()).then_some(inputs)
    };
    let (guard, mut inputs) = guards
        .into_iter()
        .flatten()
        .find_map(|guard| read_guard(&guard).map(|inputs| (guard, inputs)))?;
    // The same indirect-entry refusals as `unselected_match_arm` (#18656
    // review): a related test that reaches the owner through a helper (or
    // an unread macro) may pass an entering input no read call shows, and
    // an owner that may run again from inside its own call (a callee that
    // calls it back, any mention outside the related tests' calls) may enter
    // the block from a call that skips it. Asked last, so a seam no direct
    // call skips never pays for the workspace walk.
    // #16197: the owner-value pin looks past an unread `include!` that cannot
    // rebind the tests' assertions. The answer here only withholds that
    // credit, so it looks past the same `include!`.
    let unread = if unread_expansion_looked_past(index, related_tests) {
        UnreadItems::LookPast
    } else {
        UnreadItems::Refuse
    };
    let mut functions_by_name = std::collections::BTreeMap::<&str, Vec<_>>::new();
    for function in index.functions() {
        functions_by_name
            .entry(function.name.as_str())
            .or_default()
            .push(function);
    }
    if related_tests
        .iter()
        .any(|test| may_reach_owner_unread(test, &owner.name, &functions_by_name))
        || owner_may_call_itself(owner, &functions_by_name, index, related_tests, unread)
    {
        return None;
    }
    inputs.sort();
    inputs.dedup();
    Some(UnenteredIfBlock {
        block: guard.block(),
        parameter: guard.parameter().to_string(),
        inputs,
        after_early_return: guard.follows_early_return(),
    })
}

/// #16942: whether a default `cargo test` may skip `test`: it is
/// `#[ignore]`d, or a `cfg_attr` may introduce `ignore` under a predicate ripr
/// cannot settle (`cfg_attr(not(feature = "slow"), ignore)`); a known-false
/// predicate (`cfg_attr(any(), ignore)`) does not. Arm credit fails closed, so
/// a test that may not run selects no arm.
pub(super) fn test_may_be_ignored(test: &TestSummary) -> bool {
    super::gap_admission::is_ignored(test)
        || test.attrs.iter().any(|attr| {
            crate::analysis::facts::cfg_predicates::attribute_may_introduce(attr, "ignore")
        })
}

/// #15401: whether the file of `test` may bind `assert`, `assert_eq` or
/// `assert_ne` to something other than the standard macro (a local
/// `macro_rules!`, an import, a glob or `#[macro_use]` import that may bring
/// one). The emptiness arm reading credits a call only as an operand of
/// those assertions, which it reads by spelling, so a file where the
/// spelling may name another macro credits nothing. An unindexed file may.
fn test_file_may_rebind_assertions(
    index: &crate::analysis::rust_index::RustIndex,
    test: &TestSummary,
) -> bool {
    let Some(facts) = index.files().get(&test.file) else {
        return true;
    };
    // A parent module's `macro_rules!` reaches an out-of-line child file by
    // textual scope, so a binding anywhere in the index counts (#16907).
    macro_names_rebound(index, &["assert", "assert_eq", "assert_ne"])
        || !crate::analysis::syntax::trusted_macro_binding_sites(
            &facts.source,
            &std::collections::BTreeSet::new(),
            &["assert", "assert_eq", "assert_ne"],
            &|_, _| false,
            &|_| false,
        )
        .is_empty()
}

/// #15401: whether some related test's mentions of `owner` name it by the
/// arm readings' identity rule, so its direct call carries an input those
/// readings can judge. A decoy's same-named method, a wrapper type's method
/// and a call through a helper name nothing here, and the seam keeps its
/// activation as the owner call established it.
pub(in crate::analysis) fn repo_seam_owner_named_by_a_test(
    file: &std::path::Path,
    line: usize,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let Some(unique) = arm_reading_owner_identity(owner, index) else {
        return false;
    };
    let Some(probe) = repo_line_arm_probe(file, line, owner) else {
        return false;
    };
    let context =
        super::context::ProbeContext::new(&probe, Some(owner), Vec::new(), false, index, true);
    related_tests.iter().any(|test| {
        test.body_calls().any(|call| call.name == owner.name)
            && arm_reading_test_names_owner(&context, index, owner, test, unique, false)
    })
}

/// Whether a bare call of `owner` identifies it, for the arm readings
/// (#15359 review), and whether its name is workspace-unique. `None` when it
/// does not: a trait method runs from calls that never name it, and a
/// same-named function elsewhere makes the call ambiguous. A same-named
/// method on another type (`Other::rate` beside `Window::rate`) leaves the
/// name ambiguous, but an inherent method whose receiver the test built as
/// the owner's own impl type resolves to the owner (#15359 CI); the receiver
/// reading compares bare type names, so another method of that name on the
/// same bare type leaves the call ambiguous.
fn arm_reading_owner_identity(
    owner: &FunctionSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<bool> {
    if !matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Free
            | crate::analysis::facts::FunctionContainer::Local
            | crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) {
        return None;
    }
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
    (unique || inherent_method).then_some(unique)
}

/// Whether `test`'s mentions of `owner` name it: a unique name is enough for
/// a free function, but a method call's receiver may be a dependency value
/// whose same-named method the index never sees, so a method owner always
/// needs a receiver the reading ties to its type (#15359 review), and a test
/// file that imports the name from a foreign path may call that item instead.
/// `read_ufcs` is true only for the selector that reads `Type::owner(&value, ..)`
/// (#18029); every other reading keeps the `.owner(` form alone.
fn arm_reading_test_names_owner(
    context: &super::context::ProbeContext<'_>,
    index: &crate::analysis::rust_index::RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    unique: bool,
    read_ufcs: bool,
) -> bool {
    let imports_foreign = index.files().get(&test.file).is_some_and(|facts| {
        context.test_file_imports_foreign_callee_name(&test.file, &facts.source, &owner.name)
    });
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
                if read_ufcs {
                    super::helper_transfer::receivers_are_entry_type_reading_ufcs(
                        index, test, owner, line,
                    )
                } else {
                    super::helper_transfer::receivers_are_entry_type(index, test, owner, line)
                }
            });
    identity && !imports_foreign
}

/// The related tests whose calls of the owner's name run the owner (#22961),
/// or `None` when one of them may run another function of that name.
///
/// A name no other function has settles every test. A method shares its name
/// with methods of other types in most crates (`step`, `apply`, `next_state`),
/// and there the receiver settles the call: every call of the name in the test
/// must be on a value of the owner's type, and the type's name in the test
/// must mean the one declared beside the owner's `impl`. A test that runs only
/// another type's method of the name says nothing about the owner and is left
/// out. A trait method of the name may be found before the inherent one, so it
/// settles nothing.
fn arm_reading_tests_of_owner<'t>(
    owner: &FunctionSummary,
    related_tests: &[&'t TestSummary],
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<Vec<&'t TestSummary>> {
    use crate::analysis::facts::FunctionContainer;
    if super::helper_transfer::callee_is_unique(&owner.name, index) {
        return Some(related_tests.to_vec());
    }
    let functions = index.functions();
    if !matches!(owner.item.container, FunctionContainer::Inherent { .. })
        || !owner.item.has_self_param
        || index
            .call_identity_memos
            .function_positions_named(index, &owner.name)
            .iter()
            .filter_map(|&position| functions.get(position))
            .any(|function| {
                !matches!(
                    function.item.container,
                    FunctionContainer::Inherent { .. } | FunctionContainer::Free
                )
            })
    {
        return None;
    }
    let mut own = Vec::new();
    for &test in related_tests {
        if super::other_receiver_method::test_runs_only_another_type(index, test, owner) {
            continue;
        }
        if !super::other_receiver_method::test_calls_only_the_owner(index, test, owner) {
            return None;
        }
        own.push(test);
    }
    (!own.is_empty()).then_some(own)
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
    // A partial index cannot show which function a name means.
    if related_tests.is_empty() || !workspace_complete {
        return None;
    }
    let selector = super::arm_selection::ArmSelector::establish(probe, owner)?;
    let related_tests = &arm_reading_tests_of_owner(owner, related_tests, index)?;
    let selector =
        selector.in_workspace(index, related_tests.iter().map(|test| test.file.as_path()));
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
    // A test of another type's method of the name is read as well: its
    // mentions of the name do not run the owner (#22961).
    let mut read_tests = related_tests.clone();
    if !super::helper_transfer::callee_is_unique(&owner.name, index) {
        read_tests.extend(index.tests().iter().filter(|test| {
            test.body.contains(owner.name.as_str())
                && !related_tests.iter().any(|related| {
                    related.file == test.file && related.start_line == test.start_line
                })
                && super::other_receiver_method::test_runs_only_another_type(index, test, owner)
        }));
    }
    // A call's input names the first arm it enters, not every arm it runs
    // (#12078 review): an owner that may run again from inside its own call
    // (`Size::Small => price_cents(Size::Medium)`, a helper or function value
    // that calls it back, an operator or `Display` impl that names it) can
    // run the arm from a call that selects another one. Read after every
    // test, so a test that selects the arm skips the workspace scan.
    if owner_may_call_itself(
        owner,
        &functions_by_name,
        index,
        &read_tests,
        UnreadItems::Refuse,
    ) {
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
pub(in crate::analysis) fn missing_guard_entry_discriminator(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    related_tests: &[&TestSummary],
    flow_sinks: &[FlowSinkFact],
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
    unread: UnreadItems,
) -> Option<MissingDiscriminatorFact> {
    let reads_the_guard = match probe.family {
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion | ProbeFamily::ErrorPath => true,
        // RIPR-SPEC-0263 (#11147): an error-variant return under an
        // unentered `if` reads the guard on any diff shape. #12414: an
        // inserted return value reads the same guard. Its line is new, so the
        // #8659 baseline fold has no before-text to substitute and cannot
        // refuse it; the refusals below still hold.
        ProbeFamily::ReturnValue => {
            probe.before.is_none()
                || flow_sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ErrorVariant)
        }
        _ => false,
    };
    if !reads_the_guard {
        return None;
    }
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
        || owner_named_outside_related_tests(index, &owner.name, related_tests, unread)
    {
        return None;
    }
    // The read macros are trusted by name, so a workspace that defines,
    // imports or may glob in another macro under one of those names
    // (`macro_rules! println { .. }`) leaves that trust unestablished.
    if read_macro_name_rebound(index, related_tests) {
        return None;
    }
    let mut inputs = Vec::new();
    let mut read_a_call = false;
    let path_module = std::cell::OnceCell::new();
    for test in related_tests {
        if may_reach_owner_unread(test, &owner.name, &functions_by_name) {
            return None;
        }
        // #18328: every mention of the owner is in a related test (checked
        // above) and no helper this test calls reaches it, so a test linked
        // only by file or name that never spells the owner cannot run it.
        if !test_spells_name(test, &owner.name)
            && !*path_module.get_or_init(|| mounts_path_module(index))
        {
            continue;
        }
        inputs.extend(guard.unentered_inputs(test)?);
        read_a_call = true;
    }
    read_a_call.then(|| guard_unentered_fact(&guard, inputs, flow_sinks))
}

/// Whether any indexed source mounts a module with `#[path = ..]`. Such a
/// file may sit outside the index (generated, ignored), so a call there that
/// runs the owner is never seen; readings that drop a test for never
/// spelling the owner keep it instead (#18328 review).
pub(in crate::analysis) fn mounts_path_module(
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    index
        .files()
        .values()
        .any(|file| source_mounts_path_module(&file.source))
}

/// Spacing is free inside an attribute (`#[ path = ..]`), and
/// `#[cfg_attr(cond, path = ..)]` mounts a module too, so any `path =` in a
/// file that uses `cfg_attr` counts. Reads without allocating, since a
/// reading may ask once per finding.
fn source_mounts_path_module(source: &str) -> bool {
    let assigns = |rest: &str| rest.trim_start().starts_with('=');
    let attr_path = source.match_indices('#').any(|(at, _)| {
        source[at + 1..]
            .trim_start()
            .strip_prefix('[')
            .and_then(|rest| rest.trim_start().strip_prefix("path"))
            .is_some_and(assigns)
    });
    attr_path
        || (source.contains("cfg_attr")
            && source.match_indices("path").any(|(at, _)| {
                let before = source[..at].chars().next_back();
                !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                    && assigns(&source[at + 4..])
            }))
}

/// Whether any of `tests` calls an indexed helper that (transitively) names
/// `owner` or invokes an unread macro, or itself invokes an unread macro, so
/// it may run the owner without spelling it (#18328 review). The function map
/// is built only when there is a test to check.
pub(in crate::analysis) fn tests_may_reach_owner_unread<'t>(
    tests: impl IntoIterator<Item = &'t TestSummary>,
    owner: &str,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let mut functions_by_name = None;
    tests.into_iter().any(|test| {
        let functions_by_name = functions_by_name.get_or_insert_with(|| {
            let mut map = std::collections::BTreeMap::<&str, Vec<_>>::new();
            for function in index.functions() {
                map.entry(function.name.as_str())
                    .or_default()
                    .push(function);
            }
            map
        });
        may_reach_owner_unread(test, owner, functions_by_name)
    })
}

/// Whether `test`'s body or attributes spell `name` as a whole word, or the
/// test is macro-generated. Comments and strings are not masked, so a
/// spelling there counts and keeps the test in a reading (#18328).
fn test_spells_name(test: &TestSummary, name: &str) -> bool {
    test.generated.is_some()
        || super::reveal::contains_as_whole_word(&test.body, name)
        || test
            .attrs
            .iter()
            .any(|attr| super::reveal::contains_as_whole_word(attr, name))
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
    unread: UnreadItems,
) -> bool {
    owner_may_reenter(owner, functions_by_name)
        || invokes_unread_macro(&owner.body)
        || owner_named_outside_related_tests(index, &owner.name, related_tests, unread)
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
    // The test's own `fn name()` header reads as a call to itself, and a test
    // of the same name in another module is not what it runs (#22961).
    let header = format!("fn {}", test.name);
    let mut of_its_name = test.body_calls().filter(|call| call.name == test.name);
    let only_its_header = of_its_name
        .next()
        .is_some_and(|call| call.text.contains(&header))
        && of_its_name.next().is_none();
    // Follow helpers transitively: `check_none()` may call `inner(None)`,
    // which calls the owner. Only a different indexed function is a helper.
    let mut pending = test
        .body_calls()
        .map(|call| call.name.as_str())
        .filter(|name| *name != owner && !(only_its_header && *name == test.name))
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
pub(in crate::analysis) fn owner_named_outside_related_tests(
    index: &crate::analysis::rust_index::RustIndex,
    owner: &str,
    related_tests: &[&TestSummary],
    unread: UnreadItems,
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
            || (unread == UnreadItems::Refuse
                && crate::analysis::extract::mask_comments_and_strings(&file.source)
                    .contains("include!"))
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
            .find(|(_, ch)| !(crate::analysis::is_name_letter(ch) || *ch == '_'))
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
/// module counts as unresolved, which only withholds the guard reading. A
/// site that reaches none of `related_tests` does not (#16197): the reading
/// only withholds credit, and the pin it holds back looks past that site.
fn read_macro_name_rebound(
    index: &crate::analysis::rust_index::RustIndex,
    related_tests: &[&TestSummary],
) -> bool {
    macro_names_rebound_for(index, READ_MACROS, related_tests.iter().copied())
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
    !names_rebound_sites(index, names, false).is_empty()
}

/// #16197: [`macro_names_rebound`] for the bare calls `tests` write. A site
/// that binds a name only through a macro expansion (an unread `include!`)
/// counts only when it reaches one of them, by the rule that lets the
/// owner-value pin trust the same call. A reading that withholds credit must
/// ask this: were it to stand down for a site the pin looks past, nothing
/// would hold the pin back at inputs where both versions agree. For the same
/// reason a `#[macro_use]` module is read in its indexed file (#17911).
///
/// `names` outside the core prelude (`vec`, `println`) follow the same rule.
/// Under `#![no_std]` an expansion could bind one, so only a reading that
/// withholds credit may pass them.
pub(in crate::analysis) fn macro_names_rebound_for<'a>(
    index: &crate::analysis::rust_index::RustIndex,
    names: &[&str],
    tests: impl IntoIterator<Item = &'a TestSummary>,
) -> bool {
    names_rebound_sites(index, names, true).reach_any(index, tests)
}

/// Whether an unread macro expansion could bind one of the assertion macros
/// but reaches none of `tests`, so the owner-value pin looks past it
/// ([`macro_names_rebound_for`]).
pub(in crate::analysis) fn unread_expansion_looked_past(
    index: &crate::analysis::rust_index::RustIndex,
    tests: &[&TestSummary],
) -> bool {
    let sites = names_rebound_sites(index, &ASSERTION_MACROS, true);
    !sites.is_empty() && !sites.reach_any(index, tests.iter().copied())
}

/// What a skipped-change reading does with an item it cannot read: an
/// `include!`, or a macro called in item position.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::analysis) enum UnreadItems {
    /// Stand down: the item may run the owner with an input no test shows.
    Refuse,
    /// Read the related tests alone. The answer says they skip the change,
    /// not that nothing else reaches it, so it may only withhold credit.
    LookPast,
}

/// The memoized [`rebound_scan`]. `resolve` follows `#[macro_use]` modules to
/// their indexed files; otherwise each counts as binding every name.
pub(super) fn names_rebound_sites(
    index: &crate::analysis::rust_index::RustIndex,
    names: &[&str],
    resolve: bool,
) -> std::sync::Arc<ReboundSites> {
    index
        .call_identity_memos
        .macro_rebound(rebound_key(names, resolve), || {
            if resolve {
                super::owner_pin::rebound_scan_through_modules(index, names)
            } else {
                rebound_scan(index, names, &|_, _, _| false)
            }
        })
}

/// The indexed sites that bind a requested macro name to something other
/// than the standard macro.
#[derive(Debug, Default)]
pub(in crate::analysis) struct ReboundSites {
    /// A site that may rebind the name for a call anywhere.
    anywhere: bool,
    /// #16197: files holding a site that binds the name only through a macro
    /// expansion, each with whether the site may reach a test in that file.
    expansion: std::collections::BTreeSet<(std::path::PathBuf, bool)>,
}

impl ReboundSites {
    pub(super) fn is_empty(&self) -> bool {
        !self.anywhere && self.expansion.is_empty()
    }

    /// Whether a site may rebind the name for a call in one of `tests`.
    pub(super) fn reach_any<'a>(
        &self,
        index: &crate::analysis::rust_index::RustIndex,
        tests: impl IntoIterator<Item = &'a TestSummary>,
    ) -> bool {
        self.anywhere
            || (!self.expansion.is_empty()
                && tests.into_iter().any(|test| {
                    self.expansion.iter().any(|(holding, own_file)| {
                        super::owner_pin::expansion_site_reaches(
                            holding, *own_file, &test.file, index,
                        )
                    })
                }))
    }
}

/// Resolves an out-of-line module declaration (file, line, declaration text)
/// to its indexed file, for [`rebound_scan`].
pub(super) type ModuleResolved<'a> = &'a (dyn Fn(&std::path::Path, usize, &str) -> bool + Sync);

/// The sites in one indexed file that bind one of `names`, or `None` for a
/// file whose macro candidates can bind none of them (no parse). A pure
/// reading of that file, so [`rebound_scan`] and [`prime_rebound_scans`] may
/// read files in any order and on any thread.
fn file_rebound_sites(
    index: &crate::analysis::rust_index::RustIndex,
    path: &std::path::Path,
    file: &crate::analysis::rust_index::FileFactsView<'_>,
    names: &[&str],
    module_resolved: ModuleResolved<'_>,
    reuse: Option<&crate::analysis::seam_cache::RepoMacroSiteScanCache>,
) -> Option<Vec<crate::analysis::syntax::MacroBindingSite>> {
    if file
        .macro_candidates
        .as_deref()
        .is_some_and(|candidates| names.iter().all(|name| !candidates.may_bind(name)))
    {
        return None;
    }
    // #11613: a file whose text a stored scan holds is not parsed again, so
    // a repeat check after an edit reads the edited files.
    Some(
        super::owner_pin::stored_macro_binding_sites(
            reuse,
            &file.source,
            index.macro_scope_crates(),
            names,
            &|line, declaration| module_resolved(path, line, declaration),
            &|krate| index.drop_in_manifests.verified_root(path, krate),
        )
        .into_iter()
        .map(|(_, site)| site)
        .collect(),
    )
}

impl ReboundSites {
    /// Adds one file's sites, in source order. `true` once a site may rebind
    /// the name anywhere: the scan's answer is settled and it reads no
    /// further file.
    fn absorb(
        &mut self,
        path: &std::path::Path,
        sites: &[crate::analysis::syntax::MacroBindingSite],
    ) -> bool {
        for site in sites {
            if !super::owner_pin::binds_through_expansion(site) {
                self.anywhere = true;
                return true;
            }
            self.expansion.insert((
                path.to_path_buf(),
                super::owner_pin::expansion_reaches_own_file(site),
            ));
        }
        false
    }
}

/// The unmemoized whole-index rebound scan [`macro_names_rebound`]
/// caches. Files are read in index order and the scan stops at the first
/// site that rebinds a name anywhere.
pub(super) fn rebound_scan(
    index: &crate::analysis::rust_index::RustIndex,
    names: &[&str],
    module_resolved: ModuleResolved<'_>,
) -> ReboundSites {
    let mut found = ReboundSites::default();
    let reuse = super::owner_pin::stored_macro_scans(index);
    for (path, file) in index.files().iter() {
        if let Some(sites) =
            file_rebound_sites(index, path, &file, names, module_resolved, reuse.as_deref())
            && found.absorb(path, &sites)
        {
            return found;
        }
    }
    found
}

/// The assertion macros whose rebinding the input-assertion reading asks
/// about ([`super::owner_pin::OwnerPinSyntax::input_assertion_rebinding`]).
pub(super) const INPUT_ASSERTION_MACROS: [&str; 5] = [
    "assert",
    "debug_assert",
    "assert_eq",
    "assert_ne",
    "matches",
];

/// The three assertion macros most readings ask about.
pub(super) const ASSERTION_MACROS: [&str; 3] = ["assert", "assert_eq", "assert_ne"];

/// The rebound scans nearly every classified probe asks for first: the
/// input-assertion reading, the looked-past expansion check and the two
/// assertion-family refusals.
const PRIMED_REBOUND_SCANS: [(bool, &[&str]); 4] = [
    (false, &INPUT_ASSERTION_MACROS),
    (true, &ASSERTION_MACROS),
    (false, &ASSERTION_MACROS),
    (false, &super::owner_pin::ADMITTED_ASSERTION_MACROS),
];

/// Fills the [`names_rebound_sites`] memo for [`PRIMED_REBOUND_SCANS`]
/// before any probe is queued (#21592).
///
/// Each of those scans otherwise ran in line on the classify worker that
/// asked first, and workers that miss the memo together each run it, so a
/// four-worker run walked the corpus four times per name set. Here each
/// file is read for every name set on one thread, so the sets share its
/// memoized parse, and the files are read over the pool, as
/// [`super::owner_pin::OwnerPinSyntax::prime_workspace_macro_scan`] reads
/// its scan. Each memo entry is the ordered fold [`rebound_scan`] computes,
/// so no answer changes.
///
/// The input-assertion reading asks its module-resolving scan only where
/// the unresolved one found a site
/// ([`super::owner_pin::OwnerPinSyntax::input_assertion_rebinding`]), so
/// that scan is primed in a second pass under the same condition: a
/// workspace with no such site never pays for it.
pub(in crate::analysis) fn prime_rebound_scans(index: &crate::analysis::rust_index::RustIndex) {
    super::owner_pin::with_primed_scan_fan_out(|| {
        let through_modules = super::owner_pin::module_resolver(index);
        let files: Vec<_> = index.files().iter().collect();
        let unresolved_input =
            prime_rebound_pass(index, &files, &through_modules, &PRIMED_REBOUND_SCANS)
                .into_iter()
                .next();
        if unresolved_input.is_some_and(|sites| !sites.is_empty()) {
            prime_rebound_pass(
                index,
                &files,
                &through_modules,
                &[(true, &INPUT_ASSERTION_MACROS)],
            );
        }
    });
}

/// One priming pass: fills the memo for each of `scans` and returns the
/// entries in the same order.
fn prime_rebound_pass(
    index: &crate::analysis::rust_index::RustIndex,
    files: &[(
        &std::path::PathBuf,
        crate::analysis::rust_index::FileFactsView<'_>,
    )],
    through_modules: ModuleResolved<'_>,
    scans: &[(bool, &[&str])],
) -> Vec<std::sync::Arc<ReboundSites>> {
    let unresolved: ModuleResolved<'_> = &|_, _, _| false;
    let resolver = |resolve: bool| if resolve { through_modules } else { unresolved };
    let mut found: Vec<ReboundSites> = scans.iter().map(|_| ReboundSites::default()).collect();
    // A scan is settled once a site rebinds a name anywhere; the in-line
    // scan reads no file past it. Reading a bounded batch at a time keeps
    // that: a settled name set drops out of the later batches, and no batch
    // is read once every set has settled.
    let mut settled = vec![false; scans.len()];
    let reuse = super::owner_pin::stored_macro_scans(index);
    for batch in files.chunks(PRIMED_REBOUND_BATCH) {
        if settled.iter().all(|settled| *settled) {
            break;
        }
        let per_file = super::owner_pin::map_scans(batch, |(path, file)| {
            scans
                .iter()
                .zip(&settled)
                .map(|((resolve, names), settled)| {
                    (!settled)
                        .then(|| {
                            file_rebound_sites(
                                index,
                                path,
                                file,
                                names,
                                resolver(*resolve),
                                reuse.as_deref(),
                            )
                        })
                        .flatten()
                })
                .collect::<Vec<_>>()
        });
        for (slot, found) in found.iter_mut().enumerate() {
            for ((path, _), scans) in batch.iter().zip(&per_file) {
                if settled[slot] {
                    break;
                }
                if let Some(sites) = &scans[slot] {
                    settled[slot] = found.absorb(path, sites);
                }
            }
        }
    }
    scans
        .iter()
        .zip(found)
        .map(|((resolve, names), found)| {
            index
                .call_identity_memos
                .macro_rebound(rebound_key(names, *resolve), || found)
        })
        .collect()
}

/// How many files [`prime_rebound_scans`] reads before it folds them and
/// drops the name sets that have settled.
const PRIMED_REBOUND_BATCH: usize = 256;

/// The [`names_rebound_sites`] memo key: the module-edge reading and the
/// sorted requested name set.
fn rebound_key(names: &[&str], resolve: bool) -> (bool, Vec<String>) {
    let mut key: Vec<String> = names.iter().map(ToString::to_string).collect();
    key.sort();
    key.dedup();
    (resolve, key)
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
                .find(|(_, ch)| !(crate::analysis::is_name_letter(ch) || *ch == '_'))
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
                            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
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
            if super::literal_assertion::compares_fresh_field_projection(probe, test, assertion, index) {
                return false;
            }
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
                // pins the constructed variant field by a literal pattern;
                // #17428: `assert_eq!(owner(..), Err(E::V { f: 0 }))` pins
                // it by an exact equality on the whole wrapped value.
                || owner_fn.is_some_and(|owner| {
                    // A `#[should_panic]` test passes when the assertion fails.
                    if test
                        .attrs
                        .iter()
                        .map(String::as_str)
                        .chain(std::iter::once(test.body.as_str()))
                        .any(|text| text.contains("should_panic"))
                    {
                        return false;
                    }
                    let changed = super::variant_field_pattern::ConstructedField {
                        owner_body: &owner.body,
                        owner_start_line: owner.start_line,
                        owner_name: &owner.name,
                        probe_line: probe.location.line,
                        probe_expression: &probe.expression,
                    };
                    let names_owner = |qualifier: &[String]| {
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
                    };
                    let heads = |last: &str| {
                        *variant_heads
                            .borrow_mut()
                            .entry(last.to_string())
                            .or_insert_with(|| {
                                super::variant_field_pattern::production_literal_heads(index, last)
                            })
                    };
                    super::variant_field_pattern::pattern_pins_constructed_field(
                        &changed,
                        &test.body,
                        &assertion.text,
                        &names_owner,
                        &heads,
                    ) || probe.before.as_deref().is_some_and(|before| {
                        super::variant_field_pattern::equality_pins_constructed_field(
                            &super::variant_field_pattern::ChangedInitializer {
                                field: &changed,
                                before,
                            },
                            &test.body,
                            &assertion.text,
                            &names_owner,
                            &heads,
                            &|path| !super::custom_eq::pushed_element_may_compare_leniently(path, index),
                        )
                    })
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
            if field.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_') {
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
                .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
            .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.'));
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
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
                    .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'));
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
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
            .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
                .all(|ch| ch == '_' || crate::analysis::name_letter::is_settled_name_letter(ch))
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
                .trim_start_matches(|c: char| crate::analysis::is_name_letter(c) || c == '_')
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
        .is_some_and(|first| first.is_alphabetic() || first == '_');
    (starts_ident && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_'))
        .then_some(name)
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
                        && name.starts_with(|ch: char| {
                            crate::analysis::starts_value_name(ch) || ch == '_'
                        })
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
    /// #17961: the owner whose body says which fields of a record
    /// argument it reads; without it a record literal keeps all its values.
    field_owner: Option<&'a FunctionSummary>,
}

type ReceiverReader<'a> = dyn Fn(&TestSummary, &str) -> Option<String> + 'a;

impl<'a> ReceiverParameters<'a> {
    fn none() -> Self {
        Self {
            names: Vec::new(),
            value: None,
            text_cells: false,
            index: None,
            field_owner: None,
        }
    }

    fn reading_fields_of(self, owner: &'a FunctionSummary) -> Self {
        Self {
            field_owner: Some(owner),
            ..self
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

/// The most input rows one owner call may contribute from rstest `#[case]`
/// rows crossed with a constant-row `for` table (RIPR-SPEC-0186, #18002).
/// Both factors are literal rows written in the test, so the product is
/// bounded by source size, but it is quadratic; this keeps one call's
/// expansion small next to the other activation work.
const CASE_TABLE_ROW_BUDGET: usize = 4096;

/// Whether `case_rows` rstest cases times `table_rows` constant-table rows
/// fit [`CASE_TABLE_ROW_BUDGET`]. An overflowing product is over budget.
fn case_table_product_within_budget(case_rows: usize, table_rows: usize) -> bool {
    case_rows
        .checked_mul(table_rows)
        .is_some_and(|rows| rows <= CASE_TABLE_ROW_BUDGET)
}

/// Whether any related-test call to the owner, or to its helper chain's entry
/// function, crossed rstest `#[case]` rows with a constant-row table past
/// [`CASE_TABLE_ROW_BUDGET`] (#18002). Every same-named call counts: a call
/// this over-counts only turns a reading into an unresolved one.
pub(in crate::analysis) fn case_table_budget_exhausted(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    if !related_tests
        .iter()
        .any(|test| crate::analysis::value_resolution::rstest_case_row_count(test) > 0)
    {
        return false;
    }
    let entry = helper_chain
        .and_then(|chain| chain.hops.last())
        .map(|hop| &hop.caller);
    std::iter::once(owner).chain(entry).any(|function| {
        let mut exhausted = false;
        owner_call_parameter_values_reporting(
            related_tests,
            &function.name,
            is_free(function),
            &function_parameters(function),
            |_, _| true,
            &ReceiverParameters::reading_text_cells(true).reading_files_of(index),
            &mut exhausted,
        );
        exhausted
    })
}

/// Why a boundary is unresolved when [`case_table_budget_exhausted`] holds.
pub(in crate::analysis) fn case_table_budget_reason() -> String {
    format!(
        "a related rstest test runs its `#[case]` rows across a constant-row `for` table, giving one call more than {CASE_TABLE_ROW_BUDGET} input rows, so ripr reads none of that call's inputs and cannot tell which side of the boundary they reach; fewer cases or table rows in that test would keep its inputs readable"
    )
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
    let mut budget_exhausted = false;
    owner_call_parameter_values_reporting(
        related_tests,
        owner_name,
        free_owner,
        parameters,
        keep,
        receivers,
        &mut budget_exhausted,
    )
}

/// [`owner_call_parameter_values_where`], also setting `budget_exhausted`
/// when a call's case-by-table expansion passed [`CASE_TABLE_ROW_BUDGET`]
/// and so contributed no rows (#18002).
fn owner_call_parameter_values_reporting(
    related_tests: &[&TestSummary],
    owner_name: &str,
    free_owner: bool,
    parameters: &[String],
    keep: impl Fn(&TestSummary, &crate::analysis::facts::CallFact) -> bool,
    receivers: &ReceiverParameters<'_>,
    budget_exhausted: &mut bool,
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
            // of them (a literal or `let`). An rstest `#[case]` column reads
            // whole case rows (columns of one row stay together), crossed
            // with the table when there is one (#7127, #18002).
            let cells = arguments
                .iter()
                .enumerate()
                .filter_map(|(idx, argument)| {
                    let parameter = parameters.get(idx)?;
                    if let Some(values) = receivers.cell(test, parameter, argument) {
                        return Some((parameter, values, argument.trim(), false));
                    }
                    let values = record_field_parts(receivers.field_owner, parameter, argument)
                        .iter()
                        .flat_map(|part| {
                            owner_row_argument_values(
                                test,
                                part,
                                receivers.text_cells,
                                receivers.fold_scope(test),
                            )
                        })
                        .collect::<Vec<_>>();
                    let table_column = !values.is_empty()
                        && crate::analysis::syntax::constant_table_column(
                            &test.body,
                            crate::analysis::syntax::dereferenced_identifier(argument),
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
                // Past the expansion budget the call contributes no rows,
                // never a truncated or invented subset, and the caller is
                // told so it can keep the boundary unresolved (#18002).
                if !case_table_product_within_budget(readable_case_rows.len(), table_height) {
                    *budget_exhausted = true;
                    continue;
                }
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

/// Whether the owner's argument list, opening at or after `from` in the
/// masked text, indexes a value, opens a block or reads a tuple field. Each
/// selects part of what is written (`&"a"[1..]` is empty, `if c { "" } else
/// { "a" }` is one arm, `("", "a").1` is the second), and the cell reader
/// takes the first literal it finds, so such an argument is no row (#12771).
/// The masked text keeps byte positions, so the character before a bracket
/// is read from the original: a string's closing quote is masked away.
fn argument_list_selects_a_part(original: &str, masked: &str, from: usize) -> bool {
    if original.len() != masked.len() {
        return true;
    }
    let mut depth = 0usize;
    for (offset, ch) in masked[from..].char_indices() {
        let at = from + offset;
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return false;
                }
            }
            '{' => return true,
            '.' if original[..at].trim_end().ends_with(')') => return true,
            '[' => {
                let before = original[..at].trim_end();
                let word: String = before
                    .chars()
                    .rev()
                    .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
                    .collect();
                let indexes = match before.chars().next_back() {
                    Some('"' | ')' | ']') => true,
                    // `&mut [u8]` and `as [u8; 2]` name a type.
                    Some(_) => !word.is_empty() && word != "tum" && word != "sa",
                    None => false,
                };
                if indexes {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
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
    // callee), `>` (turbofish) or `!` (macro) is a call. Only the owner's own
    // argument list is judged (#12771): text after its closing parenthesis is
    // the rest of the statement (`, Err(1))` of an `assert_eq!`), not an
    // argument. An argument list that does not start here or never closes
    // declines.
    let chars: Vec<char> = arguments.chars().collect();
    if chars.first() != Some(&'(') {
        return false;
    }
    let mut depth = 0usize;
    let Some(close) = chars.iter().position(|ch| {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0
    }) else {
        return false;
    };
    // A second owner call in the same text (`let _ = f(""); assert_eq!(f("a"),
    // 'A');` on one line) keeps declining: the line's assertion cannot be
    // told to belong to this call.
    if chars[close + 1..]
        .iter()
        .collect::<String>()
        .contains(owner_name)
    {
        return false;
    }
    let chars = &chars[..=close];
    // An index, a block or a tuple field selects part of what is written
    // (`&"a"[1..]` is empty, `if c { "" } else { "a" }` is one arm,
    // `("", "a").1` is the second), and the cell reader takes the first
    // literal it finds, so such an argument is no row either (#12771).
    if argument_list_selects_a_part(call_text, &masked, start + owner_name.len()) {
        return false;
    }
    !chars.iter().enumerate().skip(1).any(|(idx, ch)| {
        *ch == '('
            && chars.get(idx - 1).is_some_and(|prev| {
                crate::analysis::is_name_letter(prev) || matches!(prev, '_' | ']' | ')' | '>' | '!')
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

/// How many times `text` spells a call of `name`, outside comments and
/// strings.
fn named_call_count(text: &str, name: &str) -> usize {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            !masked[..*at].chars().next_back().is_some_and(is_ident_char)
                && masked[at + name.len()..]
                    .trim_start()
                    .starts_with(['(', ':'])
        })
        .count()
}

/// Whether every related-test call to the owner, and to its helper chain's
/// entry function, supplies at least one readable argument, so each one has a
/// row in [`call_values_for_owner`] (#18044). Calls are read one argument list
/// at a time: an unreadable call beside a readable one on the same line still
/// counts. An associated owner's reader takes only the first call on a line,
/// so a line with two of them is unread. A call written in a credited test
/// helper supplies nothing, because its arguments are the helper's own
/// parameters.
fn every_boundary_call_supplies_input(
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    // An entry without parameters takes no input to read. The test function
    // itself can be recorded as one.
    let entry = helper_chain
        .and_then(|chain| chain.hops.last())
        .map(|hop| &hop.caller)
        .filter(|caller| !function_parameters(caller).is_empty());
    std::iter::once(owner).chain(entry).all(|function| {
        related_tests.iter().all(|test| {
            let scope = super::argument_fold::FoldScope::of_test(test, index);
            test.calls
                .iter()
                .filter(|call| {
                    call.name == function.name
                        && super::call_identity::qualified_owner_calls_resolve(
                            index, function, test, &call.text, call.line,
                        )
                })
                .all(|call| {
                    let rows =
                        owner_call_argument_rows(&call.text, &function.name, is_free(function));
                    (test.start_line..=test.end_line).contains(&call.line)
                        && !rows.is_empty()
                        && (is_free(function) || named_call_count(&call.text, &function.name) == 1)
                        && rows.iter().all(|arguments| {
                            arguments.iter().any(|argument| {
                                !owner_row_argument_values(test, argument, false, scope).is_empty()
                            })
                        })
                })
        })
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
        &ReceiverParameters::reading_text_cells(text_cells)
            .reading_files_of(index)
            .reading_fields_of(owner),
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
            while idx < chars.len()
                && (crate::analysis::is_name_letter(chars[idx]) || chars[idx] == '_')
            {
                idx += 1;
            }
            previous = Some('0');
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let start = idx;
            while idx < chars.len()
                && (crate::analysis::is_name_letter(chars[idx]) || chars[idx] == '_')
            {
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
        field_owner: None,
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .filter(|word| {
            word.starts_with(|c: char| crate::analysis::starts_value_name(c) || c == '_')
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
        .find(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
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
                .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
    line.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
    // #19481: `10 < input` is read as `input > 10`, before and after alike.
    let expression = mirrored_comparison::literal_on_the_right(&expression);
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
        (
            mirrored_comparison::literal_on_the_right(&before),
            before_explicit,
        )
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

/// Whether a `return_value` seam's expression is one bare ordering comparison
/// (`s.len() >= 8`, `return total > LIMIT;`). Its result is the same for every
/// input on one side of the limit, so an exact check of it at any input says
/// nothing about the limit itself (#23030). `==` and `!=`, a compound
/// condition and a comparison nested in a call are not one.
pub(in crate::analysis) fn returns_ordering_comparison(expression: &str) -> bool {
    let (expression, _) = strip_explicit_return(expression);
    is_top_level_comparison(&expression)
        && single_comparison(&expression)
            .is_some_and(|(operator, _, _)| !matches!(operator, "==" | "!="))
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
            // A `!` counts only as `!=`: the `!` of `write!(..)` or a
            // negation is no comparison (#16114 queue look-ahead).
            '!' if depth == 0 && chars.get(index) == Some(&'=') => top_level += 1,
            '<' | '>' | '=' if depth == 0 => top_level += 1,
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
pub(super) fn changed_line_is_first_decision(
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
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    let changed = condition_without_layout(comparison);
    if let Some(before) = before {
        let before_operands = top_level_connective_operands(before)?;
        if before_operands
            .iter()
            .any(|operand| condition_without_layout(operand) == changed)
        {
            return None;
        }
    }
    Some(comparison)
}

/// `text` cut to its condition (no leading `if`, no block) with the
/// whitespace outside string and char literals removed, so two spellings of
/// one condition compare equal.
pub(super) fn condition_without_layout(text: &str) -> String {
    let cleaned = clean_operand(text);
    let in_literal = literal_body_bytes(&cleaned);
    cleaned
        .char_indices()
        .filter(|(at, character)| {
            !character.is_whitespace() || in_literal.get(*at).copied().unwrap_or(false)
        })
        .map(|(_, character)| character)
        .collect()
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
            .is_some_and(|first| first.is_alphabetic() || first == '_')
            && segment
                .chars()
                .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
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

pub(super) fn clean_operand(operand: &str) -> String {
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
        |facts| {
            crate::analysis::value_resolution::owner_scoped_constant(
                &owner.file,
                &facts.source,
                name,
                owner.start_line,
                crate::analysis::value_resolution::ConstantSpelling::of(name, operand),
            )
        },
    );
    Some(BoundaryConstant {
        name: name.to_string(),
        lookup,
        offset,
    })
}

/// The integers that the constants compared in `condition` hold (#21321):
/// `50` for `n > LIMIT` with `const LIMIT: i32 = 50;`.
pub(super) fn constant_boundary_literals(
    condition: &str,
    owner: &FunctionSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<String> {
    let Some((left, right)) = comparison_operands(condition) else {
        return Vec::new();
    };
    [left, right]
        .iter()
        .filter_map(|operand| {
            constant_operand_literal(operand, owner, index).or_else(|| {
                visible_operand(operand, None).map(|operand| operand.value.replace('_', ""))
            })
        })
        .collect()
}

/// The integer of the constant that one compared operand names, when the
/// owner's own module or `impl` declares it.
pub(super) fn constant_operand_literal(
    operand: &str,
    owner: &FunctionSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<String> {
    let constant = boundary_constant(owner, operand, index)?;
    visible_operand(operand, Some(&constant)).map(|operand| operand.value.replace('_', ""))
}

/// The statically visible value of the right-hand boundary operand: its
/// literal, or the literal value of the same-file constant it names.
fn visible_operand(operand: &str, constant: Option<&BoundaryConstant>) -> Option<ExactOperand> {
    if projects_tuple_field(operand) {
        return None;
    }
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

/// Whether `operand` reads a tuple field (`self.0`, `pair().1`, `rows[0].1`,
/// `p.0.1`). The index names a field; it is not a value the code compares with
/// (#20424). The point of a float (`1.0`) follows a number that is not itself
/// a field index.
fn projects_tuple_field(operand: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(operand);
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    masked.match_indices('.').any(|(dot, _)| {
        let index = masked[dot + 1..].trim_start();
        let head = masked[..dot].trim_end();
        if !index.starts_with(|ch: char| ch.is_ascii_digit()) || head.ends_with('.') {
            return false;
        }
        let word_at = head.trim_end_matches(is_word).len();
        let word = &head[word_at..];
        match word.chars().next() {
            Some(first) if first.is_ascii_digit() => head[..word_at].ends_with('.'),
            Some(_) => true,
            None => head.ends_with([')', ']', '}', '?']),
        }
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
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
            && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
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
            crate::analysis::is_name_letter(prev)
                || matches!(prev, '_' | ')' | ']' | '}' | '?' | '\'')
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
        && (crate::analysis::is_name_letter(chars[start - 1])
            || matches!(chars[start - 1], '_' | '.'))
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

/// Whether the `r` at `at` begins a literal prefix (`r`, `br`, `cr`) rather
/// than ending an identifier.
fn raw_prefix_starts_a_token(bytes: &[u8], at: usize) -> bool {
    let word = |index: usize| {
        bytes[index].is_ascii_alphanumeric() || !bytes[index].is_ascii() || bytes[index] == b'_'
    };
    match at.checked_sub(1) {
        None => true,
        Some(prev) if !word(prev) => true,
        Some(prev) => {
            matches!(bytes[prev], b'b' | b'c')
                && prev.checked_sub(1).is_none_or(|before| !word(before))
        }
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
    if super::boundary_pairing::argument_is_whole_byte_string_literal(argument) {
        return vec![argument.trim().to_string()];
    }
    let name = crate::analysis::syntax::dereferenced_identifier(argument);
    if !crate::analysis::syntax::is_row_access(name) {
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
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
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
    let mut resume = 0usize;
    for (idx, ch) in text.char_indices() {
        if idx < resume {
            continue;
        }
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
            // A raw string (`r#"'"'"#`) is one unit, like a char literal.
            '"' => match crate::analysis::extract::mask::raw_string_close(text.as_bytes(), idx) {
                Some(close) => resume = close + 1,
                None => in_string = true,
            },
            // A char or byte literal (`','`, `b')'`, `'"'`) is one unit,
            // never a delimiter (#7990); a lifetime is not closed here.
            '\'' => {
                if let Some(close) =
                    crate::analysis::extract::mask::char_literal_close(text.as_bytes(), idx)
                {
                    resume = close + 1;
                }
            }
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
            // #17997: an owner passed as a path (`rows.all(score)`) is fed
            // by rows no call argument shows, so a sibling exact call
            // (`score(n)` after `let n = 20`) does not clear the test.
            [Some(owner.name.as_str()), entry_name]
                .into_iter()
                .flatten()
                .any(|name| passed_as_path(&test.body, name))
                || opaque_row_array_without_owner_call(owner, test)
                || test.body_calls().any(|call| {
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
        .find_map(|line| {
            if (looks_like_table_row_loose(line) || looks_like_builder_method(line))
                && spelled_line_is_unreadable(line)
            {
                return Some(format!(
                    "a related test's table row or builder line nests deeper than {MAX_SPELLED_DEPTH} levels, so ripr cannot read the inputs it passes"
                ));
            }
            // #17997: a row array beneath a lowercase call
            // (`check_all(&[(2, true)])`, `normalize(&[..])`) is dropped from
            // the rows, but the call may pass it straight to the owner, so
            // the missing input is unresolved, not a named gap.
            let scan = scan_row_arrays(line);
            if scan.opaque || scan.opens_opaque_array {
                return Some(
                    "a related test passes a row array through a call ripr cannot read, so it cannot tell which rows reach the owner".to_string(),
                );
            }
            // #17997: a builder call whose argument list continues on the
            // next line (`.amount(base` / `+ 10)`) is read one line at a
            // time, so its operator tail is never seen as part of one
            // computed argument. Its value is not read, so a missing input
            // there is unresolved, not a named gap.
            builder_line_continues(line).then(|| {
                "a related test's builder call continues its argument list on the next line, so ripr cannot read the input it passes".to_string()
            })
        })
}

/// Whether a related test hands a row array to an opaque call
/// (`check_all(&[(2, true)])`, a helper-chain entry or a wrapper) and never
/// calls the owner itself: the rows may reach the owner through that call, so
/// no owner call argument shows them (#17997).
fn opaque_row_array_without_owner_call(owner: &FunctionSummary, test: &TestSummary) -> bool {
    !test.body_calls().any(|call| call.name == owner.name)
        && test.body.lines().map(str::trim).any(|line| {
            line.contains('[') && {
                let scan = scan_row_arrays(line);
                scan.opaque || scan.opens_opaque_array
            }
        })
}

/// Whether `name` is used in `body` as a value rather than called: a whole
/// word not followed by `(` or `!` (or a field `:`) and not preceded by `.`,
/// `fn` or `let` (`.all(score)`, `.map(score)`, `let f = p::score;`).
fn passed_as_path(body: &str, name: &str) -> bool {
    let structure = structural_bytes(body);
    let bytes = structure.as_slice();
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80;
    body.match_indices(name).any(|(start, _)| {
        let end = start + name.len();
        let before = &bytes[..start];
        let after = &bytes[end..];
        if before.last().copied().is_some_and(is_ident)
            || after.first().copied().is_some_and(is_ident)
            || bytes.get(start..end) != Some(name.as_bytes())
        {
            return false;
        }
        let before = String::from_utf8_lossy(before);
        let before = before.trim_end();
        let after = String::from_utf8_lossy(after);
        let after = after.trim_start();
        let called = after.starts_with(['(', '!']);
        let field = after.starts_with(':') && !after.starts_with("::");
        !(called
            || field
            || before.ends_with('.')
            || before.ends_with("fn")
            || before.ends_with("let"))
    })
}

/// Whether a builder-style line ends inside an unclosed method-call argument
/// list (`.amount(base`), so the argument continues on a following line.
fn builder_line_continues(line: &str) -> bool {
    if !looks_like_builder_method(line) {
        return false;
    }
    let mut open: Vec<usize> = Vec::new();
    for (pos, byte) in structural_bytes(line).into_iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => open.push(pos),
            b')' | b']' | b'}' => {
                open.pop();
            }
            _ => {}
        }
    }
    open.last().is_some_and(|&pos| {
        let prefix = line.get(..pos).unwrap_or_default().trim_end();
        let name =
            prefix.trim_end_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_');
        line.as_bytes().get(pos) == Some(&b'(')
            && name.len() < prefix.len()
            && name.trim_end().ends_with('.')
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
            .rsplit(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .next()
            .unwrap_or_default();
        return name == "vec" && opener != b'{';
    }
    // Identifier characters are Unicode (`café(10)`): an ASCII-only test
    // sent a non-ASCII callee into the bare-tuple branch (#17997).
    if !(crate::analysis::is_name_letter(last) || last == '_') {
        // `(`, `,`, `&`, `=` before the group: a bare tuple or array. A
        // call on a call (`f(x)(1)`, `rows[0](1)`), a generic call
        // (`f::<T>(1)`) or a bare block is not.
        return !matches!(last, ')' | ']' | '}' | '>' | '?') && opener != b'{';
    }
    let ident_start = prefix
        .char_indices()
        .rev()
        .take_while(|(_, ch)| crate::analysis::is_name_letter(ch) || *ch == '_')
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
        // #12771: a raw string is not the cooked string its quoted text
        // spells. Read from its first quote, `r"\n"` (two bytes) became the
        // one-byte `"\n"`, and `r#"a"b"#` was cut at its inner quote. A raw
        // string with no hash and no backslash spells the same value cooked
        // and is read as that; any other yields no value.
        if ch == 'r' && raw_prefix_starts_a_token(text.as_bytes(), byte_idx) {
            let rest = &text[byte_idx + 1..];
            let hashes = rest.bytes().take_while(|byte| *byte == b'#').count();
            if rest[hashes..].starts_with('"') {
                let body_start = byte_idx + 1 + hashes + 1;
                let closer = format!("\"{}", "#".repeat(hashes));
                let body_len = text[body_start..]
                    .find(&closer)
                    .unwrap_or(text.len() - body_start);
                let body = &text[body_start..body_start + body_len];
                if hashes == 0 && !body.contains('\\') {
                    values.push(format!("\"{body}\""));
                }
                let end = (body_start + body_len + closer.len()).min(text.len());
                idx = chars
                    .iter()
                    .position(|(at, _)| *at >= end)
                    .unwrap_or(chars.len());
                continue;
            }
        }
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
            // The close comes from `char_literal_close`, the one char-literal
            // reader: `'\u{2C}'` and `'\x41'` are each one value, not a
            // literal whose inner digits are read separately (#17997).
            if let Some(close) = char_literal_close(&chars, idx) {
                let (end_byte, end_ch) = chars[close];
                if let Some(value) = text.get(byte_idx..end_byte + end_ch.len_utf8()) {
                    values.push(value.to_string());
                    idx = close + 1;
                    continue;
                }
            }
        }
        // Boolean literals are exact inputs too (#3295). Both edges
        // must be identifier boundaries: `is_true`/`true_flag` are
        // identifiers, not booleans (#3295 review).
        for literal in ["true", "false"] {
            if text[byte_idx..].starts_with(literal) {
                let before = text[..byte_idx].chars().next_back();
                let after = text[byte_idx + literal.len()..].chars().next();
                let before_ok = !before.is_some_and(|prev_ch: char| {
                    crate::analysis::is_name_letter(prev_ch) || prev_ch == '_'
                });
                let after_ok = !after.is_some_and(|next_ch: char| {
                    crate::analysis::is_name_letter(next_ch) || next_ch == '_'
                });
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
            .is_some_and(|(_, prev_ch)| {
                crate::analysis::is_name_letter(prev_ch) || *prev_ch == '_'
            });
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
    if remaining.starts_with(|ch: char| ch.is_alphabetic() || ch == '_') {
        let suffix_len = remaining
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
    (line.starts_with('(') || line.starts_with('[') || has_row_array(line)) && line.contains(',')
}

/// The broad pre-#17997 reading: any line holding `[(`. Only the unreadable
/// deep-row guard uses it, so a deep row inside a wrapper stays fail-closed.
fn looks_like_table_row_loose(line: &str) -> bool {
    (line.starts_with('(') || line.starts_with('[') || line.contains("[(")) && line.contains(',')
}

/// What [`scan_row_arrays`] found on one line.
#[derive(Default)]
struct RowArrayScan {
    /// A `[(` row array whose enclosing groups all pass contents through.
    clean: bool,
    /// A `[(` row array beneath a call that may compute its elements, or an
    /// index such as `rows[(1, 2)]`.
    opaque: bool,
    /// The line ends inside an array opened beneath an opaque call
    /// (`check_all(&[`), so the rows on the next lines feed that call.
    opens_opaque_array: bool,
}

/// Whether `line` holds a `[(` row array and every one is clean: every
/// group enclosing it, and the array itself, passes its contents through
/// ([`group_is_transparent`]). `normalize(&[(10, true)])` hands its rows to a
/// lowercase call, so `10` is that call's operand, not a row (#17997). A
/// quoted `"[("` or char literal is masked and never matches. One dirty
/// array rejects the whole line.
fn has_row_array(line: &str) -> bool {
    let scan = scan_row_arrays(line);
    scan.clean && !scan.opaque
}

/// A std collection constructor (`HashMap::from([(1, 2)])`,
/// `Vec::from([..])`) stores its argument's elements; it does not compute
/// them, so its group passes rows through.
fn is_collection_from(prefix: &str) -> bool {
    let prefix = prefix.trim_end();
    let Some(path) = prefix
        .strip_suffix("::from")
        .or_else(|| prefix.strip_suffix("::from_iter"))
    else {
        return false;
    };
    let ty = path
        .rsplit(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .next()
        .unwrap_or_default();
    matches!(
        ty,
        "Vec"
            | "VecDeque"
            | "HashMap"
            | "BTreeMap"
            | "HashSet"
            | "BTreeSet"
            | "BinaryHeap"
            | "LinkedList"
    ) && !path[..path.len() - ty.len()].trim_end().ends_with('.')
}

fn scan_row_arrays(line: &str) -> RowArrayScan {
    let structure = structural_bytes(line);
    // One entry per open group: whether it passes its contents through, and
    // its opener.
    let mut open: Vec<(bool, u8)> = Vec::new();
    let mut opaque = 0usize;
    let mut scan = RowArrayScan::default();
    for (pos, byte) in structure.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => {
                let prefix = line.get(..pos).unwrap_or_default();
                // `for x in [(1, 2)]` iterates the rows: `in` is no callee.
                let transparent = group_is_transparent(prefix, *byte)
                    || is_collection_from(prefix)
                    || prefix
                        .trim_end()
                        .strip_suffix("in")
                        .is_some_and(|rest| rest.ends_with(char::is_whitespace));
                if *byte == b'[' && structure.get(pos + 1) == Some(&b'(') {
                    if opaque > 0 || !transparent {
                        scan.opaque = true;
                    } else {
                        scan.clean = true;
                    }
                }
                opaque += usize::from(!transparent);
                open.push((transparent, *byte));
            }
            b')' | b']' | b'}' => {
                if let Some((transparent, _)) = open.pop() {
                    opaque -= usize::from(!transparent);
                }
            }
            _ => {}
        }
    }
    scan.opens_opaque_array = open.last().is_some_and(|(_, opener)| *opener == b'[')
        && open.iter().any(|(transparent, _)| !transparent);
    scan
}

/// Groups opened minus closed on `line`, for following a multi-line array.
fn net_open_groups(line: &str) -> isize {
    structural_bytes(line)
        .into_iter()
        .fold(0isize, |net, byte| match byte {
            b'(' | b'[' | b'{' => net + 1,
            b')' | b']' | b'}' => net - 1,
            _ => net,
        })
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
    ///
    /// `builder` and `with_` are matched on whole names (#20534):
    /// `Request::builder()`, `order_builder.total(5)` and `.with_limit(5)`
    /// count, `rebuilder.run(1)` and `.forthwith_send(1)` do not.
    ///
    /// The named setters stay exact method spellings (`.amount(`). Whether
    /// such a method belongs to a builder cannot be read from one line of
    /// text, so a user method with one of these names is still read as a
    /// setter. That only makes the line's values candidates for what the
    /// test passes; it never credits an assertion.
    fn of(line: &str) -> Option<Self> {
        if !(line.contains('.') && line.contains('(')) {
            return None;
        }
        let mut names = line
            .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .filter(|name| !name.is_empty());
        if line.contains("builder") && names.clone().any(name_has_builder_segment) {
            Some(Self::BuilderCall)
        } else if line.contains("with_") && names.any(|name| name.starts_with("with_")) {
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

fn name_has_builder_segment(name: &str) -> bool {
    super::decision::name_segments(name)
        .into_iter()
        .any(|segment| matches!(segment, "builder" | "builders"))
}

fn looks_like_builder_method(line: &str) -> bool {
    BuilderPattern::of(line).is_some()
}

mod earlier_exit;
pub(in crate::analysis::classify) mod loop_operand;
mod package_path_call;
mod unread_argument;
pub(in crate::analysis) use unread_argument::definite_unread_argument_reason;

#[cfg(test)]
mod method_hop_rows;
#[cfg(test)]
mod receiver_boundary;

mod past_the_limit;
pub(in crate::analysis) use past_the_limit::clamp_boundary_probe;

mod moved_threshold;
pub(crate) use moved_threshold::{MovedLimitValues, moved_limit_values};

mod branch_agreement;
mod mirrored_comparison;
mod repeated_method_call;
pub(in crate::analysis) use repeated_method_call::further_method_call_rows;

#[cfg(test)]
mod moved_threshold_tests;

#[cfg(test)]
mod rebinding_scan;

#[cfg(test)]
mod tests;
