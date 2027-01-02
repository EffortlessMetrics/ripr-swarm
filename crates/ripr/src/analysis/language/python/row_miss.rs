//! Row-local `RelatedTestMiss` for Python related tests (#5491,
//! RIPR-SPEC-0224 language-neutral contract).
//!
//! `miss` explains one related-test row and is evidence, not a verdict: this
//! pass reads the finished class and the retained row evidence and writes only
//! `RelatedTest::miss`. It never changes the class, stages, confidence,
//! ordering, repair placement or identity.
//!
//! Emitted on a `weakly_exposed` finding without a static limit, only from
//! facts the row owns (a finding-wide fact never lends a row its reason). The
//! one other case is a `static_unknown` finding with a `helper_owner_call`
//! test, whose caller-reach rows that show an ungraded assertion carry
//! `observation_unconfirmed` (#21313):
//!
//! - `weak_assertion`: the family-selected assertion (#5572) is weak or smoke.
//! - `missing_input`: a strong family-selected assertion on a predicate change
//!   whose own owner calls all resolve both compared operands off the boundary
//!   (`python_row_boundary_omission`). Fail closed: an unbound call, an
//!   unresolved or computed operand, or another row's input is unknown, never
//!   an omission.
//! - `no_call_path`: a `same_stem` or `test_name_similarity` row whose own
//!   closed body provably never reaches the owner (`row_reach`, #10040):
//!   only vouched builtin/API calls, no fixtures, hooks, conftest
//!   declarations, module effects or dynamic construct, and no mention of the
//!   owner at all. A function, method or classmethod owner only.
//! - `no_assertion`: a call-bearing row whose test is
//!   `extraction_complete_no_assertion` (#5571) after the conftest chain pass
//!   (#6657), with no activation control and no unread bare sibling module.
//!   Parametrize is activation evidence, never an oracle. Anything
//!   assertion-like, custom or dynamic is unresolved admission and keeps the
//!   row at `miss: None`.
//! - `observation_unconfirmed`: a strong family-selected assertion that this
//!   row alone neither credits as observing the changed sink nor judges to be
//!   affirmatively on another sink (that case carries no reason; see
//!   `assertion_not_observing` below). No credit never becomes a claimed
//!   mismatch. A local stand-in row
//!   (`fee = Mock(...)` shadowing the imported owner) lands here too:
//!   stand-in detection is textual and errs toward withholding credit.
//!
//! Deliberately not emitted, so the row stays `miss: None`:
//!
//! - `no_call_path` on every other name-or-location-only row (and fixture,
//!   helper, dunder and activation-limited relations): a body that calls
//!   anything RIPR cannot vouch for, mentions the owner, or sits under hooks,
//!   fixtures or conftest declarations can still reach it (callbacks and
//!   aliases, parametrize and fixture `params`, `usefixtures`, module
//!   `pytestmark`, plugins), so the claim is withheld rather than guessed.
//! - `assertion_not_observing`: not emitted. Known limit: a strong row that
//!   row sink alignment judges `AffirmativelyOtherSink` (#5574) carries no
//!   reason (`miss: None`) unless the `missing_input` proof applies first.
//!   That judgement rests partly on the assertion text not naming the changed
//!   owner, and an assertion can read the owner's output without naming it, so
//!   the miss waits until it rests only on positive evidence that the
//!   assertion reads a different owner, value or sink.
//! - `assertion_not_credited`: no typed established refusal exists (#5446);
//!   skip / xfail rows stay `activation_limited` with no oracle credit.
//! - `missing_exact_assertion`: the row observes the changed sink with a strong
//!   family-selected assertion but does not pin the finding's exact
//!   discriminator (#5575 / `row_discriminator_coverage`).
//!
//! A `helper_owner_call`, `cross_module_caller_call` or `route_helper_call`
//! row (the test calls a caller of the owner, #4568, #12955, #14150) is
//! reach-only: it never earns oracle credit, so the finding's
//! class, stages and repair routing never read its assertion. It still shows
//! the assertion the test makes on the caller's result (#17855): the row's
//! `oracle` text and `oracle_kind` are filled from the family-selected
//! assertion, its `oracle_strength` stays `unknown` ("not graded against this
//! probe") and its miss is `observation_unconfirmed`. Without this the row
//! read "uses no oracle" for a test that asserts the exact result of the
//! public call. A row that calls the owner but asserts only another behavior
//! family (an exact return value beside a changed `raise`) is shown the same
//! way (#20254).
//!
//! `missing_input` carries `RelatedTest::miss_support` (#5564): the finding's
//! predicate boundary fact, attached only because this row's own omission
//! proof holds against it. When no boundary fact exists the row keeps the miss
//! with no support and renders the generic wording. No other miss carries
//! support.

use super::admission::PythonAssertionAdmission;
use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::boundary::python_row_boundary_omission;
use super::method_result_local::is_condition_line;
use super::related_tests::{PythonRelatedCandidate, PythonRelationKind};
use super::row_discriminator_coverage::evaluate_row_discriminator_coverage;
use super::row_reach::row_cannot_reach_owner;
use super::sink_alignment::{
    AlignmentPrep, AlignmentSite, ChangedLineFacts, PythonRowSinkAlignmentState,
    SinkAlignmentChange, classify_sink_alignment_prepared, row_sink_alignments_prepared,
};
use super::{PythonOwner, PythonTest};
use crate::domain::{
    ExposureClass, MissingDiscriminatorFact, OracleStrength, ProbeFamily, RelatedTest,
    RelatedTestMiss, RelatedTestMissSupport,
};

/// The changed line, as the classifier saw it.
pub(super) struct RowMissChange<'a> {
    pub(super) owner: &'a PythonOwner,
    pub(super) line_text: &'a str,
    pub(super) old_line_text: Option<&'a str>,
    /// What the finding read about the changed line (#9833 guard entry,
    /// #17962 unread effect), so each row is read the same way.
    pub(super) line_facts: ChangedLineFacts,
    /// The changed line can decide the owner's returned value
    /// (`owner_method_result::changed_line_feeds_return`, #18849).
    pub(super) feeds_return: bool,
    /// The joined enclosing literal (new, old) of a multi-line literal element
    /// change, so a row is rechecked against the same element gate as the finding.
    pub(super) literal_pair: Option<&'a (String, String)>,
    /// Names the owner declares `global` (#17644).
    pub(super) module_globals: &'a [String],
    pub(super) result_selectors: Option<&'a [String]>,
    /// The one member of the returned object the changed line stores (#17865).
    pub(super) other_member: Option<&'a super::result_other_member::MemberStore>,
    /// The changed line is a `self` field store the returned value cannot carry (#19409).
    pub(super) unreturned_field_store: bool,
    /// The fields only a returned `self` carries (#19495 item 2).
    pub(super) self_returned_fields: &'a [String],
    /// The owner's file, where the caller has it (#23094).
    pub(super) owner_source: Option<&'a str>,
    /// The result fields the change leaves alone (#21283).
    pub(super) fields_apart: Option<&'a super::sink_alignment::field_apart::FieldsApart>,
    /// The changed store reaches no result and no test reads it (#17962).
    pub(super) unread_store: bool,
    /// Members of the built object that cannot read the changed argument (#20390).
    pub(super) unread_members: &'a [String],
    pub(super) focus: &'a PythonAssertionFocus,
    /// The finding's changed-boundary fact. It describes the change, not a
    /// row: a row may carry it as `miss_support` only after that row's own
    /// omission proof (`python_row_boundary_omission`) holds against it.
    pub(super) boundary_fact: Option<&'a MissingDiscriminatorFact>,
    /// The finding's typed exact-discriminator for this probe family (#5575).
    pub(super) exact_discriminator_fact: Option<&'a MissingDiscriminatorFact>,
}

/// Annotate `rows` (one per `candidates` entry, in order) in place.
pub(super) fn annotate_row_misses(
    rows: &mut [RelatedTest],
    candidates: &[PythonRelatedCandidate<'_>],
    class: &ExposureClass,
    has_static_limit: bool,
    change: &RowMissChange<'_>,
    prep: &AlignmentPrep<'_>,
) {
    // Class gate: only a concrete supported gap class carries row misses. A
    // `static_unknown` finding with a test that calls a caller of the owner
    // (#21313) still shows what each of them asserts.
    let only_shown = matches!(class, ExposureClass::StaticUnknown)
        && candidates
            .iter()
            .any(|candidate| candidate.relation == PythonRelationKind::HelperOwnerCall);
    if !only_shown && (has_static_limit || !matches!(class, ExposureClass::WeaklyExposed)) {
        return;
    }
    // Rows are built one per candidate, in order (`classify.rs`), and nothing
    // reorders them before this pass. Fail closed if that ever stops holding:
    // a row must never take another test's reason.
    if rows.len() != candidates.len()
        || rows.iter().zip(candidates).any(|(row, candidate)| {
            row.name != candidate.test.name
                || row.file != candidate.test.file
                || row.line != candidate.test.line
        })
    {
        return;
    }
    // Built once per owner by the caller; each strong row is still aligned on
    // its own.
    for (row, candidate) in rows.iter_mut().zip(candidates) {
        // Beside a limit, a test that calls the owner itself keeps its reading.
        if only_shown && candidate.relation.uses_oracle() {
            continue;
        }
        if show_ungraded_assertion(row, candidate, change.focus) {
            row.miss = Some(RelatedTestMiss::ObservationUnconfirmed);
            row.miss_support = None;
            continue;
        }
        if only_shown {
            continue;
        }
        row.miss = row_miss(row, candidate, candidates, change, prep);
        // #5564: `missing_input` is assigned only from this row's own
        // omission proof, so the boundary that proof was made against is
        // this row's support. Any other miss carries none; a missing
        // boundary fact leaves the row generic.
        row.miss_support = match row.miss {
            Some(RelatedTestMiss::MissingInput) => {
                change.boundary_fact.map(RelatedTestMissSupport::from_fact)
            }
            Some(RelatedTestMiss::MissingExactAssertion) => change
                .exact_discriminator_fact
                .map(RelatedTestMissSupport::from_fact),
            _ => None,
        };
    }
}

/// The first row whose own strong assertion ripr could not confirm or rule out.
/// When the changed line is a branch condition and no row says so itself, the
/// first strong row without a reason counts too: the branch may change anything
/// the test reads later, and ripr has not shown that this assertion misses it.
/// An assertion recovered from a helper the test calls is left out: its row
/// shows the helper call, and the finding keeps its plain request (#22151).
pub(super) fn unconfirmed_strong_row<'a>(
    rows: &'a [RelatedTest],
    candidates: &[PythonRelatedCandidate<'_>],
    line_text: &str,
) -> Option<&'a RelatedTest> {
    let strong_row = |miss: Option<RelatedTestMiss>| {
        rows.iter().zip(candidates).find_map(|(row, candidate)| {
            (row.oracle_strength == OracleStrength::Strong
                && row.miss == miss
                && candidate.relation.uses_oracle()
                && selected_assertion(row, candidate)
                    .is_some_and(|assertion| !assertion.helper_origin.is_helper()))
            .then_some(row)
        })
    };
    strong_row(Some(RelatedTestMiss::ObservationUnconfirmed)).or_else(|| {
        is_condition_line(line_text)
            .then(|| strong_row(None))
            .flatten()
    })
}

/// For a row with no oracle whose test does assert, show that assertion
/// instead of reading "uses no oracle": the one a caller-reach row
/// (`helper_owner_call`, `cross_module_caller_call`, `route_helper_call`) makes
/// on the caller's result (#17855), or the strongest one of a row that calls
/// the owner but asserts only another behavior family (#20254). The assertion is
/// shown, never graded: `oracle_strength` stays `unknown`, and the caller
/// returns `true` so the row is marked `observation_unconfirmed`. Runs after
/// the class and every stage are final, so no decision reads what it writes.
fn show_ungraded_assertion(
    row: &mut RelatedTest,
    candidate: &PythonRelatedCandidate<'_>,
    focus: &PythonAssertionFocus,
) -> bool {
    if !(candidate.relation.uses_oracle()
        || matches!(
            candidate.relation,
            PythonRelationKind::HelperOwnerCall
                | PythonRelationKind::CrossModuleCallerCall
                | PythonRelationKind::RouteHelperCall
        ))
        || row.oracle.is_some()
        || row.oracle_strength != OracleStrength::Unknown
    {
        return false;
    }
    let assertions = &candidate.test.assertions;
    let Some(assertion) = select_relevant_assertion(assertions, Some(focus))
        .assertion()
        .or_else(|| select_relevant_assertion(assertions, None).assertion())
    else {
        return false;
    };
    row.oracle = Some(assertion.text.clone());
    row.oracle_kind = assertion.oracle_kind.clone();
    true
}

fn row_miss(
    row: &RelatedTest,
    candidate: &PythonRelatedCandidate<'_>,
    candidates: &[PythonRelatedCandidate<'_>],
    change: &RowMissChange<'_>,
    prep: &AlignmentPrep<'_>,
) -> Option<RelatedTestMiss> {
    // A row related by name or location only (or a fixture, helper or dunder
    // protocol relation) carries no reason here: see the module docs.
    if !candidate.relation.uses_oracle() {
        return no_call_path_miss(candidate, change.owner);
    }
    // No selected assertion (none recognized, or none family-relevant):
    // admission is the authority, and only its established-absence state
    // writes `no_assertion`.
    if row.oracle.is_none() {
        return no_assertion_miss(candidate.test, change.owner);
    }
    match row.oracle_strength {
        // A plain truthiness check can catch a changed arm of a compound
        // predicate. Its smoke grade alone cannot establish that it misses.
        OracleStrength::Smoke
            if matches!(change.focus.family(), ProbeFamily::Predicate)
                && selected_assertion(row, candidate)
                    .and_then(|assertion| assertion.bare_bool_call.as_ref())
                    .is_some_and(|call| call.callee == change.owner.name)
                && super::boundary::relational_operators(change.line_text).len() > 1 =>
        {
            Some(RelatedTestMiss::ObservationUnconfirmed)
        }
        OracleStrength::Weak | OracleStrength::Smoke => Some(RelatedTestMiss::WeakAssertion),
        OracleStrength::Strong => strong_row_miss(row, candidate, candidates, change, prep),
        _ => None,
    }
}

/// `no_assertion`: the row calls the owner and its test is established to hold no
/// assertion-like construct. Admission (`admission.rs`) is the authority, the
/// conftest chain pass (`fixtures.rs`, #6657) has already withheld every test
/// a conftest can assert around, and this adds the row-local fail-closed
/// guards: a test with a skip / xfail / expected-failure control is never
/// credited with a reason it cannot reach, and a bare-importable module
/// beside the test (test support RIPR cannot read) other than the module or
/// package under test keeps the row unknown. Invisible limits stay documented in RIPR-SPEC-0224.
fn no_assertion_miss(test: &PythonTest, owner: &PythonOwner) -> Option<RelatedTestMiss> {
    (test.assertion_admission == PythonAssertionAdmission::NoAssertionLike
        && test.assertions.is_empty()
        && !super::test_activation::has_activation_control(test)
        && test
            .bare_sibling_modules
            .iter()
            .all(|module| owner.file.starts_with(module)))
    .then_some(RelatedTestMiss::NoAssertion)
}

/// `no_call_path` (#10040): a row related by file stem or test name only,
/// whose own closed body (`row_cannot_reach_owner`) provably never reaches the
/// owner. Every other name-only row, and every fixture, helper, dunder and
/// activation-limited relation, keeps no miss: the claim is the row's own
/// reachability fact, never absence of an extracted call.
fn no_call_path_miss(
    candidate: &PythonRelatedCandidate<'_>,
    owner: &PythonOwner,
) -> Option<RelatedTestMiss> {
    (matches!(
        candidate.relation,
        PythonRelationKind::SameStem | PythonRelationKind::TestNameSimilarity
    ) && row_cannot_reach_owner(owner, candidate.test))
    .then_some(RelatedTestMiss::NoCallPath)
}

fn strong_row_miss(
    row: &RelatedTest,
    candidate: &PythonRelatedCandidate<'_>,
    candidates: &[PythonRelatedCandidate<'_>],
    change: &RowMissChange<'_>,
    prep: &AlignmentPrep<'_>,
) -> Option<RelatedTestMiss> {
    if matches!(change.focus.family(), ProbeFamily::Predicate)
        && python_row_boundary_omission(
            change.line_text,
            change.old_line_text,
            change.owner,
            candidate,
            candidates,
            change.focus,
        )
    {
        return Some(RelatedTestMiss::MissingInput);
    }
    let alignment = classify_sink_alignment_prepared(
        change.owner,
        std::slice::from_ref(row),
        prep,
        change.line_facts,
        AlignmentSite {
            literal_pair: change.literal_pair,
            result_selectors: change.result_selectors,
            other_member: change.other_member,
            none_pins: None,
            module_globals: change.module_globals,
            feeds_return: change.feeds_return,
            unreturned_field_store: change.unreturned_field_store,
            self_returned_fields: change.self_returned_fields,
            owner_source: change.owner_source,
            fields_apart: change.fields_apart,
            unread_store: change.unread_store,
            unread_members: change.unread_members,
        },
        SinkAlignmentChange {
            line_text: change.line_text,
            old_line_text: change.old_line_text,
            membership_pins: &[],
        },
    );
    if alignment.observes() {
        let oracle_shape =
            selected_assertion(row, candidate).map(|assertion| assertion.oracle_shape);
        let result = evaluate_row_discriminator_coverage(
            change.focus.family(),
            change.exact_discriminator_fact,
            true,
            oracle_shape,
            row.oracle.as_deref(),
            &row.oracle_kind,
            &row.oracle_strength,
        );
        return (result.coverage
            == super::row_discriminator_coverage::PythonRowDiscriminatorCoverage::ObservesSurfaceButNotExact)
            .then_some(RelatedTestMiss::MissingExactAssertion);
    }
    let row_states = row_sink_alignments_prepared(
        change.owner,
        change.line_text,
        change.old_line_text,
        std::slice::from_ref(row),
        prep,
        change.line_facts,
        AlignmentSite {
            literal_pair: change.literal_pair,
            result_selectors: change.result_selectors,
            other_member: change.other_member,
            none_pins: None,
            module_globals: change.module_globals,
            feeds_return: change.feeds_return,
            unreturned_field_store: change.unreturned_field_store,
            self_returned_fields: change.self_returned_fields,
            owner_source: change.owner_source,
            fields_apart: change.fields_apart,
            unread_store: change.unread_store,
            unread_members: change.unread_members,
        },
    );
    match row_states.first().map(|state| state.state) {
        Some(PythonRowSinkAlignmentState::AffirmativelyOtherSink) => None,
        _ => Some(RelatedTestMiss::ObservationUnconfirmed),
    }
}

fn selected_assertion<'a>(
    row: &RelatedTest,
    candidate: &PythonRelatedCandidate<'a>,
) -> Option<&'a super::PythonAssertion> {
    row.oracle.as_ref().and_then(|text| {
        candidate
            .test
            .assertions
            .iter()
            .find(|assertion| assertion.text == *text)
    })
}
