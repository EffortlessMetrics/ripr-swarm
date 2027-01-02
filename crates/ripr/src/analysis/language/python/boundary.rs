//! Predicate boundary activation evidence for the Python preview adapter.
//!
//! A changed relational predicate (`qty > on_hand` -> `qty >= on_hand`) only
//! behaves differently when its operands are EQUAL. A strong exact-value
//! assertion that calls the owner away from that boundary (`reserve(10, 3)`)
//! still passes after the change, so reach plus a strong oracle does not
//! discriminate it. The same rule covers an equality-to-equality constant
//! change (`n == 11` -> `n == 10`): input 20 takes the else branch both ways,
//! and a `!=` comparison whose operands changed (`n != 11` -> `n != 10`,
//! `tag[:4] != "musl"` -> `tag[:3] != "mus"`): only an input that gives the
//! old and the new comparison different results notices it (#15287). `is`
//! and operator flips stay outside this gate.
//!
//! This mirrors the Rust activation rule
//! (`analysis/classify/activation.rs::missing_boundary_discriminator`):
//!
//! - the rule engages only when a strong related test calls the owner with at
//!   least one literal argument (Rust returns early when `call_values` is
//!   empty), because only then does static evidence see concrete owner inputs;
//! - the boundary is observed when some engaged call binds both comparison
//!   operands (literals, or owner parameters bound to literal arguments or
//!   literal defaults) to equal values;
//! - otherwise the boundary is missing. An operand that is neither a literal
//!   nor a parameter (`item.on_hand`, a computed `len(items)`, a comprehension
//!   local) is unresolved and never counts as observed, so this fails closed.
//!   The one derivable local is a once-bound `visible = len(text)` over an
//!   unrebound parameter that a call binds to a plain string literal (#11103):
//!   it resolves to that literal's length, so the gate can name the equality
//!   input shape instead of declining the repair card.
//!
//! A module-scope constant (`DISCOUNT_THRESHOLD = 10_000`) that nothing in the
//! module can rebind resolves to its literal, like a literal operand; a test
//! argument that names the constant imported from the owner's module binds to
//! the same value (#4227, `module_constants.rs`).
//!
//! A parametrized test's call (`sign(x)` under `@pytest.mark.parametrize("x",
//! [5, -3])`) expands into one call per statically certain case, binding the
//! case's literal argvalue (#4559, `parametrize.rs`). Without the expansion the
//! call binds nothing and a boundary no case reaches would keep `exposed`.
//!
//! When no strong call binds a literal argument (`Formatter()({...})`,
//! `reserve(item, qty)` with test locals), the rule cannot see the inputs in
//! either direction; the verdict stays with the existing oracle rules and the
//! finding carries a named `boundary_activation: unresolved` limitation.

pub(super) mod chained_comparison;
pub(super) mod identity_swap;
pub(super) mod predicate_edit;
pub(super) mod splat_length;

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::discriminators::{is_literal_python_model_field_value, python_string_literal_value};
use super::guard_activation::{name_rebound_in_owner, owner_binding_lines};
use super::module_constants::PythonModuleConstant;
use super::no_behavior::{
    call_arglists_with_offsets, call_segment_keyword_name, matching_call_paren,
    split_top_level_args,
};
use super::related_tests::{
    PythonHiddenCode, PythonRelatedCandidate, import_module_may_be_owners,
    import_source_module_matches_owner, is_python_identifier_char, method_call_receiver_is_foreign,
    owner_defining_modules_for, owner_module_callees, python_text_hides_code,
    test_body_binds_local,
};
use super::{PythonOwner, PythonTest};
use crate::{
    domain::{OracleStrength, OwnerKind, ValueContext},
    value_origins::LocatedValueFact as ValueFact,
};
use std::collections::BTreeMap;

#[cfg(test)]
mod owner_call_names_tests;

mod after_guards;
mod agreeing_sides;
mod guarded_rebinding;
mod later_rebinding;
mod length_boundary;
mod list_run;
mod observer;
mod one_sided_raise;

pub(super) mod inserted_guard;

/// One strong related call to the owner with the literal value each bound
/// parameter takes (an explicit argument or a literal default).
pub(super) struct PythonOwnerCallValues {
    /// Test file the call was read from (#8389).
    pub(super) file: std::path::PathBuf,
    pub(super) line: usize,
    pub(super) text: String,
    pub(super) values: BTreeMap<String, String>,
    /// The scalar literals of each parameter bound to a list, tuple or set
    /// display, as [`CallRow::elements`] reads them.
    pub(super) elements: BTreeMap<String, Vec<String>>,
    /// The scalar key literals of each parameter bound to a dict display, as
    /// [`CallRow::dict_keys`] reads them.
    pub(super) dict_keys: BTreeMap<String, Vec<String>>,
    /// As [`CallRow::start`].
    pub(super) start: Option<usize>,
}

/// The owner calls the boundary rule reads, for another activation rule
/// (`term_activation.rs`): the same strong rows, the same constants.
///
/// None when some strong related test calls the owner in a way no row
/// binds, so the rows do not cover every strong input.
pub(super) fn strong_owner_call_values(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<Vec<PythonOwnerCallValues>> {
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, related_candidates, focus);
    if gaps {
        return None;
    }
    Some(rows.into_iter().map(PythonOwnerCallValues::from).collect())
}

/// The owner calls of the related tests that [`strong_owner_call_values`]
/// leaves out because their assertion is weaker. None when one of those tests
/// calls the owner in a way no row binds, and for a method, whose weaker
/// tests are not read.
pub(super) fn other_owner_call_values(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<Vec<PythonOwnerCallValues>> {
    let constants = unrebound_constants(owner, related_candidates);
    let rows = weaker_owner_call_rows(owner, &constants, related_candidates, focus)?;
    Some(rows.into_iter().map(PythonOwnerCallValues::from).collect())
}

impl From<CallRow> for PythonOwnerCallValues {
    fn from(row: CallRow) -> Self {
        Self {
            file: row.file,
            line: row.line,
            text: row.text,
            values: row
                .bindings
                .into_iter()
                .map(|(parameter, binding)| (parameter, binding.value))
                .collect(),
            elements: row.elements,
            dict_keys: row.dict_keys,
            start: row.call_start,
        }
    }
}

/// The owner's module constants no related test file reassigns
/// (`pricing.DISCOUNT_THRESHOLD = 5` can change one at runtime).
pub(super) fn unrebound_constants(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Vec<PythonModuleConstant> {
    owner
        .module_constants
        .iter()
        .filter(|constant| {
            !related_candidates.iter().any(|candidate| {
                candidate
                    .test
                    .constant_rebinding
                    .assigns_attribute(&constant.name)
            })
        })
        .cloned()
        .collect()
}

/// Whether static evidence places a strong related call on the boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoundaryActivation {
    /// A strong related call binds both operands to equal literal values.
    Observed,
    /// Strong related calls bind literal owner inputs, but none places the
    /// operands on the boundary (or an operand cannot be resolved).
    Missing,
    /// A strong call supplies an input, but the compared operand cannot be
    /// evaluated for that input. Its assertion may already cover the edit.
    UnplacedOperand,
    /// No strong related call binds a literal owner input, so static evidence
    /// cannot see the activating inputs either way.
    Unresolved,
    /// Strong related tests do call the owner, but pass the inputs through a
    /// channel the reader cannot see (a `*args` unpack, a test local, a
    /// parametrize row naming a value), so no call is established to reach
    /// the boundary (#15287). Unlike `Unresolved`, the activating input is
    /// test-side text the analysis failed to read, not owner-internal state,
    /// so the finding fails closed; no repair target is named because the
    /// unread input may already sit on the boundary. Table rows passed as
    /// `f(*args)` read the same way when their items are known but the owner
    /// keeps them from placing the boundary (#20516).
    UnreadInput,
    /// A starred pytest table cannot settle the selected return.
    UnplacedSplat,
}

/// Only unique call sites are witnesses. Keep ambiguous observations out of
/// the iterator so a consumer matching by file and line cannot credit one.
/// The headline still distinguishes ambiguity from a reader without locations.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ObservedCalls {
    located: std::collections::BTreeSet<(std::path::PathBuf, usize, String)>,
    ambiguous: bool,
    /// The calls under a `pytest.raises` whose message only the inserted arm
    /// spells (`inserted_guard.rs`), by file and line.
    pinned_raises: std::collections::BTreeSet<(std::path::PathBuf, usize)>,
    /// Lines whose recorded calls all see the edit away from the boundary
    /// (#20517).
    off_boundary: std::collections::BTreeSet<(std::path::PathBuf, usize)>,
}

impl ObservedCalls {
    fn record(&mut self, file: &std::path::Path, line: usize, statement: Option<&str>) {
        if let Some(statement) = statement {
            self.located
                .insert((file.to_owned(), line, statement.trim().to_owned()));
        } else {
            self.ambiguous = true;
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &(std::path::PathBuf, usize, String)> {
        self.located.iter()
    }

    /// The recorded calls that place the changed comparison on its boundary.
    pub(super) fn on_boundary(&self) -> impl Iterator<Item = &(std::path::PathBuf, usize, String)> {
        self.located
            .iter()
            .filter(|(file, line, _)| !self.off_boundary.contains(&(file.clone(), *line)))
    }

    fn has_locations(&self) -> bool {
        self.ambiguous || !self.located.is_empty()
    }
}

/// Boundary activation evidence for one changed relational predicate.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PythonBoundaryEvidence {
    pub(super) activation: BoundaryActivation,
    /// Literal owner calls at the edited boundary. Keys retain the source statement
    /// so a separate observation in the same test cannot inherit activation.
    pub(super) observed_calls: ObservedCalls,
    /// The equality discriminator that pins the changed boundary
    /// (`qty == item.on_hand`), named only when both operands are simple
    /// names or literals.
    pub(super) discriminator: Option<String>,
    /// Literal owner-call arguments (and the boundary equality, when observed)
    /// from strong related tests.
    pub(super) observed_values: Vec<ValueFact>,
    /// Why the boundary is observed, missing, or unresolved.
    pub(super) reason: String,
}

impl PythonBoundaryEvidence {
    fn assertion_is_witnessed(
        &self,
        owner: &PythonOwner,
        test: &PythonTest,
        assertion: &super::PythonAssertion,
        credited: bool,
    ) -> bool {
        use super::related_tests::{oracle_operand_names, owner_result_locals};
        use super::truthiness_swap::strip_trailing_comment;

        let callees = owner_module_callees(test, owner);
        let names = observer::owner_calls(test, owner);
        self.observed_calls.iter().any(|(file, line, statement)| {
            if *file != test.file || *line < test.line {
                return false;
            }
            // An exception can come from any code its block runs, or from
            // entering another context manager of the header, so the block
            // has to make only the call under `raises` alone, and its message has to be the
            // inserted arm's own (#22157).
            if let Some(body) = assertion
                .exception_body_end
                .and_then(|end| assertion.gate_text.get(..end))
                .and_then(|text| text.strip_prefix(assertion.text.as_str()))
            {
                return assertion.exception_with_items == Some(1)
                    && *line == assertion.line + assertion.text.lines().count()
                    && observer::only_calls(body, &names)
                    && self
                        .observed_calls
                        .pinned_raises
                        .contains(&(file.clone(), *line));
            }
            if *line > assertion.line {
                return false;
            }
            // Call rows retain the first physical line. The assertion can
            // span lines and does not include a trailing comment.
            if *line == assertion.line {
                if !credited && !observer::compares_result(&assertion.text, &names, None) {
                    return false;
                }
                return assertion.text.trim() == statement
                    || assertion.text.lines().next().is_some_and(|first| {
                        strip_trailing_comment(first).trim()
                            == strip_trailing_comment(statement).trim()
                    });
            }
            // An earlier call can supply the compared value through a local
            // only if this very assignment bound it once (#4567).
            let Some((target, value)) = statement.split_once('=') else {
                return false;
            };
            let local = target.trim();
            if !credited
                && !observer::compares_result(&assertion.text, &names, Some((local, value)))
            {
                return false;
            }
            super::static_limits::is_simple_python_identifier(local)
                && oracle_operand_names(&assertion.text, local)
                && owner_result_locals(
                    test,
                    &callees,
                    owner.decorators.iter().any(|name| name == "async_def"),
                )
                .iter()
                .any(|name| name == local)
        })
    }

    pub(super) fn headline_observers(
        &self,
        owner: &PythonOwner,
        rows: &[crate::domain::RelatedTest],
        alignments: &[super::sink_alignment::PythonRowSinkAlignment],
        candidates: &[PythonRelatedCandidate<'_>],
    ) -> Vec<String> {
        // A lone boundary witness needs no ranking evidence, but a split
        // call still needs an explicit abstention. Preserve the original
        // behavior for readers that supply no statement location.
        let singleton = rows.len() == 1;
        if singleton && !self.observed_calls.has_locations() {
            return Vec::new();
        }
        let named = |by_credit: bool| -> Vec<&crate::domain::RelatedTest> {
            rows.iter()
                .zip(alignments)
                .zip(candidates)
                .filter(|((row, state), candidate)| {
                    let test = candidate.test;
                    state.state
                        == super::sink_alignment::PythonRowSinkAlignmentState::ConfirmedChangedSink
                        && candidate.relation.uses_oracle()
                        && test.file == row.file
                        && test.line == row.line
                        && state.credited.as_ref().is_some_and(|credit| {
                            credit.test_file == row.file
                                && credit.test_name == row.name
                                && test.assertions.iter().any(|assertion| {
                                    let credited = assertion.text == credit.text;
                                    credited == by_credit
                                        && (credited
                                            || assertion.oracle_strength == OracleStrength::Strong)
                                        && self.assertion_is_witnessed(
                                            owner, test, assertion, credited,
                                        )
                                })
                        })
                })
                .map(|((row, _), _)| row)
                .collect()
        };
        // The credit names one of several equally strong assertions. Another
        // one names its test only when no credited one is at the boundary
        // (#22157).
        let mut found = named(true);
        if found.is_empty() {
            found = named(false);
        }
        if singleton && !found.is_empty() {
            return Vec::new();
        }
        let mut observers: Vec<String> = found
            .into_iter()
            .map(|row| row.headline_observer_evidence())
            .collect();
        if observers.is_empty() {
            observers.push("related_test_observer_missing: no credited assertion paired with the changed boundary".to_string());
        }
        observers
    }
}

/// A length header with other edits in the file. Missing source
/// or ownership prevents an old input from being established (#22360).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PreviousLength<'a> {
    /// The workspace module owner holds writes made by other files.
    pub(super) owners: &'a [PythonOwner],
    pub(super) prior: &'a [PythonOwner],
    /// Writes by other changed files before the edit, if any.
    pub(super) earlier_writes: Option<&'a super::module_value::ForeignWrites>,
    /// Aligned counterpart in the original file, when unambiguous.
    pub(super) line: Option<usize>,
    pub(super) source: Option<&'a str>,
}

/// What the diff changed around a condition.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AddedCode<'a> {
    /// The 1-based changed line, when the condition is read where it stands and
    /// not from a line written for one operand.
    pub(super) line: Option<usize>,
    pub(super) previous_length: Option<PreviousLength<'a>>,
    /// The 1-based line of the changed header when the diff inserts its whole
    /// arm (`inserted_guard.rs`).
    pub(super) arm: Option<usize>,
    /// The 1-based line of an inclusive guard added around an old body (#22074).
    pub(super) wrapped: Option<usize>,
    /// The diff adds the arm or the whole function, so the condition stands in
    /// front of no old code (#21998).
    pub(super) all_new: bool,
}

/// Boundary evidence for a changed Predicate line that contains a relational
/// comparison (`<`, `<=`, `>`, `>=`), a same-operator equality (`==` ->
/// `==`) or a changed same-operator inequality (`!=` -> `!=`). Returns None
/// when the line has no such comparison (for example `if flag:`, an added
/// `if x != 5:`, or `if x is None:`), leaving the caller's
/// existing classification untouched. `relational_operators` still skips
/// `==`/`!=` so returned equalities stay return-value probes.
pub(super) fn python_boundary_evidence(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    added: AddedCode<'_>,
) -> Option<PythonBoundaryEvidence> {
    let condition = predicate_condition(line_text);
    // #21910: at the limit of a clamp both sides give the same result, so a
    // call there does not check the comparison and none is asked for.
    let agrees_at_the_limit = owner_source
        .is_some_and(|source| agreeing_sides::sides_agree_at_the_limit(source, owner, &condition));
    let inserted_guard = added.arm;
    // The header of an inserted arm can stand where a comment was removed.
    let old_line_text = old_line_text.filter(|_| inserted_guard.is_none());
    let inserted_guard = inserted_guard.filter(|line| {
        owner_source.is_some_and(|source| !inserted_guard::hides_a_binding(source, owner, *line))
    });
    let read = |moved_end| {
        boundary_evidence_from_test_calls(
            (line_text, old_line_text),
            owner,
            owner_source,
            related_candidates,
            focus,
            AddedCode {
                arm: inserted_guard,
                ..added
            },
            moved_end,
        )
    };
    let mut evidence = read(None)?;
    // One end of a range check moved: a call shown to sit on that end is a
    // witness. Any other answer keeps the reading above (#21999).
    if evidence.activation == BoundaryActivation::UnplacedOperand
        && let Some(moved_end) =
            old_line_text.and_then(|old| chained_comparison::MovedEnd::read(old, line_text))
        && owner_source
            .is_some_and(|source| chained_comparison::holds_a_whole_test(line_text, source))
        && let Some(placed) = read(Some(&moved_end))
            .filter(|placed| placed.activation == BoundaryActivation::Observed)
    {
        evidence = placed;
    }
    // Running the owner with the old condition needs a condition that replaces
    // one, and no other edit to what it measures.
    if evidence.activation != BoundaryActivation::Observed
        && added.arm.is_none()
        && added.wrapped.is_none()
        && !added.all_new
        && added.previous_length.is_none()
        && let (Some(old), Some(source)) = (old_line_text, owner_source)
        && let Some(observed) =
            list_run_evidence((old, line_text), source, owner, related_candidates, focus)
    {
        return Some(observed);
    }
    // "No test call sits on the boundary" covers the test calls only. An
    // owner that runs again inside one of them (recursion, a function of its
    // file calling it back) can meet the boundary with an argument no test
    // spells, so the miss is unknown, not a gap (#19548). Only the miss that
    // names an input to add is withdrawn: a call read on the boundary still
    // credits, and a predicate or a test input the reader could not place
    // (no input named) still fails closed.
    // A changed `!=` is credited only on a read difference and stays as it
    // is.
    let changed_inequality =
        relational_operators(&condition).is_empty() && condition.contains("!=");
    // A moved limit has already been read past the new one: its witness, or
    // the input it asks for, is no longer the limit.
    if agrees_at_the_limit
        && evidence
            .discriminator
            .as_deref()
            .is_none_or(|input| agreeing_sides::is_the_limit(input, &condition))
    {
        evidence.activation = BoundaryActivation::UnplacedOperand;
        evidence.discriminator = None;
        evidence.observed_calls = ObservedCalls::default();
        evidence
            .observed_values
            .retain(|fact| !fact.value.contains(" == "));
        evidence.reason = format!(
            "`{condition}` gives the same result on both sides at its limit, so a test there checks nothing; ripr can't judge one past it yet"
        );
        return Some(evidence);
    }
    if evidence.activation == BoundaryActivation::Missing
        && evidence.discriminator.is_some()
        && !changed_inequality
        && owner.term_facts.runs_beyond_test_calls()
    {
        evidence.activation = BoundaryActivation::Unresolved;
        evidence.discriminator = None;
        evidence.reason = format!(
            "`{}` may run again inside a test call (it calls itself, or a function of its file calls it back), so the arguments the tests pass may not be every value the changed condition `{}` sees",
            owner.qualified_name, condition
        );
    }
    // Reading a table row passed as `f(*args)` (#20516) places inputs; it is
    // no reason to trust an oracle when no input could be placed after all.
    if evidence.activation == BoundaryActivation::Unresolved
        && passes_table_rows(owner, related_candidates, focus)
    {
        evidence.activation = BoundaryActivation::UnreadInput;
        evidence.discriminator = None;
    }
    Some(evidence)
}

/// Whether a strong related test calls the owner with a parametrize row as
/// its whole argument list.
fn passes_table_rows(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    let constants = unrebound_constants(owner, related_candidates);
    strong_owner_call_rows_detail(owner, &constants, related_candidates, focus, false, None)
        .rows
        .iter()
        .any(|row| row.expansion.is_some_and(|case| case.whole_argument_list))
}

/// The strong calls that pass a written list on which the owner gives different
/// results before and after the edit (#21980).
fn list_run_evidence(
    (old_line_text, line_text): (&str, &str),
    source: &str,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, _) = strong_owner_call_rows_as_written(owner, &constants, related_candidates, focus);
    // Without a list there is nothing to run, and the owner's file need not be
    // parsed for it.
    if rows.iter().all(|row| row.lengths.is_empty()) {
        return None;
    }
    let run = list_run::ListRun::read(line_text, old_line_text, owner, source)?;
    let mut observed_calls = ObservedCalls::default();
    let mut observed_values = Vec::new();
    let method = owner.owner_kind == Some(OwnerKind::Method);
    let statement_of = |row: &CallRow| {
        row.expansion
            .and_then(|case| row.text.get(..case.statement_len))
            .unwrap_or(&row.text)
            .to_string()
    };
    // The test must pass on one version to fail on the other, so no other
    // assertion of it may fail on that version.
    let passes_on = |old: bool, test: &PythonTest, callees: &[String]| {
        !rows
            .iter()
            .filter(|other| {
                test_of_row(other, related_candidates).is_some_and(|of| std::ptr::eq(of, test))
            })
            .any(|other| run.fails_on(other, &statement_of(other), callees, old))
    };
    for row in rows.iter().filter(|row| {
        !row.lengths.is_empty()
            && !discarded_call::result_is_discarded(row, related_candidates)
            && run.difference(row).is_some_and(|difference| {
                test_of_row(row, related_candidates).is_some_and(|test| {
                    let callees = owner_call_names(owner, test, method);
                    [true, false].into_iter().any(|old| {
                        run.is_seen(&difference, &statement_of(row), test, &callees, old)
                            && passes_on(old, test, &callees)
                    })
                })
            })
    }) {
        let alone = rows
            .iter()
            .filter(|other| (&other.file, other.line) == (&row.file, row.line))
            .filter(|other| other.expansion.is_none_or(|case| case.first))
            .count()
            == 1;
        let statement = alone.then(|| {
            row.expansion
                .and_then(|case| row.text.get(..case.statement_len))
                .unwrap_or(&row.text)
        });
        observed_calls.record(&row.file, row.line, statement);
        observed_values.extend(row.elements.iter().map(|(parameter, items)| ValueFact {
            file: Some(row.file.clone()),
            line: row.line,
            text: row.text.clone(),
            value: format!("{parameter} = [{}]", items.join(", ")),
            context: ValueContext::FunctionArgument,
        }));
    }
    if observed_values.is_empty() {
        return None;
    }
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Observed,
        observed_calls,
        discriminator: None,
        observed_values,
        reason: format!(
            "A strong related test call passes a list on which `{}` gives different results with the old and the new condition",
            owner.name
        ),
    })
}

/// The related test whose body holds the call of `row`.
fn test_of_row<'a>(
    row: &CallRow,
    related_candidates: &[PythonRelatedCandidate<'a>],
) -> Option<&'a PythonTest> {
    related_candidates
        .iter()
        .map(|candidate| candidate.test)
        .find(|test| {
            test.file == row.file
                && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
        })
}

fn boundary_evidence_from_test_calls(
    (line_text, old_line_text): (&str, Option<&str>),
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    added: AddedCode<'_>,
    moved_end: Option<&chained_comparison::MovedEnd>,
) -> Option<PythonBoundaryEvidence> {
    let inserted_guard = added.arm;
    let wrapped_guard = added.wrapped;
    // An inline suite can share the header line. The recognized guard
    // contains only a name and a numeric operand, so its first colon
    // terminates the condition even if the body contains further colons.
    let line_text = wrapped_guard
        .and_then(|_| line_text.find(':'))
        .map_or(line_text, |end| &line_text[..=end]);
    let condition = predicate_condition(line_text);
    // #21910: at the limit of a clamp both sides give the same result, so a
    // call there does not check the comparison and none is asked for.
    let agrees_at_the_limit = owner_source
        .is_some_and(|source| agreeing_sides::sides_agree_at_the_limit(source, owner, &condition));
    if let Some(source) = owner_source
        && let Some(read) = length_boundary::evidence(
            line_text,
            old_line_text,
            owner,
            source,
            related_candidates,
            focus,
            added,
        )
    {
        return Some(read);
    }
    let relational = relational_operators(&condition);
    let equality_gate = relational.is_empty();
    let (operators, old_equality_operands, negated) = if equality_gate {
        let Some(gate) = equality_predicate_gate(&condition, old_line_text) else {
            // A single-operand test swap (`x is None` -> `not x`, #9186).
            use super::truthiness_swap::strip_trailing_comment;
            let old_line_text = strip_trailing_comment(old_line_text?);
            let line_text = strip_trailing_comment(line_text);
            return super::truthiness_swap::python_truthiness_swap_evidence(
                line_text,
                old_line_text,
                (
                    &predicate_condition(line_text),
                    &predicate_condition(old_line_text),
                ),
                owner,
                owner_source,
                related_candidates,
                focus,
            );
        };
        (gate.operators, gate.old_operands, gate.negated)
    } else {
        (relational, None, false)
    };
    let operands = match operators.as_slice() {
        [(start, len)] if equality_gate => comparison_operands(&condition, *start, *len),
        [(start, len)] => simple_comparison_operands(&condition, *start, *len),
        _ => moved_end.map(chained_comparison::MovedEnd::operands),
    };
    // The comparison itself changed (`n == 11` -> `n == 10`, `tag[:4] !=
    // "musl"` -> `tag[:3] != "mus"`): a call is a witness only when the old
    // and the new comparison give it different results. An input that
    // satisfies both, or neither, passes either way (#15287).
    let changed_comparison = match (&old_equality_operands, &operands) {
        (Some(old), Some(new)) => old != new,
        // An old `!=` comparison the reader cannot take apart: no call can
        // be shown to split it from the new one.
        (None, Some(_)) => negated,
        _ => false,
    };
    // When the two comparisons share no operand (a slice bound and its
    // literal moved together), one input can satisfy both, so the equality
    // alone is not the discriminator: the two results must differ.
    // A slice of the same name is not independent of another slice of it
    // either: `tag[:4] == "mus"` holds only where `tag[:3] == "mus"` does, so
    // the new equality alone would name an input both versions treat alike.
    let two_results = match (&old_equality_operands, &operands) {
        (Some((old_left, old_right)), Some((left, right))) if changed_comparison => {
            (old_left != left && old_right != right)
                || [old_left, old_right, left, right]
                    .into_iter()
                    .any(|operand| literal_slice(operand).is_some())
        }
        _ => false,
    };
    let discriminator = operands
        .as_ref()
        .map(|(left, right)| match &old_equality_operands {
            Some((old_left, old_right)) if two_results => {
                format!("({left} == {right}) != ({old_left} == {old_right})")
            }
            _ => format!("{left} == {right}"),
        });

    let constants = unrebound_constants(owner, related_candidates);
    let StrongOwnerCallRows {
        mut rows,
        mut gaps,
        unread_inputs,
    } = strong_owner_call_rows_detail(
        owner,
        &constants,
        related_candidates,
        focus,
        false,
        owner_source,
    );
    // A constructor dunder is reached by building its class (#17850).
    let constructor_dunder = rows.is_empty()
        && owner.owner_kind == Some(super::OwnerKind::Method)
        && matches!(owner.name.as_str(), "__init__" | "__post_init__")
        && !owner.class_path.is_empty();
    let mut constructor_unread = false;
    if constructor_dunder && let Some(source) = owner_source {
        let strong = strong_candidates(related_candidates, focus);
        match constructor_rows::constructor_call_rows(
            owner,
            source,
            (line_text, old_line_text),
            &constants,
            &strong,
        ) {
            Some(built) if !built.is_empty() => {
                rows = built;
                gaps = false;
            }
            // #19864: the tests build the class, but the rows cannot read
            // what those builds pass (a base class, an input set left open).
            // Falling back to the oracle verdict would credit a test whose
            // inputs never reach the boundary, so no call is established.
            _ => constructor_unread = !strong.is_empty(),
        }
    }
    // #21435: a method reads a field its class's constructor stored from the
    // test's build of the receiver (`Account(100).can_withdraw(100)`).
    if !constructor_dunder && let (Some(source), Some((left, right))) = (owner_source, &operands) {
        let fields: Vec<&str> = [left, right]
            .into_iter()
            .filter_map(|operand| operand_name(operand).strip_prefix("self."))
            .filter(|field| is_bare_name(field))
            .collect();
        if !fields.is_empty() {
            let strong = strong_candidates(related_candidates, focus);
            constructor_rows::bind_receiver_fields(
                owner,
                source,
                (line_text, old_line_text),
                &constants,
                &strong,
                &mut rows,
                &fields,
            );
        }
    }
    // A call the runner makes outside the related test bodies (module scope,
    // `setUp`, a fixture, a helper) is an input no row reads (#18246): the
    // rows alone cannot show that no call reaches the boundary.
    let setup_side = setup_side::setup_side_owner_channel(owner, related_candidates);
    let mut gaps = gaps || setup_side.is_some();
    // A once-bound `local = len(param)` takes the length of the literal string
    // each call passes, so the comparison against it is readable (#11103).
    let mut derived_locals: Vec<String> = Vec::new();
    if let (Some((left, right)), Some(source)) = (&operands, owner_source) {
        for operand in [left, right] {
            if static_operand(operand, &constants).is_some() {
                continue;
            }
            if let Some(parameter) = len_local_parameter(source, owner, operand, line_text)
                && derive_len_local(&mut rows, operand, &parameter)
            {
                derived_locals.push(operand.clone());
            } else if let Some((parameter, steps)) =
                derived_numeric_local::parameter(source, owner, operand, line_text)
                && derived_numeric_local::derive(&mut rows, operand, &parameter, &steps)
            {
                // #17746: `n = abs(float(value))` or a plain `n = value`.
                derived_locals.push(operand.clone());
            }
        }
    }
    // #20271: a call that never gets to the changed line is no witness,
    // whatever its argument equals.
    let reach = added
        .line
        .zip(owner_source)
        .filter(|_| !rows.is_empty())
        .and_then(|(line, source)| {
            condition_reach::ConditionReach::read(
                owner,
                source,
                line,
                &constants,
                related_candidates,
            )
        });
    let kept_off_by = |rows: &[CallRow]| -> Vec<Option<condition_reach::Unreached>> {
        rows.iter()
            .map(|row| reach.as_ref().and_then(|reach| reach.unreached(row)))
            .collect()
    };
    let mut kept_out = kept_off_by(&rows);
    if let (Some((left, right)), Some(old)) = (&operands, old_line_text)
        && reversing_flip(&condition, old, left, right)
        && rows.iter().zip(&kept_out).any(|(row, unreached)| {
            unreached.is_none()
                && matches!(
                    (
                        resolve_gate_operand(left, row, &constants),
                        resolve_gate_operand(right, row, &constants),
                    ),
                    (Some(l), Some(r)) if literals_equal(&l, &r) == Some(false)
                )
        })
    {
        // A reversing flip (`a > b` -> `a < b`) changes the result for every
        // unequal pair, not only at the boundary. A strong call that places
        // the operands at two statically unequal literals therefore
        // discriminates it, and the equality boundary is not what differs.
        // Calls that only place the operands equal (or unresolved) fall
        // through to the adjacent-boundary rules below and stay unproven.
        return None;
    }
    // A literal argument normally cannot stand for a rebound parameter.
    // The sole-yield, unit-step generator grammar is a closed exception.
    let walk = operands.as_ref().and_then(|(left, right)| {
        let walk = super::loop_walk::generator_walk(
            owner_source?,
            owner,
            line_text,
            old_line_text,
            left,
            right,
        )?;
        (!gaps
            && !rows.is_empty()
            && rows.iter().all(|row| {
                resolve_gate_operand(left, row, &constants)
                    .is_some_and(|value| value.parse::<i128>().is_ok())
                    && super::loop_walk::sequence_oracle_observes_row(
                        row,
                        owner,
                        related_candidates,
                    )
            }))
        .then_some(walk)
    });
    // Parameters of a range check that only `int(..)` or `float(..)` rebinds.
    let mut coerced: Vec<String> = Vec::new();
    // Calls another condition keeps from the changed one (#20517).
    let mut unreached: Vec<CallRow> = Vec::new();
    // Calls that see the edit away from the boundary (#20517).
    let mut off_boundary: Vec<CallRow> = Vec::new();
    let mut boundary_is_reachable = true;
    let mut below_guards = false;
    if let (Some((left, right)), Some(source)) = (&operands, owner_source) {
        // A changed `!=` comparison reads its old operands against the same
        // call arguments, so a rebound old operand is as unplaceable as a
        // rebound new one.
        let old_pairs = old_equality_operands
            .as_ref()
            .filter(|_| negated)
            .map(|(old_left, old_right)| [(old_left, old_right), (old_right, old_left)]);
        // `n == 1` -> `n <= 1` differs below the literal, not at it. A row
        // that already splits the two versions there leaves nothing to name
        // at equality, so the skipped rebinding must not place the operand.
        let split_off_boundary =
            !equality_gate && predicate_edit::splits_off_boundary(line_text, old_line_text, &rows);
        // The clamp's own `n = top` runs after its comparison read the call's
        // argument (#21910).
        let assigned_only_after =
            || later_rebinding::only_after_the_condition(source, owner, line_text);
        for (operand, other) in [(left, right), (right, left)]
            .into_iter()
            .chain(old_pairs.into_iter().flatten())
            .chain(
                moved_end
                    .iter()
                    .flat_map(|moved_end| moved_end.operand_pairs()),
            )
        {
            let small_bound = static_operand(other, &constants)
                .and_then(|value| value.parse::<f64>().ok())
                .is_some_and(|value| value.abs() < 9_007_199_254_740_992.0);
            let operand = operand_name(operand);
            if owner
                .parameters
                .iter()
                .any(|parameter| parameter.name == operand)
                && name_rebound_in_owner(source, owner, operand)
                && !(moved_end.is_some()
                    && chained_comparison::integer_kept_by_rebinding(source, owner, operand)
                    && {
                        coerced.push(operand.to_owned());
                        true
                    })
                && walk.is_none()
                && inserted_guard
                    .is_none_or(|line| inserted_guard::binds_above(source, owner, line, operand))
                && (moved_end.is_some()
                    || !numeric_coercion_rebinding(source, owner, operand, &rows, small_bound))
                && ((split_off_boundary && !(agrees_at_the_limit && assigned_only_after()))
                    || (!guarded_rebinding::never_runs(source, owner, operand, &rows)
                        && !assigned_only_after()))
            {
                // A moved range end is read without the guards above it.
                if moved_end.is_none()
                    && let Some(reach) = after_guards::split(
                        (line_text, old_line_text),
                        (operand, other),
                        owner,
                        source,
                        &rows,
                        &constants,
                        related_candidates,
                    )
                    // A call no row reads may still get there.
                    && !(gaps && reach.reaching.is_empty())
                {
                    boundary_is_reachable = reach.boundary_is_reachable;
                    if reach.reaching.is_empty() {
                        return Some(PythonBoundaryEvidence {
                            activation: BoundaryActivation::Missing,
                            observed_calls: Default::default(),
                            discriminator: discriminator.filter(|_| boundary_is_reachable),
                            observed_values: Vec::new(),
                            reason: format!(
                                "no strong related test call to `{}` that static evidence can read gets to the changed boundary of `{condition}`: another condition decides the result for each of them",
                                owner.name
                            ),
                        });
                    }
                    below_guards = true;
                    rows = reach.reaching;
                    off_boundary = reach.off_boundary;
                    gaps |= !reach.unknown.is_empty();
                    unreached.extend(reach.unreached);
                    unreached.extend(reach.unknown);
                    continue;
                }
                // The owner rebinds the operand (a loop counter such as
                // `start -= 1`), so the call argument does not stay the
                // value the predicate reads and the boundary may be reached
                // inside the owner. Static evidence cannot place the input
                // either way: unknown, never a missing-boundary gap. When
                // the tests also pass inputs the reader could not see, the
                // unread input fails closed the same as an unrebound one
                // (#15287), still without naming a repair target.
                // A changed `!=` comparison is credited only on a read
                // difference, so it fails closed here too.
                return Some(PythonBoundaryEvidence {
                    activation: if unread_inputs || negated {
                        BoundaryActivation::UnreadInput
                    } else if wrapped_guard.is_some() {
                        // The input cannot show both sides of the new guard.
                        BoundaryActivation::UnplacedOperand
                    } else {
                        BoundaryActivation::Unresolved
                    },
                    observed_calls: Default::default(),
                    discriminator: None,
                    observed_values: Vec::new(),
                    reason: format!(
                        "`{operand}` is rebound inside `{}`, so a call argument does not fix its value at the changed boundary of `{condition}`",
                        owner.name
                    ),
                });
            }
        }
    }
    if below_guards {
        // The loop above kept only the calls that get to the comparison.
        kept_out = kept_off_by(&rows);
    }
    let kept_out: std::collections::HashMap<*const CallRow, &condition_reach::Unreached> = rows
        .iter()
        .zip(&kept_out)
        .filter_map(|(row, unreached)| Some((std::ptr::from_ref(row), unreached.as_ref()?)))
        .collect();
    let kept_out_by = |row: &CallRow| kept_out.get(&std::ptr::from_ref(row)).copied();
    let mut observed_values: Vec<ValueFact> = rows
        .iter()
        .flat_map(|row| {
            row.bindings
                .iter()
                .filter(|(parameter, binding)| {
                    !binding.from_default && !derived_locals.contains(parameter)
                })
                .map(|(parameter, binding)| ValueFact {
                    file: Some(row.file.clone()),
                    line: row.line,
                    text: row.text.clone(),
                    value: format!("{parameter} = {}", binding.value),
                    context: ValueContext::FunctionArgument,
                })
        })
        .collect();
    // A comprehension filter ranges over a parameter's elements, so a call
    // that binds that parameter to a literal list is an input the rule can see.
    let filter = python_comprehension_filter(line_text);
    if let Some(filter) = &filter {
        observed_values.extend(rows.iter().filter_map(|row| {
            let elements = row.elements.get(filter.iterable)?;
            Some(ValueFact {
                file: Some(row.file.clone()),
                line: row.line,
                text: row.text.clone(),
                value: format!("{} = [{}]", filter.iterable, elements.join(", ")),
                context: ValueContext::FunctionArgument,
            })
        }));
    }
    // A changed condition the reader cannot take apart into two simple operands.
    let unplaced_operand = |observed_values: Vec<ValueFact>| PythonBoundaryEvidence {
        activation: BoundaryActivation::UnplacedOperand,
        observed_calls: Default::default(),
        discriminator: None,
        observed_values,
        reason: if operators.len() > 1 {
            format!(
                "The changed predicate `{condition}` holds {} relational comparisons; static evidence cannot establish which boundary a related test call pins",
                operators.len()
            )
        } else {
            format!(
                "The changed predicate `{condition}` compares a computed operand; static evidence cannot establish that a related test call pins its boundary"
            )
        },
    };
    // A changed `!=` comparison is judged on every recognized call, including
    // one that passes nothing and takes the parameter's literal default.
    // A literal default can supply either input to a wrapped guard.
    if observed_values.is_empty() && ((!negated && wrapped_guard.is_none()) || rows.is_empty()) {
        // A recognized strong call whose arguments went unread (a `*` unpack,
        // a bare name it could not bind) is test-side input the analysis could
        // not see (#15287). A recognized call whose argument is not a literal
        // (a constructor or function call such as `td(seconds=0.12)`) is the
        // same: no input is placed at the boundary, so the finding fails
        // closed instead of keeping exposure credit (#18095). Two shapes keep
        // the oracle verdict with the named limitation: a call whose compared
        // operands all resolve (for example through a literal default), and a
        // call with a readable list display, which the loop-selector and
        // identity rules judge. No recognized call at all (an implicit dunder,
        // a construct-call) keeps it too.
        // A computed operand (`len(items) > 5`, `sum(items) > 5`) is neither: no
        // rule judges it, and a readable list does not say what the operand is
        // once the owner has shortened or filtered it (#20275).
        let computed_from_a_list =
            operands.is_none() && rows.iter().any(|row| !row.elements.is_empty());
        let read_some_input = rows.iter().any(|row| {
            let Some((left, right)) = &operands else {
                return false;
            };
            let resolves = |operand: &str| resolve_gate_operand(operand, row, &constants).is_some();
            // A list display counts only when no compared owner parameter (or
            // attribute of one, `e.seconds`) is left unread for that call: a
            // readable list beside an unread compared argument places nothing
            // at the boundary.
            let names_parameter = |operand: &str| {
                let root = operand_name(operand).split('.').next().unwrap_or_default();
                owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == root)
            };
            [left, right].into_iter().all(|operand| resolves(operand))
                || (!row.elements.is_empty()
                    && [left, right]
                        .into_iter()
                        .all(|operand| resolves(operand) || !names_parameter(operand)))
        });
        if !unread_inputs && computed_from_a_list {
            return Some(unplaced_operand(observed_values));
        }
        // The quoted call is the first by file and line, so the reason (and
        // every artifact that carries it) is the same on every run.
        if !unread_inputs
            && !read_some_input
            && let Some(call) = rows
                .iter()
                .min_by(|a, b| (&a.file, a.line, &a.text).cmp(&(&b.file, b.line, &b.text)))
        {
            return Some(PythonBoundaryEvidence {
                activation: BoundaryActivation::UnreadInput,
                observed_calls: Default::default(),
                discriminator: None,
                observed_values,
                reason: format!(
                    "no strong related test call to `{}` binds a literal argument (for example `{}` at line {}), so no call is established to reach the changed boundary of `{condition}`",
                    owner.name,
                    call.text.trim(),
                    call.line
                ),
            });
        }
        if unread_inputs {
            return Some(PythonBoundaryEvidence {
                activation: BoundaryActivation::UnreadInput,
                observed_calls: Default::default(),
                discriminator: None,
                observed_values,
                reason: format!(
                    "no strong related test call to `{}` binds a literal argument, and some pass inputs in a form static evidence cannot read (a `*args` unpack, a test local, a parametrize row naming a value), so no call is established to reach the changed boundary of `{condition}`",
                    owner.name
                ),
            });
        }
        if constructor_unread {
            return Some(PythonBoundaryEvidence {
                activation: BoundaryActivation::UnreadInput,
                observed_calls: Default::default(),
                discriminator: None,
                observed_values,
                reason: format!(
                    "the related tests build `{}`, but static evidence cannot read the inputs those builds pass to `{}` (for example through a base class or a build it cannot follow), so no call is established to reach the changed boundary of `{condition}`",
                    owner.class_path, owner.name
                ),
            });
        }
        let operands_resolve = operands.as_ref().is_some_and(|(left, right)| {
            rows.iter().any(|row| {
                let resolves =
                    |operand: &str| resolve_gate_operand(operand, row, &constants).is_some();
                resolves(left) && resolves(right)
            })
        });
        if !(read_some_input && operands_resolve) {
            // List-shaped inputs keep `Unresolved` so loop-selector and identity
            // rules judge them. Only resolved compared operands (for example
            // `low=None, high=None` defaults) enter the main boundary loop when
            // defaults stay out of `observed_values` (#22186).
            return Some(PythonBoundaryEvidence {
                activation: BoundaryActivation::Unresolved,
                observed_calls: Default::default(),
                discriminator,
                observed_values,
                reason: format!(
                    "no strong related test call to `{}` binds a literal argument, so static evidence cannot place an input at the changed boundary of `{condition}`",
                    owner.name
                ),
            });
        }
    }

    let Some((left, right)) = operands else {
        return Some(unplaced_operand(observed_values));
    };

    // A call another condition decides may still pass the boundary input.
    let kept = if unreached.is_empty() {
        ""
    } else {
        " for which the changed comparison decides the result"
    };
    let mut observed_calls = ObservedCalls::default();
    let mut call_counts = BTreeMap::new();
    for row in rows.iter().chain(&unreached) {
        // Each source call contributes one row or one run of parametrized
        // cases. Two distinct calls on a line must stay ambiguous (#17225).
        if row.expansion.is_some_and(|case| !case.first) {
            continue;
        }
        *call_counts.entry((&row.file, row.line)).or_insert(0usize) += 1;
    }
    let record = |observed: &mut ObservedCalls, row: &CallRow| {
        let statement = (call_counts.get(&(&row.file, row.line)) == Some(&1)).then(|| {
            row.expansion
                .map_or(row.text.as_str(), |case| &row.text[..case.statement_len])
        });
        observed.record(&row.file, row.line, statement);
    };
    let mut observed_new = false;
    let mut observed_old = false;
    let mut left_values = Vec::new();
    let mut right_values = Vec::new();
    // The comprehension local takes each element of its iterable; any other
    // operand resolves to its one value.
    let candidates = |operand: &str, row: &CallRow| -> Vec<String> {
        match &filter {
            Some(filter) if filter.local == operand => row
                .elements
                .get(filter.iterable)
                .cloned()
                .unwrap_or_default(),
            _ => {
                let mut values: Vec<_> = resolve_gate_operand(operand, row, &constants)
                    .into_iter()
                    .collect();
                if let Some(walk) = &walk
                    && operand == walk.local
                    && values
                        .iter()
                        .any(|value| value.parse::<i128>().is_ok_and(|start| walk.reaches(start)))
                {
                    values.push(walk.bound.clone());
                }
                values
            }
        }
    };
    // Missing is an aggregate claim: every relevant call must be placeable.
    // Keep a resolved witness even if another call is unknown, but do not let
    // the resolved values hide a call that could be at the boundary.
    let unresolved = |operand: &str, row: &CallRow| match &filter {
        Some(filter) if filter.local == operand => !row.elements.contains_key(filter.iterable),
        _ => resolve_gate_operand(operand, row, &constants).is_none(),
    };
    let unplaced_call = gaps
        || rows.iter().any(|row| {
            unresolved(&left, row)
                || unresolved(&right, row)
                || old_equality_operands
                    .as_ref()
                    .is_some_and(|(left, right)| unresolved(left, row) || unresolved(right, row))
        });
    // An unresolved operand no call binds (a rebound module constant such
    // as `DISCOUNT_THRESHOLD`) is not an unplaced call: the calls are
    // placed, and the boundary diagnostic below names that operand as
    // unresolved (#11103). Only a gap in the calls themselves, or an
    // unresolved call-bound operand (a parameter, its attribute, or a
    // comprehension local over a parameter), makes placement unknown.
    let call_bound = |operand: &str| {
        let root = operand_name(operand)
            .trim_start_matches('-')
            .split('.')
            .next()
            .unwrap_or(operand);
        owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == root)
            || filter.as_ref().is_some_and(|filter| {
                filter.local == operand
                    && owner
                        .parameters
                        .iter()
                        .any(|parameter| parameter.name == filter.iterable)
            })
    };
    let returns = discarded_call::ReturnShape::of(owner, owner_source);
    let unread = discarded_call::unread_results(&rows, related_candidates, returns);
    let read_rows = || {
        rows.iter()
            .zip(&unread)
            .filter_map(|(row, unread)| (!unread).then_some(row))
    };
    let unplaced_call_input = gaps
        || read_rows().any(|row| {
            // A discarded call is not strong evidence, so its unresolved
            // inputs do not choose the reason (#18243).
            let mut operands: Vec<&str> = vec![&left, &right];
            if let Some((old_left, old_right)) = &old_equality_operands {
                operands.push(old_left);
                operands.push(old_right);
            }
            operands
                .iter()
                .any(|operand| call_bound(operand) && unresolved(operand, row))
        });
    let reads_the_result = |row: &CallRow| {
        discarded_call::strong_assertion_reads(row, owner, related_candidates)
            || one_sided_raise::is_checked(
                row,
                owner,
                &constants,
                owner_source,
                line_text,
                related_candidates,
            )
    };
    // A moved constant (`score >= 70` -> `score >= 71`) differs on the
    // inputs between the two constants, not where the operands are equal
    // (#18250). A unit-step walk passes every value up to the bound, so it
    // keeps the equality rule. A discarded call places an input the test does
    // not observe (#18243).
    let observed_rows: Vec<&CallRow> = read_rows().collect();
    let moved = (!equality_gate && walk.is_none())
        .then(|| {
            let old_condition = predicate_condition(old_line_text?);
            let old_operators = relational_operators(&old_condition);
            let [(old_start, old_len)] = old_operators.as_slice() else {
                return None;
            };
            let [(start, len)] = operators.as_slice() else {
                return None;
            };
            let (old_left, old_right) =
                simple_comparison_operands(&old_condition, *old_start, *old_len)?;
            moved_bound::MovedBound::read(
                condition.get(*start..start + len)?,
                (&left, &right),
                old_condition.get(*old_start..old_start + old_len)?,
                (&old_left, &old_right),
            )
        })
        .flatten()
        .map(|moved| moved.on_a_clamp(agrees_at_the_limit))
        // Bounds one apart leave no whole number to ask for beside the limit.
        .filter(|moved| !agrees_at_the_limit || moved.splits_beside_the_new_bound())
        // `amount >= 100` -> `amount > 99` gives every integer the same
        // result, so no integer input separates the two versions and the
        // equality rule keeps reading whether the tests pin the boundary the
        // new line draws. A call between the bounds (`99.5`) still does.
        .filter(|moved| {
            !moved.same_on_integers()
                // A call that leaves before the line is no such witness.
                || observed_rows.iter().any(|row| {
                    kept_out_by(row).is_none()
                        && candidates(&moved.variable, row)
                            .iter()
                            .any(|value| moved.splits(value) == Some(true))
                })
        });
    if let Some(moved) = moved {
        let (old_comparison, new_comparison) = (moved.comparison(false), moved.comparison(true));
        let mut values = Vec::new();
        let mut unread = gaps;
        let mut observed = false;
        // Two results that trade places keep their sum, and beside a call the
        // reader cannot see, the assertion may read that one instead.
        let needs_a_read = below_guards && (gaps || moved.is_reversed());
        let mut kept_off = None;
        for &row in &observed_rows {
            let unreached = kept_out_by(row);
            let found = candidates(&moved.variable, row);
            unread |= found.is_empty();
            for value in &found {
                match moved.splits(value) {
                    Some(true) if unreached.is_some() => {
                        kept_off.get_or_insert((row, unreached, value.clone()));
                    }
                    Some(true) if !needs_a_read || reads_the_result(row) => {
                        observed = true;
                        record(&mut observed_calls, row);
                        observed_values.push(ValueFact {
                            file: Some(row.file.clone()),
                            line: row.line,
                            text: format!(
                                "{} | {}",
                                row.text,
                                operand_provenance(&moved.variable, value, &constants)
                            ),
                            value: format!("{} == {value}", moved.variable),
                            context: ValueContext::FunctionArgument,
                        });
                    }
                    Some(_) => {}
                    None => unread = true,
                }
            }
            values.extend(found);
        }
        crate::analysis::classify::sort_value_facts(&mut observed_values);
        let unplaced_operand = !observed && values.is_empty();
        let reason = if observed {
            format!(
                "A strong related test call places {} where `{old_comparison}` and `{new_comparison}` give different results",
                moved.variable
            )
        } else if let Some(channel) = &setup_side {
            format!(
                "{channel}, so static evidence cannot determine whether a call there reaches the changed boundary of `{condition}`"
            )
        } else if let Some((row, Some(why), value)) = &kept_off {
            kept_off_reason(
                owner,
                row,
                why,
                &format!("{} equal to {value}", moved.variable),
                &condition,
            )
        } else if values.is_empty() {
            format!(
                "static evidence cannot bind `{}` to a test input, so the boundary cannot become a repair target",
                moved.variable
            )
        } else if unread {
            format!(
                "Some strong related calls have unresolved inputs, so static evidence cannot determine whether they reach the changed boundary of `{condition}`"
            )
        } else {
            format!(
                "No strong related test call{kept} places {variable} where `{old_comparison}` and `{new_comparison}` give different results, as {variable} equal to {bound} does; observed {variable} values: {observed}",
                variable = moved.variable,
                bound = moved.separating_bound(),
                observed = list_or_unresolved(values),
            )
        };
        return Some(PythonBoundaryEvidence {
            observed_calls,
            activation: if observed {
                BoundaryActivation::Observed
            } else if unplaced_operand {
                BoundaryActivation::UnplacedOperand
            } else {
                BoundaryActivation::Missing
            },
            discriminator: (observed
                || (boundary_is_reachable
                    && !(unread
                        || unplaced_operand
                        || reach.as_ref().is_some_and(|reach| {
                            reach.excludes_value(&moved.variable, moved.separating_bound())
                        }))))
            .then(|| format!("{} == {}", moved.variable, moved.separating_bound())),
            observed_values,
            reason,
        });
    }
    // A call that never gets to the guard shows neither of its sides.
    let entering_rows: Vec<&CallRow> = observed_rows
        .iter()
        .copied()
        .filter(|row| kept_out_by(row).is_none())
        .collect();
    // Equality skips a new strict arm (#21929) but enters an old body
    // behind a new inclusive guard (#22074). Both run the old code there.
    if let (Some(line), Some(source)) = (inserted_guard.or(wrapped_guard), owner_source)
        && !equality_gate
    {
        let read = |rows: &[&CallRow], calls: &mut ObservedCalls| {
            inserted_guard::evidence(
                line,
                wrapped_guard.is_some(),
                source,
                owner,
                &inserted_guard::Calls {
                    rows,
                    gaps,
                    setup_side: setup_side.as_deref(),
                    constants: &constants,
                    related: related_candidates,
                },
                observed_values.clone(),
                &mut |row| record(calls, row),
            )
        };
        // When every call is kept off, the condition still names the input to
        // add, unless the way to it already excludes every such input.
        let kept_off = observed_rows
            .first()
            .and_then(|row| kept_out_by(row).map(|why| (*row, why)))
            .filter(|_| entering_rows.is_empty() && !gaps && setup_side.is_none());
        if let Some((row, why)) = kept_off {
            if let Some(verdict) = read(&observed_rows, &mut ObservedCalls::default()) {
                let mut evidence = verdict.with_calls(ObservedCalls::default());
                evidence.activation = BoundaryActivation::Missing;
                evidence.reason = format!(
                    "The related test call `{}` at line {} does not reach the added condition `{condition}`: {}",
                    row.text.trim(),
                    row.line,
                    why.describe(&owner.name)
                );
                let shut = condition_reach::ConditionReach::read(
                    owner,
                    source,
                    line + 1,
                    &constants,
                    related_candidates,
                )
                .is_some_and(|reach| reach.no_number_runs());
                evidence.discriminator = evidence.discriminator.filter(|_| !shut);
                return Some(evidence);
            }
        } else if let Some(verdict) = read(&entering_rows, &mut observed_calls) {
            return Some(verdict.with_calls(observed_calls));
        }
    }
    let mut kept_off = None;
    let mut same_result = false;
    for (row, unread) in rows.iter().zip(&unread) {
        // A call whose result no strong assertion reads places an input the
        // test does not observe (#18243). Beside a call the reader cannot
        // see, the strong assertion may read that one instead (#20517).
        if *unread || (below_guards && gaps && !reads_the_result(row)) {
            if below_guards {
                // It still shows that the calls bind the operands.
                left_values.extend(candidates(&left, row));
                right_values.extend(candidates(&right, row));
            }
            continue;
        }
        let left_candidates = candidates(&left, row);
        let right_candidates = candidates(&right, row);
        let places_boundary = |left_value: &str, right_value: &str| {
            literals_equal(left_value, right_value) == Some(true)
                && (equality_gate
                    || (chained_comparison::has_an_order(left_value)
                        && chained_comparison::has_an_order(right_value)))
        };
        let on_moved_end =
            moved_end.is_none_or(|moved_end| moved_end.placed_by(row, &constants, &coerced));
        let placed_new = left_candidates
            .iter()
            .filter(|_| on_moved_end)
            .find_map(|left_value| {
                right_candidates
                    .iter()
                    .find(|right_value| places_boundary(left_value, right_value))
                    .map(|right_value| (left_value, right_value))
            });
        let old_values = old_equality_operands
            .as_ref()
            .and_then(|(old_left, old_right)| {
                Some((
                    resolve_gate_operand(old_left, row, &constants)?,
                    resolve_gate_operand(old_right, row, &constants)?,
                ))
            });
        let placed_old = old_values
            .as_ref()
            .filter(|(old_left, old_right)| places_boundary(old_left, old_right));
        // A changed comparison is witnessed by a different result. When both
        // sides are read, equal results credit nothing; an unread side keeps
        // the equality the call does place, except for `!=`, where only a
        // read difference counts.
        let witness = if changed_comparison {
            let new_equal = if placed_new.is_some() {
                Some(true)
            } else {
                match (
                    resolve_gate_operand(&left, row, &constants),
                    resolve_gate_operand(&right, row, &constants),
                ) {
                    (Some(left_value), Some(right_value)) => {
                        literals_equal(&left_value, &right_value)
                    }
                    _ => None,
                }
            };
            let old_equal = old_values
                .as_ref()
                .and_then(|(old_left, old_right)| literals_equal(old_left, old_right));
            // `literals_equal` compares string bodies as written, so an
            // escape (`"\u006dusl"`) could read unequal to the text it
            // spells. For `!=` such a value is unread.
            let escaped = |value: &String| negated && value.contains('\\');
            let escaped_operand = [&left, &right]
                .into_iter()
                .chain(old_equality_operands.iter().flat_map(|(l, r)| [l, r]))
                .any(|operand| {
                    resolve_gate_operand(operand, row, &constants).is_some_and(|v| escaped(&v))
                });
            let (new_equal, old_equal) = if escaped_operand {
                (None, None)
            } else {
                (new_equal, old_equal)
            };
            match (new_equal, old_equal) {
                (Some(new_equal), Some(old_equal)) => {
                    same_result |= new_equal == old_equal;
                    new_equal != old_equal
                }
                _ => !negated,
            }
        } else {
            true
        };
        if witness
            && let Some(why) = kept_out_by(row)
            && (placed_new.is_some() || placed_old.is_some())
        {
            kept_off.get_or_insert((row, why));
        }
        let witness = witness && kept_out_by(row).is_none();
        if witness && let Some((left_value, right_value)) = placed_new {
            observed_new = true;
            record(&mut observed_calls, row);
            observed_values.push(ValueFact {
                file: Some(row.file.clone()),
                line: row.line,
                text: format!(
                    "{} | {}; {}",
                    if walk.is_some() {
                        format!("{} (unit-step generator walk)", row.text)
                    } else {
                        row.text.clone()
                    },
                    operand_provenance(&left, left_value, &constants),
                    operand_provenance(&right, right_value, &constants)
                ),
                value: format!("{left} == {right}"),
                context: ValueContext::FunctionArgument,
            });
        }
        left_values.extend(left_candidates);
        right_values.extend(right_candidates);
        if witness
            && let (Some((old_left, old_right)), Some((old_left_value, old_right_value))) =
                (&old_equality_operands, placed_old)
        {
            observed_old = true;
            record(&mut observed_calls, row);
            observed_values.push(ValueFact {
                file: Some(row.file.clone()),
                line: row.line,
                text: format!(
                    "{} | {}; {}",
                    row.text,
                    operand_provenance(old_left, old_left_value, &constants),
                    operand_provenance(old_right, old_right_value, &constants)
                ),
                value: format!("{old_left} == {old_right}"),
                context: ValueContext::FunctionArgument,
            });
        }
    }
    // A rewrite that keeps the predicate on every integer (`v >= 100` ->
    // `v > 99`) changes no behavior, so what a test must notice is a wrong
    // version of the new line. The equality row pins its operator flip, but
    // Python's mutation tool also shifts a number literal up by one
    // (mutmut: `n` -> `n + 1`). For `v > C` and `v <= C` (and their
    // mirrors) that moves the boundary off the equality point to
    // `v == C + 1`, which a further row must place (#10842). `v >= C` and
    // `v < C` move it onto `v == C`. A behavior change keeps the equality
    // rule: the equality row notices the edit itself (RIPR-SPEC-0238 #39).
    let step = observed_new
        .then(|| literal_step(&condition, &operators, &left, &right))
        .flatten()
        .filter(|step| {
            static_operand(&step.variable, &constants).is_none()
                && old_line_text.is_some_and(|old| integer_equivalent_rewrite(line_text, old))
        })
        .filter(|step| {
            !rows.iter().any(|row| {
                kept_out_by(row).is_none()
                    && candidates(&step.variable, row).iter().any(|value| {
                        literals_equal(value, &step.value) == Some(true)
                            && chained_comparison::has_an_order(value)
                            && chained_comparison::has_an_order(&step.value)
                    })
            })
        });
    // A shifted bound the way to the line already keeps out is no target:
    // no added test can place that value on the line.
    let step = step.filter(|step| {
        !reach
            .as_ref()
            .is_some_and(|reach| reach.excludes_value(&step.variable, &step.value))
    });
    if let Some(step) = step {
        if gaps || rows.iter().any(|row| unresolved(&step.variable, row)) {
            crate::analysis::classify::sort_value_facts(&mut observed_values);
            return Some(PythonBoundaryEvidence {
                activation: BoundaryActivation::Missing,
                observed_calls: Default::default(),
                discriminator: None,
                observed_values,
                reason: format!(
                    "Some strong related calls have unresolved inputs, so static evidence cannot determine whether they reach the shifted boundary of `{condition}`"
                ),
            });
        }
        let observed_lists = format!(
            "observed {} values: {}",
            step.variable,
            list_or_unresolved(if step.variable == left {
                left_values
            } else {
                right_values
            })
        );
        crate::analysis::classify::sort_value_facts(&mut observed_values);
        return Some(PythonBoundaryEvidence {
            activation: BoundaryActivation::Missing,
            observed_calls: Default::default(),
            discriminator: boundary_is_reachable
                .then(|| format!("{} == {}", step.variable, step.value)),
            observed_values,
            reason: format!(
                "A strong related test call places {left} equal to {right}, but none places {variable} equal to {value}, where the shifted bound `{shifted}` differs; {observed_lists}",
                variable = step.variable,
                value = step.value,
                shifted = step.shifted,
            ),
        });
    }
    let on_boundary: std::collections::BTreeSet<_> = observed_calls
        .iter()
        .map(|(file, line, _)| (file.clone(), *line))
        .collect();
    let mut observed_off_boundary = false;
    let unread = discarded_call::unread_results(&off_boundary, related_candidates, returns);
    for (row, unread) in off_boundary.iter().zip(&unread) {
        if !unread && reads_the_result(row) {
            observed_off_boundary = true;
            record(&mut observed_calls, row);
            let place = (row.file.clone(), row.line);
            if !on_boundary.contains(&place) {
                observed_calls.off_boundary.insert(place);
            }
        }
    }
    let observed = observed_new || observed_old || observed_off_boundary;
    // Preserve distinct source files while collapsing exact duplicate facts
    // and ordering tied rows deterministically (#8389).
    crate::analysis::classify::sort_value_facts(&mut observed_values);

    // An operand that no strong call resolves (`item.on_hand`, a test local)
    // leaves the boundary unknown rather than missed: the test input may sit
    // on it at runtime (`reserve(Item("a", 3), 3)`). The finding still fails
    // closed to weak, but the equality is not handed out as a repair target,
    // so no repair card asks for a test that may already exist.
    let unresolved_operand = [(&left, &left_values), (&right, &right_values)]
        .into_iter()
        .find_map(|(operand, values)| {
            (static_operand(operand, &constants).is_none() && values.is_empty())
                .then(|| operand.to_owned())
        });
    // No added input places a value the path to the line already excludes.
    let infeasible = reach.as_ref().is_some_and(|reach| {
        [(&left, &right), (&right, &left)]
            .into_iter()
            .any(|(operand, other)| {
                static_operand(other, &constants)
                    .is_some_and(|value| reach.excludes_value(operand, &value))
            })
    });
    let discriminator = if observed
        || (boundary_is_reachable && unresolved_operand.is_none() && !unplaced_call && !infeasible)
    {
        discriminator
    } else {
        None
    };
    let reason = if observed_new {
        format!("A strong related test call places {left} equal to {right}")
    } else if let Some((old_left, old_right)) = &old_equality_operands
        && observed_old
    {
        format!("A strong related test call places {old_left} equal to {old_right}")
    } else if observed_off_boundary {
        format!(
            "A strong related test call gives the old and the new comparison different results away from {left} equal to {right}"
        )
    } else if let Some(channel) = &setup_side {
        format!(
            "{channel}, so static evidence cannot determine whether a call there reaches the changed boundary of `{condition}`"
        )
    } else if let Some((row, why)) = kept_off {
        kept_off_reason(
            owner,
            row,
            why,
            &format!("{left} equal to {right}"),
            &condition,
        )
    } else if let Some(operand) = unresolved_operand.as_deref() {
        format!(
            "static evidence cannot bind `{operand}` to a test input, so the boundary equality cannot become a repair target"
        )
    } else if unplaced_call_input {
        format!(
            "Some strong related calls have unresolved inputs, so static evidence cannot determine whether they reach the changed boundary of `{condition}`"
        )
    } else if let Some((old_left, old_right)) = &old_equality_operands
        && same_result
        && two_results
    {
        let operator = if negated { "!=" } else { "==" };
        format!(
            "No strong related test call gives `{old_left} {operator} {old_right}` and `{left} {operator} {right}` different results; {}",
            [(&left, left_values), (&right, right_values)]
                .into_iter()
                .filter(|(operand, _)| static_operand(operand, &constants).is_none())
                .map(|(operand, values)| {
                    format!("observed {operand} values: {}", list_or_unresolved(values))
                })
                .collect::<Vec<_>>()
                .join("; ")
        )
    } else {
        // A literal operand is its own value and a module constant names its
        // one value; only operands that vary with the test input are listed.
        let observed_lists = [(&left, left_values), (&right, right_values)]
            .into_iter()
            .filter(|(operand, _)| static_operand(operand, &constants).is_none())
            .map(|(operand, values)| {
                format!("observed {operand} values: {}", list_or_unresolved(values))
            })
            .collect::<Vec<_>>();
        let constants = [&left, &right]
            .into_iter()
            .filter_map(|operand| module_constant(operand, &constants))
            .map(|constant| format!(" (module constant {})", constant_provenance(constant)))
            .collect::<String>();
        let place = match &old_equality_operands {
            Some((old_left, old_right)) if *old_left != left || *old_right != right => {
                format!("{left} equal to {right} or {old_left} equal to {old_right}")
            }
            _ => format!("{left} equal to {right}"),
        };
        format!(
            "No strong related test call{kept} places {place}{constants}; {}",
            observed_lists.join("; ")
        )
    };
    Some(PythonBoundaryEvidence {
        observed_calls,
        activation: if observed {
            BoundaryActivation::Observed
        } else if unresolved_operand.is_some() {
            BoundaryActivation::UnplacedOperand
        } else {
            BoundaryActivation::Missing
        },
        discriminator,
        observed_values,
        reason,
    })
}

/// Why the call that places the boundary values does not count (#20271).
fn kept_off_reason(
    owner: &PythonOwner,
    row: &CallRow,
    why: &condition_reach::Unreached,
    places: &str,
    condition: &str,
) -> String {
    format!(
        "The related test call `{}` at line {} places {places} but does not reach the changed predicate `{condition}`: {}",
        row.text.trim(),
        row.line,
        why.describe(&owner.name)
    )
}

/// The owner parameter `local` measures when its single binding in the owner
/// is a plain `local = len(parameter)` that precedes the changed line and the
/// parameter is never rebound. Anything else (a second binding, a loop target,
/// a computed argument, a rebound parameter, a binding after the predicate) is
/// not derivable and the operand stays unresolved (#11103; rebound and
/// loop-carried shapes stay with #9733 and #9426).
fn len_local_parameter(
    owner_source: &str,
    owner: &PythonOwner,
    local: &str,
    changed_line_text: &str,
) -> Option<String> {
    if !is_simple_operand(local) || local.contains('.') {
        return None;
    }
    let bindings = owner_binding_lines(owner_source, owner, local);
    let [(binding_index, binding)] = bindings.as_slice() else {
        return None;
    };
    // `visible = len(s)` or the annotated `visible: int = len(s)`.
    let suffix = binding.strip_prefix(local)?.trim_start();
    let value = match suffix.strip_prefix(':') {
        Some(annotated) => annotated.split_once('=')?.1.trim(),
        None => suffix.strip_prefix('=')?.trim(),
    };
    let argument = value
        .strip_prefix("len")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?
        .trim();
    let parameter_ok = !argument.is_empty()
        && argument.chars().all(is_python_identifier_char)
        && !argument.starts_with(|ch: char| ch.is_ascii_digit())
        && argument != local
        && owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == argument)
        && !name_rebound_in_owner(owner_source, owner, argument);
    // A physical line can hide a second binding in an inline suite, e.g.
    // `if (lambda q: q)(gnu): n = 5` (#19113). Confirm both names against
    // the parsed body before assigning the literal's length to the local.
    if !parameter_ok
        || owner.term_facts.body_binding_count(local) != Some(1)
        || owner.term_facts.body_binding_count(argument) != Some(0)
    {
        return None;
    }
    let changed_index = owner_source
        .lines()
        .enumerate()
        .skip(owner.start_line)
        .take(owner.end_line.saturating_sub(owner.start_line))
        .find(|(_, line)| line.trim() == changed_line_text.trim())
        .map(|(index, _)| index)?;
    (*binding_index < changed_index).then(|| argument.to_string())
}

/// Bind `local` in every row whose call passes `parameter` a plain string
/// literal to that literal's length in characters. All or nothing: a row whose
/// call passes a prefixed, escaped, concatenated or non-literal argument (or
/// none) could sit on the boundary unseen, so any such row leaves the operand
/// unresolved for every row. Returns whether the local was derived.
fn derive_len_local(rows: &mut [CallRow], local: &str, parameter: &str) -> bool {
    let lengths: Option<Vec<String>> = rows
        .iter()
        .map(|row| {
            let body = python_string_literal_value(&row.bindings.get(parameter)?.value)?;
            (!body.contains(['\\', '\r'])).then(|| body.chars().count().to_string())
        })
        .collect();
    let Some(lengths) = lengths.filter(|lengths| !lengths.is_empty()) else {
        return false;
    };
    for (row, value) in rows.iter_mut().zip(lengths) {
        row.bindings.insert(
            local.to_string(),
            Binding {
                value,
                from_default: false,
            },
        );
    }
    true
}

/// Whether ONE related row's own calls provably leave the changed predicate
/// boundary unexercised (#5491, RIPR-SPEC-0224 row-owned support). Unlike
/// [`python_boundary_evidence`], which reads every strong row and is allowed
/// to leave an operand unresolved, this holds only when every owner call of
/// `candidate` binds, both compared operands resolve for every call, and no
/// call places them on the boundary (new, or old for `==` -> `==`). Another
/// row's input never counts, and an unreadable call, an unresolved operand or
/// a computed comparison is unknown, not an omission. `all_candidates` only
/// decides which module constants a related test rebinds.
pub(super) fn python_row_boundary_omission(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
    all_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    let condition = predicate_condition(line_text);
    let relational = relational_operators(&condition);
    // Old and new compared pairs. A relational change must keep the very same
    // operands (`x >= 10` -> `x > 20` changes more than the operator), so its
    // old pair is the new pair; an equality change must read both pairs.
    let (operators, old_pair) = if relational.is_empty() {
        let Some(gate) = equality_predicate_gate(&condition, old_line_text) else {
            return false;
        };
        // A `!=` change has no single constant move to name by omission.
        if gate.negated {
            return false;
        }
        let Some(old_pair) = gate.old_operands else {
            return false;
        };
        (gate.operators, Some(old_pair))
    } else {
        (relational, None)
    };
    let &[(start, len)] = operators.as_slice() else {
        return false;
    };
    let Some((left, right)) = simple_comparison_operands(&condition, start, len) else {
        return false;
    };
    let new_operator = condition[start..start + len].to_string();
    // An equality change must be the whole condition on both sides, so a
    // wider edit (`== 2 and f` -> `== 3 or f`) is not read as a constant move.
    if old_pair.is_some()
        && !(is_whole_comparison(&condition, &left, "==")
            && old_line_text.is_some_and(|old| {
                let old_condition = predicate_condition(old);
                old_pair.as_ref().is_some_and(|(old_left, old_right)| {
                    is_whole_comparison(&old_condition, old_left, "==")
                        && is_whole_comparison(&old_condition, old_right, "==")
                })
            }))
    {
        return false;
    }
    // Recursion or a call back into project code can reach the boundary with
    // inputs the test never names: the owner may call only builtins, and no
    // method of anything but its receiver or a literal (#19501).
    if owner.term_facts.calls_own_name()
        || owner.term_facts.calls_opaque_attribute()
        || owner
            .module_callees
            .iter()
            .chain(&owner.same_class_callees)
            .any(|callee| {
                callee == &owner.name
                    || !super::row_reach::SAFE_BARE_CALLS.contains(&callee.as_str())
            })
    {
        return false;
    }
    if old_pair.is_none()
        && !relational_change_keeps_boundary(line_text, old_line_text, &left, &right, &new_operator)
    {
        return false;
    }
    // A compared parameter the body rebinds (`qty = qty + 1`) is not the
    // call-site value; only parameters the body provably never rebinds count.
    let operands = [Some(&left), Some(&right)]
        .into_iter()
        .chain(old_pair.iter().flat_map(|(l, r)| [Some(l), Some(r)]))
        .flatten();
    for operand in operands {
        let base = integer_offset(operand).map_or(operand.as_str(), |(base, _)| base);
        let is_parameter = owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == base);
        if is_parameter && !owner.term_facts.is_stable_parameter(base) {
            return false;
        }
    }
    // A free function's bare-name call is the owner's only when this test's
    // import resolves the name to the owner's module; a same-named function of
    // another module is not an owner call.
    let method_call = !matches!(owner.owner_kind, Some(OwnerKind::Function));
    if !method_call && owner_module_callees(candidate.test, owner).is_empty() {
        return false;
    }
    let names = owner_call_names(owner, candidate.test, method_call);
    if !super::row_reach::row_reaches_owner_only_by_direct_calls(owner, candidate.test, &names) {
        return false;
    }
    let constants = unrebound_constants(owner, all_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, std::slice::from_ref(candidate), focus);
    if gaps || rows.is_empty() {
        return false;
    }
    let off_boundary = |left_operand: &str, right_operand: &str, row: &CallRow| match (
        resolve_operand(left_operand, row, &constants),
        resolve_operand(right_operand, row, &constants),
    ) {
        (Some(left_value), Some(right_value)) => provably_unequal(&left_value, &right_value),
        _ => false,
    };
    rows.iter().all(|row| {
        off_boundary(&left, &right, row)
            && old_pair
                .as_ref()
                .is_none_or(|(old_left, old_right)| off_boundary(old_left, old_right, row))
    })
}

/// Whether `condition` is exactly `<operand> <operator> <operand>` (spacing
/// aside), with no `and`/`or`/`not` or other term around it.
fn is_whole_comparison(condition: &str, operand: &str, operator: &str) -> bool {
    let squashed = condition.split_whitespace().collect::<Vec<_>>().join(" ");
    let squashed = squashed.trim_start_matches('(').trim_end_matches(')');
    squashed.contains(&format!(" {operator} "))
        && squashed.contains(operand)
        && !squashed
            .split_whitespace()
            .any(|word| matches!(word, "and" | "or" | "not" | "if" | "else" | "in" | "is"))
}

/// A relational change whose changed lines are identical once the single
/// relational operator is normalized, with the same operands and the same
/// direction (`>` <-> `>=`, `<` <-> `<=`): only inclusivity moves, so the old
/// and new predicates agree everywhere but at equality. A reversed direction,
/// a moved operand or any other edit on the line (`and force` -> `or force`)
/// differs away from the boundary.
fn relational_change_keeps_boundary(
    line_text: &str,
    old_line_text: Option<&str>,
    left: &str,
    right: &str,
    new_operator: &str,
) -> bool {
    let Some(old) = old_line_text else {
        return false;
    };
    let old_condition = predicate_condition(old);
    let &[(start, len)] = relational_operators(&old_condition).as_slice() else {
        return false;
    };
    let direction = |operator: &str| {
        if operator.starts_with('>') {
            Some(true)
        } else if operator.starts_with('<') {
            Some(false)
        } else {
            None
        }
    };
    let old_operator = &old_condition[start..start + len];
    if direction(old_operator).is_none()
        || direction(old_operator) != direction(new_operator)
        || !simple_comparison_operands(&old_condition, start, len)
            .is_some_and(|(old_left, old_right)| old_left == left && old_right == right)
    {
        return false;
    }
    // Same line once the operator is blanked out on both sides.
    let new_condition = predicate_condition(line_text);
    let &[(new_start, new_len)] = relational_operators(&new_condition).as_slice() else {
        return false;
    };
    let blank = |line: &str, condition: &str, at: usize, width: usize| {
        let marked = format!("{}\u{1}{}", &condition[..at], &condition[at + width..]);
        line.replacen(condition, &marked, 1)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    blank(old, &old_condition, start, len) == blank(line_text, &new_condition, new_start, new_len)
}

/// Both literals are of one comparable kind and differ. Mixed kinds
/// (`True` vs `1`), escaped or prefixed strings and anything unparsed are
/// unknown, never "unequal".
fn provably_unequal(left: &str, right: &str) -> bool {
    #[derive(PartialEq)]
    enum Kind {
        Number(String),
        Text(String),
        Singleton(String),
    }
    fn kind(value: &str) -> Option<Kind> {
        if matches!(value, "True" | "False" | "None") {
            return Some(Kind::Singleton(value.to_string()));
        }
        if let Some(number) = canonical_decimal(value) {
            return Some(Kind::Number(number));
        }
        let quoted = value.starts_with(['\'', '"']);
        if quoted && !value.contains('\\') {
            return python_string_literal_value(value).map(Kind::Text);
        }
        None
    }
    match (kind(left), kind(right)) {
        (Some(left), Some(right)) => {
            std::mem::discriminant(&left) == std::mem::discriminant(&right) && left != right
        }
        _ => false,
    }
}

/// Whether the old and new predicates are each one relational comparison of
/// the same name against an integer literal, true on exactly the same
/// integers (`v >= 100` and `v > 99`, `v < 10` and `9 >= v`), with the rest
/// of the condition unchanged (`and flag` -> `or flag` is a behavior change)
/// and the line around the condition unchanged (`return 0 if v >= 100 else 6`
/// -> `return 0 if v > 99 else 5` changes a branch value).
pub(super) fn integer_equivalent_rewrite(new_line_text: &str, old_line_text: &str) -> bool {
    let new_condition = predicate_condition(new_line_text);
    let old_condition = predicate_condition(old_line_text);
    let outside = |line: &str, condition: &str| {
        line.replacen(condition, "\u{0}", 1)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    if outside(new_line_text, &new_condition) != outside(old_line_text, &old_condition) {
        return false;
    }
    match (integer_bound(&new_condition), integer_bound(&old_condition)) {
        (Some(new), Some(old)) => new == old,
        _ => false,
    }
}

/// The inclusive bound a comparison of a name against an integer literal
/// sets on the name, and the condition text around the comparison:
/// (name, lower bound?, bound, surrounding text).
fn integer_bound(condition: &str) -> Option<(String, bool, i128, String)> {
    let operators = relational_operators(condition);
    let [(start, len)] = operators.as_slice() else {
        return None;
    };
    let operator = condition.get(*start..start + len)?;
    let (left, right) = simple_comparison_operands(condition, *start, *len)?;
    let before = condition
        .get(..*start)?
        .trim_end()
        .strip_suffix(left.as_str())?;
    let after = condition
        .get(start + len..)?
        .trim_start()
        .strip_prefix(right.as_str())?;
    let surrounding = format!("{before}\u{0}{after}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let integer = |operand: &str| -> Option<i128> {
        let value = canonical_decimal(&literal_value(operand)?)?;
        if value.contains('.') {
            return None;
        }
        value.parse().ok()
    };
    // Read as `name <operator> bound`.
    let (name, operator, bound) = match (integer(&left), integer(&right)) {
        (None, Some(bound)) => (left, operator, bound),
        (Some(bound), None) => (
            right,
            match operator {
                "<" => ">",
                "<=" => ">=",
                ">" => "<",
                ">=" => "<=",
                _ => return None,
            },
            bound,
        ),
        _ => return None,
    };
    if literal_value(&name).is_some() {
        return None;
    }
    let (lower, bound) = match operator {
        ">" => (true, bound.checked_add(1)?),
        ">=" => (true, bound),
        "<" => (false, bound.checked_sub(1)?),
        "<=" => (false, bound),
        _ => return None,
    };
    Some((name, lower, bound, surrounding))
}

/// The row a one-up shift of a literal integer bound needs (#10842).
struct LiteralStep {
    /// The operand that varies with the test input.
    variable: String,
    /// `C + 1`, where the shifted comparison first differs.
    value: String,
    /// The comparison with the bound shifted (`amount > 100`).
    shifted: String,
}

/// For one relational comparison of a name against an integer literal,
/// the input value at which the literal shifted up by one changes the
/// result, when that is not the equality point already required. A bound
/// spelled as a module constant or an offset (`LIMIT - 1`), a float and a
/// comparison of two names keep the equality rule alone.
fn literal_step(
    condition: &str,
    operators: &[(usize, usize)],
    left: &str,
    right: &str,
) -> Option<LiteralStep> {
    let [(start, len)] = operators else {
        return None;
    };
    let operator = condition.get(*start..start + len)?;
    let integer = |operand: &str| {
        literal_value(operand)
            .and_then(|value| canonical_decimal(&value))
            .filter(|value| !value.contains('.'))
    };
    let (variable, bound, needs_step) = match (integer(left), integer(right)) {
        (None, Some(bound)) => (left, bound, matches!(operator, ">" | "<=")),
        (Some(bound), None) => (right, bound, matches!(operator, "<" | ">=")),
        _ => return None,
    };
    if !needs_step || literal_value(variable).is_some() {
        return None;
    }
    let value = shifted_integer(&bound, 1)?;
    let shifted = if variable == left {
        format!("{left} {operator} {value}")
    } else {
        format!("{value} {operator} {right}")
    };
    Some(LiteralStep {
        variable: variable.to_string(),
        value,
        shifted,
    })
}

/// Whether the old predicate compares the same operands in the same order
/// with the mirrored relational operator (`<` <-> `>`, `<=` <-> `>=`).
fn reversing_flip(new_condition: &str, old_line_text: &str, left: &str, right: &str) -> bool {
    let old_condition = predicate_condition(old_line_text);
    let new_ops = relational_operators(new_condition);
    let old_ops = relational_operators(&old_condition);
    let ([(new_start, new_len)], [(old_start, old_len)]) = (new_ops.as_slice(), old_ops.as_slice())
    else {
        return false;
    };
    let Some((old_left, old_right)) =
        simple_comparison_operands(&old_condition, *old_start, *old_len)
    else {
        return false;
    };
    let (Some(new_op), Some(old_op)) = (
        new_condition.get(*new_start..new_start + new_len),
        old_condition.get(*old_start..old_start + old_len),
    ) else {
        return false;
    };
    old_left == left
        && old_right == right
        && matches!(
            (old_op, new_op),
            ("<", ">") | (">", "<") | ("<=", ">=") | (">=", "<=")
        )
}

fn operand_provenance(operand: &str, value: &str, constants: &[PythonModuleConstant]) -> String {
    if literal_value(operand).is_some() {
        format!("literal operand {operand}")
    } else if let Some(constant) = module_constant(operand, constants) {
        format!("module constant {}", constant_provenance(constant))
    } else {
        format!("{operand} = {value}")
    }
}

fn constant_provenance(constant: &PythonModuleConstant) -> String {
    format!(
        "{} = {} at line {}",
        constant.name, constant.value, constant.line
    )
}

/// The module constant a comparison operand names, when the owner sees one.
fn module_constant<'a>(
    operand: &str,
    constants: &'a [PythonModuleConstant],
) -> Option<&'a PythonModuleConstant> {
    constants.iter().find(|constant| constant.name == operand)
}

/// An operand's value independent of any test call: its own literal, or the
/// literal of the module constant it names.
pub(super) fn static_operand(operand: &str, constants: &[PythonModuleConstant]) -> Option<String> {
    if let Some((base, offset)) = integer_offset(operand) {
        return static_operand(base, constants).and_then(|value| shifted_integer(&value, offset));
    }
    literal_value(operand)
        .or_else(|| module_constant(operand, constants).map(|constant| constant.value.clone()))
}

fn list_or_unresolved(mut values: Vec<String>) -> String {
    values.sort();
    values.dedup();
    if values.is_empty() {
        "unresolved".to_string()
    } else {
        values.join(", ")
    }
}

/// The boolean condition of a changed predicate line: the control prefix
/// (`if`/`elif`/`while`) and trailing `:` stripped, or the condition between
/// ` if ` and ` else ` of a conditional expression.
pub(super) fn predicate_condition(line_text: &str) -> String {
    if let Some(condition) = python_return_comparison(line_text) {
        return condition.to_string();
    }
    if let Some(filter) = python_comprehension_filter(line_text) {
        return filter.condition.to_string();
    }
    // A comment after the header (`if n >= 50:  # bulk`) is no part of it.
    let text = super::truthiness_swap::strip_trailing_comment(line_text)
        .trim()
        .trim_end_matches(':')
        .trim();
    for prefix in ["if ", "elif ", "while "] {
        if let Some(stripped) = text.strip_prefix(prefix) {
            return stripped.trim().to_string();
        }
    }
    if let Some((_, after_if)) = text.split_once(" if ")
        && let Some((condition, _)) = after_if.split_once(" else ")
    {
        return condition.trim().to_string();
    }
    text.to_string()
}

/// The `if` clause of a comprehension or generator expression on a changed
/// line: `sum(p for p in prices if p > 0)`.
pub(super) struct ComprehensionFilter<'a> {
    pub(super) condition: &'a str,
    /// The element name the clause binds (`p`).
    pub(super) local: &'a str,
    /// The iterable it ranges over (`prices`), a plain name.
    pub(super) iterable: &'a str,
}

/// The filter clause of a comprehension when it is exactly one relational
/// comparison between simple operands. The kept elements change only where an
/// element meets the bound, so the line is a predicate: an exact oracle over
/// elements far from the bound passes before and after the change. A clause
/// with several comparisons, a computed operand, or an iterable that is not a
/// plain name stays a return-value probe.
pub(super) fn python_comprehension_filter(line_text: &str) -> Option<ComprehensionFilter<'_>> {
    let text = line_text.trim();
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    let mut for_at = None;
    for (idx, ch) in text.char_indices() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth > 0 && text[idx..].starts_with(" for ") => {
                for_at = Some(idx + " for ".len());
                break;
            }
            _ => {}
        }
    }
    let rest = text.get(for_at?..)?;
    let (local, rest) = rest.split_once(" in ")?;
    let (iterable, rest) = rest.split_once(" if ")?;
    let local = local.trim();
    let iterable = iterable.trim();
    if !super::static_limits::is_simple_python_identifier(local)
        || !super::static_limits::is_simple_python_identifier(iterable)
    {
        return None;
    }
    let mut closer = rest.len();
    let mut nested = 0usize;
    for (idx, ch) in rest.char_indices() {
        match ch {
            '(' | '[' | '{' => nested += 1,
            ')' | ']' | '}' if nested == 0 => {
                closer = idx;
                break;
            }
            ')' | ']' | '}' => nested -= 1,
            _ => {}
        }
    }
    let condition = rest.get(..closer)?.trim();
    let [(start, len)] = relational_operators(condition)[..] else {
        return None;
    };
    let (left, right) = simple_comparison_operands(condition, start, len)?;
    // The comparison must be the whole clause: a trailing `and False` or a
    // further `if` clause can exclude the very element that meets the bound.
    let whole_sides = is_simple_operand(&left)
        && is_simple_operand(&right)
        && condition.get(..start)?.trim() == left
        && condition.get(start + len..)?.trim() == right;
    if !whole_sides {
        return None;
    }
    Some(ComprehensionFilter {
        condition,
        local,
        iterable,
    })
}

/// The comparison of a `return <a> <op> <b>` line whose returned expression
/// is exactly one relational comparison between simple operands. The
/// returned bool changes only at the boundary, so the line is a predicate:
/// an exact oracle on an input far from `a == b` (`is_large(500) == True`)
/// returns the same value before and after a `>=` -> `>` change.
pub(super) fn python_return_comparison(line_text: &str) -> Option<&str> {
    let expression = super::truthiness_swap::strip_trailing_comment(line_text)
        .trim()
        .strip_prefix("return ")?
        .trim();
    let [(start, len)] = relational_operators(expression)[..] else {
        return None;
    };
    let (left, right) = simple_comparison_operands(expression, start, len)?;
    // An offset operand (`total + 1 > limit`) is a boundary inside an `if`,
    // but a returned arithmetic expression keeps its return-value family.
    let whole_sides = is_simple_operand(&left)
        && is_simple_operand(&right)
        && expression.get(..start)?.trim() == left
        && expression.get(start + len..)?.trim() == right;
    whole_sides.then_some(expression)
}

/// Byte offset and length of every relational comparison operator outside
/// string literals. Shift (`<<`, `>>`), arrow (`->`) and comparison-equality
/// (`==`, `!=`) operators are not relational boundaries.
pub(super) fn relational_operators(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut operators = Vec::new();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut idx = 0usize;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if escaped {
            escaped = false;
            idx += 1;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            idx += 1;
            continue;
        }
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            idx += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'#' => break,
            b'<' | b'>' => {
                let next = bytes.get(idx + 1).copied();
                let prev = idx.checked_sub(1).map(|p| bytes[p]);
                if next == Some(byte) || prev == Some(b'-') {
                    // `<<` / `>>` shift (and `<<=` / `>>=`), or the `->` arrow.
                    idx += 2;
                    continue;
                }
                let len = if next == Some(b'=') { 2 } else { 1 };
                operators.push((idx, len));
                idx += len;
                continue;
            }
            _ => {}
        }
        idx += 1;
    }
    operators
}

struct EqualityGate {
    operators: Vec<(usize, usize)>,
    old_operands: Option<(String, String)>,
    /// `!=` -> `!=`: only an input that gives the old and the new comparison
    /// different results is a witness (#15287).
    negated: bool,
}

/// `==` -> `==`, or `!=` -> `!=` with a changed comparison. Mixed old forms
/// (`is`, relational, `==` against `!=`) stay outside the gate so
/// complementary mutations keep today's verdict.
fn equality_predicate_gate(condition: &str, old_line_text: Option<&str>) -> Option<EqualityGate> {
    // `==` -> `==` only: an added line has no old equality to compare.
    let old = old_line_text?;
    let old_condition = predicate_condition(old);
    if live_keyword(condition, "is")
        || live_keyword(&old_condition, "is")
        || !relational_operators(&old_condition).is_empty()
    {
        return None;
    }
    let negated = live_token(condition, "!=");
    let operators_of = |text: &str| match (negated, live_token(text, "!=")) {
        (false, false) => Some(equality_operators(text)),
        // An `==` beside the `!=` is a second comparison the gate cannot read.
        (true, true) if equality_operators(text).is_empty() => Some(inequality_operators(text)),
        _ => None,
    };
    let operators = operators_of(condition)?;
    let old_operators = operators_of(&old_condition)?;
    let ([(start, len)], [(old_start, old_len)]) = (operators.as_slice(), old_operators.as_slice())
    else {
        return None;
    };
    let old_operands = comparison_operands(&old_condition, *old_start, *old_len);
    // The text around the `!=` comparison changed too (`n != 11 and on` ->
    // `n != 10 or on`): a call can split the whole conditions without
    // splitting the comparisons, so the comparison-only witness does not
    // apply and the edit stays outside the gate.
    if negated
        && let (Some(old), Some(new)) =
            (&old_operands, comparison_operands(condition, *start, *len))
        && comparison_surroundings(&old_condition, *old_start, *old_len, old)
            != comparison_surroundings(condition, *start, *len, &new)
    {
        return None;
    }
    // An unchanged `!=` comparison is not what the edit changed: an input on
    // the equality skips the arm and says nothing about the changed text.
    if negated
        && old_operands.is_some()
        && old_operands == comparison_operands(condition, *start, *len)
    {
        return None;
    }
    Some(EqualityGate {
        operators,
        old_operands,
        negated,
    })
}

/// The condition text outside one comparison, whitespace removed: what sits
/// before its left operand and after its right operand.
fn comparison_surroundings(
    condition: &str,
    operator_start: usize,
    operator_len: usize,
    (left, right): &(String, String),
) -> Option<String> {
    let before = condition.get(..operator_start)?.trim_end();
    let after = condition.get(operator_start + operator_len..)?.trim_start();
    let around = [
        before.strip_suffix(left.as_str())?,
        after.strip_prefix(right.as_str())?,
    ];
    Some(around.concat().split_whitespace().collect())
}

/// Byte offset and length of every `!=` comparison outside string literals
/// and comments.
fn inequality_operators(text: &str) -> Vec<(usize, usize)> {
    let mut hidden = PythonHiddenCode::new(text);
    text.match_indices("!=")
        .filter(|(idx, _)| !hidden.hides(*idx))
        .map(|(idx, token)| (idx, token.len()))
        .collect()
}

/// The operands of an equality gate comparison: two simple operands
/// ([`simple_comparison_operands`]), or, when the comparison is the whole
/// condition, simple operands and literal-bounded slices of a name
/// (`tag[:4] != "musl"`, #15287).
fn comparison_operands(
    condition: &str,
    operator_start: usize,
    operator_len: usize,
) -> Option<(String, String)> {
    simple_comparison_operands(condition, operator_start, operator_len).or_else(|| {
        let left = condition.get(..operator_start)?.trim();
        let right = condition.get(operator_start + operator_len..)?.trim();
        let operand_ok =
            |operand: &str| is_simple_operand(operand) || literal_slice(operand).is_some();
        (operand_ok(left)
            && operand_ok(right)
            && (literal_slice(left).is_some() || literal_slice(right).is_some()))
        .then(|| (left.to_string(), right.to_string()))
    })
}

/// `name[lower:upper]` with optional integer-literal bounds and no step: the
/// name and the two bounds.
fn literal_slice(operand: &str) -> Option<(&str, Option<i64>, Option<i64>)> {
    let (name, rest) = operand.split_once('[')?;
    let (lower, upper) = rest.strip_suffix(']')?.split_once(':')?;
    let bound = |text: &str| {
        let text = text.trim();
        if text.is_empty() {
            return Some(None);
        }
        let digits = text.strip_prefix('-').unwrap_or(text);
        (!digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit()))
            .then(|| text.parse::<i64>().ok())
            .flatten()
            .map(Some)
    };
    super::static_limits::is_simple_python_identifier(name)
        .then(|| Some((name, bound(lower)?, bound(upper)?)))?
}

/// The name a gate operand reads from the call: the sliced name, or the
/// operand itself.
pub(super) fn operand_name(operand: &str) -> &str {
    literal_slice(operand).map_or(operand, |(name, _, _)| name)
}

/// [`resolve_operand`], reading a literal-bounded slice of a name bound to a
/// plain string literal as the string Python's slice yields. A string whose
/// slice would need quoting or escaping stays unresolved.
fn resolve_gate_operand(
    operand: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<String> {
    let Some((name, lower, upper)) = literal_slice(operand) else {
        return resolve_operand(operand, row, constants);
    };
    let text = python_string_literal_value(&resolve_operand(name, row, constants)?)
        .filter(|text| !text.contains('\\'))?;
    let characters: Vec<char> = text.chars().collect();
    let length = i64::try_from(characters.len()).ok()?;
    let index = |bound: Option<i64>, default: i64| {
        let bound = bound.unwrap_or(default);
        usize::try_from(if bound < 0 {
            (bound + length).max(0)
        } else {
            bound.min(length)
        })
        .ok()
    };
    let (lower, upper) = (index(lower, 0)?, index(upper, length)?);
    let slice: String = characters.get(lower..upper.max(lower))?.iter().collect();
    // ASCII only: a non-ASCII slice stays unresolved.
    slice
        .chars()
        .all(|ch| ch == ' ' || (ch.is_ascii_graphic() && !matches!(ch, '"' | '\'')))
        .then(|| format!("\"{slice}\""))
}

/// Byte offset and length of every `==` comparison outside string literals.
/// `!=` is not an equality boundary (handle `==` only).
fn equality_operators(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut operators = Vec::new();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut idx = 0usize;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if escaped {
            escaped = false;
            idx += 1;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            idx += 1;
            continue;
        }
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            idx += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'#' => break,
            b'=' => {
                let next = bytes.get(idx + 1).copied();
                let prev = idx.checked_sub(1).map(|p| bytes[p]);
                if next == Some(b'=') && prev != Some(b'!') && prev != Some(b'=') {
                    operators.push((idx, 2));
                    idx += 2;
                    continue;
                }
            }
            _ => {}
        }
        idx += 1;
    }
    operators
}

fn live_token(text: &str, token: &str) -> bool {
    let mut hidden = PythonHiddenCode::new(text);
    text.match_indices(token).any(|(idx, _)| !hidden.hides(idx))
}

fn live_keyword(text: &str, keyword: &str) -> bool {
    let mut hidden = PythonHiddenCode::new(text);
    text.match_indices(keyword).any(|(idx, _)| {
        let end = idx + keyword.len();
        !hidden.hides(idx)
            && !text[..idx]
                .chars()
                .next_back()
                .is_some_and(is_python_identifier_char)
            && !text[end..]
                .chars()
                .next()
                .is_some_and(is_python_identifier_char)
    })
}

/// The two operands of the only relational comparison in `condition`, when
/// both are complete simple operands: a name, dotted attribute path, or
/// scalar literal. Returns None for a computed operand (`len(items)`,
/// `a + b`, `values[0]`), so the caller never binds a partial operand.
pub(super) fn simple_comparison_operands(
    condition: &str,
    operator_start: usize,
    operator_len: usize,
) -> Option<(String, String)> {
    let left_side = condition.get(..operator_start)?.trim_end();
    let right_side = condition.get(operator_start + operator_len..)?.trim_start();

    let left_start = trailing_operand_start(left_side);
    let before_left = left_side[..left_start].trim_end();

    let mut left_start = left_start;
    let mut before_left = before_left;
    // `C - 1 < x`: a trailing integer literal may close a `base +/- N` operand.
    if let Some(extended) = leading_offset_start(left_side, left_start) {
        left_start = extended;
        before_left = left_side[..left_start].trim_end();
    }
    let left = &left_side[left_start..];
    let left_boundary_ok = before_left.is_empty()
        || before_left.ends_with('(')
        || ["not", "and", "or", "if"]
            .into_iter()
            .any(|keyword| ends_with_keyword(before_left, keyword));

    let mut right_end = leading_operand_end(right_side);
    // `x > C - 1`: a simple operand followed by `+ N` or `- N`.
    if let Some(extended) = trailing_offset_end(right_side, right_end) {
        right_end = extended;
    }
    let right = &right_side[..right_end];
    let after_right = right_side[right_end..].trim_start();
    let right_boundary_ok = after_right.is_empty()
        || after_right.starts_with(')')
        || ["and", "or", "for", "if", "else"]
            .into_iter()
            .any(|keyword| starts_with_keyword(after_right, keyword));

    let operand_ok = |operand: &str| {
        is_simple_operand(operand)
            || integer_offset(operand).is_some_and(|(base, _)| is_simple_operand(base))
    };
    (left_boundary_ok && right_boundary_ok && operand_ok(left) && operand_ok(right))
        .then(|| (left.to_string(), right.to_string()))
}

/// A `base + N` / `base - N` operand with an integer literal offset, the
/// rewritten form of an inclusive bound (`x >= C` as `x > C - 1`). Returns the
/// base text and the signed offset.
fn integer_offset(operand: &str) -> Option<(&str, i128)> {
    let idx = operand.rfind(['+', '-'])?;
    let base = operand[..idx].trim_end();
    let digits = operand[idx + 1..].trim_start();
    if base.is_empty() || digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let magnitude: i128 = digits.parse().ok()?;
    let offset = if operand[idx..].starts_with('-') {
        -magnitude
    } else {
        magnitude
    };
    Some((base, offset))
}

/// End of `text[..end]` extended over a following `+ N` / `- N` integer offset.
fn trailing_offset_end(text: &str, end: usize) -> Option<usize> {
    let rest = &text[end..];
    let after_space = rest.trim_start();
    let sign = after_space
        .chars()
        .next()
        .filter(|ch| matches!(ch, '+' | '-'))?;
    let digits = after_space[sign.len_utf8()..].trim_start();
    let digit_len = digits.chars().take_while(char::is_ascii_digit).count();
    if digit_len == 0 || digits[digit_len..].starts_with(|ch: char| is_operand_char(ch)) {
        return None;
    }
    Some(text.len() - digits.len() + digit_len)
}

/// Start of a `base + N` / `base - N` operand whose integer literal begins at
/// `start` in `text`, when the text before it is `base +` or `base -`.
fn leading_offset_start(text: &str, start: usize) -> Option<usize> {
    let literal = &text[start..];
    if literal.is_empty() || !literal.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let before = text[..start].trim_end();
    let sign = before
        .chars()
        .next_back()
        .filter(|ch| matches!(ch, '+' | '-'))?;
    let before_sign = before[..before.len() - sign.len_utf8()].trim_end();
    let base_start = trailing_operand_start(before_sign);
    let base = &before_sign[base_start..];
    is_simple_operand(base).then_some(base_start)
}

/// An integer value shifted by `offset`; None for any non-integer value.
fn shifted_integer(value: &str, offset: i128) -> Option<String> {
    let canonical = canonical_decimal(value)?;
    let integer: i128 = canonical.parse().ok()?;
    Some(integer.checked_add(offset)?.to_string())
}

/// Byte offset where the operand that ends `text` starts: a quoted string
/// literal, or a run of name/number/attribute characters.
fn trailing_operand_start(text: &str) -> usize {
    if let Some(quote) = text
        .chars()
        .next_back()
        .filter(|ch| matches!(ch, '"' | '\''))
    {
        let body_end = text.len() - quote.len_utf8();
        return text[..body_end].rfind(quote).unwrap_or(body_end);
    }
    text.char_indices()
        .rev()
        .find(|(_, ch)| !is_operand_char(*ch))
        .map_or(0, |(idx, ch)| idx + ch.len_utf8())
}

/// Byte offset where the operand that starts `text` ends: a quoted string
/// literal, an optionally negative number, or a run of name/attribute
/// characters.
fn leading_operand_end(text: &str) -> usize {
    if let Some(quote) = text.chars().next().filter(|ch| matches!(ch, '"' | '\'')) {
        let body_start = quote.len_utf8();
        return text[body_start..]
            .find(quote)
            .map_or(text.len(), |idx| body_start + idx + quote.len_utf8());
    }
    let sign =
        usize::from(text.starts_with('-') && text[1..].starts_with(|ch: char| ch.is_ascii_digit()));
    text[sign..]
        .char_indices()
        .find(|(_, ch)| !is_operand_char(*ch))
        .map_or(text.len(), |(idx, _)| sign + idx)
}

fn is_operand_char(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.'
}

fn is_simple_operand(operand: &str) -> bool {
    let unsigned = operand.strip_prefix('-').unwrap_or(operand);
    !unsigned.is_empty()
        && !unsigned.starts_with('.')
        && !unsigned.ends_with('.')
        && (literal_value(operand).is_some()
            || unsigned
                .split('.')
                .all(super::static_limits::is_simple_python_identifier))
}

fn ends_with_keyword(text: &str, keyword: &str) -> bool {
    text.strip_suffix(keyword).is_some_and(|before| {
        before.is_empty() || before.ends_with(|ch: char| ch.is_whitespace() || ch == '(')
    })
}

fn starts_with_keyword(text: &str, keyword: &str) -> bool {
    text.strip_prefix(keyword)
        .is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace))
}

/// Owner parameters paired with the parametrize argname their argument names.
type CaseArguments = Vec<(String, String)>;

/// What one call's arguments bind: scalar literals, the parametrize pairing,
/// the element literals of list-like arguments, the key literals of dict
/// arguments, and whether an explicit argument was a bare name the reader
/// could not bind (#15287).
/// Last, the item count of each list or tuple display (#20255).
type BoundArguments = (
    BTreeMap<String, Binding>,
    CaseArguments,
    BTreeMap<String, Vec<String>>,
    BTreeMap<String, Vec<String>>,
    bool,
    LoopArguments,
    BTreeMap<String, usize>,
);

/// Owner parameters whose argument is a test `for`-loop name over a closed
/// literal sequence, with the values it takes (#18201).
type LoopArguments = Vec<(String, Vec<String>)>;

/// The element literals, dict key literals and display item counts one call
/// binds, by parameter.
type ArgumentDisplays<'a> = (
    &'a BTreeMap<String, Vec<String>>,
    &'a BTreeMap<String, Vec<String>>,
    &'a BTreeMap<String, usize>,
);

/// A literal binding for one owner parameter in one test call.
#[derive(Clone, Debug)]
pub(super) struct Binding {
    pub(super) value: String,
    pub(super) from_default: bool,
}

/// Preserve the original statement boundary independently of display labels.
/// A parameter value can itself contain the label delimiter.
#[derive(Clone, Copy, Debug)]
pub(super) struct CaseExpansion {
    first: bool,
    statement_len: usize,
    /// The case spells the call's whole argument list (`f(*args)`, #20516).
    whole_argument_list: bool,
}

/// One analyzable call to the owner from a strong related test.
#[derive(Clone, Debug)]
pub(super) struct CallRow {
    pub(super) expansion: Option<CaseExpansion>,
    /// Test file the call was read from (#8389).
    pub(super) file: std::path::PathBuf,
    pub(super) line: usize,
    pub(super) text: String,
    pub(super) bindings: BTreeMap<String, Binding>,
    /// The scalar literals of each owner parameter bound to a list, tuple or
    /// set display (`prices` in `fetch_total([3, -1, 4])`), for the
    /// comprehension-element boundary rule. Never read as a scalar binding.
    pub(super) elements: BTreeMap<String, Vec<String>>,
    /// The scalar key literals of each owner parameter bound to a dict
    /// display (`d` in `score({"k": 2})`), for the `dict.get` fallback rule
    /// (#16203).
    pub(super) dict_keys: BTreeMap<String, Vec<String>>,
    /// The item count of each owner parameter bound to a list or tuple
    /// display, whatever its items are (`length_boundary.rs`, #20255).
    pub(super) lengths: BTreeMap<String, usize>,
    /// Where the call's arguments start in the test's body text, for a call
    /// written there.
    pub(super) call_start: Option<usize>,
}

impl CallRow {
    /// Hold what the call gives the parameter `from` under the name `to`.
    fn rename(&mut self, from: &str, to: &str) {
        fn rename<V>(map: &mut BTreeMap<String, V>, from: &str, to: &str) {
            if let Some(value) = map.remove(from) {
                map.insert(to.to_string(), value);
            }
        }
        if from != to {
            rename(&mut self.bindings, from, to);
            rename(&mut self.elements, from, to);
            rename(&mut self.dict_keys, from, to);
            rename(&mut self.lengths, from, to);
        }
    }
}

/// Owner calls from related tests whose strongest assertion is strong: the
/// same tests that could credit `exposed`. Each analyzable call binds owner
/// parameters to literal arguments (or literal defaults when omitted).
/// The strong owner-call rows, and whether some strong related test has an
/// owner call that binds no row (a `*args` unpack, a comment inside the
/// argument list) or no owner call this reader recognizes at all. A rule
/// that needs every strong input (`term_activation.rs`, `guard_activation.rs`)
/// treats that as unresolved; the boundary rule also retains such gaps when
/// deciding whether all calls miss a boundary.
///
/// An owner that runs again inside one test call (recursion, or a function
/// of its file that calls it back) also reports a gap: the rows are then not
/// every input the changed line sees (#19548).
pub(super) fn strong_owner_call_rows_with_gaps(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> (Vec<CallRow>, bool) {
    strong_owner_call_rows_with_gaps_and_source(owner, constants, related_candidates, focus, None)
}

pub(super) fn strong_owner_call_rows_with_gaps_and_source(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    owner_source: Option<&str>,
) -> (Vec<CallRow>, bool) {
    let (rows, gaps) = strong_owner_call_rows_as_written_with_source(
        owner,
        constants,
        related_candidates,
        focus,
        owner_source,
    );
    (rows, gaps || owner.term_facts.runs_beyond_test_calls())
}

/// The rows and gaps of the test calls alone, for a reading that credits on
/// one witnessing row (`match_alternatives.rs`, `range_activation.rs`, the
/// entered-guard credit of `guard_activation.rs`): a call back into the owner
/// takes no witness away.
pub(super) fn strong_owner_call_rows_as_written(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> (Vec<CallRow>, bool) {
    strong_owner_call_rows_as_written_with_source(owner, constants, related_candidates, focus, None)
}

pub(super) fn strong_owner_call_rows_as_written_with_source(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    owner_source: Option<&str>,
) -> (Vec<CallRow>, bool) {
    let detail = strong_owner_call_rows_detail(
        owner,
        constants,
        related_candidates,
        focus,
        false,
        owner_source,
    );
    (detail.rows, detail.gaps)
}

/// [`strong_owner_call_rows_with_gaps`] that also expands an owner argument
/// naming a test `for` loop over a closed literal sequence into one row per
/// value (#18201). The expanded rows are a superset of the inputs the loop
/// runs, so it serves only a rule that proves EVERY input misses a guard;
/// the credit-side readers keep the unexpanded rows. A call back into the
/// owner runs inputs no test wrote, so it counts as a gap here too.
pub(super) fn strong_owner_call_rows_expanding_loops(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> (Vec<CallRow>, bool) {
    let detail =
        strong_owner_call_rows_detail(owner, constants, related_candidates, focus, true, None);
    (
        detail.rows,
        detail.gaps || owner.term_facts.runs_beyond_test_calls(),
    )
}

/// [`strong_owner_call_rows_with_gaps`], also saying whether some strong
/// related test has a recognized owner call whose inputs went unread: an
/// argument list that did not bind (a `*args` unpack, a comment inside it) or
/// an argument that is a bare name the reader could not bind (a reassigned
/// test local, a parametrize argname without readable cases).
struct StrongOwnerCallRows {
    rows: Vec<CallRow>,
    gaps: bool,
    unread_inputs: bool,
}

/// The related tests whose family-selected assertion is strong.
fn strong_candidates<'c, 'a>(
    related_candidates: &'c [PythonRelatedCandidate<'a>],
    focus: &PythonAssertionFocus,
) -> Vec<&'c PythonRelatedCandidate<'a>> {
    related_candidates
        .iter()
        .filter(|candidate| is_strong(candidate, focus))
        .collect()
}

/// Whether the family-selected assertion of a related test is strong, or
/// `focus` reads the calls of a test whatever it asserts.
pub(super) fn is_strong(
    candidate: &PythonRelatedCandidate<'_>,
    focus: &PythonAssertionFocus,
) -> bool {
    candidate.relation.uses_oracle()
        && (focus.any_strength()
            || select_relevant_assertion(&candidate.test.assertions, Some(focus))
                .assertion()
                .is_some_and(|assertion| {
                    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                }))
}

/// Whether the owner is called on a receiver, and how many leading parameters
/// that receiver fills. None for an owner no test calls by name.
fn call_form(owner: &PythonOwner) -> Option<(bool, usize)> {
    match owner.owner_kind {
        Some(OwnerKind::Method) => Some((true, 1)),
        Some(OwnerKind::ClassMethod) => {
            let is_static = owner
                .decorators
                .iter()
                .any(|decorator| decorator.ends_with("staticmethod"));
            Some((true, usize::from(!is_static)))
        }
        Some(OwnerKind::Function) => Some((false, 0)),
        _ => None,
    }
}

fn strong_owner_call_rows_detail(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    expand_loops: bool,
    owner_source: Option<&str>,
) -> StrongOwnerCallRows {
    let Some((method_call, skip)) = call_form(owner) else {
        return StrongOwnerCallRows {
            rows: Vec::new(),
            gaps: true,
            unread_inputs: false,
        };
    };
    let mut rows = Vec::new();
    let mut gaps = false;
    let mut unread_inputs = false;
    // A strong row is one whose family-selected assertion (#5572) is strong:
    // the same assertion the finding's row displays. Constructor rows read
    // the same set (#18123 review).
    for candidate in strong_candidates(related_candidates, focus) {
        let (candidate_rows, candidate_gaps, candidate_unread) = candidate_call_rows(
            owner,
            constants,
            candidate,
            method_call,
            skip,
            expand_loops,
            owner_source,
        );
        rows.extend(candidate_rows);
        gaps |= candidate_gaps;
        unread_inputs |= candidate_unread;
    }
    StrongOwnerCallRows {
        rows,
        gaps,
        unread_inputs,
    }
}

/// The analyzable owner calls of one related test regardless of how strong
/// its selected assertion is, for a rule that reads a weaker assertion
/// (`caplog_text.rs`). None when any call of the test goes unbound or the
/// test makes no recognized owner call.
pub(super) fn owner_call_rows_for_candidate(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    candidate: &PythonRelatedCandidate<'_>,
) -> Option<Vec<CallRow>> {
    if owner.owner_kind != Some(OwnerKind::Function) || !candidate.relation.uses_oracle() {
        return None;
    }
    let (rows, gaps, _) = candidate_call_rows(owner, constants, candidate, false, 0, false, None);
    (!gaps && !rows.is_empty()).then_some(rows)
}

/// [`owner_call_rows_for_candidate`], but keeps readable rows even when some
/// call went unbound (#22273 constructor same-outcome with `pytest.raises`).
pub(super) fn owner_call_rows_for_candidate_lenient(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    candidate: &PythonRelatedCandidate<'_>,
) -> Vec<CallRow> {
    if owner.owner_kind != Some(OwnerKind::Function) || !candidate.relation.uses_oracle() {
        return Vec::new();
    }
    candidate_call_rows(owner, constants, candidate, false, 0, false, None).0
}

/// The names a related test calls the owner by.
fn candidate_call_names(
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
    method_call: bool,
) -> Vec<String> {
    match candidate.forwarder {
        // A pure forwarder returns `owner(<its own parameters>)`, so its
        // arguments bind the owner's parameters in order (#19203).
        Some(forwarder) if !method_call => forwarder.call_names(candidate.test),
        Some(_) => Vec::new(),
        None => owner_call_names(owner, candidate.test, method_call),
    }
}

/// The owner calls of the related tests whose assertion is weaker than strong,
/// for a rule that must know every input a test gives the owner (#21846). None
/// when such a test names the owner and some call of it goes unbound.
pub(super) fn weaker_owner_call_rows(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<Vec<CallRow>> {
    let strong = strong_candidates(related_candidates, focus);
    let mut rows = Vec::new();
    for candidate in related_candidates {
        let test = candidate.test;
        // A test related by its file or name alone may not call the owner.
        let names_owner = owner_module_callees(test, owner)
            .iter()
            .filter_map(|callee| callee.rsplit('.').next())
            .chain([owner.name.as_str()])
            .any(|name| test.body_text.contains(name));
        if !names_owner || strong.iter().any(|other| std::ptr::eq(*other, candidate)) {
            continue;
        }
        rows.extend(owner_call_rows_for_candidate(owner, constants, candidate)?);
    }
    Some(rows)
}

/// One related test's owner-call rows, whether some call went unbound or
/// none was recognized, and whether some recognized call went unbound or
/// passed a bare name the reader could not bind.
fn candidate_call_rows(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    candidate: &PythonRelatedCandidate<'_>,
    method_call: bool,
    skip: usize,
    expand_loops: bool,
    owner_source: Option<&str>,
) -> (Vec<CallRow>, bool, bool) {
    let mut rows = Vec::new();
    let mut gaps = false;
    let mut unbound = false;
    // The test body, plus the call each callable-form exception assertion
    // makes (RIPR-SPEC-0238 rule 13: `assertRaisesRegex(E, 'm', owner, 20)`
    // calls `owner(20)`).
    let mut sources = vec![(candidate.test.line, candidate.test.body_text.as_str())];
    // An assertion written only in dead code (#19737) makes no call.
    sources.extend(
        candidate
            .test
            .assertions
            .iter()
            .filter(|assertion| {
                !assertion.source_range.is_some_and(|range| {
                    super::dead_code::is_dead(
                        &candidate.test.dead_ranges,
                        usize::from(range.start()),
                    )
                })
            })
            .filter_map(|assertion| {
                assertion
                    .callable_call
                    .as_deref()
                    .map(|call| (assertion.line, call))
            }),
    );
    let mut candidate_rows = 0usize;
    // A forwarder may name the parameters it hands on otherwise (`run(n)`
    // returning `fee(n)`): its calls bind under its names, and the rows go
    // back to the owner's (#21491).
    let renamed = candidate
        .forwarder
        .and_then(|forwarder| super::forwarder_rows::owner_named_as(owner, forwarder.owner));
    let called = renamed.as_ref().unwrap_or(owner);
    // A method call on a receiver bound to another class does not run the
    // owner, so its arguments are no owner inputs (#11044).
    let owner_class = owner
        .qualified_name
        .rsplit_once('.')
        .map(|(class, _)| class)
        .filter(|class| !class.is_empty() && *class != "<module>");
    let names = candidate_call_names(owner, candidate, method_call);
    for name in names {
        for (first_line, text) in &sources {
            for (offset, arglist) in call_arglists_with_offsets(text, &name, method_call) {
                if method_call
                    && owner_class.is_some_and(|class| {
                        method_call_receiver_is_foreign(candidate.test, owner, class, text, offset)
                    })
                {
                    continue;
                }
                // A name's value is only read from the test body itself, at
                // the call's position in it (#10707).
                let call_start = std::ptr::eq(*text, candidate.test.body_text.as_str())
                    .then(|| arglist.as_ptr().addr() - text.as_ptr().addr());
                // A call only in code that never runs is no test input
                // (#19737): no row, and no gap either.
                if call_start.is_some_and(|start| {
                    super::dead_code::is_dead(&candidate.test.dead_ranges, start)
                }) {
                    continue;
                }
                // `f(*row)` over a table of argument lists is one written-out
                // call per case (#20516).
                if let Some(cases) = splat_case_arguments(candidate.test, arglist) {
                    candidate_rows += 1;
                    let line = first_line + text[..offset].matches('\n').count();
                    let arglist_end =
                        arglist.as_ptr().addr() - text.as_ptr().addr() + arglist.len();
                    let text = call_line_text(text, offset, arglist_end + 1 - offset);
                    for (index, (shown, arguments)) in cases.into_iter().enumerate() {
                        // An item of the row is module-scope text, so no test
                        // local or argname gives it a value.
                        let bound = arguments.and_then(|arguments| {
                            if super::call_failure::literal_arglist_binding_mismatch(
                                called,
                                owner_source,
                                skip,
                                &arguments,
                            ) {
                                return None;
                            }
                            bind_call_arguments(
                                called,
                                constants,
                                candidate.test,
                                skip,
                                &arguments,
                                None,
                                false,
                            )
                        });
                        let Some((bindings, _, elements, dict_keys, unread_name, _, lengths)) =
                            bound.filter(|(_, items, ..)| items.is_empty())
                        else {
                            gaps = true;
                            unbound = true;
                            continue;
                        };
                        unbound |= unread_name;
                        rows.push(CallRow {
                            expansion: Some(CaseExpansion {
                                first: index == 0,
                                statement_len: text.len(),
                                whole_argument_list: true,
                            }),
                            file: candidate.test.file.clone(),
                            line,
                            text: format!("{text}{PARAMETRIZE_ROW_MARKER}{shown}]"),
                            bindings,
                            elements,
                            dict_keys,
                            lengths,
                            call_start,
                        });
                    }
                    continue;
                }
                let Some((
                    bindings,
                    case_arguments,
                    elements,
                    dict_keys,
                    mut unread_name,
                    loop_arguments,
                    lengths,
                )) = bind_call_arguments(
                    called,
                    constants,
                    candidate.test,
                    skip,
                    arglist,
                    call_start,
                    expand_loops,
                )
                else {
                    // The binder refuses every unpack. `**kwargs` over a
                    // parametrize column of dict literals runs the call each
                    // case spells (#21647).
                    if let Some(parametrize) = &candidate.test.parametrize
                        && let Some(arglists) =
                            case_keywords::case_keyword_arglists(candidate.test, arglist)
                    {
                        let line = first_line + text[..offset].matches('\n').count();
                        let arglist_end =
                            arglist.as_ptr().addr() - text.as_ptr().addr() + arglist.len();
                        let shown = call_line_text(text, offset, arglist_end + 1 - offset);
                        let mut case_rows = Vec::new();
                        let mut unread = false;
                        for (index, (case, spelled)) in
                            parametrize.cases.iter().zip(&arglists).enumerate()
                        {
                            let Some((
                                bindings,
                                case_arguments,
                                elements,
                                dict_keys,
                                unread_name,
                                _,
                                lengths,
                            )) = bind_call_arguments(
                                owner,
                                constants,
                                candidate.test,
                                skip,
                                spelled,
                                call_start,
                                false,
                            )
                            else {
                                case_rows.clear();
                                break;
                            };
                            unread |= unread_name
                                || case_arguments.iter().any(|(_, argname)| {
                                    case.get(argname).is_some_and(|value| {
                                        literal_value(value).is_none() && is_bare_name(value.trim())
                                    })
                                });
                            case_rows.push(parametrize_case_row(
                                &candidate.test.file,
                                line,
                                &shown,
                                &bindings,
                                (&elements, &dict_keys, &lengths),
                                &case_arguments,
                                (index, case),
                            ));
                        }
                        if case_rows.is_empty() {
                            gaps = true;
                            unbound = true;
                        } else {
                            unbound |= unread;
                            candidate_rows += 1;
                            rows.extend(case_rows);
                        }
                        continue;
                    }
                    gaps = true;
                    unbound = true;
                    continue;
                };
                let binding_sets = expand_loop_bindings(
                    &bindings,
                    &loop_arguments,
                    !case_arguments.is_empty(),
                    &mut unread_name,
                );
                unbound |= unread_name;
                candidate_rows += 1;
                let line = first_line + text[..offset].matches('\n').count();
                // The call runs from its name to its closing parenthesis,
                // the byte after the arglist; whitespace between the name
                // and `(` is part of it.
                let arglist_end = arglist.as_ptr().addr() - text.as_ptr().addr() + arglist.len();
                let text = call_line_text(text, offset, arglist_end + 1 - offset);
                match (&candidate.test.parametrize, case_arguments.is_empty()) {
                    (Some(parametrize), false) => {
                        // A case row naming a value (`(MUSL_AMD64, (1, 2))`)
                        // passes an input the reader does not bind (#15287).
                        unbound |= parametrize.cases.iter().any(|case| {
                            case_arguments.iter().any(|(_, argname)| {
                                case.get(argname).is_some_and(|value| {
                                    literal_value(value).is_none() && is_bare_name(value.trim())
                                })
                            })
                        });
                        // A list the test also names elsewhere (`v.pop()`) may
                        // not keep the row's item count (#20255).
                        let measured: Vec<(String, String)> = case_arguments
                            .iter()
                            .filter(|(_, argname)| {
                                length_boundary::named_once(&candidate.test.body_text, argname)
                            })
                            .cloned()
                            .collect();
                        rows.extend(parametrize.cases.iter().enumerate().map(|(index, case)| {
                            let mut row = parametrize_case_row(
                                &candidate.test.file,
                                line,
                                &text,
                                &bindings,
                                (&elements, &dict_keys, &lengths),
                                &case_arguments,
                                (index, case),
                            );
                            row.call_start = call_start;
                            for (parameter, argname) in &measured {
                                row.lengths.extend(
                                    case.get(argname)
                                        .and_then(|value| length_boundary::static_length(value))
                                        .map(|length| (parameter.clone(), length)),
                                );
                            }
                            row
                        }));
                    }
                    _ => rows.extend(binding_sets.into_iter().map(|bindings| CallRow {
                        file: candidate.test.file.clone(),
                        expansion: None,
                        line,
                        text: text.clone(),
                        bindings,
                        elements: elements.clone(),
                        dict_keys: dict_keys.clone(),
                        lengths: lengths.clone(),
                        call_start,
                    })),
                }
            }
        }
    }
    gaps |= candidate_rows == 0;
    if renamed.is_some() {
        for row in &mut rows {
            for (from, to) in called.parameters.iter().zip(&owner.parameters) {
                row.rename(&from.name, &to.name);
            }
        }
    }
    // A literal the forwarder adds is an input, not an owner default (#22645).
    // A test call that passes that parameter too raises and is no input.
    if let Some(fixed) = candidate
        .forwarder
        .and_then(|forwarder| super::forwarder_rows::fixed_arguments(forwarder.owner, owner))
    {
        for parameter in fixed.iter().filter_map(|(at, _)| owner.parameters.get(*at)) {
            rows.retain_mut(|row| match row.bindings.get_mut(&parameter.name) {
                Some(binding) => std::mem::replace(&mut binding.from_default, false),
                None => true,
            });
        }
    }
    (rows, gaps, unbound)
}

/// Each parametrize case of a call whose whole argument list is `*NAME`, as
/// the text to show and the arguments the case's list or tuple display spells
/// out (`None` for a case with any other value). `None` when `NAME` is no
/// argname of every case, or the test names it anywhere else and so may change
/// the list before the call.
fn splat_case_arguments(test: &PythonTest, arglist: &str) -> Option<Vec<(String, Option<String>)>> {
    let (name, tail) = splat_parametrize_prefix(arglist)?;
    let parametrize = test.parametrize.as_ref()?;
    if !parametrize.binds(name)
        || test_body_binds_local(test, name)
        || case_name_may_be_rebound(&test.body_text, name)
        || !length_boundary::named_once(&test.body_text, name)
    {
        return None;
    }
    let cases = parametrize.cases.iter().filter_map(|case| {
        let value = case.get(name)?.trim();
        let items = length_boundary::display_length(value)
            .and_then(|_| value.get(1..value.len().checked_sub(1)?));
        let arguments = items.map(|items| {
            splat_row_arguments_text(items, tail.as_deref().filter(|tail| !tail.is_empty()))
        });
        let shown = match tail.as_deref().filter(|tail| !tail.is_empty()) {
            Some(tail) => format!("{name}={value}, {tail}"),
            None => format!("{name}={value}"),
        };
        Some((shown, arguments))
    });
    Some(cases.collect())
}

/// The literal argument list for one expanded `f(*row, …)` case: the tuple or
/// list interior plus any keywords written beside the splat.
fn splat_row_arguments_text(items: &str, keyword_tail: Option<&str>) -> String {
    let trimmed = items.trim().trim_end_matches(',');
    match keyword_tail {
        Some(tail) if trimmed.is_empty() => tail.to_string(),
        Some(tail) => format!("{trimmed}, {tail}"),
        None => trimmed.to_string(),
    }
}

/// The parametrize argname of `*NAME` and any literal keyword suffix (`*args,
/// flag=True`) when the call argument list is only that splat plus keywords.
fn splat_parametrize_prefix(arglist: &str) -> Option<(&str, Option<String>)> {
    let segments: Vec<&str> = split_top_level_args(arglist);
    let first = segments.first()?.trim();
    if first.starts_with("**") {
        return None;
    }
    let name = first.strip_prefix('*')?.trim();
    if !is_bare_name(name) {
        return None;
    }
    let tail = segments.get(1..).and_then(|rest| {
        let joined: Vec<_> = rest
            .iter()
            .map(|segment| segment.trim())
            .filter(|s| !s.is_empty())
            .collect();
        (!joined.is_empty()).then(|| joined.join(", "))
    });
    Some((name, tail))
}

/// The most call rows one call expands to across loop-driven arguments.
const LOOP_ROW_LIMIT: usize = 256;

/// One binding set per combination of loop-driven argument values (#18201).
/// Without loop arguments this is the call's own bindings. A loop argument
/// beside a parametrize pairing, or a product past [`LOOP_ROW_LIMIT`], is
/// not expanded and the argument stays unread.
fn expand_loop_bindings(
    bindings: &BTreeMap<String, Binding>,
    loop_arguments: &LoopArguments,
    has_case_arguments: bool,
    unread: &mut bool,
) -> Vec<BTreeMap<String, Binding>> {
    let mut sets = vec![bindings.clone()];
    if loop_arguments.is_empty() {
        return sets;
    }
    let product: usize = loop_arguments
        .iter()
        .try_fold(1usize, |total, (_, values)| total.checked_mul(values.len()))
        .unwrap_or(usize::MAX);
    if has_case_arguments || product > LOOP_ROW_LIMIT {
        *unread = true;
        return sets;
    }
    for (parameter, values) in loop_arguments {
        sets = sets
            .into_iter()
            .flat_map(|set| {
                values.iter().map(move |value| {
                    let mut expanded = set.clone();
                    expanded.insert(
                        parameter.clone(),
                        Binding {
                            value: value.clone(),
                            from_default: false,
                        },
                    );
                    expanded
                })
            })
            .collect();
    }
    sets
}

/// The owner's own name plus any `from M import owner as alias` alias and
/// module-qualified spelling (`utils.sign`, #4567); a method is only called
/// through its own attribute name. Module-qualified calls must bind here too,
/// or a call the alignment credits would skip the boundary gate.
pub(super) fn owner_call_names(
    owner: &PythonOwner,
    test: &PythonTest,
    method_call: bool,
) -> Vec<String> {
    let mut names = Vec::new();
    if method_call || super::related_tests::test_binds_bare_owner_name(test, owner) {
        names.push(owner.name.clone());
    }
    if !method_call {
        names.extend(
            test.imports
                .iter()
                .filter(|import| import.imported == owner.name && import.alias != owner.name)
                .map(|import| import.alias.clone()),
        );
        names.extend(
            owner_module_callees(test, owner)
                .into_iter()
                .filter(|callee| callee.contains('.')),
        );
    }
    names.sort();
    names.dedup();
    names
}

/// The longest source excerpt, in bytes, a call row keeps as evidence text.
/// A row is kept per owner call and its text is cloned into every value fact
/// of that call, so an unbounded physical line (`assert f(0) == 1 and f(1) == 1
/// and ...`) would cost O(calls x line length) memory. An ordinary line is
/// shown whole; only a longer one is cut to a window of at most this many
/// bytes around the call (plus up to six bytes of `...` cut markers).
const CALL_ROW_TEXT_LIMIT: usize = 240;
/// How much of a cut line is kept before the call; the rest follows it.
const CALL_ROW_TEXT_LEAD: usize = 60;

fn call_line_text(body: &str, offset: usize, call_len: usize) -> String {
    let start = body[..offset].rfind('\n').map_or(0, |idx| idx + 1);
    let end = body[offset..]
        .find('\n')
        .map_or(body.len(), |idx| offset + idx);
    let line = body[start..end].trim();
    if line.len() <= CALL_ROW_TEXT_LIMIT {
        return line.to_string();
    }
    // Cut to a window that starts a little before the call, on character
    // boundaries, and mark each cut side.
    // A call that fits the window is kept whole: the lead shrinks so its
    // closing parenthesis stays inside.
    let lead = CALL_ROW_TEXT_LEAD.min(CALL_ROW_TEXT_LIMIT.saturating_sub(call_len));
    // Round the start forward (toward the call) so the window never loses
    // trailing bytes of a call that fits it.
    let mut from = offset.saturating_sub(lead).max(start);
    while !body.is_char_boundary(from) {
        from += 1;
    }
    let mut to = (from + CALL_ROW_TEXT_LIMIT).min(end);
    while !body.is_char_boundary(to) {
        to -= 1;
    }
    let window = body[from..to].trim();
    format!(
        "{}{window}{}",
        // A marker only where visible text was cut, not bare indentation or
        // trailing whitespace.
        if body[start..from].trim().is_empty() {
            ""
        } else {
            "..."
        },
        if body[to..end].trim().is_empty() {
            ""
        } else {
            "..."
        }
    )
}

/// The [`CallRow::dict_keys`] entry holding the keywords a call passes beyond
/// the named parameters, spelled as string literals: the keys of the owner's
/// `**kwargs` (#20684). No parameter can carry this name.
pub(super) const CAPTURED_KEYWORDS: &str = "**";

/// Bind a call's literal arguments to owner parameters. Positional arguments
/// bind in declaration order after `skip` implicit receivers; keyword
/// arguments bind by name; an omitted parameter with a literal default binds
/// to that default. An argument naming an owner-module constant the test
/// imports binds to that constant's literal. Returns None for a `*args` /
/// `**kwargs` unpack, whose binding is undecidable. Other non-literal
/// arguments stay unbound (unresolved).
///
/// The second value pairs each owner parameter whose argument is a bare
/// parametrize argname of the test (`sign(x)` under `parametrize("x", ...)`)
/// with that argname, for per-case expansion (#4559). An argname the test body
/// rebinds is not paired.
/// Whether the call segment is `name=value` (a keyword argument).
fn keyword_segment(segment: &str) -> bool {
    call_segment_keyword_name(segment).is_some()
}

fn bind_call_arguments(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    test: &PythonTest,
    skip: usize,
    arglist: &str,
    call_start: Option<usize>,
    expand_loops: bool,
) -> Option<BoundArguments> {
    let positional: Vec<&str> = owner
        .parameters
        .iter()
        .filter(|parameter| !parameter.keyword_only)
        .skip(skip)
        .map(|parameter| parameter.name.as_str())
        .collect();
    let mut bound_names = Vec::new();
    let mut bindings = BTreeMap::new();
    let mut elements = BTreeMap::new();
    let mut dict_keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
    dict_keys.insert(CAPTURED_KEYWORDS.to_string(), Vec::new());
    let mut lengths = BTreeMap::new();
    let mut case_arguments = Vec::new();
    let mut unread_name = false;
    let mut loop_arguments = Vec::new();
    let mut position = 0usize;
    for segment in split_top_level_args(arglist) {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        if segment.starts_with('*') || segment.contains('#') {
            return None;
        }
        let (name, value) = match call_segment_keyword_name(segment) {
            Some(name) => {
                let value = segment
                    .split_once('=')
                    .map(|(_, value)| value.trim())
                    .unwrap_or_default();
                (Some(name.to_string()), value)
            }
            None => {
                let name = positional.get(position).map(|name| (*name).to_string());
                position += 1;
                (name, segment)
            }
        };
        let Some(name) = name else {
            continue;
        };
        // A keyword names a declared, keyword-bindable parameter or it is
        // captured by `**kwargs`; it never binds an owner local of that name
        // (`limit = 10` in the body is not `limit=3` at the call).
        if !owner
            .parameters
            .iter()
            .skip(skip)
            .any(|parameter| parameter.name == name && !parameter.positional_only)
            && keyword_segment(segment)
        {
            dict_keys
                .entry(CAPTURED_KEYWORDS.to_string())
                .or_default()
                .push(format!("'{name}'"));
            continue;
        }
        bound_names.push(name.clone());
        if let Some(keys) = super::call_variant::literal_dict_keys(value) {
            dict_keys.insert(name.clone(), keys);
        }
        if let Some(length) = length_boundary::display_length(value) {
            lengths.insert(name.clone(), length);
        }
        if let Some(literals) = literal_elements(value) {
            elements.insert(name, literals);
        } else if call_start.is_some_and(|start| {
            super::test_local_literal::test_local_is_empty_display(test, value, start)
        }) {
            lengths.insert(name.clone(), 0);
            elements.insert(name, Vec::new());
        } else if let Some(value) = literal_value(value)
            .or_else(|| super::integer_expression::folded_integer(value))
            .or_else(|| imported_constant_value(owner, constants, test, value))
        {
            bindings.insert(
                name,
                Binding {
                    value,
                    from_default: false,
                },
            );
        } else if let Some(value) = call_start
            .and_then(|start| super::test_local_literal::test_local_literal(test, value, start))
        {
            bindings.insert(
                name,
                Binding {
                    value,
                    from_default: false,
                },
            );
        } else if let Some(value) = super::test_local_literal::test_module_constant(test, value) {
            bindings.insert(
                name,
                Binding {
                    value,
                    from_default: false,
                },
            );
        } else if let Some(value) = super::class_constant::test_class_constant_value(test, value) {
            bindings.insert(
                name,
                Binding {
                    value,
                    from_default: false,
                },
            );
        } else if test
            .parametrize
            .as_ref()
            .is_some_and(|parametrize| parametrize.binds(value))
            && !test_body_binds_local(test, value)
            && !case_name_may_be_rebound(&test.body_text, value)
        {
            case_arguments.push((name, value.to_string()));
        } else if let Some(values) = expand_loops
            .then_some(call_start)
            .flatten()
            .and_then(|start| super::test_local_literal::test_loop_values(test, value, start))
        {
            loop_arguments.push((name, values));
        } else if let Some(value) = call_start
            .and_then(|start| super::computed_argument::computed_integer(test, value, start))
        {
            bindings.insert(
                name,
                Binding {
                    value,
                    from_default: false,
                },
            );
        } else if is_bare_name(value) {
            unread_name = true;
        }
    }
    for parameter in owner.parameters.iter().skip(skip) {
        if bound_names.contains(&parameter.name) {
            continue;
        }
        if let Some(value) = parameter.default.as_deref().and_then(literal_value) {
            bindings.insert(
                parameter.name.clone(),
                Binding {
                    value,
                    from_default: true,
                },
            );
        }
    }
    Some((
        bindings,
        case_arguments,
        elements,
        dict_keys,
        unread_name,
        loop_arguments,
        lengths,
    ))
}

/// A bare (optionally dotted) name such as `quantity` or `cases.LOW`: test
/// text whose value lives elsewhere, unlike a call or display the test
/// spells out.
fn is_bare_name(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|first| first.is_alphabetic() || first == '_')
                && part
                    .chars()
                    .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        })
        && !matches!(text, "True" | "False" | "None")
}

/// The scalar literals of a list, tuple or set display whose every element is
/// a scalar literal (`[3, -1, 4]`); None for anything else, including a
/// display with a computed or nested element, whose elements are not all
/// known.
pub(super) fn literal_elements(text: &str) -> Option<Vec<String>> {
    let text = text.trim();
    let inner = ["[]", "()", "{}"].into_iter().find_map(|pair| {
        let (open, close) = (pair.chars().next()?, pair.chars().nth(1)?);
        text.strip_prefix(open)?.strip_suffix(close)
    })?;
    // A parenthesized scalar (`(None)`, `(0)`, `('')`) is the scalar itself, not
    // a one-element tuple: a tuple display needs a top-level comma.
    if text.starts_with('(') && !inner.trim().is_empty() && split_top_level_args(inner).len() < 2 {
        return None;
    }
    let segments: Vec<&str> = split_top_level_args(inner)
        .into_iter()
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    segments
        .iter()
        .map(|segment| literal_value(segment))
        .collect()
}

/// What a parametrize case row's text carries after the call: such a row
/// binds the decorator's values, which the test body may change in place
/// before the call.
pub(super) const PARAMETRIZE_ROW_MARKER: &str = " [parametrize ";

/// One call row per parametrize case: each paired owner parameter binds the
/// case's argvalue when it is a literal and stays unresolved otherwise.
fn parametrize_case_row(
    file: &std::path::Path,
    line: usize,
    text: &str,
    bindings: &BTreeMap<String, Binding>,
    (elements, dict_keys, lengths): ArgumentDisplays<'_>,
    case_arguments: &[(String, String)],
    (index, case): (usize, &BTreeMap<String, String>),
) -> CallRow {
    let mut bindings = bindings.clone();
    let mut elements = elements.clone();
    let mut dict_keys = dict_keys.clone();
    let mut shown = Vec::new();
    for (parameter, argname) in case_arguments {
        let Some(value) = case.get(argname) else {
            continue;
        };
        shown.push(format!("{argname}={value}"));
        if let Some(literals) = literal_elements(value) {
            elements.insert(parameter.clone(), literals);
        }
        if let Some(keys) = super::call_variant::literal_dict_keys(value) {
            dict_keys.insert(parameter.clone(), keys);
        }
        // A row spelled `1024 * 1024` binds the value it computes
        // (`integer_expression.rs`).
        if let Some(value) =
            literal_value(value).or_else(|| super::integer_expression::folded_integer(value))
        {
            bindings.insert(
                parameter.clone(),
                Binding {
                    value,
                    from_default: false,
                },
            );
        }
    }
    CallRow {
        expansion: Some(CaseExpansion {
            first: index == 0,
            statement_len: text.len(),
            whole_argument_list: false,
        }),
        file: file.to_path_buf(),
        line,
        text: format!("{text}{PARAMETRIZE_ROW_MARKER}{}]", shown.join(", ")),
        bindings,
        elements,
        dict_keys,
        lengths: lengths.clone(),
        call_start: None,
    }
}

/// The literal of an owner-module constant that a test-call argument names
/// through the test's own import of it: `DISCOUNT_THRESHOLD` or an alias after
/// `from pricing import DISCOUNT_THRESHOLD [as T]`, or `pricing.DISCOUNT_THRESHOLD`
/// after `import pricing` / `from pkg import pricing`. The argument is then the
/// boundary value by identity. A name the test did not import from the
/// owner's module, or that the test or its module rebinds, stays unresolved.
/// The module the attribute is read through must still identify the owner's
/// module for this test: a test-local module of that name ahead on `sys.path`
/// (#13706) or a rival project's module (#4566) leaves it unresolved (#14035).
fn imported_constant_value(
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    test: &PythonTest,
    argument: &str,
) -> Option<String> {
    // The project-relative names (#13675) a test inside the owner's nested
    // project may import it under count too, but never a package that only
    // re-exports the owner's class: its own namespace answers the attribute
    // (#14035).
    let owner_modules = owner_defining_modules_for(owner, &test.file);
    let constant = constants.iter().find(|constant| {
        test.imports.iter().any(|import| {
            if test.constant_rebinding.rebinds(&import.alias) {
                return false;
            }
            if import.alias == argument {
                return import.imported == constant.name
                    && owner_modules.contains(&import.source_module)
                    && import_source_module_matches_owner(import, owner, &test.file);
            }
            let module = if import.source_module.is_empty() {
                import.imported.clone()
            } else {
                format!("{}.{}", import.source_module, import.imported)
            };
            argument
                .strip_prefix(import.alias.as_str())
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|name| name == constant.name)
                && owner_modules.contains(&module)
                && import_module_may_be_owners(import, owner, &test.file)
        })
    })?;
    Some(constant.value.clone())
}

/// Whether the owner's only binding of parameter `name` is its first body
/// statement `name = float(name)` or `name = int(name)`, and every strong call
/// row binds `name` to a numeric literal that conversion leaves equal
/// (#15287: marshmallow `value = float(value)` before `if value < 0:`). The
/// conversion then runs unconditionally before any comparison and the call's
/// literal still fixes the compared value. An `int` conversion takes only
/// integer literals (it truncates a float); a `float` one takes floats and
/// integers within 2**53. A larger integer may round onto a neighbour, so it
/// is taken only when the other operand is a literal below 2**53 in
/// magnitude (`small_bound`): the rounded value can then never equal it, and
/// equality is all the boundary rule reads.
/// Anything else stays a rebinding the boundary rule cannot see through.
fn numeric_coercion_rebinding(
    owner_source: &str,
    owner: &PythonOwner,
    name: &str,
    rows: &[CallRow],
    small_bound: bool,
) -> bool {
    let Some(conversion) = leading_numeric_coercion(owner_source, owner, name) else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    rows.iter().all(|row| {
        row.bindings.get(name).is_some_and(|binding| {
            let value = binding.value.as_str();
            match value.parse::<i128>() {
                Ok(integer) => {
                    conversion == "int" || integer.unsigned_abs() <= 1 << 53 || small_bound
                }
                // A float literal is kept only when its decimal spelling is
                // the value Python stores: `1.0000000000000001` is the float
                // `1.0`, so its spelling would compare unequal to a `1` bound
                // that the call actually meets.
                Err(_) => {
                    conversion == "float"
                        && value.bytes().any(|byte| matches!(byte, b'.' | b'e' | b'E'))
                        && value.parse::<f64>().is_ok_and(|float| {
                            float.is_finite()
                                && canonical_decimal(value).is_some()
                                && canonical_decimal(value)
                                    == canonical_decimal(&format!("{float}"))
                        })
                }
            }
        })
    })
}

struct OwnerCoercion {
    source: String,
    function: String,
    binding: Option<(String, &'static str)>,
}

// Adjacent changed lines normally belong to the same owner. Keep only its
// source-derived binding (including a refused parse), never a row decision.
thread_local! {
    static LAST_COERCION: std::cell::RefCell<Option<OwnerCoercion>> = const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    static COERCION_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `"float"` or `"int"` when the parsed module defines the function owner
/// once, undecorated, and its body opens with `name = float(name)` (or
/// `int`), after an optional docstring, and binds `name` nowhere else. The
/// parse avoids the line reader's over-refusal (`fromtimestamp(value, tz=..)`
/// reads like a tuple target there); a nested scope, `global`, `match` or any
/// other binding the scope walk cannot enumerate refuses, and so does any
/// binding of the conversion's own name in the module.
fn leading_numeric_coercion(
    owner_source: &str,
    owner: &PythonOwner,
    name: &str,
) -> Option<&'static str> {
    if owner.owner_kind != Some(OwnerKind::Function)
        || !owner.class_path.is_empty()
        || !owner.decorators.is_empty()
    {
        return None;
    }
    // A parameter named `float`/`int` (`fee(value, float=lambda x: 0)`)
    // shadows the builtin inside the body.
    if owner
        .parameters
        .iter()
        .any(|parameter| matches!(parameter.name.as_str(), "float" | "int"))
    {
        return None;
    }
    LAST_COERCION.with_borrow_mut(|last| {
        let entry = match last {
            Some(entry) if entry.function == owner.name && entry.source == owner_source => entry,
            _ => last.insert(OwnerCoercion {
                source: owner_source.to_owned(),
                function: owner.name.clone(),
                binding: read_owner_coercion(owner_source, &owner.name),
            }),
        };
        let (target, conversion) = entry.binding.as_ref()?;
        (target == name).then_some(*conversion)
    })
}

fn read_owner_coercion(owner_source: &str, function_name: &str) -> Option<(String, &'static str)> {
    use rustpython_parser::ast::{Constant, Expr, Mod, Stmt};
    #[cfg(test)]
    COERCION_PARSES.with(|count| count.set(count.get() + 1));
    let Ok(Mod::Module(module)) =
        super::source_facts::parse_module_result(std::path::Path::new("<owner>"), owner_source)
    else {
        return None;
    };
    let mut definitions = module.body.iter().filter(|stmt| match stmt {
        Stmt::FunctionDef(function) => function.name.as_str() == function_name,
        Stmt::AsyncFunctionDef(function) => function.name.as_str() == function_name,
        _ => false,
    });
    let Some(Stmt::FunctionDef(function)) = definitions.next() else {
        return None;
    };
    if definitions.next().is_some() || !function.decorator_list.is_empty() {
        return None;
    }
    let mut body = function.body.as_slice();
    if let [Stmt::Expr(docstring), rest @ ..] = body
        && matches!(
            docstring.value.as_ref(),
            Expr::Constant(constant) if matches!(constant.value, Constant::Str(_))
        )
    {
        body = rest;
    }
    let [Stmt::Assign(assign), rest @ ..] = body else {
        return None;
    };
    let [Expr::Name(target)] = assign.targets.as_slice() else {
        return None;
    };
    let Expr::Call(call) = assign.value.as_ref() else {
        return None;
    };
    let Expr::Name(callee) = call.func.as_ref() else {
        return None;
    };
    let conversion = match callee.id.as_str() {
        "float" => "float",
        "int" => "int",
        _ => return None,
    };
    let [Expr::Name(argument)] = call.args.as_slice() else {
        return None;
    };
    let name = target.id.as_str();
    if argument.id.as_str() != name
        || !call.keywords.is_empty()
        || super::module_constants::body_rebinds_name(rest, name)
        || super::module_constants::body_bound_names(rest)?
            .iter()
            .any(|bound| bound == name)
        // A module that binds `float`/`int` anywhere may shadow the builtin.
        || super::related_tests::text_binds_name(owner_source, conversion)
    {
        return None;
    }
    Some((name.to_owned(), conversion))
}

/// A comparison operand's value in one call row: its own literal, the literal
/// of the module constant it names, or the literal bound to the owner parameter
/// it names. Anything else is unresolved.
pub(super) fn resolve_operand(
    operand: &str,
    row: &CallRow,
    constants: &[PythonModuleConstant],
) -> Option<String> {
    if let Some((base, offset)) = integer_offset(operand) {
        return resolve_operand(base, row, constants)
            .and_then(|value| shifted_integer(&value, offset));
    }
    static_operand(operand, constants)
        .or_else(|| row.bindings.get(operand).map(|b| b.value.clone()))
}

/// The canonical text of a scalar Python literal (number with `_` separators
/// removed, string, `True`/`False`/`None`), or None for anything else.
pub(super) fn literal_value(text: &str) -> Option<String> {
    let text = text.trim();
    let without_separators: String = text.chars().filter(|ch| *ch != '_').collect();
    let numeric = !without_separators.is_empty()
        && without_separators
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.' || ch == '-');
    if numeric && is_literal_python_model_field_value(&without_separators) {
        return Some(without_separators);
    }
    if is_literal_python_model_field_value(text) {
        return Some(text.to_string());
    }
    None
}

/// Literal equality as Python compares scalar values: decimals by value
/// (`100 == 100.0`), bools against numbers (`True == 1`, `False == 0`),
/// strings by decoded content, and `True`/`False`/`None` by identity. An int
/// spelling is the exact number and a float spelling is the nearest double,
/// so above `2^53` an int spelling and a `.0` spelling can be unequal
/// (`9007199254740993 != 9007199254740993.0`) or equal to a neighbour
/// (`9007199254740992 == 9007199254740993.0`).
/// Returns `None` when static evidence cannot read the comparison (mixed
/// unreadable kinds, escapes, prefixes, a float that is not finite) rather
/// than a definite inequality.
pub(super) fn literals_equal(left: &str, right: &str) -> Option<bool> {
    match (bool_as_decimal(left), bool_as_decimal(right)) {
        (Some(left), Some(right)) => return Some(left == right),
        (Some(bool_value), None) => {
            if let Some(number) = canonical_decimal(right) {
                return Some(number == bool_value);
            }
        }
        (None, Some(bool_value)) => {
            if let Some(number) = canonical_decimal(left) {
                return Some(number == bool_value);
            }
        }
        (None, None) => {}
    }
    match (canonical_decimal(left), canonical_decimal(right)) {
        (Some(canonical_left), Some(canonical_right)) => {
            return decimal_spellings_equal(
                &canonical_left,
                left.contains('.'),
                &canonical_right,
                right.contains('.'),
            );
        }
        (Some(_), None) | (None, Some(_)) => return None,
        (None, None) => {}
    }
    match (
        python_string_literal_value(left),
        python_string_literal_value(right),
    ) {
        (Some(left), Some(right)) => Some(left == right),
        (None, None) => {
            if left == right {
                Some(true)
            } else if provably_unequal(left, right) {
                Some(false)
            } else {
                None
            }
        }
        _ => {
            if provably_unequal(left, right) {
                Some(false)
            } else {
                None
            }
        }
    }
}

/// The decimal value Python equates a bool literal with.
fn bool_as_decimal(text: &str) -> Option<String> {
    match text {
        "True" => Some("1".to_string()),
        "False" => Some("0".to_string()),
        _ => None,
    }
}

/// Canonical text of a plain decimal literal so values Python compares equal
/// render identically: `100`, `100.0` and `0100.00` all become `100`, and
/// `-0.0` becomes `0`. None for anything that is not a plain decimal.
pub(super) fn canonical_decimal(text: &str) -> Option<String> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if integer.is_empty() && fraction.is_empty()
        || !integer
            .chars()
            .chain(fraction.chars())
            .all(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    let integer = integer.trim_start_matches('0');
    let fraction = fraction.trim_end_matches('0');
    let magnitude = match (integer.is_empty(), fraction.is_empty()) {
        (true, true) => return Some("0".to_string()),
        (false, true) => integer.to_string(),
        (true, false) => format!("0.{fraction}"),
        (false, false) => format!("{integer}.{fraction}"),
    };
    Some(if negative {
        format!("-{magnitude}")
    } else {
        magnitude
    })
}

/// Whether Python finds two canonical decimal spellings equal. Two int
/// spellings compare by their digits; two float spellings name a double each
/// and are equal when it is one double (`0.1` and the full decimal of the
/// double it names). An int spelling is exact and a float spelling is the
/// nearest double, so above `2^53` that double can be a neighbour of the
/// digits it spells: `9007199254740993.0` is `...992`, which equals the int
/// `9007199254740992` and not the int `9007199254740993`. `None` when a float
/// is not finite.
fn decimal_spellings_equal(
    left: &str,
    left_is_float: bool,
    right: &str,
    right_is_float: bool,
) -> Option<bool> {
    match (left_is_float, right_is_float) {
        (false, false) => Some(left == right),
        (true, true) => {
            let left: f64 = left.parse().ok()?;
            let right: f64 = right.parse().ok()?;
            if !left.is_finite() || !right.is_finite() {
                return None;
            }
            // Compared as doubles, as Python compares them, not by a margin.
            Some(left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal))
        }
        (true, false) => int_equals_float(right, left),
        (false, true) => int_equals_float(left, right),
    }
}

/// Whether the int spelled by `int_text` equals the double spelled by
/// `float_text`, as Python compares an int with a float: exactly, with the
/// int unrounded.
fn int_equals_float(int_text: &str, float_text: &str) -> Option<bool> {
    let float = float_text.parse::<f64>().ok()?;
    if !float.is_finite() {
        return None;
    }
    if float.fract() != 0.0 {
        return Some(false);
    }
    // Printed with no fraction digits, a double shows the exact integer it
    // holds, whatever its size (`1e30` is `1000000000000000019884624838656`).
    let spelled = format!("{float:.0}");
    let (negative, digits) = spelled
        .strip_prefix('-')
        .map_or((false, spelled.as_str()), |rest| (true, rest));
    if digits == "0" {
        return Some(int_text == "0");
    }
    Some(negative == int_text.starts_with('-') && digits == int_text.trim_start_matches('-'))
}

/// Whether a parametrize argname may name something other than the case
/// value where the owner call reads it, beyond the statement bindings the
/// recorded cases already exclude (`parametrize.rs`, #4612 review): a
/// `lambda` may shadow it with a parameter, and a comprehension's `for`
/// target may name it. Textual and fail-closed: any live `lambda`, or any
/// live `for ... in` whose target (across lines) mentions the name, counts.
fn case_name_may_be_rebound(test_text: &str, name: &str) -> bool {
    let Some(body) = test_body_after_header(test_text) else {
        return true;
    };
    let live_words = |word: &str| -> Vec<usize> {
        body.match_indices(word)
            .map(|(idx, _)| idx)
            .filter(|&idx| {
                let end = idx + word.len();
                !body[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch == '.' || is_python_identifier_char(ch))
                    && !body[end..]
                        .chars()
                        .next()
                        .is_some_and(is_python_identifier_char)
                    && !python_text_hides_code(body, idx)
            })
            .collect()
    };
    if !live_words("lambda").is_empty() {
        return true;
    }
    let mentions = live_words(name);
    live_words("for").into_iter().any(|for_idx| {
        let target_start = for_idx + "for".len();
        let target_end = body[target_start..]
            .find(" in ")
            .map_or(body.len(), |offset| target_start + offset);
        mentions
            .iter()
            .any(|&idx| idx > target_start && idx < target_end)
    })
}

/// The test function's text after its `def ...(...):` header.
fn test_body_after_header(text: &str) -> Option<&str> {
    let def = text.find("def ")?;
    let open = def + text[def..].find('(')?;
    let close = matching_call_paren(text, open)?;
    let colon = close + text[close..].find(':')?;
    text.get(colon + 1..)
}

mod case_keywords;
pub(super) mod condition_reach;
mod constructor_rows;
mod derived_numeric_local;
mod moved_bound;
pub(super) mod setup_side;

pub(in crate::analysis::language::python) use constructor_rows::{
    construction_runs_owner, constructor_call_rows,
};

/// Whether code the related test bodies do not show may call the owner: a
/// test file's module scope, class bodies, setup hooks, fixtures or helpers,
/// or a requested fixture (`setup_side::setup_side_owner_channel`).
pub(super) fn owner_named_outside_test_bodies(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    setup_side::setup_side_owner_channel(owner, related_candidates).is_some()
}

#[cfg(test)]
mod numeric_coercion_tests;

pub(super) mod discarded_call;

#[cfg(test)]
mod literals_equal_tests;

#[cfg(test)]
mod call_line_text_tests;

#[cfg(test)]
mod length_boundary_static_length_tests;

#[cfg(test)]
mod length_boundary_unreadable_row_tests;

/// The seed line without a trailing `#` comment. A `#` inside a quoted
/// string (the `float("-inf")` seed) is not a comment.
fn without_trailing_comment(line: &str) -> String {
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, ch) {
            (Some(active), '\\') if active != '\'' => escaped = true,
            (Some(active), ch) if ch == active => quote = None,
            (None, '\'' | '"') => quote = Some(ch),
            (None, '#') => return line[..index].trim_end().to_string(),
            _ => {}
        }
    }
    line.to_string()
}

/// A deliberately narrow unresolved case: an adjacent comparison change in
/// the first statement of a loop, observed by one direct literal-sequence or literal-tuple value
/// assertion. The loop element and accumulator are not owner arguments, so a
/// literal list alone does not place either operand at the changed boundary.
/// An `owner([]) is None` (or `== None`) assertion on an empty literal input
/// may sit beside those pins: the empty input never enters the loop (#12954).
/// Identity assertions and other test shapes retain their existing treatment.
pub(super) fn unresolved_loop_list_boundary(
    line: usize,
    line_text: &str,
    old_line: Option<&str>,
    source: Option<&str>,
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    let Some(old_line) = old_line else {
        return false;
    };
    if !line_text.trim_start().starts_with("if ") || !old_line.trim_start().starts_with("if ") {
        return false;
    }
    let new = predicate_condition(line_text);
    let old = predicate_condition(old_line);
    let new_ops = relational_operators(&new);
    let old_ops = relational_operators(&old);
    let ([(ns, nl)], [(os, ol)]) = (new_ops.as_slice(), old_ops.as_slice()) else {
        return false;
    };
    let (Some((left, right)), Some((old_left, old_right))) = (
        simple_comparison_operands(&new, *ns, *nl),
        simple_comparison_operands(&old, *os, *ol),
    ) else {
        return false;
    };
    if left != old_left
        || right != old_right
        || !matches!(
            (old.get(*os..os + ol), new.get(*ns..ns + nl)),
            (Some(">"), Some(">="))
                | (Some(">="), Some(">"))
                | (Some("<"), Some("<="))
                | (Some("<="), Some("<"))
        )
    {
        return false;
    }
    // The edit must change only the relational operator: any other change to
    // the condition (for example removing `or True`) is a different edit.
    let (Some(old_op), Some(new_prefix), Some(new_suffix)) =
        (old.get(*os..os + ol), new.get(..*ns), new.get(ns + nl..))
    else {
        return false;
    };
    if format!("{new_prefix}{old_op}{new_suffix}").trim() != old.trim() {
        return false;
    }
    // The condition must be the comparison alone. A further conjunct or
    // disjunct (`if x >= best and xs.pop():`) can run on different iterations
    // after the edit and change the selected value, so an integer pin can
    // tell the two sides apart there.
    let Some(new_op) = new.get(*ns..ns + nl) else {
        return false;
    };
    let unspaced = |text: &str| text.split_whitespace().collect::<String>();
    // The one exception is the `None`-seeded selector's own guard,
    // `best is None or x > best`: `is None` has no effect and only holds
    // before the first element is taken (checked with the body below).
    let none_guarded =
        unspaced(&new) == unspaced(&format!("{right} is None or {left}{new_op}{right}"));
    if !none_guarded && unspaced(&new) != unspaced(&format!("{left}{new_op}{right}")) {
        return false;
    }
    // Only the complete accumulator-selection owner is understood here. An
    // arbitrary loop can visibly return or mutate on the equality branch.
    let Some(source) = source else { return false };
    let Some(parameter) = owner.parameters.first() else {
        return false;
    };
    if !(1..=2).contains(&owner.parameters.len()) || parameter.keyword_only {
        return false;
    }
    if owner.owner_kind != Some(OwnerKind::Function) || left == right {
        return false;
    }
    if owner.parameters.get(1).is_some_and(|extra| {
        extra.name == left
            || extra.name == right
            || matches!(extra.name.as_str(), "iter" | "next" | "StopIteration")
    }) {
        return false;
    }
    let Some(start) = owner.start_line.checked_sub(1) else {
        return false;
    };
    let Some(length) = owner
        .end_line
        .checked_sub(owner.start_line)
        .and_then(|n| n.checked_add(1))
    else {
        return false;
    };
    let lines: Vec<_> = source.lines().skip(start).take(length).collect();
    let indentation = |text: &str| super::guard_activation::leading_whitespace(text);
    let valid_shape = match lines.as_slice() {
        [
            definition,
            iterator,
            try_line,
            initial,
            handler,
            empty,
            loop_line,
            condition,
            update,
            result,
        ] if line == owner.start_line + 7 => {
            let Some(iterator_name) = iterator
                .trim()
                .strip_suffix(&format!(" = iter({})", parameter.name))
            else {
                return false;
            };
            let indent = indentation(definition);
            !none_guarded
                && !iterator_name.is_empty()
                && owner
                    .parameters
                    .get(1)
                    .is_none_or(|extra| extra.name != iterator_name)
                && iterator_name
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || c == '_')
                && iterator.trim() == format!("{iterator_name} = iter({})", parameter.name)
                && try_line.trim() == "try:"
                && initial.trim() == format!("{right} = next({iterator_name})")
                && handler.trim() == "except StopIteration:"
                && empty.trim() == "return None"
                && loop_line.trim() == format!("for {left} in {iterator_name}:")
                && condition.trim() == line_text.trim()
                && update.trim() == format!("{right} = {left}")
                && result.trim() == format!("return {right}")
                && [iterator, try_line, handler, loop_line, result]
                    .iter()
                    .all(|line| indentation(line) == indent + 4)
                && [initial, empty, condition]
                    .iter()
                    .all(|line| indentation(line) == indent + 8)
                && indentation(update) == indent + 12
        }
        [definition, initial, loop_line, condition, update, result]
            if line == owner.start_line + 3 =>
        {
            let indent = indentation(definition);
            // A trailing comment on the seed line does not change the seed.
            let seed = without_trailing_comment(initial);
            let seed = seed.trim();
            let seeded = if none_guarded {
                // `best = None` takes the first element through the guard,
                // then compares the rest exactly as the `xs[0]` forms do.
                seed == format!("{right} = None")
                    && loop_line.trim() == format!("for {left} in {}:", parameter.name)
            } else if seed.starts_with(&format!("{right} = float(")) {
                // `best = float("-inf")` (`"inf"` for a minimum) takes the first
                // finite element under either operator, then compares the rest
                // exactly as the `xs[0]` forms do.
                let infinity = if new_op.starts_with('>') {
                    "-inf"
                } else {
                    "inf"
                };
                [
                    format!("{right} = float(\"{infinity}\")"),
                    format!("{right} = float('{infinity}')"),
                ]
                .contains(&seed.to_string())
                    && loop_line.trim() == format!("for {left} in {}:", parameter.name)
            } else if seed.starts_with(&format!("{right} = ")) && seed.ends_with("math.inf") {
                // `best = -math.inf` (`math.inf` for a minimum) is the same
                // infinity once nothing in the module can rebind `math`.
                let infinity = if new_op.starts_with('>') {
                    "-math.inf"
                } else {
                    "math.inf"
                };
                seed == format!("{right} = {infinity}")
                    && loop_line.trim() == format!("for {left} in {}:", parameter.name)
                    && super::math_infinity::stdlib_math_unrebound(source)
            } else if seed == format!("{right} = -inf") || seed == format!("{right} = inf") {
                // `from math import inf` with `best = -inf` (`inf` for a
                // minimum) is the same infinity once the import is the one
                // plain stdlib binding and nothing rebinds `inf`.
                let infinity = if new_op.starts_with('>') {
                    "-inf"
                } else {
                    "inf"
                };
                seed == format!("{right} = {infinity}")
                    && loop_line.trim() == format!("for {left} in {}:", parameter.name)
                    && super::math_infinity::imported_math_inf_unrebound(source)
            } else {
                seed == format!("{right} = {}[0]", parameter.name)
                    // `for x in xs:` also visits `xs[0]` first; comparing it
                    // with itself keeps `best` or rebinds it to the same object.
                    && [
                        format!("for {left} in {}[1:]:", parameter.name),
                        format!("for {left} in {}:", parameter.name),
                    ]
                    .contains(&loop_line.trim().to_string())
            };
            seeded
                && condition.trim() == line_text.trim()
                && update.trim() == format!("{right} = {left}")
                && result.trim() == format!("return {right}")
                && [initial, loop_line, result]
                    .iter()
                    .all(|line| indentation(line) == indent + 4)
                && indentation(condition) == indent + 8
                && indentation(update) == indent + 12
        }
        _ => false,
    };
    if !valid_shape {
        return false;
    }
    let constants = unrebound_constants(owner, candidates);
    let (rows, _) = strong_owner_call_rows_with_gaps(owner, &constants, candidates, focus);
    let oracle_candidates: Vec<_> = candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .collect();
    !oracle_candidates.is_empty()
        && oracle_candidates.iter().all(|candidate| {
            // Every assertion must independently be a strong direct literal
            // sequence value pin. In particular, an identity assertion must
            // not disappear behind the selected stronger numeric assertion.
            !candidate.test.assertions.is_empty()
                && candidate.test.assertions.iter().all(|assertion| {
                    (assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                        && rows.iter().any(|row| {
                            row.file == candidate.test.file
                                && ((row.line == assertion.line
                                    && is_direct_integer_sequence_assertion(row, owner, candidate))
                                    || is_indirect_integer_sequence_assertion(
                                        row, owner, candidate, assertion,
                                    ))
                        }))
                        || is_empty_input_none_assertion(&assertion.gate_text, owner, candidate)
                })
        })
        // At least one real value pin: empty-input `None` checks alone are
        // not this rule's evidence.
        && oracle_candidates.iter().any(|candidate| {
            candidate
                .test
                .assertions
                .iter()
                .any(|assertion| !is_empty_input_none_assertion(&assertion.gate_text, owner, candidate))
        })
}

/// #12954: `assert owner([]) is None` (or `== None`, or `()` for the input)
/// on a one-parameter owner. The empty input never enters the selection
/// loop, so the assertion cannot observe a changed loop comparison either
/// way, whatever its oracle strength. A `None` check on a non-empty input, an
/// `is not None` check, a message, another callee or a rebound owner name is
/// outside the rule.
fn is_empty_input_none_assertion(
    text: &str,
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
) -> bool {
    use rustpython_parser::ast::{self, Expr, Mod, Stmt};
    if owner.parameters.len() != 1 {
        return false;
    }
    let Ok(Mod::Module(module)) = super::source_facts::parse_module_result(
        std::path::Path::new("<loop-boundary-empty-none>"),
        text.trim(),
    ) else {
        return false;
    };
    let test = match module.body.as_slice() {
        [Stmt::Assert(assertion)] if assertion.msg.is_none() => assertion.test.as_ref(),
        [Stmt::Expr(expression)] => expression.value.as_ref(),
        _ => return false,
    };
    let Expr::Compare(compare) = test else {
        return false;
    };
    let ([ast::CmpOp::Is | ast::CmpOp::Eq], [right]) =
        (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return false;
    };
    if !matches!(right, Expr::Constant(value) if matches!(value.value, ast::Constant::None)) {
        return false;
    }
    let Expr::Call(call) = compare.left.as_ref() else {
        return false;
    };
    let Expr::Name(callee) = call.func.as_ref() else {
        return false;
    };
    let callee = callee.id.to_string();
    let bindings = &candidate.test.constant_rebinding;
    if !owner_module_callees(candidate.test, owner).contains(&callee)
        || bindings.assigns_attribute(&owner.name)
        || bindings.rebinds(&callee)
        || !call.keywords.is_empty()
    {
        return false;
    }
    matches!(
        call.args.as_slice(),
        [Expr::List(list)] if list.elts.is_empty()
    ) || matches!(
        call.args.as_slice(),
        [Expr::Tuple(tuple)] if tuple.elts.is_empty()
    )
}

/// A literal a selection loop can compare and a value pin can check: an
/// integer, float, string or boolean constant, optionally signed when numeric.
/// Elements that compare equal under the selector's `>=`/`<=` also compare
/// equal under `==` against any such literal, so a value pin cannot tell which
/// of two equal elements was selected (#12954). `None`, containers and other
/// expressions are left out.
fn selection_literal(expr: &rustpython_parser::ast::Expr) -> bool {
    use rustpython_parser::ast::{self, Expr};
    match expr {
        Expr::Constant(value) => matches!(
            value.value,
            ast::Constant::Int(_)
                | ast::Constant::Float(_)
                | ast::Constant::Str(_)
                | ast::Constant::Bool(_)
        ),
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd) => {
            matches!(
                unary.operand.as_ref(),
                Expr::Constant(value)
                    if matches!(value.value, ast::Constant::Int(_) | ast::Constant::Float(_))
            )
        }
        _ => false,
    }
}

fn is_direct_integer_sequence_assertion(
    row: &CallRow,
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
) -> bool {
    use rustpython_parser::ast::{self, Expr, Mod, Stmt};
    fn integer(expr: &Expr) -> bool {
        match expr {
            Expr::Constant(value) => matches!(value.value, ast::Constant::Int(_)),
            Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd) => {
                matches!(unary.operand.as_ref(), Expr::Constant(value) if matches!(value.value, ast::Constant::Int(_)))
            }
            _ => false,
        }
    }
    let Ok(Mod::Module(module)) = super::source_facts::parse_module_result(
        std::path::Path::new("<loop-boundary-oracle>"),
        &row.text,
    ) else {
        return false;
    };
    fn callee_name(expr: &Expr) -> Option<String> {
        match expr {
            Expr::Name(name) => Some(name.id.to_string()),
            Expr::Attribute(attribute) => Some(format!(
                "{}.{}",
                callee_name(&attribute.value)?,
                attribute.attr
            )),
            _ => None,
        }
    }
    fn value_pin(expr: &Expr, owner: &PythonOwner, candidate: &PythonRelatedCandidate<'_>) -> bool {
        if let Expr::BoolOp(boolean) = expr {
            return matches!(boolean.op, ast::BoolOp::And)
                && !boolean.values.is_empty()
                && boolean
                    .values
                    .iter()
                    .all(|value| value_pin(value, owner, candidate));
        }
        let Expr::Compare(compare) = expr else {
            return false;
        };
        let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
        else {
            return false;
        };
        let observed = if selection_literal(right) {
            compare.left.as_ref()
        } else if selection_literal(&compare.left) {
            right
        } else {
            return false;
        };
        let Expr::Call(call) = observed else {
            return false;
        };
        let Some(callee) = callee_name(&call.func) else {
            return false;
        };
        let bindings = &candidate.test.constant_rebinding;
        let Some(root) = callee.split('.').next() else {
            return false;
        };
        if !owner_module_callees(candidate.test, owner).contains(&callee)
            || bindings.assigns_attribute(&owner.name)
            || bindings.rebinds(root)
        {
            return false;
        }
        // Python evaluates defaults at definition time, even when the call
        // supplies this argument. Do not bypass an effectful default.
        if owner.parameters.len() == 2
            && owner
                .parameters
                .iter()
                .filter_map(|parameter| parameter.default.as_deref())
                .any(|default| {
                    super::approx_band::parse_expression(default)
                        .is_none_or(|value| !integer(&value))
                })
        {
            return false;
        }
        let argument = match (
            owner.parameters.as_slice(),
            call.args.as_slice(),
            call.keywords.as_slice(),
        ) {
            ([_], [argument], []) => argument,
            ([_, extra], [argument, value], []) if !extra.keyword_only && integer(value) => {
                argument
            }
            ([_, extra], [argument], [keyword])
                if !extra.positional_only
                    && keyword
                        .arg
                        .as_ref()
                        .is_some_and(|name| name.as_str() == extra.name)
                    && integer(&keyword.value) =>
            {
                argument
            }
            ([_, extra], [argument], [])
                if extra
                    .default
                    .as_deref()
                    .and_then(super::approx_band::parse_expression)
                    .is_some_and(|value| integer(&value)) =>
            {
                argument
            }
            _ => return false,
        };
        let elements = match argument {
            Expr::List(list) => &list.elts,
            Expr::Tuple(tuple) => &tuple.elts,
            _ => return false,
        };
        !elements.is_empty() && elements.iter().all(selection_literal)
    }
    !module.body.is_empty() && module.body.iter().all(|statement| {
        matches!(statement, Stmt::Assert(assertion) if assertion.msg.is_none() && value_pin(&assertion.test, owner, candidate))
    })
}

/// A closed result alias: one direct numeric owner call assigned to a local,
/// followed immediately by one literal equality assertion on that same local.
/// Other statements and assertions, decorators, fixtures, and aliases through
/// wrappers are deliberately outside the rule.
fn is_indirect_integer_sequence_assertion(
    row: &CallRow,
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
    assertion: &super::PythonAssertion,
) -> bool {
    use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
    let rebinding = &candidate.test.constant_rebinding;
    if row.line >= assertion.line
        || candidate.test.assertions.len() != 1
        || !candidate.test.decorators.is_empty()
        || !candidate.test.fixtures.is_empty()
        || rebinding.implicit_reach
        || rebinding.header_reach
        || rebinding.fixture_substitution
        || rebinding.module_opaque
        || rebinding.edited_in_diff
    {
        return false;
    }
    let Ok(Mod::Module(module)) = super::source_facts::parse_module_result(
        std::path::Path::new("<loop-boundary-result>"),
        &candidate.test.body_text,
    ) else {
        return false;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return false;
    };
    let [Stmt::Assign(assignment), Stmt::Assert(check)] = function.body.as_slice() else {
        return false;
    };
    let [Expr::Name(target)] = assignment.targets.as_slice() else {
        return false;
    };
    if !matches!(assignment.value.as_ref(), Expr::Call(_)) || check.msg.is_some() {
        return false;
    }
    let Expr::Compare(compare) = check.test.as_ref() else {
        return false;
    };
    let ([ast::CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return false;
    };
    let same_local = |value: &Expr| matches!(value, Expr::Name(name) if name.id == target.id);
    if !((same_local(&compare.left) && selection_literal(right))
        || (selection_literal(&compare.left) && same_local(right)))
    {
        return false;
    }
    let Some((row_target, call)) = row.text.split_once('=') else {
        return false;
    };
    if row_target.trim() != target.id.as_str() {
        return false;
    }
    // The row must be this test's own assignment. Rows come from every
    // related test of the file, and an earlier test's `result = owner([1, 5])`
    // must not stand in for this test's call on other arguments.
    let own_call = candidate.test.body_text.get(
        assignment.value.range().start().to_usize()..assignment.value.range().end().to_usize(),
    );
    if own_call.is_none_or(|own| own.trim() != call.trim()) {
        return false;
    }
    let mut direct = row.clone();
    direct.text = format!("assert {} == 0", call.trim());
    is_direct_integer_sequence_assertion(&direct, owner, candidate)
}
